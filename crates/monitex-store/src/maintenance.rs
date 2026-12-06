//! Mantenimiento de la base de datos: rollups agregados y retención.
//!
//! El motor escribe una fila de `check_results` por chequeo; sin mantenimiento
//! esa tabla crece sin límite. [`run_maintenance`] hace dos cosas en una sola
//! pasada, en este orden:
//!
//! 1. Reconstruye de forma idempotente los rollups `hour` y `day` a partir de
//!    los chequeos crudos que todavía existen.
//! 2. Purga los chequeos crudos más viejos que la retención configurada y los
//!    rollups que ya no se necesitan.
//!
//! Construir **antes** de purgar es deliberado: el detalle de los chequeos que
//! se van a borrar se agrega primero en los rollups.
//!
//! Se ejecuta desde una tarea de Tokio del servidor y desde
//! `monitex-server db maintain`. Para no bloquear al motor, cada monitor se
//! procesa con una consulta acotada por ventana y sus rollups se escriben en
//! una transacción corta. Al final se hace `PRAGMA wal_checkpoint(TRUNCATE)`
//! para devolver el espacio del WAL.

use std::collections::BTreeMap;

use monitex_core::repo::StorageError;
use monitex_core::time::Timestamp;
use sqlx::SqlitePool;

use crate::{SqliteStore, db_error};

/// Retención de los rollups horarios (30 días).
pub const HOURLY_ROLLUP_RETENTION_DAYS: i64 = 30;
/// Retención de los rollups diarios (365 días).
pub const DAILY_ROLLUP_RETENTION_DAYS: i64 = 365;
/// Ventana de chequeos crudos que alimenta los rollups horarios (7 días).
pub const HOURLY_ROLLUP_WINDOW_DAYS: i64 = 7;
/// Ventana de chequeos crudos que alimenta los rollups diarios (365 días).
pub const DAILY_ROLLUP_WINDOW_DAYS: i64 = 365;

const MS_PER_HOUR: i64 = 3_600_000;
const MS_PER_DAY: i64 = 86_400_000;

/// Resultado de una pasada de mantenimiento.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceReport {
    /// Chequeos crudos borrados (en `dry_run`, los que se borrarían).
    pub raw_deleted: u64,
    /// Rollups insertados o actualizados (en `dry_run`, los que se escribirían).
    pub rollups_written: u64,
    /// Chequeos crudos que quedan en la tabla tras la pasada.
    pub raw_remaining: i64,
    /// Tamaño del archivo principal de la BD en bytes (0 si es en memoria).
    pub db_size_bytes: i64,
    /// Tamaño del archivo WAL en bytes (0 tras el checkpoint o en memoria).
    pub wal_size_bytes: i64,
}

/// Granularidad de un rollup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Granularity {
    /// Bucket de una hora.
    Hour,
    /// Bucket de un día natural UTC (medianoche a medianoche).
    Day,
}

impl Granularity {
    /// Valor de la columna `rollups.granularity`.
    fn as_str(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
        }
    }

    /// Ancho del bucket en milisegundos.
    fn bucket_ms(self) -> i64 {
        match self {
            Self::Hour => MS_PER_HOUR,
            Self::Day => MS_PER_DAY,
        }
    }

    /// Retención de los rollups de esta granularidad en milisegundos.
    fn retention_ms(self) -> i64 {
        match self {
            Self::Hour => HOURLY_ROLLUP_RETENTION_DAYS * MS_PER_DAY,
            Self::Day => DAILY_ROLLUP_RETENTION_DAYS * MS_PER_DAY,
        }
    }
}

/// Acumulador de un bucket mientras se recorre un monitor.
#[derive(Debug, Default)]
struct Bucket {
    checks_up: i64,
    checks_down: i64,
    /// Latencia de los chequeos OK; se ordena al cerrar el bucket.
    latencies: Vec<i64>,
}

impl Bucket {
    /// Suma un chequeo al bucket.
    fn push(&mut self, ok: bool, latency_ms: i64) {
        if ok {
            self.checks_up += 1;
            self.latencies.push(latency_ms.max(0));
        } else {
            self.checks_down += 1;
        }
    }

    /// Cierra el bucket: conteos y p50/p95 de los chequeos OK (`None` si no
    /// hubo ninguno).
    fn finish(mut self) -> (i64, i64, Option<i64>, Option<i64>) {
        if self.latencies.is_empty() {
            return (self.checks_up, self.checks_down, None, None);
        }
        self.latencies.sort_unstable();
        let p50 = nearest_rank(&self.latencies, 0.50);
        let p95 = nearest_rank(&self.latencies, 0.95);
        (self.checks_up, self.checks_down, Some(p50), Some(p95))
    }
}

/// Percentil por rango más cercano (misma regla que `Store::monitor_stats`).
fn nearest_rank(sorted: &[i64], percentile: f64) -> i64 {
    let rank = ((sorted.len() as f64) * percentile).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

/// Inicio (UTC) del bucket que contiene `at`.
fn bucket_start(at: Timestamp, width_ms: i64) -> Timestamp {
    at.div_euclid(width_ms) * width_ms
}

/// Fila de rollup lista para escribir.
#[derive(Debug)]
struct RollupRow {
    monitor_id: i64,
    bucket_start: Timestamp,
    granularity: &'static str,
    checks_up: i64,
    checks_down: i64,
    latency_p50: Option<i64>,
    latency_p95: Option<i64>,
}

/// Ejecuta una pasada de mantenimiento: rollups + retención.
///
/// - Rollups horarios: se reconstruyen los buckets de los últimos 7 días.
/// - Rollups diarios: se reconstruyen los buckets de los últimos 365 días.
/// - `check_results` con `checked_at < now - retention_days` se borran.
/// - Rollups horarios de más de 30 días y diarios de más de 365 días se borran.
///
/// Es idempotente: repetir la pasada con el mismo `now` no duplica filas y
/// vuelve a dejar los mismos valores (`ON CONFLICT ... DO UPDATE`).
///
/// Con `dry_run = true` no se escribe ni se borra nada: el reporte indica lo
/// que se haría y `raw_remaining` es el conteo actual.
///
/// # Errors
///
/// Devuelve [`StorageError`] si falla una consulta o una transacción. Si
/// `retention_days` es 0 devuelve [`StorageError::InvalidData`] para no vaciar
/// la tabla por error de configuración.
pub async fn run_maintenance(
    store: &SqliteStore,
    retention_days: u32,
    now: Timestamp,
    dry_run: bool,
) -> Result<MaintenanceReport, StorageError> {
    if retention_days == 0 {
        return Err(StorageError::InvalidData(
            "retention_days debe ser >= 1".to_owned(),
        ));
    }
    let pool = store.pool();
    let raw_cutoff = now - i64::from(retention_days) * MS_PER_DAY;

    let rollups_written = rebuild_rollups(pool, now, raw_cutoff, dry_run).await?;

    let raw_deleted = if dry_run {
        count_checks_before(pool, raw_cutoff).await? as u64
    } else {
        sqlx::query("DELETE FROM check_results WHERE checked_at < ?")
            .bind(raw_cutoff)
            .execute(pool)
            .await
            .map_err(db_error)?
            .rows_affected()
    };

    if !dry_run {
        purge_old_rollups(pool, now).await?;
        // Devuelve al sistema operativo el espacio que ocupó el WAL con los
        // UPSERT y la purga. Es una operación corta; si otro lector la impide
        // el PRAGMA reporta "busy" y seguimos (no es un error fatal).
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_optional(pool)
            .await
            .map_err(db_error)?;
    }

    let raw_remaining = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM check_results")
        .fetch_one(pool)
        .await
        .map_err(db_error)?;
    let (db_size_bytes, wal_size_bytes) = store.db_sizes();

    Ok(MaintenanceReport {
        raw_deleted,
        rollups_written,
        raw_remaining,
        db_size_bytes,
        wal_size_bytes,
    })
}

/// Reconstruye los rollups de todos los monitores con datos en la ventana.
async fn rebuild_rollups(
    pool: &SqlitePool,
    now: Timestamp,
    raw_cutoff: Timestamp,
    dry_run: bool,
) -> Result<u64, StorageError> {
    let window_start = now - DAILY_ROLLUP_WINDOW_DAYS * MS_PER_DAY;
    let monitors = sqlx::query_scalar::<_, i64>(
        "SELECT DISTINCT monitor_id FROM check_results
         WHERE checked_at >= ? AND checked_at <= ?
         ORDER BY monitor_id",
    )
    .bind(window_start)
    .bind(now)
    .fetch_all(pool)
    .await
    .map_err(db_error)?;

    let mut written = 0_u64;
    for monitor_id in monitors {
        let rows = monitor_rollups(pool, monitor_id, now).await?;
        written += rows.len() as u64;
        if !dry_run && !rows.is_empty() {
            write_rollups(pool, &rows, raw_cutoff).await?;
        }
    }
    Ok(written)
}

/// Calcula los rollups de un monitor con una única consulta acotada por la
/// ventana diaria; los buckets horarios se filtran en memoria.
async fn monitor_rollups(
    pool: &SqlitePool,
    monitor_id: i64,
    now: Timestamp,
) -> Result<Vec<RollupRow>, StorageError> {
    let window_start = now - DAILY_ROLLUP_WINDOW_DAYS * MS_PER_DAY;
    let hourly_start = now - HOURLY_ROLLUP_WINDOW_DAYS * MS_PER_DAY;
    let checks = sqlx::query_as::<_, (Timestamp, i64, i64)>(
        "SELECT checked_at, ok, latency_ms FROM check_results
         WHERE monitor_id = ? AND checked_at >= ? AND checked_at <= ?
         ORDER BY checked_at, id",
    )
    .bind(monitor_id)
    .bind(window_start)
    .bind(now)
    .fetch_all(pool)
    .await
    .map_err(db_error)?;
    if checks.is_empty() {
        return Ok(Vec::new());
    }

    let mut hourly: BTreeMap<Timestamp, Bucket> = BTreeMap::new();
    let mut daily: BTreeMap<Timestamp, Bucket> = BTreeMap::new();
    for (checked_at, ok, latency_ms) in checks {
        let ok = ok != 0;
        let latency_ms = latency_ms.max(0);
        daily
            .entry(bucket_start(checked_at, Granularity::Day.bucket_ms()))
            .or_default()
            .push(ok, latency_ms);
        if checked_at >= hourly_start {
            hourly
                .entry(bucket_start(checked_at, Granularity::Hour.bucket_ms()))
                .or_default()
                .push(ok, latency_ms);
        }
    }

    let mut rows = Vec::with_capacity(hourly.len() + daily.len());
    for (bucket_start, bucket) in hourly {
        let (checks_up, checks_down, latency_p50, latency_p95) = bucket.finish();
        rows.push(RollupRow {
            monitor_id,
            bucket_start,
            granularity: Granularity::Hour.as_str(),
            checks_up,
            checks_down,
            latency_p50,
            latency_p95,
        });
    }
    for (bucket_start, bucket) in daily {
        let (checks_up, checks_down, latency_p50, latency_p95) = bucket.finish();
        rows.push(RollupRow {
            monitor_id,
            bucket_start,
            granularity: Granularity::Day.as_str(),
            checks_up,
            checks_down,
            latency_p50,
            latency_p95,
        });
    }
    Ok(rows)
}

/// Escribe los rollups de un monitor en una transacción corta.
///
/// Si el bucket ya no está completo en crudo (una pasada anterior purgó parte
/// de sus chequeos), un `DO UPDATE` lo pisaría con conteos parciales; en ese
/// caso se conserva la fila existente con `DO NOTHING`.
async fn write_rollups(
    pool: &SqlitePool,
    rows: &[RollupRow],
    raw_cutoff: Timestamp,
) -> Result<(), StorageError> {
    let mut transaction = pool.begin().await.map_err(db_error)?;
    for row in rows {
        let statement = if row.bucket_start < raw_cutoff {
            "INSERT INTO rollups
                (monitor_id, bucket_start, granularity, checks_up, checks_down,
                 latency_p50, latency_p95)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(monitor_id, bucket_start, granularity) DO NOTHING"
        } else {
            "INSERT INTO rollups
                (monitor_id, bucket_start, granularity, checks_up, checks_down,
                 latency_p50, latency_p95)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(monitor_id, bucket_start, granularity) DO UPDATE SET
                 checks_up = excluded.checks_up,
                 checks_down = excluded.checks_down,
                 latency_p50 = excluded.latency_p50,
                 latency_p95 = excluded.latency_p95"
        };
        sqlx::query(statement)
            .bind(row.monitor_id)
            .bind(row.bucket_start)
            .bind(row.granularity)
            .bind(row.checks_up)
            .bind(row.checks_down)
            .bind(row.latency_p50)
            .bind(row.latency_p95)
            .execute(&mut *transaction)
            .await
            .map_err(db_error)?;
    }
    transaction.commit().await.map_err(db_error)
}

/// Borra los rollups que ya superaron su retención.
async fn purge_old_rollups(pool: &SqlitePool, now: Timestamp) -> Result<(), StorageError> {
    for granularity in [Granularity::Hour, Granularity::Day] {
        let cutoff = now - granularity.retention_ms();
        sqlx::query("DELETE FROM rollups WHERE granularity = ? AND bucket_start < ?")
            .bind(granularity.as_str())
            .bind(cutoff)
            .execute(pool)
            .await
            .map_err(db_error)?;
    }
    Ok(())
}

/// Cuántos chequeos crudos quedarían por debajo del corte (dry-run).
async fn count_checks_before(pool: &SqlitePool, cutoff: Timestamp) -> Result<i64, StorageError> {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM check_results WHERE checked_at < ?")
        .bind(cutoff)
        .fetch_one(pool)
        .await
        .map_err(db_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitex_core::check::{CheckResult, ErrorKind};
    use monitex_core::monitor::{HttpMethod, MonitorKind, NewMonitor};
    use monitex_core::project::NewProject;
    use monitex_core::repo::Store;
    use sqlx::SqlitePool;

    async fn store() -> SqliteStore {
        let store = SqliteStore::open_in_memory().await.expect("abrir BD");
        store.migrate().await.expect("migrar");
        store
    }

    async fn monitor(store: &SqliteStore) -> monitex_core::MonitorId {
        let account = store.bootstrap().await.expect("cuenta");
        let project = store
            .create_project(&NewProject {
                account_id: account.id,
                name: "Web".into(),
                slug: "web".into(),
                color: None,
            })
            .await
            .expect("proyecto");
        store
            .create_monitor(&NewMonitor {
                account_id: account.id,
                project_id: project.id,
                name: "web".into(),
                kind: MonitorKind::Http,
                target: "https://ejemplo.com".into(),
                method: HttpMethod::Get,
                headers: Vec::new(),
                expected_status: Some(200),
                keyword: None,
                interval_s: 60,
                timeout_ms: 10_000,
                retries_down: 3,
                retries_up: 2,
                enabled: true,
            })
            .await
            .expect("monitor")
            .id
    }

    async fn insert_check_at(
        store: &SqliteStore,
        monitor: monitex_core::MonitorId,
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

    async fn count_rollups(pool: &SqlitePool) -> i64 {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM rollups")
            .fetch_one(pool)
            .await
            .expect("contar rollups")
    }

    async fn count_rollups_by(pool: &SqlitePool, granularity: &str) -> i64 {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM rollups WHERE granularity = ?")
            .bind(granularity)
            .fetch_one(pool)
            .await
            .expect("contar rollups por granularidad")
    }

    type RollupData = (i64, i64, Option<i64>, Option<i64>);

    async fn rollup(
        store: &SqliteStore,
        monitor: monitex_core::MonitorId,
        bucket_start: Timestamp,
        granularity: &str,
    ) -> RollupData {
        sqlx::query_as(
            "SELECT checks_up, checks_down, latency_p50, latency_p95 FROM rollups
             WHERE monitor_id = ? AND bucket_start = ? AND granularity = ?",
        )
        .bind(monitor.as_i64())
        .bind(bucket_start)
        .bind(granularity)
        .fetch_one(store.pool())
        .await
        .expect("leer rollup")
    }

    #[tokio::test]
    async fn construye_rollups_purga_e_es_idempotente() {
        let store = store().await;
        let monitor = monitor(&store).await;
        let now = 300 * MS_PER_DAY + 12 * MS_PER_HOUR;
        // Bucket viejo (hace 3 días, 10:00 UTC): 3 OK y 1 fallo.
        let old_bucket = 297 * MS_PER_DAY + 10 * MS_PER_HOUR;
        insert_check_at(&store, monitor, old_bucket, false, 50).await;
        insert_check_at(&store, monitor, old_bucket + 15 * 60_000, true, 400).await;
        insert_check_at(&store, monitor, old_bucket + 30 * 60_000, true, 100).await;
        insert_check_at(&store, monitor, old_bucket + 45 * 60_000, true, 200).await;

        // Día con solo fallos: p50/p95 deben quedar NULL.
        let down_day = 295 * MS_PER_DAY;
        insert_check_at(&store, monitor, down_day + 9 * MS_PER_HOUR, false, 80).await;

        // Día partido por el corte de retención (299 a las 10:00 y 14:00).
        let cutoff_day = 299 * MS_PER_DAY;
        insert_check_at(&store, monitor, cutoff_day + 10 * MS_PER_HOUR, true, 100).await;
        insert_check_at(&store, monitor, cutoff_day + 14 * MS_PER_HOUR, true, 300).await;

        // Chequeos recientes (hoy): sobreviven a la purga.
        let recent_hour = 300 * MS_PER_DAY + 11 * MS_PER_HOUR;
        insert_check_at(&store, monitor, recent_hour + 30 * 60_000, true, 250).await;
        insert_check_at(&store, monitor, recent_hour + 45 * 60_000, true, 150).await;

        let total_inserted = 9;
        let expected_deleted = 6;
        let expected_remaining = total_inserted - expected_deleted;

        // Dry-run: cuenta lo que borraría pero no escribe ni borra nada.
        let dry = run_maintenance(&store, 1, now, true)
            .await
            .expect("dry-run");
        assert_eq!(dry.raw_deleted, expected_deleted as u64);
        assert_eq!(dry.raw_remaining, total_inserted);
        assert_eq!(dry.rollups_written, 9);
        assert_eq!(count_rollups(store.pool()).await, 0);

        // Pasada real.
        let report = run_maintenance(&store, 1, now, false)
            .await
            .expect("mantenimiento");
        assert_eq!(report.raw_deleted, expected_deleted as u64);
        assert_eq!(report.raw_remaining, expected_remaining);
        assert_eq!(report.rollups_written, 9);

        // Horario del bucket viejo: 3 OK (100/200/400) y 1 fallo.
        assert_eq!(
            rollup(&store, monitor, old_bucket, "hour").await,
            (3, 1, Some(200), Some(400)),
            "p50/p95 de los OK del bucket horario viejo"
        );
        // Diario equivalente.
        assert_eq!(
            rollup(&store, monitor, 297 * MS_PER_DAY, "day").await,
            (3, 1, Some(200), Some(400))
        );
        // Solo fallos -> NULL.
        assert_eq!(
            rollup(&store, monitor, down_day, "day").await,
            (0, 1, None, None)
        );
        // Día partido por el corte: el rollup se calculó antes de purgar.
        assert_eq!(
            rollup(&store, monitor, cutoff_day, "day").await,
            (2, 0, Some(100), Some(300))
        );
        assert_eq!(
            rollup(&store, monitor, cutoff_day + 10 * MS_PER_HOUR, "hour").await,
            (1, 0, Some(100), Some(100))
        );
        // Recientes: 11:30 y 11:45 -> 150/250.
        assert_eq!(
            rollup(&store, monitor, recent_hour, "hour").await,
            (2, 0, Some(150), Some(250))
        );
        assert_eq!(
            rollup(&store, monitor, 300 * MS_PER_DAY, "day").await,
            (2, 0, Some(150), Some(250))
        );
        assert_eq!(
            report.rollups_written,
            count_rollups(store.pool()).await as u64,
            "cada rollup escrito debe existir una sola vez"
        );

        // Segunda pasada: idempotente y no pisa el bucket parcialmente purgado.
        let before = count_rollups(store.pool()).await;
        let second = run_maintenance(&store, 1, now, false)
            .await
            .expect("segunda pasada");
        assert_eq!(second.raw_deleted, 0);
        assert_eq!(second.raw_remaining, expected_remaining);
        assert_eq!(count_rollups(store.pool()).await, before);
        assert_eq!(
            rollup(&store, monitor, cutoff_day, "day").await,
            (2, 0, Some(100), Some(300)),
            "el rollup completo no se pisa con datos parciales"
        );
        assert_eq!(
            rollup(&store, monitor, 297 * MS_PER_DAY, "day").await,
            (3, 1, Some(200), Some(400))
        );

        // La retención también purga rollups viejos.
        let ancient = now - (DAILY_ROLLUP_RETENTION_DAYS + 10) * MS_PER_DAY;
        sqlx::query(
            "INSERT INTO rollups
                (monitor_id, bucket_start, granularity, checks_up, checks_down,
                 latency_p50, latency_p95)
             VALUES (?, ?, 'day', 1, 0, 10, 10)",
        )
        .bind(monitor.as_i64())
        .bind(ancient)
        .execute(store.pool())
        .await
        .expect("rollup antiguo");
        sqlx::query(
            "INSERT INTO rollups
                (monitor_id, bucket_start, granularity, checks_up, checks_down,
                 latency_p50, latency_p95)
             VALUES (?, ?, 'hour', 1, 0, 10, 10)",
        )
        .bind(monitor.as_i64())
        .bind(now - (HOURLY_ROLLUP_RETENTION_DAYS + 1) * MS_PER_DAY)
        .execute(store.pool())
        .await
        .expect("rollup horario antiguo");
        run_maintenance(&store, 1, now, false)
            .await
            .expect("tercera pasada");
        assert_eq!(
            count_rollups_by(store.pool(), "day").await,
            4,
            "los diarios viejos se purgan, los recientes se quedan"
        );
        assert_eq!(count_rollups_by(store.pool(), "hour").await, 5);
    }

    #[tokio::test]
    async fn sin_chequeos_no_hace_nada() {
        let store = store().await;
        store.bootstrap().await.expect("cuenta");
        let report = run_maintenance(&store, 30, 300 * MS_PER_DAY, false)
            .await
            .expect("mantenimiento");
        assert_eq!(
            report,
            MaintenanceReport {
                raw_deleted: 0,
                rollups_written: 0,
                raw_remaining: 0,
                db_size_bytes: 0,
                wal_size_bytes: 0,
            }
        );
        assert_eq!(count_rollups(store.pool()).await, 0);
    }

    #[tokio::test]
    async fn retencion_grande_no_borra() {
        let store = store().await;
        let monitor = monitor(&store).await;
        let now = 1_000 * MS_PER_DAY;
        let old = now - 100 * MS_PER_DAY;
        insert_check_at(&store, monitor, old + 5 * MS_PER_HOUR, true, 120).await;

        let report = run_maintenance(&store, 3_650, now, false)
            .await
            .expect("mantenimiento");
        assert_eq!(report.raw_deleted, 0);
        assert_eq!(report.raw_remaining, 1);
        // Diario sí (dentro de los 365 días), horario no (fuera de 7 días).
        assert_eq!(
            rollup(&store, monitor, bucket_start(old, MS_PER_DAY), "day").await,
            (1, 0, Some(120), Some(120))
        );
        assert_eq!(count_rollups_by(store.pool(), "hour").await, 0);
    }

    #[tokio::test]
    async fn retencion_cero_es_error() {
        let store = store().await;
        let error = run_maintenance(&store, 0, 0, false)
            .await
            .expect_err("retención 0 inválida");
        assert!(matches!(error, StorageError::InvalidData(_)));
    }
}
