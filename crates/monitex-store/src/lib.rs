//! # monitex-store
//!
//! Adaptador SQLite del puerto [`Store`] (definido en `monitex-core`).
//!
//! - WAL + `foreign_keys=ON` + `busy_timeout`.
//! - Migraciones embebidas con `sqlx::migrate!` (el binario se auto-migra).
//! - Toda consulta filtra por `account_id` cuando aplica (multi-tenant).
//!
//! El porqué de SQLite está en `docs/adr/0003-sqlite-primero.md`.

use std::str::FromStr;
use std::time::Duration;

use monitex_core::account::Account;
use monitex_core::check::{CheckResult, CheckSnapshot, ErrorKind};
use monitex_core::ids::{AccountId, IncidentId, MonitorId, ProjectId};
use monitex_core::incident::{Incident, IncidentEvent};
use monitex_core::monitor::{HttpMethod, Monitor, MonitorKind, NewMonitor};
use monitex_core::plan::Plan;
use monitex_core::project::{NewProject, Project};
use monitex_core::repo::{MonitorFilter, StorageError, Store};
use monitex_core::time::{Timestamp, unix_ms};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{FromRow, SqlitePool};

/// Implementación SQLite del puerto de almacenamiento.
#[derive(Debug, Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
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
        Ok(Self { pool })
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
        Ok(Self { pool })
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
    ) -> Result<(), StorageError> {
        sqlx::query(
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
        Ok(())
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
}
