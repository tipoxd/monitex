//! Puertos de persistencia: lo que el dominio necesita de la infraestructura.
//!
//! La implementación real está en `monitex-store` (SQLite). Al ser traits,
//! cambiar a Postgres más adelante es un adaptador nuevo (ADR 0003).

use crate::account::Account;
use crate::channel::{Channel, NewChannel};
use crate::check::{CheckResult, CheckSnapshot, ErrorKind};
use crate::ids::{AccountId, ChannelId, EventId, IncidentId, MonitorId, ProjectId};
use crate::incident::{Incident, IncidentEvent, IncidentEventKind};
use crate::monitor::{Monitor, NewMonitor};
use crate::outbox::{OutboxEntry, OutboxItem};
use crate::plan::Plan;
use crate::project::{NewProject, Project};
use crate::time::Timestamp;
use crate::user::{SessionContext, User};

/// Estadísticas calculadas de un monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorStats {
    /// Uptime 24 h (0–100) o `None` sin datos.
    pub uptime_24h: Option<f64>,
    /// Uptime 7 días.
    pub uptime_7d: Option<f64>,
    /// Uptime 30 días.
    pub uptime_30d: Option<f64>,
    /// Chequeos en 24 h.
    pub checks_24h: i64,
    /// Latencia media de chequeos OK en 24 h.
    pub avg_latency_ms: Option<f64>,
    /// Latencia p95 en 24 h.
    pub p95_latency_ms: Option<u32>,
    /// Latencia mínima en 24 h.
    pub min_latency_ms: Option<u32>,
    /// Latencia máxima en 24 h.
    pub max_latency_ms: Option<u32>,
    /// Incidentes en 30 días.
    pub incidents_30d: i64,
}

/// Fila del reporte diario (sin el uptime derivado: lo calcula la API).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyReportRow {
    /// Monitor.
    pub monitor_id: i64,
    /// Nombre del monitor.
    pub monitor_name: String,
    /// Nombre del proyecto.
    pub project_name: String,
    /// Inicio del día UTC (ms desde epoch, medianoche).
    pub day_start: Timestamp,
    /// Chequeos OK del día.
    pub checks_up: i64,
    /// Chequeos fallidos del día.
    pub checks_down: i64,
    /// Latencia p50 de los chequeos OK (ms) o `None` sin OK.
    pub latency_p50_ms: Option<i64>,
    /// Latencia p95 de los chequeos OK (ms) o `None` sin OK.
    pub latency_p95_ms: Option<i64>,
}

/// Snapshot agregado para métricas (sin datos personales).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricsSnapshot {
    /// Monitores totales.
    pub monitors_total: i64,
    /// Monitores activos.
    pub monitors_enabled: i64,
    /// Monitores activos cuyo último chequeo fue OK.
    pub monitors_up: i64,
    /// Monitores activos cuyo último chequeo falló.
    pub monitors_down: i64,
    /// Incidentes abiertos.
    pub incidents_open: i64,
    /// Notificaciones pendientes de envío.
    pub outbox_pending: i64,
    /// Antigüedad (ms) de la notificación pendiente más antigua.
    pub outbox_oldest_ms: Option<i64>,
    /// Tamaño del archivo de BD en bytes.
    pub db_size_bytes: i64,
    /// Tamaño del WAL en bytes.
    pub db_wal_bytes: i64,
}

/// Código de un solo uso guardado (hash) para recuperar/cambiar contraseña.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAuthCode {
    /// Identificador.
    pub id: i64,
    /// Hash del código.
    pub code_hash: String,
    /// Expiración (ms Unix).
    pub expires_at: i64,
    /// Intentos fallidos.
    pub attempts: i64,
}

/// Error de la capa de almacenamiento.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StorageError {
    /// Falla del motor de base de datos.
    #[error("base de datos: {0}")]
    Database(String),
    /// El registro no existe (o no pertenece a la cuenta).
    #[error("registro no encontrado")]
    NotFound,
    /// Violación de unicidad/regla.
    #[error("conflicto: {0}")]
    Conflict(String),
    /// Dato inválido detectado al mapear desde la BD.
    #[error("dato inválido: {0}")]
    InvalidData(String),
}

/// Filtro de listado de monitores.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonitorFilter {
    /// Limitar a una cuenta (obligatorio en cloud; `None` = todas).
    pub account: Option<AccountId>,
    /// Limitar a un proyecto.
    pub project: Option<ProjectId>,
    /// Solo monitores activos (lo que usa el scheduler).
    pub enabled_only: bool,
}

impl MonitorFilter {
    /// Monitores activos de todas las cuentas (scheduler).
    pub fn enabled() -> Self {
        Self {
            enabled_only: true,
            ..Self::default()
        }
    }
}

/// Puerto de almacenamiento.
///
/// `async-trait` boxea los futuros para que sean `Send` y el motor pueda
/// lanzarlos en tareas de Tokio. La implementación debe ser `Clone` y barata
/// de clonar (un pool de conexiones).
#[async_trait::async_trait]
pub trait Store: Clone + Send + Sync + 'static {
    /// Garantiza la cuenta self-hosted y la devuelve.
    async fn bootstrap(&self) -> Result<Account, StorageError>;

    /// Cuenta por id.
    async fn account(&self, id: AccountId) -> Result<Account, StorageError>;

    /// Plan por código.
    async fn plan(&self, code: &str) -> Result<Plan, StorageError>;

    /// Todos los planes disponibles.
    async fn list_plans(&self) -> Result<Vec<Plan>, StorageError>;

    /// Proyectos de una cuenta.
    async fn list_projects(&self, account: AccountId) -> Result<Vec<Project>, StorageError>;

    /// Crea un proyecto.
    async fn create_project(&self, new: &NewProject) -> Result<Project, StorageError>;

    /// Cantidad de proyectos de una cuenta (cuotas).
    async fn count_projects(&self, account: AccountId) -> Result<i64, StorageError>;

    /// Borra un proyecto (sus monitores deben haberse movido antes).
    async fn delete_project(&self, id: ProjectId) -> Result<(), StorageError>;

    /// Monitores que cumplen el filtro.
    async fn list_monitors(&self, filter: &MonitorFilter) -> Result<Vec<Monitor>, StorageError>;

    /// Un monitor por id.
    async fn monitor(&self, id: MonitorId) -> Result<Monitor, StorageError>;

    /// Crea un monitor (ya validado en `core`).
    async fn create_monitor(&self, new: &NewMonitor) -> Result<Monitor, StorageError>;

    /// Activa/desactiva un monitor.
    async fn set_monitor_enabled(&self, id: MonitorId, enabled: bool) -> Result<(), StorageError>;

    /// Cantidad de monitores de una cuenta (cuotas).
    async fn count_monitors(&self, account: AccountId) -> Result<i64, StorageError>;

    /// Persiste un chequeo.
    async fn insert_check(&self, check: &CheckResult) -> Result<(), StorageError>;

    /// Últimos chequeos de un monitor, del más reciente al más viejo.
    async fn recent_checks(
        &self,
        monitor: MonitorId,
        limit: u32,
    ) -> Result<Vec<CheckSnapshot>, StorageError>;

    /// Último chequeo de un monitor (para listados).
    async fn latest_check(&self, monitor: MonitorId) -> Result<Option<CheckResult>, StorageError>;

    /// Incidente abierto del monitor, si lo hay.
    async fn find_open_incident(
        &self,
        monitor: MonitorId,
    ) -> Result<Option<Incident>, StorageError>;

    /// Abre un incidente (falla con `Conflict` si ya había uno abierto).
    async fn insert_incident(
        &self,
        monitor: MonitorId,
        cause: Option<ErrorKind>,
        started_at: Timestamp,
    ) -> Result<Incident, StorageError>;

    /// Marca un incidente como resuelto.
    async fn resolve_incident(
        &self,
        incident: IncidentId,
        resolved_at: Timestamp,
    ) -> Result<(), StorageError>;

    /// Añade un evento a la bitácora del incidente y devuelve su id.
    async fn insert_event(
        &self,
        incident: IncidentId,
        event: &IncidentEvent,
    ) -> Result<EventId, StorageError>;

    /// Un proyecto por id (para renderizar mensajes).
    async fn project(&self, id: ProjectId) -> Result<Project, StorageError>;

    /// Último evento de un tipo dentro de un incidente.
    async fn last_event_at(
        &self,
        incident: IncidentId,
        kind: IncidentEventKind,
    ) -> Result<Option<Timestamp>, StorageError>;

    /// Crea un canal; `secret_enc` es el secreto ya cifrado (o `None`).
    async fn create_channel(
        &self,
        new: &NewChannel,
        secret_enc: Option<&[u8]>,
    ) -> Result<Channel, StorageError>;

    /// Canales de una cuenta.
    async fn list_channels(&self, account: AccountId) -> Result<Vec<Channel>, StorageError>;

    /// Un canal por id.
    async fn channel(&self, id: ChannelId) -> Result<Channel, StorageError>;

    /// Secreto cifrado de un canal.
    async fn channel_secret(&self, id: ChannelId) -> Result<Option<Vec<u8>>, StorageError>;

    /// Activa/desactiva un canal.
    async fn set_channel_enabled(&self, id: ChannelId, enabled: bool) -> Result<(), StorageError>;

    /// Borra un canal (y sus asociaciones).
    async fn delete_channel(&self, id: ChannelId) -> Result<(), StorageError>;

    /// Guarda el PNG del icono (favicon) ya normalizado del monitor.
    async fn set_monitor_icon(
        &self,
        id: MonitorId,
        png: &[u8],
        fetched_at: i64,
    ) -> Result<(), StorageError>;

    /// Icono PNG del monitor, si ya se descargó.
    async fn monitor_icon(&self, id: MonitorId) -> Result<Option<Vec<u8>>, StorageError>;

    /// Reemplaza el secreto cifrado de un canal (rotación).
    async fn set_channel_secret(
        &self,
        id: ChannelId,
        secret_enc: &[u8],
    ) -> Result<(), StorageError>;

    /// Asocia un canal a un monitor (idempotente).
    async fn link_channel(
        &self,
        monitor: MonitorId,
        channel: ChannelId,
    ) -> Result<(), StorageError>;

    /// Canales asociados a un monitor.
    async fn channels_for_monitor(
        &self,
        monitor: MonitorId,
    ) -> Result<Vec<ChannelId>, StorageError>;

    /// Encola una notificación y devuelve su id.
    async fn enqueue_notification(
        &self,
        account: AccountId,
        incident_event: EventId,
        channel: ChannelId,
        payload_json: &str,
        now: Timestamp,
    ) -> Result<i64, StorageError>;

    /// Notificaciones pendientes cuya hora de reintento ya llegó.
    async fn due_notifications(
        &self,
        now: Timestamp,
        limit: u32,
    ) -> Result<Vec<OutboxItem>, StorageError>;

    /// Marca una notificación como enviada.
    async fn mark_notification_sent(&self, id: i64, sent_at: Timestamp)
    -> Result<(), StorageError>;

    /// Reprograma una notificación fallida.
    async fn mark_notification_failed(
        &self,
        id: i64,
        attempts: i64,
        next_attempt_at: Timestamp,
        error: &str,
    ) -> Result<(), StorageError>;

    /// Descarta una notificación (error permanente o reintentos agotados).
    async fn mark_notification_dead(&self, id: i64, error: &str) -> Result<(), StorageError>;

    /// Últimas entradas del outbox de una cuenta (diagnóstico).
    async fn outbox_entries(
        &self,
        account: AccountId,
        limit: u32,
    ) -> Result<Vec<OutboxEntry>, StorageError>;

    // ---- Cuentas, usuarios y sesiones (F3) ----

    /// Crea un usuario en una cuenta.
    async fn create_user(
        &self,
        account: AccountId,
        email: &str,
        password_hash: &str,
        role: &str,
    ) -> Result<User, StorageError>;

    /// Busca un usuario por email.
    async fn user_by_email(&self, email: &str) -> Result<Option<User>, StorageError>;

    /// Usuario y su hash de contraseña (solo para el login).
    async fn user_credentials(&self, email: &str) -> Result<Option<(User, String)>, StorageError>;

    /// Cambia la contraseña de un usuario.
    async fn set_user_password(&self, email: &str, password_hash: &str)
    -> Result<(), StorageError>;

    /// Lista usuarios de una cuenta.
    async fn list_users(&self, account: AccountId) -> Result<Vec<User>, StorageError>;

    /// Guarda el secreto TOTP cifrado y su estado.
    async fn set_user_totp(
        &self,
        user_id: i64,
        secret_enc: Option<&[u8]>,
        enabled: bool,
    ) -> Result<(), StorageError>;

    /// Secreto TOTP cifrado y si está activo.
    async fn user_totp(&self, user_id: i64) -> Result<Option<(Vec<u8>, bool)>, StorageError>;

    /// Reemplaza el código pendiente de un propósito (`reset`/`change`).
    async fn replace_auth_code(
        &self,
        user_id: i64,
        purpose: &str,
        code_hash: &str,
        expires_at: i64,
        created_at: i64,
    ) -> Result<(), StorageError>;

    /// Código pendiente de un propósito.
    async fn auth_code(
        &self,
        user_id: i64,
        purpose: &str,
    ) -> Result<Option<StoredAuthCode>, StorageError>;

    /// Suma un intento fallido al código.
    async fn bump_auth_code_attempts(&self, id: i64) -> Result<(), StorageError>;

    /// Borra los códigos pendientes de un usuario.
    async fn delete_auth_codes(&self, user_id: i64) -> Result<(), StorageError>;

    /// Borra todas las sesiones de un usuario (al cambiar la contraseña).
    async fn delete_user_sessions(&self, user_id: i64) -> Result<(), StorageError>;

    /// Crea una sesión (token ya hasheado).
    async fn create_session(
        &self,
        user: i64,
        token_hash: &str,
        created_at: Timestamp,
        expires_at: Timestamp,
    ) -> Result<(), StorageError>;

    /// Resuelve usuario + cuenta a partir de un token hasheado no vencido.
    async fn session_context(
        &self,
        token_hash: &str,
        now: Timestamp,
    ) -> Result<Option<SessionContext>, StorageError>;

    /// Borra una sesión por token hasheado.
    async fn delete_session(&self, token_hash: &str) -> Result<(), StorageError>;

    /// Purga sesiones vencidas.
    async fn purge_expired_sessions(&self, now: Timestamp) -> Result<(), StorageError>;

    /// Cambia el plan de una cuenta (operación de administración).
    async fn set_account_plan(
        &self,
        account: AccountId,
        plan_code: &str,
    ) -> Result<(), StorageError>;

    // ---- Consultas de la UI/API (F3) ----

    /// Reemplaza la configuración de un monitor (validada antes).
    async fn update_monitor(&self, monitor: &Monitor) -> Result<(), StorageError>;

    /// Borra un monitor y su histórico (cascada).
    async fn delete_monitor(&self, id: MonitorId) -> Result<(), StorageError>;

    /// Cantidad de canales de una cuenta (cuotas).
    async fn count_channels(&self, account: AccountId) -> Result<i64, StorageError>;

    /// Incidentes recientes de una cuenta con el nombre del monitor.
    async fn list_incidents(
        &self,
        account: AccountId,
        limit: u32,
    ) -> Result<Vec<crate::incident::IncidentSummary>, StorageError>;

    /// Últimos chequeos completos de un monitor (para la gráfica).
    async fn heartbeats(
        &self,
        monitor: MonitorId,
        limit: u32,
    ) -> Result<Vec<CheckResult>, StorageError>;

    /// Snapshot agregado para métricas Prometheus.
    async fn metrics_snapshot(&self) -> Result<MetricsSnapshot, StorageError>;

    /// Estadísticas agregadas de un monitor (uptime, latencia, incidentes).
    async fn monitor_stats(
        &self,
        monitor: MonitorId,
        now: Timestamp,
    ) -> Result<MonitorStats, StorageError>;

    /// Reporte diario de los últimos `days` días UTC de la cuenta.
    ///
    /// Los días ya cerrados salen de `rollups` (`granularity = 'day'`); el día
    /// en curso se calcula con los `check_results` crudos. Las filas van
    /// ordenadas por `day_start` descendente, proyecto y monitor.
    async fn daily_report(
        &self,
        account_id: AccountId,
        days: u32,
        now: Timestamp,
    ) -> Result<Vec<DailyReportRow>, StorageError>;

    /// Incidentes de un monitor concreto.
    async fn incidents_for_monitor(
        &self,
        monitor: MonitorId,
        limit: u32,
    ) -> Result<Vec<crate::incident::IncidentSummary>, StorageError>;
}
