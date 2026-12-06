//! # monitex-store
//!
//! Adaptador SQLite del puerto [`Store`] (definido en `monitex-core`).
//!
//! - WAL + `foreign_keys=ON` + `busy_timeout`.
//! - Migraciones embebidas con `sqlx::migrate!` (el binario se auto-migra).
//! - Toda consulta filtra por `account_id` cuando aplica (multi-tenant).
//!
//! El porqué de SQLite está en `docs/adr/0003-sqlite-primero.md`.

pub mod maintenance;

pub use maintenance::{MaintenanceReport, run_maintenance};

use std::str::FromStr;
use std::time::Duration;

use monitex_core::account::Account;
use monitex_core::channel::{Channel, ChannelConfig, NewChannel};
use monitex_core::check::{CheckResult, CheckSnapshot, ErrorKind};
use monitex_core::ids::{AccountId, ChannelId, EventId, IncidentId, MonitorId, ProjectId};
use monitex_core::incident::{Incident, IncidentEvent, IncidentEventKind, IncidentSummary};
use monitex_core::monitor::{HttpMethod, Monitor, MonitorKind, NewMonitor};
use monitex_core::outbox::{OutboxEntry, OutboxItem, OutboxStatus};
use monitex_core::plan::Plan;
use monitex_core::project::{NewProject, Project};
use monitex_core::repo::{
    DailyReportRow, MetricsSnapshot, MonitorFilter, MonitorStats, StorageError, Store,
    StoredAuthCode,
};
use monitex_core::time::{Clock, SystemClock};
use monitex_core::time::{Timestamp, unix_ms};
use monitex_core::user::{SessionContext, User};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{FromRow, SqlitePool};

/// Implementación SQLite del puerto de almacenamiento.
#[derive(Debug, Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
    path: Option<std::path::PathBuf>,
}

impl SqliteStore {
    /// Abre (o crea) la base de datos en `path`.
    ///
    /// # Errores
    /// Devuelve [`StorageError`] si no se puede abrir o crear el archivo.
    pub async fn open(path: impl AsRef<std::path::Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| StorageError::Database(error.to_string()))?;
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await
            .map_err(db_error)?;
        Ok(Self {
            pool,
            path: Some(path.to_path_buf()),
        })
    }

    /// Base de datos en memoria (tests).
    ///
    /// # Errores
    /// Devuelve [`StorageError`] si no se puede inicializar SQLite.
    pub async fn open_in_memory() -> Result<Self, StorageError> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(|error| StorageError::Database(error.to_string()))?
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(db_error)?;
        Ok(Self { pool, path: None })
    }

    /// Aplica las migraciones embebidas.
    ///
    /// # Errores
    /// Devuelve [`StorageError`] si una migración falla.
    pub async fn migrate(&self) -> Result<(), StorageError> {
        sqlx::migrate!("./migrations")
            .run(&self.pool)
            .await
            .map_err(|error| StorageError::Database(error.to_string()))
    }

    /// Acceso al pool (para herramientas y tests).
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Tamaños reales de la BD: `(archivo principal, WAL)` en bytes.
    ///
    /// En una BD en memoria devuelve `(0, 0)`.
    pub(crate) fn db_sizes(&self) -> (i64, i64) {
        let Some(path) = self.path.as_deref() else {
            return (0, 0);
        };
        let size = |candidate: &std::path::Path| {
            std::fs::metadata(candidate)
                .map(|metadata| metadata.len() as i64)
                .unwrap_or(0)
        };
        let mut wal = path.as_os_str().to_owned();
        wal.push("-wal");
        (size(path), size(std::path::Path::new(&wal)))
    }
}

#[async_trait::async_trait]
impl Store for SqliteStore {
    async fn bootstrap(&self) -> Result<Account, StorageError> {
        let existing = sqlx::query_as::<_, AccountRow>(
            "SELECT id, name, slug, plan_code, created_at FROM accounts ORDER BY id LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        if let Some(row) = existing {
            return account_from_row(row);
        }
        let now = unix_ms();
        let result = sqlx::query(
            "INSERT INTO accounts (name, slug, plan_code, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind("Local")
        .bind("local")
        .bind(Plan::SELFHOSTED)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(Account {
            id: AccountId::new(result.last_insert_rowid()),
            name: "Local".to_owned(),
            slug: "local".to_owned(),
            plan_code: Plan::SELFHOSTED.to_owned(),
            created_at: now,
        })
    }

    async fn account(&self, id: AccountId) -> Result<Account, StorageError> {
        let row = sqlx::query_as::<_, AccountRow>(
            "SELECT id, name, slug, plan_code, created_at FROM accounts WHERE id = ?",
        )
        .bind(id.as_i64())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(StorageError::NotFound)?;
        account_from_row(row)
    }

    async fn plan(&self, code: &str) -> Result<Plan, StorageError> {
        let row = sqlx::query_as::<_, PlanRow>(
            "SELECT code, name, max_projects, max_monitors, min_interval_s, max_channels,
                    retention_days, features_json, price_cents, currency, is_public
             FROM plans WHERE code = ?",
        )
        .bind(code)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(StorageError::NotFound)?;
        plan_from_row(row)
    }

    async fn list_plans(&self) -> Result<Vec<Plan>, StorageError> {
        let rows = sqlx::query_as::<_, PlanRow>(
            "SELECT code, name, max_projects, max_monitors, min_interval_s, max_channels,
                    retention_days, features_json, price_cents, currency, is_public
             FROM plans ORDER BY price_cents, code",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter().map(plan_from_row).collect()
    }

    async fn list_projects(&self, account: AccountId) -> Result<Vec<Project>, StorageError> {
        let rows = sqlx::query_as::<_, ProjectRow>(
            "SELECT id, account_id, name, slug, color, created_at
             FROM projects WHERE account_id = ? ORDER BY id",
        )
        .bind(account.as_i64())
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter().map(project_from_row).collect()
    }

    async fn create_project(&self, new: &NewProject) -> Result<Project, StorageError> {
        let now = unix_ms();
        let result = sqlx::query(
            "INSERT INTO projects (account_id, name, slug, color, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(new.account_id.as_i64())
        .bind(&new.name)
        .bind(&new.slug)
        .bind(new.color.as_deref())
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(Project {
            id: ProjectId::new(result.last_insert_rowid()),
            account_id: new.account_id,
            name: new.name.clone(),
            slug: new.slug.clone(),
            color: new.color.clone(),
            created_at: now,
        })
    }

    async fn delete_project(&self, id: ProjectId) -> Result<(), StorageError> {
        let result = sqlx::query("DELETE FROM projects WHERE id = ?")
            .bind(id.as_i64())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn count_projects(&self, account: AccountId) -> Result<i64, StorageError> {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM projects WHERE account_id = ?")
            .bind(account.as_i64())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)
    }

    async fn list_monitors(&self, filter: &MonitorFilter) -> Result<Vec<Monitor>, StorageError> {
        let account = filter.account.map(|id| id.as_i64());
        let project = filter.project.map(|id| id.as_i64());
        let enabled_only = i64::from(filter.enabled_only);
        let rows = sqlx::query_as::<_, MonitorRow>(
            "SELECT id, account_id, project_id, name, kind, target, method, headers_json,
                    expected_status, keyword, interval_s, timeout_ms, retries_down, retries_up,
                    enabled, created_at, updated_at
             FROM monitors
             WHERE (? IS NULL OR account_id = ?)
               AND (? IS NULL OR project_id = ?)
               AND (? = 0 OR enabled = 1)
             ORDER BY id",
        )
        .bind(account)
        .bind(account)
        .bind(project)
        .bind(project)
        .bind(enabled_only)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter().map(monitor_from_row).collect()
    }

    async fn monitor(&self, id: MonitorId) -> Result<Monitor, StorageError> {
        let row = sqlx::query_as::<_, MonitorRow>(
            "SELECT id, account_id, project_id, name, kind, target, method, headers_json,
                    expected_status, keyword, interval_s, timeout_ms, retries_down, retries_up,
                    enabled, created_at, updated_at
             FROM monitors WHERE id = ?",
        )
        .bind(id.as_i64())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(StorageError::NotFound)?;
        monitor_from_row(row)
    }

    async fn create_monitor(&self, new: &NewMonitor) -> Result<Monitor, StorageError> {
        let now = unix_ms();
        let headers_json = serde_json::to_string(&new.headers)
            .map_err(|error| StorageError::InvalidData(error.to_string()))?;
        let result = sqlx::query(
            "INSERT INTO monitors (account_id, project_id, name, kind, target, method,
                                   headers_json, expected_status, keyword, interval_s, timeout_ms,
                                   retries_down, retries_up, enabled, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new.account_id.as_i64())
        .bind(new.project_id.as_i64())
        .bind(&new.name)
        .bind(new.kind.as_str())
        .bind(&new.target)
        .bind(new.method.as_str())
        .bind(&headers_json)
        .bind(new.expected_status.map(i64::from))
        .bind(new.keyword.as_deref())
        .bind(i64::from(new.interval_s))
        .bind(new.timeout_ms as i64)
        .bind(i64::from(new.retries_down))
        .bind(i64::from(new.retries_up))
        .bind(i64::from(new.enabled))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(Monitor {
            id: MonitorId::new(result.last_insert_rowid()),
            account_id: new.account_id,
            project_id: new.project_id,
            name: new.name.clone(),
            kind: new.kind,
            target: new.target.clone(),
            method: new.method,
            headers: new.headers.clone(),
            expected_status: new.expected_status,
            keyword: new.keyword.clone(),
            interval_s: new.interval_s,
            timeout_ms: new.timeout_ms,
            retries_down: new.retries_down,
            retries_up: new.retries_up,
            enabled: new.enabled,
            created_at: now,
            updated_at: now,
        })
    }

    async fn set_monitor_enabled(&self, id: MonitorId, enabled: bool) -> Result<(), StorageError> {
        let result = sqlx::query("UPDATE monitors SET enabled = ?, updated_at = ? WHERE id = ?")
            .bind(i64::from(enabled))
            .bind(unix_ms())
            .bind(id.as_i64())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn count_monitors(&self, account: AccountId) -> Result<i64, StorageError> {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM monitors WHERE account_id = ?")
            .bind(account.as_i64())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)
    }

    async fn insert_check(&self, check: &CheckResult) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO check_results
                (monitor_id, checked_at, ok, latency_ms, status_code, error_kind, tls_days)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(check.monitor_id.as_i64())
        .bind(check.checked_at)
        .bind(i64::from(check.ok))
        .bind(i64::from(check.latency_ms))
        .bind(check.status_code.map(i64::from))
        .bind(check.error_kind.map(ErrorKind::as_str))
        .bind(check.tls_days.map(i64::from))
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn recent_checks(
        &self,
        monitor: MonitorId,
        limit: u32,
    ) -> Result<Vec<CheckSnapshot>, StorageError> {
        let rows = sqlx::query_as::<_, CheckRow>(
            "SELECT id, monitor_id, checked_at, ok, latency_ms, status_code, error_kind, tls_days
             FROM check_results WHERE monitor_id = ?
             ORDER BY checked_at DESC, id DESC LIMIT ?",
        )
        .bind(monitor.as_i64())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(rows
            .into_iter()
            .map(|row| CheckSnapshot {
                ok: row.ok != 0,
                error: row
                    .error_kind
                    .and_then(|kind| ErrorKind::from_str_lossy(&kind)),
            })
            .collect())
    }

    async fn latest_check(&self, monitor: MonitorId) -> Result<Option<CheckResult>, StorageError> {
        let row = sqlx::query_as::<_, CheckRow>(
            "SELECT id, monitor_id, checked_at, ok, latency_ms, status_code, error_kind, tls_days
             FROM check_results WHERE monitor_id = ?
             ORDER BY checked_at DESC, id DESC LIMIT 1",
        )
        .bind(monitor.as_i64())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        row.map(check_from_row).transpose()
    }

    async fn find_open_incident(
        &self,
        monitor: MonitorId,
    ) -> Result<Option<Incident>, StorageError> {
        let row = sqlx::query_as::<_, IncidentRow>(
            "SELECT id, monitor_id, started_at, resolved_at, cause, acknowledged_at
             FROM incidents WHERE monitor_id = ? AND resolved_at IS NULL LIMIT 1",
        )
        .bind(monitor.as_i64())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        row.map(incident_from_row).transpose()
    }

    async fn insert_incident(
        &self,
        monitor: MonitorId,
        cause: Option<ErrorKind>,
        started_at: Timestamp,
    ) -> Result<Incident, StorageError> {
        let result = sqlx::query(
            "INSERT INTO incidents (account_id, monitor_id, started_at, cause)
             SELECT account_id, id, ?, ? FROM monitors WHERE id = ?",
        )
        .bind(started_at)
        .bind(cause.map(ErrorKind::as_str))
        .bind(monitor.as_i64())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(Incident {
            id: IncidentId::new(result.last_insert_rowid()),
            monitor_id: monitor,
            started_at,
            resolved_at: None,
            cause,
            acknowledged_at: None,
        })
    }

    async fn resolve_incident(
        &self,
        incident: IncidentId,
        resolved_at: Timestamp,
    ) -> Result<(), StorageError> {
        let result = sqlx::query(
            "UPDATE incidents SET resolved_at = ? WHERE id = ? AND resolved_at IS NULL",
        )
        .bind(resolved_at)
        .bind(incident.as_i64())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn insert_event(
        &self,
        incident: IncidentId,
        event: &IncidentEvent,
    ) -> Result<EventId, StorageError> {
        let result = sqlx::query(
            "INSERT INTO incident_events (incident_id, kind, message, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(incident.as_i64())
        .bind(event.kind.as_str())
        .bind(event.message.as_deref())
        .bind(event.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(EventId::new(result.last_insert_rowid()))
    }

    async fn project(&self, id: ProjectId) -> Result<Project, StorageError> {
        let row = sqlx::query_as::<_, ProjectRow>(
            "SELECT id, account_id, name, slug, color, created_at FROM projects WHERE id = ?",
        )
        .bind(id.as_i64())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(StorageError::NotFound)?;
        project_from_row(row)
    }

    async fn last_event_at(
        &self,
        incident: IncidentId,
        kind: IncidentEventKind,
    ) -> Result<Option<Timestamp>, StorageError> {
        sqlx::query_scalar::<_, Option<i64>>(
            "SELECT MAX(created_at) FROM incident_events WHERE incident_id = ? AND kind = ?",
        )
        .bind(incident.as_i64())
        .bind(kind.as_str())
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)
    }

    async fn create_channel(
        &self,
        new: &NewChannel,
        secret_enc: Option<&[u8]>,
    ) -> Result<Channel, StorageError> {
        if let Err(error) = new.validate() {
            return Err(StorageError::InvalidData(error.to_string()));
        }
        let now = unix_ms();
        let config_json = serde_json::to_string(&new.config)
            .map_err(|error| StorageError::InvalidData(error.to_string()))?;
        let result = sqlx::query(
            "INSERT INTO channels (account_id, name, kind, config_json, secret_enc, enabled, created_at)
             VALUES (?, ?, ?, ?, ?, 1, ?)",
        )
        .bind(new.account_id.as_i64())
        .bind(&new.name)
        .bind(new.config.kind().as_str())
        .bind(&config_json)
        .bind(secret_enc)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(Channel {
            id: ChannelId::new(result.last_insert_rowid()),
            account_id: new.account_id,
            name: new.name.clone(),
            config: new.config.clone(),
            has_secret: secret_enc.is_some(),
            enabled: true,
            created_at: now,
        })
    }

    async fn list_channels(&self, account: AccountId) -> Result<Vec<Channel>, StorageError> {
        let rows = sqlx::query_as::<_, ChannelRow>(
            "SELECT id, account_id, name, kind, config_json,
                    secret_enc IS NOT NULL AS has_secret, enabled, created_at
             FROM channels WHERE account_id = ? ORDER BY id",
        )
        .bind(account.as_i64())
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter().map(channel_from_row).collect()
    }

    async fn channel(&self, id: ChannelId) -> Result<Channel, StorageError> {
        let row = sqlx::query_as::<_, ChannelRow>(
            "SELECT id, account_id, name, kind, config_json,
                    secret_enc IS NOT NULL AS has_secret, enabled, created_at
             FROM channels WHERE id = ?",
        )
        .bind(id.as_i64())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(StorageError::NotFound)?;
        channel_from_row(row)
    }

    async fn channel_secret(&self, id: ChannelId) -> Result<Option<Vec<u8>>, StorageError> {
        let row = sqlx::query_scalar::<_, Option<Vec<u8>>>(
            "SELECT secret_enc FROM channels WHERE id = ?",
        )
        .bind(id.as_i64())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        row.ok_or(StorageError::NotFound)
    }

    async fn set_channel_enabled(&self, id: ChannelId, enabled: bool) -> Result<(), StorageError> {
        let result = sqlx::query("UPDATE channels SET enabled = ? WHERE id = ?")
            .bind(if enabled { 1_i64 } else { 0_i64 })
            .bind(id.as_i64())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn delete_channel(&self, id: ChannelId) -> Result<(), StorageError> {
        let result = sqlx::query("DELETE FROM channels WHERE id = ?")
            .bind(id.as_i64())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn set_monitor_icon(
        &self,
        id: MonitorId,
        png: &[u8],
        fetched_at: i64,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO monitor_icons (monitor_id, png, fetched_at) VALUES (?, ?, ?)
             ON CONFLICT(monitor_id) DO UPDATE SET png = excluded.png,
                                                  fetched_at = excluded.fetched_at",
        )
        .bind(id.as_i64())
        .bind(png)
        .bind(fetched_at)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn monitor_icon(&self, id: MonitorId) -> Result<Option<Vec<u8>>, StorageError> {
        let row =
            sqlx::query_scalar::<_, Vec<u8>>("SELECT png FROM monitor_icons WHERE monitor_id = ?")
                .bind(id.as_i64())
                .fetch_optional(&self.pool)
                .await
                .map_err(db_error)?;
        Ok(row)
    }

    async fn set_channel_secret(
        &self,
        id: ChannelId,
        secret_enc: &[u8],
    ) -> Result<(), StorageError> {
        let result = sqlx::query("UPDATE channels SET secret_enc = ? WHERE id = ?")
            .bind(secret_enc)
            .bind(id.as_i64())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn link_channel(
        &self,
        monitor: MonitorId,
        channel: ChannelId,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT OR IGNORE INTO monitor_channels (monitor_id, channel_id) VALUES (?, ?)",
        )
        .bind(monitor.as_i64())
        .bind(channel.as_i64())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn channels_for_monitor(
        &self,
        monitor: MonitorId,
    ) -> Result<Vec<ChannelId>, StorageError> {
        let ids = sqlx::query_scalar::<_, i64>(
            "SELECT channel_id FROM monitor_channels WHERE monitor_id = ? ORDER BY channel_id",
        )
        .bind(monitor.as_i64())
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(ids.into_iter().map(ChannelId::new).collect())
    }

    async fn enqueue_notification(
        &self,
        account: AccountId,
        incident_event: EventId,
        channel: ChannelId,
        payload_json: &str,
        now: Timestamp,
    ) -> Result<i64, StorageError> {
        let result = sqlx::query(
            "INSERT INTO notification_outbox
                (account_id, incident_event_id, channel_id, payload_json, attempts,
                 next_attempt_at, status)
             VALUES (?, ?, ?, ?, 0, ?, 'pending')",
        )
        .bind(account.as_i64())
        .bind(incident_event.as_i64())
        .bind(channel.as_i64())
        .bind(payload_json)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(result.last_insert_rowid())
    }

    async fn due_notifications(
        &self,
        now: Timestamp,
        limit: u32,
    ) -> Result<Vec<OutboxItem>, StorageError> {
        let rows = sqlx::query_as::<_, OutboxItemRow>(
            "SELECT id, channel_id, payload_json, attempts FROM notification_outbox
             WHERE status = 'pending' AND next_attempt_at <= ?
             ORDER BY next_attempt_at, id LIMIT ?",
        )
        .bind(now)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(rows
            .into_iter()
            .map(|row| OutboxItem {
                id: row.id,
                channel_id: ChannelId::new(row.channel_id),
                payload_json: row.payload_json,
                attempts: row.attempts,
            })
            .collect())
    }

    async fn mark_notification_sent(
        &self,
        id: i64,
        sent_at: Timestamp,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE notification_outbox SET status = 'sent', sent_at = ?, last_error = NULL
             WHERE id = ?",
        )
        .bind(sent_at)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn mark_notification_failed(
        &self,
        id: i64,
        attempts: i64,
        next_attempt_at: Timestamp,
        error: &str,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE notification_outbox SET attempts = ?, next_attempt_at = ?, last_error = ?
             WHERE id = ?",
        )
        .bind(attempts)
        .bind(next_attempt_at)
        .bind(error)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn mark_notification_dead(&self, id: i64, error: &str) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE notification_outbox SET status = 'failed', last_error = ? WHERE id = ?",
        )
        .bind(error)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn outbox_entries(
        &self,
        account: AccountId,
        limit: u32,
    ) -> Result<Vec<OutboxEntry>, StorageError> {
        let rows = sqlx::query_as::<_, OutboxEntryRow>(
            "SELECT o.id, o.channel_id, c.name AS channel_name, o.status, o.attempts,
                    o.next_attempt_at, o.last_error
             FROM notification_outbox o
             JOIN channels c ON c.id = o.channel_id
             WHERE o.account_id = ?
             ORDER BY o.id DESC LIMIT ?",
        )
        .bind(account.as_i64())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok(OutboxEntry {
                    id: row.id,
                    channel_id: ChannelId::new(row.channel_id),
                    channel_name: row.channel_name,
                    status: OutboxStatus::from_str_lossy(&row.status)
                        .ok_or_else(|| invalid(format!("estado desconocido '{}'", row.status)))?,
                    attempts: row.attempts,
                    next_attempt_at: row.next_attempt_at,
                    last_error: row.last_error,
                })
            })
            .collect()
    }

    // ---- Cuentas, usuarios y sesiones (F3) ----

    async fn create_user(
        &self,
        account: AccountId,
        email: &str,
        password_hash: &str,
        role: &str,
    ) -> Result<User, StorageError> {
        let now = unix_ms();
        let result = sqlx::query(
            "INSERT INTO users (account_id, email, password_hash, role, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(account.as_i64())
        .bind(email.trim().to_lowercase())
        .bind(password_hash)
        .bind(role)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(User {
            id: result.last_insert_rowid(),
            account_id: account,
            email: email.trim().to_lowercase(),
            role: role.to_owned(),
            created_at: now,
        })
    }

    async fn user_by_email(&self, email: &str) -> Result<Option<User>, StorageError> {
        let row = sqlx::query_as::<_, UserRow>(
            "SELECT id, account_id, email, role, created_at FROM users
             WHERE email = ? LIMIT 1",
        )
        .bind(email.trim().to_lowercase())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        row.map(user_from_row).transpose()
    }

    async fn user_credentials(&self, email: &str) -> Result<Option<(User, String)>, StorageError> {
        let row = sqlx::query_as::<_, CredentialRow>(
            "SELECT id, account_id, email, role, created_at, password_hash FROM users
             WHERE email = ? LIMIT 1",
        )
        .bind(email.trim().to_lowercase())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        row.map(|row| {
            Ok((
                User {
                    id: row.id,
                    account_id: AccountId::new(row.account_id),
                    email: row.email,
                    role: row.role,
                    created_at: row.created_at,
                },
                row.password_hash,
            ))
        })
        .transpose()
    }

    async fn set_user_password(
        &self,
        email: &str,
        password_hash: &str,
    ) -> Result<(), StorageError> {
        let result = sqlx::query("UPDATE users SET password_hash = ? WHERE email = ?")
            .bind(password_hash)
            .bind(email.trim().to_lowercase())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn list_users(&self, account: AccountId) -> Result<Vec<User>, StorageError> {
        let rows = sqlx::query_as::<_, UserRow>(
            "SELECT id, account_id, email, role, created_at FROM users
             WHERE account_id = ? ORDER BY id",
        )
        .bind(account.as_i64())
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter().map(user_from_row).collect()
    }

    async fn set_user_totp(
        &self,
        user_id: i64,
        secret_enc: Option<&[u8]>,
        enabled: bool,
    ) -> Result<(), StorageError> {
        sqlx::query("UPDATE users SET totp_secret_enc = ?, totp_enabled = ? WHERE id = ?")
            .bind(secret_enc)
            .bind(i64::from(enabled))
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }

    async fn user_totp(&self, user_id: i64) -> Result<Option<(Vec<u8>, bool)>, StorageError> {
        let row = sqlx::query_as::<_, (Option<Vec<u8>>, i64)>(
            "SELECT totp_secret_enc, totp_enabled FROM users WHERE id = ?",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(row.and_then(|(secret, enabled)| secret.map(|secret| (secret, enabled != 0))))
    }

    async fn replace_auth_code(
        &self,
        user_id: i64,
        purpose: &str,
        code_hash: &str,
        expires_at: i64,
        created_at: i64,
    ) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM auth_codes WHERE user_id = ? AND purpose = ?")
            .bind(user_id)
            .bind(purpose)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        sqlx::query(
            "INSERT INTO auth_codes (user_id, purpose, code_hash, expires_at, attempts, created_at)
             VALUES (?, ?, ?, ?, 0, ?)",
        )
        .bind(user_id)
        .bind(purpose)
        .bind(code_hash)
        .bind(expires_at)
        .bind(created_at)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn auth_code(
        &self,
        user_id: i64,
        purpose: &str,
    ) -> Result<Option<StoredAuthCode>, StorageError> {
        let row = sqlx::query_as::<_, (i64, String, i64, i64)>(
            "SELECT id, code_hash, expires_at, attempts FROM auth_codes
             WHERE user_id = ? AND purpose = ?
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(user_id)
        .bind(purpose)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(
            row.map(|(id, code_hash, expires_at, attempts)| StoredAuthCode {
                id,
                code_hash,
                expires_at,
                attempts,
            }),
        )
    }

    async fn bump_auth_code_attempts(&self, id: i64) -> Result<(), StorageError> {
        sqlx::query("UPDATE auth_codes SET attempts = attempts + 1 WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }

    async fn delete_auth_codes(&self, user_id: i64) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM auth_codes WHERE user_id = ?")
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }

    async fn delete_user_sessions(&self, user_id: i64) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM sessions WHERE user_id = ?")
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }

    async fn create_session(
        &self,
        user: i64,
        token_hash: &str,
        created_at: Timestamp,
        expires_at: Timestamp,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO sessions (user_id, token_hash, created_at, expires_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(user)
        .bind(token_hash)
        .bind(created_at)
        .bind(expires_at)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn session_context(
        &self,
        token_hash: &str,
        now: Timestamp,
    ) -> Result<Option<SessionContext>, StorageError> {
        let row = sqlx::query_as::<_, SessionRow>(
            "SELECT u.id AS user_id, u.email, u.role, u.created_at AS user_created_at,
                    u.account_id AS user_account_id,
                    a.id AS account_id, a.name AS account_name, a.slug AS account_slug,
                    a.plan_code, a.created_at AS account_created_at,
                    s.expires_at
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             JOIN accounts a ON a.id = u.account_id
             WHERE s.token_hash = ? AND s.expires_at > ?
             LIMIT 1",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(row.map(|row| {
            let user = User {
                id: row.user_id,
                account_id: AccountId::new(row.user_account_id),
                email: row.email,
                role: row.role,
                created_at: row.user_created_at,
            };
            let account = Account {
                id: AccountId::new(row.account_id),
                name: row.account_name,
                slug: row.account_slug,
                plan_code: row.plan_code,
                created_at: row.account_created_at,
            };
            SessionContext {
                user,
                account,
                expires_at: row.expires_at,
            }
        }))
    }

    async fn delete_session(&self, token_hash: &str) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(token_hash)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }

    async fn purge_expired_sessions(&self, now: Timestamp) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }

    async fn set_account_plan(
        &self,
        account: AccountId,
        plan_code: &str,
    ) -> Result<(), StorageError> {
        self.plan(plan_code).await?;
        let result = sqlx::query("UPDATE accounts SET plan_code = ? WHERE id = ?")
            .bind(plan_code)
            .bind(account.as_i64())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    // ---- Consultas de la UI/API (F3) ----

    async fn update_monitor(&self, monitor: &Monitor) -> Result<(), StorageError> {
        let headers_json = serde_json::to_string(&monitor.headers)
            .map_err(|error| StorageError::InvalidData(error.to_string()))?;
        let result = sqlx::query(
            "UPDATE monitors SET project_id = ?, name = ?, kind = ?, target = ?, method = ?,
                    headers_json = ?, expected_status = ?, keyword = ?, interval_s = ?,
                    timeout_ms = ?, retries_down = ?, retries_up = ?, enabled = ?,
                    updated_at = ?
             WHERE id = ?",
        )
        .bind(monitor.project_id.as_i64())
        .bind(&monitor.name)
        .bind(monitor.kind.as_str())
        .bind(&monitor.target)
        .bind(monitor.method.as_str())
        .bind(&headers_json)
        .bind(monitor.expected_status.map(i64::from))
        .bind(monitor.keyword.as_deref())
        .bind(i64::from(monitor.interval_s))
        .bind(monitor.timeout_ms as i64)
        .bind(i64::from(monitor.retries_down))
        .bind(i64::from(monitor.retries_up))
        .bind(i64::from(monitor.enabled))
        .bind(monitor.updated_at)
        .bind(monitor.id.as_i64())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn delete_monitor(&self, id: MonitorId) -> Result<(), StorageError> {
        let result = sqlx::query("DELETE FROM monitors WHERE id = ?")
            .bind(id.as_i64())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(StorageError::NotFound);
        }
        Ok(())
    }

    async fn count_channels(&self, account: AccountId) -> Result<i64, StorageError> {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM channels WHERE account_id = ?")
            .bind(account.as_i64())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)
    }

    async fn list_incidents(
        &self,
        account: AccountId,
        limit: u32,
    ) -> Result<Vec<IncidentSummary>, StorageError> {
        let rows = sqlx::query_as::<_, IncidentJoinRow>(
            "SELECT i.id, i.monitor_id, i.started_at, i.resolved_at, i.cause,
                    i.acknowledged_at, m.name AS monitor_name
             FROM incidents i
             JOIN monitors m ON m.id = i.monitor_id
             WHERE i.account_id = ?
             ORDER BY i.started_at DESC, i.id DESC LIMIT ?",
        )
        .bind(account.as_i64())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok(IncidentSummary {
                    incident: Incident {
                        id: IncidentId::new(row.id),
                        monitor_id: MonitorId::new(row.monitor_id),
                        started_at: row.started_at,
                        resolved_at: row.resolved_at,
                        cause: row
                            .cause
                            .and_then(|cause| ErrorKind::from_str_lossy(&cause)),
                        acknowledged_at: row.acknowledged_at,
                    },
                    monitor_name: row.monitor_name,
                })
            })
            .collect()
    }

    async fn metrics_snapshot(&self) -> Result<MetricsSnapshot, StorageError> {
        let monitors = sqlx::query_as::<_, (i64, i64, i64, i64)>(
            "SELECT
                COUNT(*),
                COALESCE(SUM(CASE WHEN m.enabled = 1 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN m.enabled = 1 AND
                    (SELECT cr.ok FROM check_results cr
                     WHERE cr.monitor_id = m.id
                     ORDER BY cr.checked_at DESC, cr.id DESC LIMIT 1) = 1
                    THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN m.enabled = 1 AND
                    (SELECT cr.ok FROM check_results cr
                     WHERE cr.monitor_id = m.id
                     ORDER BY cr.checked_at DESC, cr.id DESC LIMIT 1) = 0
                    THEN 1 ELSE 0 END), 0)
             FROM monitors m",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        let incidents_open = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM incidents WHERE resolved_at IS NULL",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        let (outbox_pending, outbox_oldest_at) = sqlx::query_as::<_, (i64, Option<i64>)>(
            "SELECT COUNT(*), MIN(next_attempt_at) FROM notification_outbox
             WHERE sent_at IS NULL",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        let now = SystemClock.now();
        let outbox_oldest_ms = outbox_oldest_at.map(|at| (now - at).max(0));
        let (db_size_bytes, db_wal_bytes) = self.db_sizes();
        Ok(MetricsSnapshot {
            monitors_total: monitors.0,
            monitors_enabled: monitors.1,
            monitors_up: monitors.2,
            monitors_down: monitors.3,
            incidents_open,
            outbox_pending,
            outbox_oldest_ms,
            db_size_bytes,
            db_wal_bytes,
        })
    }

    async fn monitor_stats(
        &self,
        monitor: MonitorId,
        now: Timestamp,
    ) -> Result<MonitorStats, StorageError> {
        let day = 24 * 60 * 60 * 1000_i64;
        let window = |days: i64| now - days * day;
        let mut uptimes = [None, None, None];
        for (index, days) in [1_i64, 7, 30].into_iter().enumerate() {
            let row = sqlx::query_as::<_, (i64, i64)>(
                "SELECT COUNT(*), COALESCE(SUM(ok), 0) FROM check_results
                 WHERE monitor_id = ? AND checked_at >= ?",
            )
            .bind(monitor.as_i64())
            .bind(window(days))
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
            if row.0 > 0 {
                uptimes[index] = Some((row.1 as f64 / row.0 as f64) * 100.0);
            }
        }
        let (checks_24h, _) = sqlx::query_as::<_, (i64, i64)>(
            "SELECT COUNT(*), COALESCE(SUM(ok), 0) FROM check_results
             WHERE monitor_id = ? AND checked_at >= ?",
        )
        .bind(monitor.as_i64())
        .bind(window(1))
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        let mut latencies: Vec<u32> = sqlx::query_scalar::<_, i64>(
            "SELECT latency_ms FROM check_results
             WHERE monitor_id = ? AND checked_at >= ? AND ok = 1
             ORDER BY latency_ms ASC",
        )
        .bind(monitor.as_i64())
        .bind(window(1))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|value| value.max(0) as u32)
        .collect();
        latencies.sort_unstable();
        let (avg_latency_ms, p95_latency_ms, min_latency_ms, max_latency_ms) =
            if latencies.is_empty() {
                (None, None, None, None)
            } else {
                let total: u64 = latencies.iter().map(|value| u64::from(*value)).sum();
                let average = total as f64 / latencies.len() as f64;
                let index = ((latencies.len() as f64) * 0.95).ceil() as usize;
                let p95 = latencies[(index.saturating_sub(1)).min(latencies.len() - 1)];
                (
                    Some(average),
                    Some(p95),
                    Some(latencies[0]),
                    Some(latencies[latencies.len() - 1]),
                )
            };
        let incidents_30d = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM incidents WHERE monitor_id = ? AND started_at >= ?",
        )
        .bind(monitor.as_i64())
        .bind(window(30))
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(MonitorStats {
            uptime_24h: uptimes[0],
            uptime_7d: uptimes[1],
            uptime_30d: uptimes[2],
            checks_24h,
            avg_latency_ms,
            p95_latency_ms,
            min_latency_ms,
            max_latency_ms,
            incidents_30d,
        })
    }

    async fn incidents_for_monitor(
        &self,
        monitor: MonitorId,
        limit: u32,
    ) -> Result<Vec<IncidentSummary>, StorageError> {
        let rows = sqlx::query_as::<_, IncidentJoinRow>(
            "SELECT i.id, i.monitor_id, i.started_at, i.resolved_at, i.cause,
                    i.acknowledged_at, m.name AS monitor_name
             FROM incidents i
             JOIN monitors m ON m.id = i.monitor_id
             WHERE i.monitor_id = ?
             ORDER BY i.started_at DESC, i.id DESC LIMIT ?",
        )
        .bind(monitor.as_i64())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok(IncidentSummary {
                    incident: Incident {
                        id: IncidentId::new(row.id),
                        monitor_id: MonitorId::new(row.monitor_id),
                        started_at: row.started_at,
                        resolved_at: row.resolved_at,
                        cause: row
                            .cause
                            .and_then(|cause| ErrorKind::from_str_lossy(&cause)),
                        acknowledged_at: row.acknowledged_at,
                    },
                    monitor_name: row.monitor_name,
                })
            })
            .collect()
    }

    async fn heartbeats(
        &self,
        monitor: MonitorId,
        limit: u32,
    ) -> Result<Vec<CheckResult>, StorageError> {
        let rows = sqlx::query_as::<_, CheckRow>(
            "SELECT id, monitor_id, checked_at, ok, latency_ms, status_code, error_kind, tls_days
             FROM check_results WHERE monitor_id = ?
             ORDER BY checked_at DESC, id DESC LIMIT ?",
        )
        .bind(monitor.as_i64())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter().map(check_from_row).collect()
    }

    async fn daily_report(
        &self,
        account_id: AccountId,
        days: u32,
        now: Timestamp,
    ) -> Result<Vec<DailyReportRow>, StorageError> {
        const MS_PER_DAY: Timestamp = 86_400_000;
        let days = days.max(1);
        let today = now.div_euclid(MS_PER_DAY) * MS_PER_DAY;
        let tomorrow = today + MS_PER_DAY;
        let cutoff = today - i64::from(days - 1) * MS_PER_DAY;

        // Días ya cerrados: rollups diarios de la ventana, sin incluir hoy
        // (hoy se calcula con los chequeos crudos para no duplicar).
        let rollups = sqlx::query_as::<_, DailyReportRollupRow>(
            "SELECT r.monitor_id AS monitor_id,
                    m.name AS monitor_name,
                    p.name AS project_name,
                    r.bucket_start AS day_start,
                    r.checks_up AS checks_up,
                    r.checks_down AS checks_down,
                    r.latency_p50 AS latency_p50_ms,
                    r.latency_p95 AS latency_p95_ms
             FROM rollups r
             JOIN monitors m ON m.id = r.monitor_id
             JOIN projects p ON p.id = m.project_id
             WHERE m.account_id = ?
               AND r.granularity = 'day'
               AND r.bucket_start >= ?
               AND r.bucket_start < ?
             ORDER BY r.bucket_start DESC, p.name, m.name",
        )
        .bind(account_id.as_i64())
        .bind(cutoff)
        .bind(today)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        // Hoy: conteos y percentiles (rango más cercano sobre los OK) desde
        // `check_results` crudos. El p50/p95 se calcula en SQL con
        // `ROW_NUMBER()` para no traer todas las latencias a memoria; la
        // fórmula entera `ceil(n*p)` es `(n*p + 99) / 100`.
        let today_rows = sqlx::query_as::<_, DailyReportTodayRow>(
            "WITH today_counts AS (
                 SELECT c.monitor_id AS monitor_id,
                        SUM(CASE WHEN c.ok = 1 THEN 1 ELSE 0 END) AS checks_up,
                        SUM(CASE WHEN c.ok = 0 THEN 1 ELSE 0 END) AS checks_down
                 FROM check_results c
                 JOIN monitors m ON m.id = c.monitor_id
                 WHERE m.account_id = ?
                   AND c.checked_at >= ?
                   AND c.checked_at < ?
                 GROUP BY c.monitor_id
             ),
             today_latencies AS (
                 SELECT c.monitor_id AS monitor_id,
                        c.latency_ms AS latency_ms,
                        ROW_NUMBER() OVER (
                            PARTITION BY c.monitor_id ORDER BY c.latency_ms
                        ) AS rn,
                        COUNT(*) OVER (PARTITION BY c.monitor_id) AS total
                 FROM check_results c
                 JOIN monitors m ON m.id = c.monitor_id
                 WHERE m.account_id = ?
                   AND c.checked_at >= ?
                   AND c.checked_at < ?
                   AND c.ok = 1
             ),
             today_percentiles AS (
                 SELECT monitor_id,
                        MAX(CASE WHEN rn = (total * 50 + 99) / 100
                                 THEN latency_ms END) AS latency_p50_ms,
                        MAX(CASE WHEN rn = (total * 95 + 99) / 100
                                 THEN latency_ms END) AS latency_p95_ms
                 FROM today_latencies
                 GROUP BY monitor_id
             )
             SELECT tc.monitor_id AS monitor_id,
                    m.name AS monitor_name,
                    p.name AS project_name,
                    tc.checks_up AS checks_up,
                    tc.checks_down AS checks_down,
                    tp.latency_p50_ms AS latency_p50_ms,
                    tp.latency_p95_ms AS latency_p95_ms
             FROM today_counts tc
             JOIN monitors m ON m.id = tc.monitor_id
             JOIN projects p ON p.id = m.project_id
             LEFT JOIN today_percentiles tp ON tp.monitor_id = tc.monitor_id
             ORDER BY p.name, m.name",
        )
        .bind(account_id.as_i64())
        .bind(today)
        .bind(tomorrow)
        .bind(account_id.as_i64())
        .bind(today)
        .bind(tomorrow)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        let mut rows: Vec<DailyReportRow> = rollups
            .into_iter()
            .map(|row| DailyReportRow {
                monitor_id: row.monitor_id,
                monitor_name: row.monitor_name,
                project_name: row.project_name,
                day_start: row.day_start,
                checks_up: row.checks_up,
                checks_down: row.checks_down,
                latency_p50_ms: row.latency_p50_ms,
                latency_p95_ms: row.latency_p95_ms,
            })
            .collect();
        rows.extend(today_rows.into_iter().map(|row| DailyReportRow {
            monitor_id: row.monitor_id,
            monitor_name: row.monitor_name,
            project_name: row.project_name,
            day_start: today,
            checks_up: row.checks_up,
            checks_down: row.checks_down,
            latency_p50_ms: row.latency_p50_ms,
            latency_p95_ms: row.latency_p95_ms,
        }));
        rows.sort_by(|left, right| {
            right
                .day_start
                .cmp(&left.day_start)
                .then_with(|| left.project_name.cmp(&right.project_name))
                .then_with(|| left.monitor_name.cmp(&right.monitor_name))
                .then_with(|| left.monitor_id.cmp(&right.monitor_id))
        });
        Ok(rows)
    }
}

// --------------------------------------------------------------------------
// Mapeo de filas
// --------------------------------------------------------------------------

fn db_error(error: sqlx::Error) -> StorageError {
    if let sqlx::Error::Database(database_error) = &error
        && database_error.is_unique_violation()
    {
        return StorageError::Conflict(database_error.message().to_owned());
    }
    StorageError::Database(error.to_string())
}

fn invalid(message: impl Into<String>) -> StorageError {
    StorageError::InvalidData(message.into())
}

#[derive(Debug, FromRow)]
struct AccountRow {
    id: i64,
    name: String,
    slug: String,
    plan_code: String,
    created_at: i64,
}

fn account_from_row(row: AccountRow) -> Result<Account, StorageError> {
    Ok(Account {
        id: AccountId::new(row.id),
        name: row.name,
        slug: row.slug,
        plan_code: row.plan_code,
        created_at: row.created_at,
    })
}

#[derive(Debug, FromRow)]
struct PlanRow {
    code: String,
    name: String,
    max_projects: i64,
    max_monitors: i64,
    min_interval_s: i64,
    max_channels: i64,
    retention_days: i64,
    features_json: String,
    price_cents: i64,
    currency: String,
    is_public: i64,
}

fn plan_from_row(row: PlanRow) -> Result<Plan, StorageError> {
    let features: Vec<String> = serde_json::from_str(&row.features_json)
        .map_err(|error| invalid(format!("features_json: {error}")))?;
    Ok(Plan {
        code: row.code,
        name: row.name,
        max_projects: row.max_projects,
        max_monitors: row.max_monitors,
        min_interval_s: u32_field(row.min_interval_s, "min_interval_s")?,
        max_channels: row.max_channels,
        retention_days: row.retention_days,
        features,
        price_cents: row.price_cents,
        currency: row.currency,
        is_public: row.is_public != 0,
    })
}

#[derive(Debug, FromRow)]
struct ProjectRow {
    id: i64,
    account_id: i64,
    name: String,
    slug: String,
    color: Option<String>,
    created_at: i64,
}

fn project_from_row(row: ProjectRow) -> Result<Project, StorageError> {
    Ok(Project {
        id: ProjectId::new(row.id),
        account_id: AccountId::new(row.account_id),
        name: row.name,
        slug: row.slug,
        color: row.color,
        created_at: row.created_at,
    })
}

#[derive(Debug, FromRow)]
struct MonitorRow {
    id: i64,
    account_id: i64,
    project_id: i64,
    name: String,
    kind: String,
    target: String,
    method: String,
    headers_json: String,
    expected_status: Option<i64>,
    keyword: Option<String>,
    interval_s: i64,
    timeout_ms: i64,
    retries_down: i64,
    retries_up: i64,
    enabled: i64,
    created_at: i64,
    updated_at: i64,
}

fn monitor_from_row(row: MonitorRow) -> Result<Monitor, StorageError> {
    let kind = MonitorKind::from_str_lossy(&row.kind)
        .ok_or_else(|| invalid(format!("kind desconocido '{}'", row.kind)))?;
    let method = HttpMethod::from_str_lossy(&row.method)
        .ok_or_else(|| invalid(format!("method desconocido '{}'", row.method)))?;
    let headers: Vec<(String, String)> = serde_json::from_str(&row.headers_json)
        .map_err(|error| invalid(format!("headers_json: {error}")))?;
    let expected_status = row
        .expected_status
        .map(|value| u16_field(value, "expected_status"))
        .transpose()?;
    Ok(Monitor {
        id: MonitorId::new(row.id),
        account_id: AccountId::new(row.account_id),
        project_id: ProjectId::new(row.project_id),
        name: row.name,
        kind,
        target: row.target,
        method,
        headers,
        expected_status,
        keyword: row.keyword,
        interval_s: u32_field(row.interval_s, "interval_s")?,
        timeout_ms: u64_field(row.timeout_ms, "timeout_ms")?,
        retries_down: u8_field(row.retries_down, "retries_down")?,
        retries_up: u8_field(row.retries_up, "retries_up")?,
        enabled: row.enabled != 0,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

#[derive(Debug, FromRow)]
struct CheckRow {
    #[allow(dead_code)]
    id: i64,
    monitor_id: i64,
    checked_at: i64,
    ok: i64,
    latency_ms: i64,
    status_code: Option<i64>,
    error_kind: Option<String>,
    tls_days: Option<i64>,
}

fn check_from_row(row: CheckRow) -> Result<CheckResult, StorageError> {
    Ok(CheckResult {
        monitor_id: MonitorId::new(row.monitor_id),
        checked_at: row.checked_at,
        ok: row.ok != 0,
        latency_ms: u32_field(row.latency_ms, "latency_ms")?,
        status_code: row
            .status_code
            .map(|value| u16_field(value, "status_code"))
            .transpose()?,
        error_kind: row
            .error_kind
            .and_then(|kind| ErrorKind::from_str_lossy(&kind)),
        tls_days: row
            .tls_days
            .map(|value| u16_field(value, "tls_days"))
            .transpose()?,
    })
}

#[derive(Debug, FromRow)]
struct DailyReportRollupRow {
    monitor_id: i64,
    monitor_name: String,
    project_name: String,
    day_start: i64,
    checks_up: i64,
    checks_down: i64,
    latency_p50_ms: Option<i64>,
    latency_p95_ms: Option<i64>,
}

#[derive(Debug, FromRow)]
struct DailyReportTodayRow {
    monitor_id: i64,
    monitor_name: String,
    project_name: String,
    checks_up: i64,
    checks_down: i64,
    latency_p50_ms: Option<i64>,
    latency_p95_ms: Option<i64>,
}

#[derive(Debug, FromRow)]
struct IncidentRow {
    id: i64,
    monitor_id: i64,
    started_at: i64,
    resolved_at: Option<i64>,
    cause: Option<String>,
    acknowledged_at: Option<i64>,
}

fn incident_from_row(row: IncidentRow) -> Result<Incident, StorageError> {
    Ok(Incident {
        id: IncidentId::new(row.id),
        monitor_id: MonitorId::new(row.monitor_id),
        started_at: row.started_at,
        resolved_at: row.resolved_at,
        cause: row
            .cause
            .and_then(|cause| ErrorKind::from_str_lossy(&cause)),
        acknowledged_at: row.acknowledged_at,
    })
}

#[derive(Debug, FromRow)]
struct ChannelRow {
    id: i64,
    account_id: i64,
    name: String,
    #[allow(dead_code)]
    kind: String,
    config_json: String,
    has_secret: i64,
    enabled: i64,
    created_at: i64,
}

fn channel_from_row(row: ChannelRow) -> Result<Channel, StorageError> {
    let config: ChannelConfig = serde_json::from_str(&row.config_json)
        .map_err(|error| invalid(format!("config_json: {error}")))?;
    Ok(Channel {
        id: ChannelId::new(row.id),
        account_id: AccountId::new(row.account_id),
        name: row.name,
        config,
        has_secret: row.has_secret != 0,
        enabled: row.enabled != 0,
        created_at: row.created_at,
    })
}

#[derive(Debug, FromRow)]
struct OutboxItemRow {
    id: i64,
    channel_id: i64,
    payload_json: String,
    attempts: i64,
}

#[derive(Debug, FromRow)]
struct OutboxEntryRow {
    id: i64,
    channel_id: i64,
    channel_name: String,
    status: String,
    attempts: i64,
    next_attempt_at: i64,
    last_error: Option<String>,
}

#[derive(Debug, FromRow)]
struct UserRow {
    id: i64,
    account_id: i64,
    email: String,
    role: String,
    created_at: i64,
}

fn user_from_row(row: UserRow) -> Result<User, StorageError> {
    Ok(User {
        id: row.id,
        account_id: AccountId::new(row.account_id),
        email: row.email,
        role: row.role,
        created_at: row.created_at,
    })
}

#[derive(Debug, FromRow)]
struct CredentialRow {
    id: i64,
    account_id: i64,
    email: String,
    role: String,
    created_at: i64,
    password_hash: String,
}

#[derive(Debug, FromRow)]
struct SessionRow {
    user_id: i64,
    email: String,
    role: String,
    user_created_at: i64,
    user_account_id: i64,
    account_id: i64,
    account_name: String,
    account_slug: String,
    plan_code: String,
    account_created_at: i64,
    expires_at: i64,
}

#[derive(Debug, FromRow)]
struct IncidentJoinRow {
    id: i64,
    monitor_id: i64,
    started_at: i64,
    resolved_at: Option<i64>,
    cause: Option<String>,
    acknowledged_at: Option<i64>,
    monitor_name: String,
}

fn u8_field(value: i64, field: &str) -> Result<u8, StorageError> {
    u8::try_from(value).map_err(|_| invalid(format!("{field} fuera de rango: {value}")))
}

fn u16_field(value: i64, field: &str) -> Result<u16, StorageError> {
    u16::try_from(value).map_err(|_| invalid(format!("{field} fuera de rango: {value}")))
}

fn u32_field(value: i64, field: &str) -> Result<u32, StorageError> {
    u32::try_from(value).map_err(|_| invalid(format!("{field} fuera de rango: {value}")))
}

fn u64_field(value: i64, field: &str) -> Result<u64, StorageError> {
    u64::try_from(value).map_err(|_| invalid(format!("{field} fuera de rango: {value}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitex_core::channel::{ChannelConfig, NewChannel};
    use monitex_core::check::ProbeOutcome;
    use monitex_core::incident::IncidentEventKind;
    use monitex_core::project::slugify;

    async fn store() -> SqliteStore {
        let store = SqliteStore::open_in_memory().await.expect("open");
        store.migrate().await.expect("migrate");
        store
    }

    fn new_monitor(account: AccountId, project: ProjectId, target: &str) -> NewMonitor {
        NewMonitor {
            account_id: account,
            project_id: project,
            name: "api-pagos".into(),
            kind: MonitorKind::Http,
            target: target.into(),
            method: HttpMethod::Get,
            headers: vec![("Authorization".into(), "Bearer test".into())],
            expected_status: Some(200),
            keyword: None,
            interval_s: 60,
            timeout_ms: 10_000,
            retries_down: 3,
            retries_up: 2,
            enabled: true,
        }
    }

    async fn project(store: &SqliteStore, account: AccountId) -> Project {
        store
            .create_project(&NewProject {
                account_id: account,
                name: "APIs Laravel".into(),
                slug: slugify("APIs Laravel"),
                color: None,
            })
            .await
            .expect("project")
    }

    const DAY_MS: i64 = 86_400_000;

    async fn insert_check_at(
        store: &SqliteStore,
        monitor: MonitorId,
        at: Timestamp,
        ok: bool,
        latency_ms: u32,
    ) {
        store
            .insert_check(&CheckResult {
                monitor_id: monitor,
                checked_at: at,
                ok,
                latency_ms,
                status_code: ok.then_some(200),
                error_kind: (!ok).then_some(ErrorKind::Timeout),
                tls_days: None,
            })
            .await
            .expect("insertar chequeo");
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_rollup(
        store: &SqliteStore,
        monitor: MonitorId,
        bucket_start: Timestamp,
        granularity: &str,
        checks_up: i64,
        checks_down: i64,
        latency_p50: Option<i64>,
        latency_p95: Option<i64>,
    ) {
        sqlx::query(
            "INSERT INTO rollups
                (monitor_id, bucket_start, granularity, checks_up, checks_down,
                 latency_p50, latency_p95)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(monitor.as_i64())
        .bind(bucket_start)
        .bind(granularity)
        .bind(checks_up)
        .bind(checks_down)
        .bind(latency_p50)
        .bind(latency_p95)
        .execute(store.pool())
        .await
        .expect("insertar rollup");
    }

    #[tokio::test]
    async fn bootstrap_crea_cuenta_y_planes() {
        let store = store().await;
        let account = store.bootstrap().await.expect("bootstrap");
        assert_eq!(account.plan_code, Plan::SELFHOSTED);
        // Idempotente.
        let again = store.bootstrap().await.expect("bootstrap 2");
        assert_eq!(account.id, again.id);

        let plans = store.list_plans().await.expect("plans");
        assert_eq!(plans.len(), 4);
        let selfhosted = store.plan(Plan::SELFHOSTED).await.expect("plan");
        assert!(!selfhosted.has_monitor_limit());
        let free = store.plan("free").await.expect("free");
        assert_eq!(free.max_monitors, 5);
        assert_eq!(free.min_interval_s, 300);
        assert!(store.plan("no-existe").await.is_err());
    }

    #[tokio::test]
    async fn proyectos_y_monitores() {
        let store = store().await;
        let account = store.bootstrap().await.expect("account");
        let project = project(&store, account.id).await;
        assert_eq!(store.count_projects(account.id).await.unwrap(), 1);

        let monitor = store
            .create_monitor(&new_monitor(
                account.id,
                project.id,
                "https://api.ejemplo.com/health",
            ))
            .await
            .expect("monitor");
        assert_eq!(monitor.headers.len(), 1);
        assert_eq!(store.count_monitors(account.id).await.unwrap(), 1);

        let listed = store
            .list_monitors(&MonitorFilter {
                account: Some(account.id),
                ..MonitorFilter::default()
            })
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].target, "https://api.ejemplo.com/health");

        let enabled = store
            .list_monitors(&MonitorFilter::enabled())
            .await
            .unwrap();
        assert_eq!(enabled.len(), 1);

        store
            .set_monitor_enabled(monitor.id, false)
            .await
            .expect("disable");
        assert!(
            store
                .list_monitors(&MonitorFilter::enabled())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(!store.monitor(monitor.id).await.unwrap().enabled);
    }

    #[tokio::test]
    async fn proyecto_duplicado_es_conflicto() {
        let store = store().await;
        let account = store.bootstrap().await.expect("account");
        let new_project = NewProject {
            account_id: account.id,
            name: "Web".into(),
            slug: "web".into(),
            color: None,
        };
        store.create_project(&new_project).await.expect("uno");
        let error = store.create_project(&new_project).await.expect_err("dup");
        assert!(matches!(error, StorageError::Conflict(_)));
    }

    #[tokio::test]
    async fn chequeos_e_incidentes() {
        let store = store().await;
        let account = store.bootstrap().await.expect("account");
        let project = project(&store, account.id).await;
        let monitor = store
            .create_monitor(&new_monitor(
                account.id,
                project.id,
                "https://api.ejemplo.com",
            ))
            .await
            .unwrap();

        let mut timestamps = Vec::new();
        for offset in 0..3 {
            let at = 1_000 + offset;
            timestamps.push(at);
            store
                .insert_check(&CheckResult {
                    monitor_id: monitor.id,
                    checked_at: at,
                    ok: false,
                    latency_ms: 500,
                    status_code: Some(503),
                    error_kind: Some(ErrorKind::BadStatus),
                    tls_days: None,
                })
                .await
                .unwrap();
        }
        let recent = store.recent_checks(monitor.id, 10).await.unwrap();
        assert_eq!(recent.len(), 3);
        assert!(recent.iter().all(|snapshot| !snapshot.ok));

        let incident = store
            .insert_incident(monitor.id, Some(ErrorKind::BadStatus), 1_100)
            .await
            .expect("incidente");
        store
            .insert_event(
                incident.id,
                &IncidentEvent {
                    kind: IncidentEventKind::Opened,
                    message: None,
                    created_at: 1_100,
                },
            )
            .await
            .unwrap();
        let open = store.find_open_incident(monitor.id).await.unwrap();
        assert_eq!(open.as_ref().map(|item| item.id), Some(incident.id));

        // Un segundo incidente abierto choca con el índice parcial único.
        assert!(
            store
                .insert_incident(monitor.id, None, 1_200)
                .await
                .is_err()
        );

        let latest = store
            .latest_check(monitor.id)
            .await
            .unwrap()
            .expect("check");
        assert_eq!(latest.error_kind, Some(ErrorKind::BadStatus));
        assert_eq!(latest.latency_ms, 500);

        store.resolve_incident(incident.id, 1_500).await.unwrap();
        assert!(
            store
                .find_open_incident(monitor.id)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn ultimos_chequeos_en_orden() {
        let store = store().await;
        let account = store.bootstrap().await.expect("account");
        let project = project(&store, account.id).await;
        let monitor = store
            .create_monitor(&new_monitor(account.id, project.id, "https://x.dev"))
            .await
            .unwrap();
        for (offset, ok) in [(1_i64, false), (2, true), (3, false)] {
            let outcome = if ok {
                ProbeOutcome::success(100, Some(200))
            } else {
                ProbeOutcome::failure(ErrorKind::Timeout, 100, None)
            };
            store
                .insert_check(&CheckResult {
                    monitor_id: monitor.id,
                    checked_at: 1_000 + offset,
                    ok: outcome.ok,
                    latency_ms: outcome.latency_ms,
                    status_code: outcome.status_code,
                    error_kind: outcome.error,
                    tls_days: None,
                })
                .await
                .unwrap();
        }
        let recent = store.recent_checks(monitor.id, 2).await.unwrap();
        assert_eq!(recent.len(), 2);
        assert!(!recent[0].ok, "el más reciente primero");
        assert!(recent[1].ok);
    }

    #[tokio::test]
    async fn canales_y_outbox() {
        let store = store().await;
        let account = store.bootstrap().await.expect("account");
        let project = project(&store, account.id).await;
        let monitor = store
            .create_monitor(&new_monitor(account.id, project.id, "https://x.dev"))
            .await
            .unwrap();

        let channel = store
            .create_channel(
                &NewChannel {
                    account_id: account.id,
                    name: "Telegram alertas".into(),
                    config: ChannelConfig::Telegram {
                        chat_id: "123".into(),
                        silent: false,
                    },
                },
                Some(&[9_u8, 8, 7]),
            )
            .await
            .expect("canal");
        assert!(channel.has_secret);
        assert_eq!(
            store.channel_secret(channel.id).await.unwrap(),
            Some(vec![9_u8, 8, 7])
        );
        assert_eq!(store.list_channels(account.id).await.unwrap().len(), 1);

        store.link_channel(monitor.id, channel.id).await.unwrap();
        assert_eq!(
            store.channels_for_monitor(monitor.id).await.unwrap(),
            vec![channel.id]
        );

        let incident = store
            .insert_incident(monitor.id, None, 1_000)
            .await
            .unwrap();
        let event_id = store
            .insert_event(
                incident.id,
                &IncidentEvent {
                    kind: IncidentEventKind::Opened,
                    message: None,
                    created_at: 1_000,
                },
            )
            .await
            .expect("evento");
        assert_eq!(
            store
                .last_event_at(incident.id, IncidentEventKind::Opened)
                .await
                .unwrap(),
            Some(1_000)
        );

        let payload = serde_json::to_string(&monitex_core::render_test()).unwrap();
        let outbox_id = store
            .enqueue_notification(account.id, event_id, channel.id, &payload, 1_000)
            .await
            .expect("encolar");

        let due = store.due_notifications(1_000, 10).await.unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, outbox_id);

        store
            .mark_notification_failed(outbox_id, 1, 31_000, "timeout")
            .await
            .unwrap();
        assert!(store.due_notifications(1_000, 10).await.unwrap().is_empty());
        assert_eq!(store.due_notifications(31_000, 10).await.unwrap().len(), 1);

        store
            .mark_notification_sent(outbox_id, 40_000)
            .await
            .unwrap();
        let entries = store.outbox_entries(account.id, 10).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, OutboxStatus::Sent);
        assert_eq!(entries[0].channel_name, "Telegram alertas");
        assert!(entries[0].last_error.is_none());
    }

    #[tokio::test]
    async fn canal_invalido_no_se_crea() {
        let store = store().await;
        let account = store.bootstrap().await.expect("account");
        let result = store
            .create_channel(
                &NewChannel {
                    account_id: account.id,
                    name: "Telegram".into(),
                    config: ChannelConfig::Telegram {
                        chat_id: "  ".into(),
                        silent: false,
                    },
                },
                None,
            )
            .await;
        assert!(matches!(result, Err(StorageError::InvalidData(_))));
    }

    #[tokio::test]
    async fn reporte_diario_usa_rollups_ayer_y_crudo_hoy() {
        let store = store().await;
        let account = store.bootstrap().await.expect("account");
        let project = project(&store, account.id).await;
        let mut first_new = new_monitor(account.id, project.id, "https://api.ejemplo.com");
        first_new.name = "api-pagos".into();
        let first = store.create_monitor(&first_new).await.expect("monitor 1");
        let mut second_new = new_monitor(account.id, project.id, "https://web.ejemplo.com");
        second_new.name = "web".into();
        let second = store.create_monitor(&second_new).await.expect("monitor 2");
        let mut empty_new = new_monitor(account.id, project.id, "https://vacio.ejemplo.com");
        empty_new.name = "sin-datos".into();
        let empty = store.create_monitor(&empty_new).await.expect("monitor 3");

        let now = 300 * DAY_MS + 12 * 3_600_000;
        let today = 300 * DAY_MS;
        let yesterday = 299 * DAY_MS;

        // Días cerrados: rollups diarios ayer y fuera de la ventana.
        insert_rollup(
            &store,
            first.id,
            yesterday,
            "day",
            8,
            2,
            Some(100),
            Some(400),
        )
        .await;
        insert_rollup(
            &store,
            second.id,
            yesterday,
            "day",
            3,
            0,
            Some(40),
            Some(60),
        )
        .await;
        insert_rollup(
            &store,
            first.id,
            200 * DAY_MS,
            "day",
            1,
            0,
            Some(10),
            Some(10),
        )
        .await;
        // Rollup de hoy y horario: no deben entrar en el reporte diario.
        insert_rollup(&store, first.id, today, "day", 99, 99, Some(1), Some(1)).await;
        insert_rollup(
            &store,
            first.id,
            today - 3_600_000,
            "hour",
            7,
            7,
            Some(1),
            Some(1),
        )
        .await;

        // Hoy: monitor 1 con 5 OK (p50=30, p95=50) y 1 fallo.
        for (index, latency) in [10_u32, 20, 30, 40, 50].into_iter().enumerate() {
            insert_check_at(
                &store,
                first.id,
                today + 3_600_000 + index as i64,
                true,
                latency,
            )
            .await;
        }
        insert_check_at(&store, first.id, today + 2 * 3_600_000, false, 90).await;
        // Hoy: monitor 2 solo con fallos → p50/p95 NULL.
        insert_check_at(&store, second.id, today + 3_600_000, false, 70).await;
        insert_check_at(&store, second.id, today + 3_600_000 + 1, false, 80).await;

        // Otra cuenta con datos: el reporte es multi-tenant.
        let other = sqlx::query(
            "INSERT INTO accounts (name, slug, plan_code, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind("Otra")
        .bind("otra")
        .bind(Plan::SELFHOSTED)
        .bind(now)
        .execute(store.pool())
        .await
        .expect("otra cuenta")
        .last_insert_rowid();
        let other_account = AccountId::new(other);
        let other_project = store
            .create_project(&NewProject {
                account_id: other_account,
                name: "Otra".into(),
                slug: "otra".into(),
                color: None,
            })
            .await
            .expect("otro proyecto");
        let other_monitor = store
            .create_monitor(&new_monitor(
                other_account,
                other_project.id,
                "https://otra.ejemplo.com",
            ))
            .await
            .expect("otro monitor");
        insert_rollup(
            &store,
            other_monitor.id,
            yesterday,
            "day",
            5,
            0,
            Some(1),
            Some(1),
        )
        .await;
        insert_check_at(&store, other_monitor.id, today + 60_000, true, 5).await;

        let rows = store
            .daily_report(account.id, 2, now)
            .await
            .expect("reporte");
        assert_eq!(rows.len(), 4, "2 filas de hoy + 2 de ayer: {rows:?}");
        // Hoy primero; dentro del día, proyecto y nombre.
        assert_eq!(rows[0].monitor_id, first.id.as_i64());
        assert_eq!(rows[0].day_start, today);
        assert_eq!(rows[0].project_name, "APIs Laravel");
        assert_eq!(rows[0].monitor_name, "api-pagos");
        assert_eq!(rows[0].checks_up, 5);
        assert_eq!(rows[0].checks_down, 1);
        assert_eq!(rows[0].latency_p50_ms, Some(30));
        assert_eq!(rows[0].latency_p95_ms, Some(50));

        assert_eq!(rows[1].monitor_id, second.id.as_i64());
        assert_eq!(rows[1].day_start, today);
        assert_eq!(rows[1].checks_up, 0);
        assert_eq!(rows[1].checks_down, 2);
        assert_eq!(rows[1].latency_p50_ms, None);
        assert_eq!(rows[1].latency_p95_ms, None);

        // Ayer sale de los rollups tal cual.
        assert_eq!(rows[2].monitor_id, first.id.as_i64());
        assert_eq!(rows[2].day_start, yesterday);
        assert_eq!(rows[2].checks_up, 8);
        assert_eq!(rows[2].checks_down, 2);
        assert_eq!(rows[2].latency_p50_ms, Some(100));
        assert_eq!(rows[2].latency_p95_ms, Some(400));
        assert_eq!(rows[3].monitor_id, second.id.as_i64());
        assert_eq!(rows[3].day_start, yesterday);
        assert_eq!(rows[3].checks_up, 3);
        assert_eq!(rows[3].latency_p50_ms, Some(40));

        // Rollups fuera de ventana, monitores sin datos y otra cuenta quedan fuera.
        assert!(rows.iter().all(|row| row.day_start >= yesterday));
        assert!(rows.iter().all(|row| row.monitor_id != empty.id.as_i64()));
        assert!(
            rows.iter()
                .all(|row| row.monitor_id != other_monitor.id.as_i64())
        );

        // days=1 deja solo el día en curso.
        let only_today = store.daily_report(account.id, 1, now).await.expect("hoy");
        assert_eq!(only_today.len(), 2);
        assert!(only_today.iter().all(|row| row.day_start == today));
    }
}
