//! DTOs de la API `/api/v1`.
//!
//! Viven en el núcleo para que el servidor y el futuro cliente HTTP (UI)
//! compartan exactamente el mismo contrato JSON. Las conversiones desde los
//! tipos de dominio están en `impl From<...>`.

use serde::{Deserialize, Serialize};

use crate::account::Account;
use crate::channel::{Channel, ChannelConfig, ChannelKind, ChannelSecret};
use crate::check::CheckResult;
use crate::incident::Incident;
use crate::monitor::Monitor;
use crate::plan::Plan;
use crate::project::Project;
use crate::time::Timestamp;
use crate::user::User;

/// Respuesta de `GET /api/v1/health`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    /// Siempre `ok`.
    pub status: String,
    /// Versión del producto.
    pub version: String,
    /// Nombre del producto.
    pub name: String,
}

/// Cuerpo estándar de error.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorBody {
    /// Código estable (`unauthorized`, `not_found`, `validation`,
    /// `plan_limit`, `conflict`, `internal`).
    pub error: String,
    /// Mensaje humano.
    pub message: String,
    /// Límite implicado (solo `plan_limit`).
    pub limit: Option<String>,
    /// Máximo permitido (solo `plan_limit`, `-1` = ilimitado).
    pub allowed: Option<i64>,
    /// Valor actual (solo `plan_limit`).
    pub current: Option<i64>,
}

/// Cuenta visible al usuario.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountDto {
    /// Id.
    pub id: i64,
    /// Nombre.
    pub name: String,
    /// Slug.
    pub slug: String,
    /// Código de plan.
    pub plan_code: String,
}

impl From<&Account> for AccountDto {
    fn from(account: &Account) -> Self {
        Self {
            id: account.id.as_i64(),
            name: account.name.clone(),
            slug: account.slug.clone(),
            plan_code: account.plan_code.clone(),
        }
    }
}

/// Usuario visible al usuario.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserDto {
    /// Id.
    pub id: i64,
    /// Email.
    pub email: String,
    /// Rol.
    pub role: String,
}

impl From<&User> for UserDto {
    fn from(user: &User) -> Self {
        Self {
            id: user.id,
            email: user.email.clone(),
            role: user.role.clone(),
        }
    }
}

/// Plan y límites.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanDto {
    /// Código.
    pub code: String,
    /// Nombre.
    pub name: String,
    /// Máximo de proyectos (`-1` ilimitado).
    pub max_projects: i64,
    /// Máximo de monitores (`-1` ilimitado).
    pub max_monitors: i64,
    /// Intervalo mínimo (segundos).
    pub min_interval_s: u32,
    /// Máximo de canales (`-1` ilimitado).
    pub max_channels: i64,
    /// Retención (días, `-1` configurable).
    pub retention_days: i64,
    /// Features.
    pub features: Vec<String>,
    /// Precio en céntimos.
    pub price_cents: i64,
    /// Moneda.
    pub currency: String,
}

impl From<&Plan> for PlanDto {
    fn from(plan: &Plan) -> Self {
        Self {
            code: plan.code.clone(),
            name: plan.name.clone(),
            max_projects: plan.max_projects,
            max_monitors: plan.max_monitors,
            min_interval_s: plan.min_interval_s,
            max_channels: plan.max_channels,
            retention_days: plan.retention_days,
            features: plan.features.clone(),
            price_cents: plan.price_cents,
            currency: plan.currency.clone(),
        }
    }
}

/// Consumo actual de cuotas.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageDto {
    /// Proyectos.
    pub projects: i64,
    /// Monitores.
    pub monitors: i64,
    /// Canales.
    pub channels: i64,
}

/// Respuesta de `GET /api/v1/plan`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanInfoDto {
    /// Plan.
    pub plan: PlanDto,
    /// Consumo.
    pub usage: UsageDto,
}

/// Proyecto.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDto {
    /// Id.
    pub id: i64,
    /// Nombre.
    pub name: String,
    /// Slug.
    pub slug: String,
    /// Color.
    pub color: Option<String>,
    /// Creación.
    pub created_at: Timestamp,
}

impl From<&Project> for ProjectDto {
    fn from(project: &Project) -> Self {
        Self {
            id: project.id.as_i64(),
            name: project.name.clone(),
            slug: project.slug.clone(),
            color: project.color.clone(),
            created_at: project.created_at,
        }
    }
}

/// Último chequeo de un monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastCheckDto {
    /// Instante.
    pub checked_at: Timestamp,
    /// ¿OK?
    pub ok: bool,
    /// Latencia.
    pub latency_ms: u32,
    /// Status HTTP.
    pub status_code: Option<u16>,
    /// Error clasificado.
    pub error_kind: Option<String>,
}

impl From<&CheckResult> for LastCheckDto {
    fn from(check: &CheckResult) -> Self {
        Self {
            checked_at: check.checked_at,
            ok: check.ok,
            latency_ms: check.latency_ms,
            status_code: check.status_code,
            error_kind: check.error_kind.map(|kind| kind.as_str().to_owned()),
        }
    }
}

/// Monitor visible en la API (sin valores de headers: pueden ser tokens).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorDto {
    /// Id.
    pub id: i64,
    /// Proyecto.
    pub project_id: i64,
    /// Nombre.
    pub name: String,
    /// Tipo (`http`, `tcp`, `heartbeat`).
    pub kind: String,
    /// URL o `host:puerto`.
    pub target: String,
    /// Método HTTP.
    pub method: String,
    /// Status esperado.
    pub expected_status: Option<u16>,
    /// Keyword.
    pub keyword: Option<String>,
    /// ¿Tiene headers configurados? (los valores no se exponen).
    pub has_headers: bool,
    /// Intervalo (segundos).
    pub interval_s: u32,
    /// Timeout (ms).
    pub timeout_ms: u64,
    /// Reintentos para caída.
    pub retries_down: u8,
    /// Reintentos para recuperación.
    pub retries_up: u8,
    /// Activo.
    pub enabled: bool,
    /// Creación.
    pub created_at: Timestamp,
    /// Última modificación.
    pub updated_at: Timestamp,
    /// Último chequeo.
    pub last_check: Option<LastCheckDto>,
}

impl MonitorDto {
    /// Construye el DTO; `last_check` se consulta aparte.
    pub fn new(monitor: &Monitor, last_check: Option<&CheckResult>) -> Self {
        Self {
            id: monitor.id.as_i64(),
            project_id: monitor.project_id.as_i64(),
            name: monitor.name.clone(),
            kind: monitor.kind.as_str().to_owned(),
            target: monitor.target.clone(),
            method: monitor.method.as_str().to_owned(),
            expected_status: monitor.expected_status,
            keyword: monitor.keyword.clone(),
            has_headers: !monitor.headers.is_empty(),
            interval_s: monitor.interval_s,
            timeout_ms: monitor.timeout_ms,
            retries_down: monitor.retries_down,
            retries_up: monitor.retries_up,
            enabled: monitor.enabled,
            created_at: monitor.created_at,
            updated_at: monitor.updated_at,
            last_check: last_check.map(LastCheckDto::from),
        }
    }
}

/// Incidente con el nombre del monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncidentDto {
    /// Id.
    pub id: i64,
    /// Monitor.
    pub monitor_id: i64,
    /// Nombre del monitor.
    pub monitor_name: String,
    /// Inicio.
    pub started_at: Timestamp,
    /// Fin (`None` = abierto).
    pub resolved_at: Option<Timestamp>,
    /// Causa.
    pub cause: Option<String>,
    /// Duración en ms (hasta ahora si sigue abierto).
    pub duration_ms: Timestamp,
    /// Reconocido.
    pub acknowledged_at: Option<Timestamp>,
}

/// Construye el DTO de un incidente.
pub fn incident_dto(incident: &Incident, monitor_name: &str, now: Timestamp) -> IncidentDto {
    IncidentDto {
        id: incident.id.as_i64(),
        monitor_id: incident.monitor_id.as_i64(),
        monitor_name: monitor_name.to_owned(),
        started_at: incident.started_at,
        resolved_at: incident.resolved_at,
        cause: incident.cause.map(|cause| cause.as_str().to_owned()),
        duration_ms: incident.duration_ms(now),
        acknowledged_at: incident.acknowledged_at,
    }
}

/// Canal visible en la API (sin secretos).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelDto {
    /// Id.
    pub id: i64,
    /// Nombre.
    pub name: String,
    /// Tipo.
    pub kind: String,
    /// Configuración no secreta.
    pub config: ChannelConfig,
    /// ¿Tiene secreto?
    pub has_secret: bool,
    /// Activo.
    pub enabled: bool,
    /// Creación.
    pub created_at: Timestamp,
}

impl From<&Channel> for ChannelDto {
    fn from(channel: &Channel) -> Self {
        Self {
            id: channel.id.as_i64(),
            name: channel.name.clone(),
            kind: channel.kind().as_str().to_owned(),
            config: channel.config.clone(),
            has_secret: channel.has_secret,
            enabled: channel.enabled,
            created_at: channel.created_at,
        }
    }
}

/// Respuesta del dashboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryDto {
    /// Plan y consumo.
    pub plan: PlanInfoDto,
    /// Proyectos.
    pub projects: Vec<ProjectDto>,
    /// Monitores con su último chequeo.
    pub monitors: Vec<MonitorDto>,
    /// Incidentes recientes.
    pub incidents: Vec<IncidentDto>,
}

/// Petición de login.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    /// Email.
    pub email: String,
    /// Contraseña.
    pub password: String,
}

/// Respuesta de login.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    /// Token de sesión (se guarda hasheado en la BD).
    pub token: String,
    /// Expiración (ms UNIX).
    pub expires_at: Timestamp,
    /// Usuario.
    pub user: UserDto,
    /// Cuenta.
    pub account: AccountDto,
}

/// Respuesta de `GET /api/v1/auth/me`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeResponse {
    /// Usuario.
    pub user: UserDto,
    /// Cuenta.
    pub account: AccountDto,
}

/// Petición de creación de proyecto.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProjectRequest {
    /// Nombre.
    pub name: String,
    /// Slug (si falta, se deriva del nombre).
    pub slug: Option<String>,
    /// Color.
    pub color: Option<String>,
}

/// Petición de creación de monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateMonitorRequest {
    /// Proyecto.
    pub project_id: i64,
    /// Nombre.
    pub name: String,
    /// Tipo (`http`, `tcp`, `heartbeat`).
    pub kind: String,
    /// URL o `host:puerto`.
    pub target: String,
    /// Método HTTP (por defecto GET).
    pub method: Option<String>,
    /// Headers extra.
    pub headers: Option<Vec<(String, String)>>,
    /// Status esperado.
    pub expected_status: Option<u16>,
    /// Keyword.
    pub keyword: Option<String>,
    /// Intervalo (segundos, por defecto 60).
    pub interval_s: Option<u32>,
    /// Timeout (ms, por defecto 10000).
    pub timeout_ms: Option<u64>,
    /// Reintentos para caída (por defecto 3).
    pub retries_down: Option<u8>,
    /// Reintentos para recuperación (por defecto 2).
    pub retries_up: Option<u8>,
    /// Activo (por defecto true).
    pub enabled: Option<bool>,
    /// Canales a asociar al crear el monitor.
    pub channel_ids: Option<Vec<i64>>,
}

/// Petición de actualización parcial de canal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateChannelRequest {
    /// Activar o pausar el canal.
    pub enabled: Option<bool>,
}

/// Petición de actualización parcial de monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateMonitorRequest {
    /// Proyecto al que mover el monitor.
    pub project_id: Option<i64>,
    /// Nombre.
    pub name: Option<String>,
    /// Activo.
    pub enabled: Option<bool>,
    /// Intervalo.
    pub interval_s: Option<u32>,
    /// Timeout.
    pub timeout_ms: Option<u64>,
    /// Reintentos para caída.
    pub retries_down: Option<u8>,
    /// Reintentos para recuperación.
    pub retries_up: Option<u8>,
}

/// Petición de creación de canal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChannelRequest {
    /// Nombre.
    pub name: String,
    /// Configuración no secreta (el `type` elige el canal).
    pub config: ChannelConfig,
    /// Secreto (se cifra antes de guardar).
    pub secret: ChannelSecret,
}

/// Petición de asociación canal ↔ monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkChannelRequest {
    /// Canal.
    pub channel_id: i64,
}

/// Estadísticas agregadas del detalle de un monitor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MonitorStatsDto {
    /// Uptime 24 h (0–100) o `None` sin datos.
    pub uptime_24h: Option<f64>,
    /// Uptime 7 días.
    pub uptime_7d: Option<f64>,
    /// Uptime 30 días.
    pub uptime_30d: Option<f64>,
    /// Chequeos en 24 h.
    pub checks_24h: i64,
    /// Latencia media de chequeos OK en 24 h (ms).
    pub avg_latency_ms: Option<f64>,
    /// Latencia p95 de chequeos OK en 24 h (ms).
    pub p95_latency_ms: Option<u32>,
    /// Latencia mínima en 24 h.
    pub min_latency_ms: Option<u32>,
    /// Latencia máxima en 24 h.
    pub max_latency_ms: Option<u32>,
    /// Incidentes en 30 días.
    pub incidents_30d: i64,
}

/// Fila del reporte diario: un monitor en un día UTC.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DailyReportRowDto {
    /// Monitor.
    pub monitor_id: i64,
    /// Nombre del monitor.
    pub monitor_name: String,
    /// Nombre del proyecto.
    pub project_name: String,
    /// Inicio del día UTC (ms desde epoch, medianoche).
    pub day_start: i64,
    /// Chequeos OK del día.
    pub checks_up: i64,
    /// Chequeos fallidos del día.
    pub checks_down: i64,
    /// Uptime del día (0–100) o `None` sin chequeos.
    pub uptime_percent: Option<f64>,
    /// Latencia p50 de los chequeos OK (ms) o `None` sin OK.
    pub latency_p50_ms: Option<i64>,
    /// Latencia p95 de los chequeos OK (ms) o `None` sin OK.
    pub latency_p95_ms: Option<i64>,
}

/// Respuesta de `GET /api/v1/reports/daily`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DailyReportResponse {
    /// Días solicitados (ya recortados a 1..=365).
    pub days: u32,
    /// Filas del reporte, ordenadas por día descendente, proyecto y monitor.
    pub rows: Vec<DailyReportRowDto>,
}

/// Heartbeat para la gráfica del monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatDto {
    /// Instante.
    pub checked_at: Timestamp,
    /// ¿OK?
    pub ok: bool,
    /// Latencia.
    pub latency_ms: u32,
    /// Status HTTP.
    pub status_code: Option<u16>,
    /// Error.
    pub error_kind: Option<String>,
}

impl From<&CheckResult> for HeartbeatDto {
    fn from(check: &CheckResult) -> Self {
        Self {
            checked_at: check.checked_at,
            ok: check.ok,
            latency_ms: check.latency_ms,
            status_code: check.status_code,
            error_kind: check.error_kind.map(|kind| kind.as_str().to_owned()),
        }
    }
}

/// Respuesta genérica de operación correcta.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OkResponse {
    /// Mensaje.
    pub message: String,
}

/// Tipo de canal en minúsculas (help para clientes).
pub fn channel_kind_str(kind: ChannelKind) -> &'static str {
    kind.as_str()
}

// --- Seguridad de la cuenta (recuperar/cambiar contraseña y 2FA) ---

/// Petición de código para recuperar la contraseña.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForgotPasswordRequest {
    /// Email de la cuenta.
    pub email: String,
}

/// Respuesta al pedir recuperación: cómo se entrega el código.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForgotPasswordResponse {
    /// `email` o `totp`.
    pub method: String,
    /// Mensaje para mostrar.
    pub message: String,
}

/// Restablecer contraseña con el código recibido o el 2FA.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResetPasswordRequest {
    /// Email.
    pub email: String,
    /// Código de email o TOTP.
    pub code: String,
    /// Contraseña nueva.
    pub new_password: String,
}

/// Pedir código para cambiar la contraseña (usuario autenticado).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangePasswordCodeRequest {
    /// `email` (envía código) o `totp` (usa la app).
    pub method: String,
}

/// Cambiar contraseña (usuario autenticado).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangePasswordRequest {
    /// Contraseña actual.
    pub current_password: String,
    /// `email` o `totp`.
    pub method: String,
    /// Código recibido o TOTP.
    pub code: String,
    /// Contraseña nueva.
    pub new_password: String,
}

/// Datos para activar 2FA (TOTP).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TwoFactorSetupResponse {
    /// Secreto en base32 (para introducir a mano).
    pub secret: String,
    /// URI `otpauth://` (para QR).
    pub otpauth_uri: String,
}

/// Confirmar el código de 2FA.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwoFactorCodeRequest {
    /// Código de 6 dígitos.
    pub code: String,
}

/// Desactivar 2FA (contraseña + código).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwoFactorDisableRequest {
    /// Contraseña actual.
    pub password: String,
    /// Código TOTP actual.
    pub code: String,
}

/// Estado de seguridad de la cuenta.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecurityInfoResponse {
    /// Email.
    pub email: String,
    /// ¿2FA activo?
    pub two_factor_enabled: bool,
}
