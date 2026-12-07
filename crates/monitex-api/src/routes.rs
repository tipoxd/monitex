//! Handlers de la API `/api/v1`.

use axum::Json;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use monitex_core::api_types::{
    AccountDto, ChangePasswordCodeRequest, ChangePasswordRequest, ChannelDto, CreateChannelRequest,
    CreateMonitorRequest, CreateProjectRequest, DailyReportResponse, DailyReportRowDto,
    ForgotPasswordRequest, ForgotPasswordResponse, HealthResponse, HeartbeatDto, IncidentDto,
    LinkChannelRequest, LoginRequest, LoginResponse, MeResponse, MonitorDto, MonitorStatsDto,
    OkResponse, PlanDto, PlanInfoDto, ProjectDto, ResetPasswordRequest, SecurityInfoResponse,
    SummaryDto, TwoFactorCodeRequest, TwoFactorDisableRequest, TwoFactorSetupResponse,
    UpdateChannelRequest, UpdateMonitorRequest, UsageDto, UserDto, incident_dto,
};
use monitex_core::channel::{Channel, ChannelConfig, ChannelKind, ChannelSecret, NewChannel};
use monitex_core::ids::{AccountId, ChannelId, MonitorId, ProjectId};
use monitex_core::incident::IncidentSummary;
use monitex_core::monitor::{HttpMethod, Monitor, MonitorKind, NewMonitor};
use monitex_core::project::NewProject;
use monitex_core::repo::DailyReportRow;
use monitex_core::time::unix_ms;
use monitex_core::{Account, BRANDING, MonitorFilter, Store, VERSION, render_test, slugify};

use crate::AppState;
use crate::auth::{
    AuthCtx, SESSION_DAYS, generate_token, hash_password, hash_token, new_totp_secret, random_code,
    totp_uri, validate_password, verify_password, verify_totp,
};
use crate::error::ApiError;
use monitex_notify::EmailNotifier;

type JsonResult<T> = Result<Json<T>, ApiError>;

/// Límite máximo de registros que devuelve un listado.
const MAX_LIMIT: u32 = 500;
/// Días por defecto del reporte diario.
const DEFAULT_REPORT_DAYS: u32 = 30;
/// Días máximos del reporte diario.
const MAX_REPORT_DAYS: u32 = 365;

#[derive(Debug, Deserialize)]
/// Query de `GET /api/v1/reports/daily`.
pub struct DailyReportQuery {
    /// Días a incluir (1..=365, defecto 30).
    pub days: Option<u32>,
}

#[derive(Debug, Deserialize)]
/// Query de `GET /api/v1/monitors`.
pub struct MonitorsQuery {
    /// Filtrar por proyecto.
    pub project_id: Option<i64>,
    /// Solo activos.
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
/// Query genérica con `limit`.
pub struct LimitQuery {
    /// Máximo de elementos (1..=500, defecto 100).
    pub limit: Option<u32>,
}

fn clamp_limit(limit: Option<u32>, default: u32) -> u32 {
    limit.unwrap_or(default).clamp(1, MAX_LIMIT)
}

/// `GET /api/v1/health` (público).
pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_owned(),
        version: VERSION.to_owned(),
        name: BRANDING.product_name.to_owned(),
    })
}

/// Parámetros de `DELETE /projects/{id}`.
#[derive(Debug, serde::Deserialize)]
pub struct DeleteProjectQuery {
    /// Borrar también los monitores del proyecto.
    #[serde(default)]
    pub with_monitors: bool,
}

/// `POST /api/v1/auth/login`.
///
/// # Errores
/// 401 si el email no existe o la contraseña no coincide; 429 si hay demasiados
/// intentos fallidos seguidos para ese email.
pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> JsonResult<LoginResponse> {
    let key = payload.email.trim().to_ascii_lowercase();
    if let Err(retry_after_s) = state.login_limiter.check(&key) {
        return Err(ApiError::TooManyRequests { retry_after_s });
    }
    let Some((user, password_hash)) = state.store.user_credentials(&payload.email).await? else {
        state.login_limiter.record_failure(&key);
        return Err(ApiError::unauthorized());
    };
    if !verify_password(&payload.password, &password_hash) {
        state.login_limiter.record_failure(&key);
        return Err(ApiError::unauthorized());
    }
    state.login_limiter.reset(&key);
    let account = state.store.account(user.account_id).await?;
    let token = generate_token();
    let token_hash = hash_token(&token);
    let now = unix_ms();
    let expires_at = now + SESSION_DAYS * 86_400_000;
    state.store.purge_expired_sessions(now).await?;
    state
        .store
        .create_session(user.id, &token_hash, now, expires_at)
        .await?;
    Ok(Json(LoginResponse {
        token,
        expires_at,
        user: UserDto::from(&user),
        account: AccountDto::from(&account),
    }))
}

/// `GET /api/v1/auth/me`.
pub async fn me(Extension(ctx): Extension<AuthCtx>) -> Json<MeResponse> {
    Json(MeResponse {
        user: UserDto::from(&ctx.user),
        account: AccountDto::from(&ctx.account),
    })
}

/// `POST /api/v1/auth/logout`.
///
/// # Errores
/// 500 si falla la BD.
pub async fn logout(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> Result<StatusCode, ApiError> {
    state.store.delete_session(&ctx.token_hash).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/plan`.
///
/// # Errores
/// 500 si falla la BD.
pub async fn plan(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> JsonResult<PlanInfoDto> {
    Ok(Json(plan_info(&state, &ctx.account).await?))
}

/// `GET /api/v1/summary`.
///
/// # Errores
/// 500 si falla la BD.
pub async fn summary(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> JsonResult<SummaryDto> {
    let plan = plan_info(&state, &ctx.account).await?;
    let projects = state
        .store
        .list_projects(ctx.account.id)
        .await?
        .iter()
        .map(ProjectDto::from)
        .collect();
    let monitors = state
        .store
        .list_monitors(&MonitorFilter {
            account: Some(ctx.account.id),
            ..MonitorFilter::default()
        })
        .await?;
    let mut monitor_dtos = Vec::with_capacity(monitors.len());
    for monitor in &monitors {
        monitor_dtos.push(monitor_dto(&state, monitor).await?);
    }
    let now = unix_ms();
    let incidents = state
        .store
        .list_incidents(ctx.account.id, 10)
        .await?
        .iter()
        .map(|summary| incident_dto(&summary.incident, &summary.monitor_name, now))
        .collect();
    Ok(Json(SummaryDto {
        plan,
        projects,
        monitors: monitor_dtos,
        incidents,
    }))
}

/// `GET /api/v1/projects`.
///
/// # Errores
/// 500 si falla la BD.
pub async fn list_projects(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> JsonResult<Vec<ProjectDto>> {
    let projects = state.store.list_projects(ctx.account.id).await?;
    Ok(Json(projects.iter().map(ProjectDto::from).collect()))
}

/// `POST /api/v1/projects`.
///
/// # Errores
/// 400 si el nombre está vacío; 402 si el plan no permite más proyectos.
pub async fn create_project(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(request): Json<CreateProjectRequest>,
) -> JsonResult<ProjectDto> {
    let plan = state.store.plan(&ctx.account.plan_code).await?;
    let current = state.store.count_projects(ctx.account.id).await?;
    ensure_quota("projects", plan.max_projects, current)?;
    let name = request.name.trim();
    if name.is_empty() {
        return Err(ApiError::validation(
            "el nombre del proyecto es obligatorio",
        ));
    }
    let slug = request
        .slug
        .map(|slug| slug.trim().to_owned())
        .filter(|slug| !slug.is_empty())
        .unwrap_or_else(|| slugify(name));
    let project = state
        .store
        .create_project(&NewProject {
            account_id: ctx.account.id,
            name: name.to_owned(),
            slug,
            color: request.color,
        })
        .await?;
    Ok(Json(ProjectDto::from(&project)))
}

/// `DELETE /api/v1/projects/{id}`.
///
/// Sin `?with_monitors=true` exige que el proyecto esté vacío. Con el parámetro
/// borra también sus monitores (cascada de la BD).
///
/// # Errores
/// 404 si el proyecto no es de la cuenta; 409 si tiene monitores y no se pidió
/// `with_monitors`.
pub async fn delete_project(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Query(query): Query<DeleteProjectQuery>,
) -> Result<StatusCode, ApiError> {
    let project = owned_project(&state, &ctx.account, id).await?;
    let monitors = state
        .store
        .list_monitors(&MonitorFilter {
            account: Some(ctx.account.id),
            project: Some(project.id),
            enabled_only: false,
        })
        .await?;
    if !monitors.is_empty() && !query.with_monitors {
        return Err(ApiError::Conflict(
            "el proyecto tiene monitores; usa ?with_monitors=true para borrarlos también"
                .to_owned(),
        ));
    }
    // La FK `projects` → `monitors` es ON DELETE CASCADE: al borrar el proyecto se
    // van sus monitores y los datos asociados (chequeos, incidentes, outbox…).
    state.store.delete_project(project.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/monitors/{id}/icon`.
///
/// Devuelve el PNG del favicon (32×32) guardado para el monitor.
///
/// # Errores
/// 404 si el monitor no es de la cuenta o aún no tiene icono.
pub async fn monitor_icon(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let monitor = owned_monitor(&state, &ctx.account, id).await?;
    match state.store.monitor_icon(monitor.id).await? {
        Some(png) => Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response()),
        None => Err(ApiError::NotFound("icono no disponible".to_owned())),
    }
}

/// `GET /api/v1/monitors`.
///
/// # Errores
/// 500 si falla la BD.
pub async fn list_monitors(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Query(query): Query<MonitorsQuery>,
) -> JsonResult<Vec<MonitorDto>> {
    let monitors = state
        .store
        .list_monitors(&MonitorFilter {
            account: Some(ctx.account.id),
            project: query.project_id.map(ProjectId::new),
            enabled_only: query.enabled.unwrap_or(false),
        })
        .await?;
    let mut dtos = Vec::with_capacity(monitors.len());
    for monitor in &monitors {
        dtos.push(monitor_dto(&state, monitor).await?);
    }
    Ok(Json(dtos))
}

/// `POST /api/v1/monitors`.
///
/// # Errores
/// 400 si la configuración es inválida; 402 si se agotó la cuota; 404 si el
/// proyecto no existe o es de otra cuenta.
pub async fn create_monitor(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(request): Json<CreateMonitorRequest>,
) -> JsonResult<MonitorDto> {
    let project = owned_project(&state, &ctx.account, request.project_id).await?;
    let plan = state.store.plan(&ctx.account.plan_code).await?;
    let current = state.store.count_monitors(ctx.account.id).await?;
    ensure_quota("monitors", plan.max_monitors, current)?;

    let kind = MonitorKind::from_str_lossy(&request.kind)
        .ok_or_else(|| ApiError::validation(format!("tipo inválido: {}", request.kind)))?;
    let method = match request.method.as_deref() {
        Some(method) => HttpMethod::from_str_lossy(method)
            .ok_or_else(|| ApiError::validation(format!("método HTTP inválido: {method}")))?,
        None => HttpMethod::Get,
    };
    let new_monitor = NewMonitor {
        account_id: ctx.account.id,
        project_id: project.id,
        name: request.name,
        kind,
        target: request.target,
        method,
        headers: request.headers.unwrap_or_default(),
        expected_status: request.expected_status,
        keyword: request.keyword,
        interval_s: request.interval_s.unwrap_or(60),
        timeout_ms: request.timeout_ms.unwrap_or(10_000),
        retries_down: request.retries_down.unwrap_or(3),
        retries_up: request.retries_up.unwrap_or(2),
        enabled: request.enabled.unwrap_or(true),
    };
    new_monitor
        .validate(&plan)
        .map_err(|error| ApiError::validation(error.to_string()))?;
    let monitor = state.store.create_monitor(&new_monitor).await?;
    for channel_id in request.channel_ids.unwrap_or_default() {
        let channel = owned_channel(&state, &ctx.account, channel_id).await?;
        state.store.link_channel(monitor.id, channel.id).await?;
    }
    Ok(Json(monitor_dto(&state, &monitor).await?))
}

/// `POST /api/v1/monitors/{id}/duplicate`.
///
/// Copia la configuración del monitor (incluidos headers y canales asociados)
/// con el sufijo ` (copia)` en el nombre.
///
/// # Errores
/// 402 si no cabe en el plan; 404 si no existe o es de otra cuenta.
pub async fn duplicate_monitor(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> JsonResult<MonitorDto> {
    let monitor = owned_monitor(&state, &ctx.account, id).await?;
    let plan = state.store.plan(&ctx.account.plan_code).await?;
    let current = state.store.count_monitors(ctx.account.id).await?;
    ensure_quota("monitors", plan.max_monitors, current)?;

    let mut copy = new_monitor_from(&monitor);
    copy.name = format!("{} (copia)", monitor.name);
    copy.validate(&plan)
        .map_err(|error| ApiError::validation(error.to_string()))?;
    let created = state.store.create_monitor(&copy).await?;
    for channel_id in state.store.channels_for_monitor(monitor.id).await? {
        state.store.link_channel(created.id, channel_id).await?;
    }
    Ok(Json(monitor_dto(&state, &created).await?))
}

/// `PATCH /api/v1/monitors/{id}`.
///
/// # Errores
/// 400 si los cambios violan los límites; 404 si no existe o es de otra cuenta.
pub async fn update_monitor(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(request): Json<UpdateMonitorRequest>,
) -> JsonResult<MonitorDto> {
    let mut monitor = owned_monitor(&state, &ctx.account, id).await?;
    if let Some(project_id) = request.project_id {
        let project = owned_project(&state, &ctx.account, project_id).await?;
        monitor.project_id = project.id;
    }
    if let Some(name) = request.name {
        monitor.name = name;
    }
    if let Some(enabled) = request.enabled {
        monitor.enabled = enabled;
    }
    if let Some(interval_s) = request.interval_s {
        monitor.interval_s = interval_s;
    }
    if let Some(timeout_ms) = request.timeout_ms {
        monitor.timeout_ms = timeout_ms;
    }
    if let Some(retries_down) = request.retries_down {
        monitor.retries_down = retries_down;
    }
    if let Some(retries_up) = request.retries_up {
        monitor.retries_up = retries_up;
    }
    let plan = state.store.plan(&ctx.account.plan_code).await?;
    new_monitor_from(&monitor)
        .validate(&plan)
        .map_err(|error| ApiError::validation(error.to_string()))?;
    monitor.updated_at = unix_ms();
    state.store.update_monitor(&monitor).await?;
    Ok(Json(monitor_dto(&state, &monitor).await?))
}

/// `DELETE /api/v1/monitors/{id}`.
///
/// # Errores
/// 404 si no existe o es de otra cuenta.
pub async fn delete_monitor(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let monitor = owned_monitor(&state, &ctx.account, id).await?;
    state.store.delete_monitor(monitor.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/monitors/{id}/checks`.
///
/// # Errores
/// 404 si el monitor no es de la cuenta.
pub async fn monitor_checks(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Query(query): Query<LimitQuery>,
) -> JsonResult<Vec<HeartbeatDto>> {
    let monitor = owned_monitor(&state, &ctx.account, id).await?;
    let checks = state
        .store
        .heartbeats(monitor.id, clamp_limit(query.limit, 100))
        .await?;
    Ok(Json(checks.iter().map(HeartbeatDto::from).collect()))
}

/// `GET /api/v1/monitors/{id}/stats`.
///
/// Uptime 24 h/7 d/30 d, latencias y incidentes agregados.
///
/// # Errores
/// 404 si el monitor no es de la cuenta.
pub async fn monitor_stats(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> JsonResult<MonitorStatsDto> {
    let monitor = owned_monitor(&state, &ctx.account, id).await?;
    let stats = state.store.monitor_stats(monitor.id, unix_ms()).await?;
    Ok(Json(MonitorStatsDto {
        uptime_24h: stats.uptime_24h,
        uptime_7d: stats.uptime_7d,
        uptime_30d: stats.uptime_30d,
        checks_24h: stats.checks_24h,
        avg_latency_ms: stats.avg_latency_ms,
        p95_latency_ms: stats.p95_latency_ms,
        min_latency_ms: stats.min_latency_ms,
        max_latency_ms: stats.max_latency_ms,
        incidents_30d: stats.incidents_30d,
    }))
}

/// `GET /api/v1/reports/daily?days=30`.
///
/// Reporte diario de los monitores de la cuenta. Los días anteriores a hoy
/// salen de los rollups diarios y el día en curso de los chequeos crudos. El
/// uptime se calcula aquí a partir de los conteos.
///
/// # Errores
/// 500 si falla la BD.
pub async fn daily_report(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Query(query): Query<DailyReportQuery>,
) -> JsonResult<DailyReportResponse> {
    let days = query
        .days
        .unwrap_or(DEFAULT_REPORT_DAYS)
        .clamp(1, MAX_REPORT_DAYS);
    let rows = state
        .store
        .daily_report(ctx.account.id, days, unix_ms())
        .await?;
    Ok(Json(DailyReportResponse {
        days,
        rows: rows.iter().map(daily_report_row_dto).collect(),
    }))
}

fn daily_report_row_dto(row: &DailyReportRow) -> DailyReportRowDto {
    let total = row.checks_up + row.checks_down;
    DailyReportRowDto {
        monitor_id: row.monitor_id,
        monitor_name: row.monitor_name.clone(),
        project_name: row.project_name.clone(),
        day_start: row.day_start,
        checks_up: row.checks_up,
        checks_down: row.checks_down,
        uptime_percent: (total > 0).then(|| (row.checks_up as f64 / total as f64) * 100.0),
        latency_p50_ms: row.latency_p50_ms,
        latency_p95_ms: row.latency_p95_ms,
    }
}

/// `GET /api/v1/monitors/{id}/incidents`.
///
/// # Errores
/// 404 si el monitor no es de la cuenta.
pub async fn monitor_incidents(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Query(query): Query<LimitQuery>,
) -> JsonResult<Vec<IncidentDto>> {
    let monitor = owned_monitor(&state, &ctx.account, id).await?;
    let incidents = state
        .store
        .incidents_for_monitor(monitor.id, clamp_limit(query.limit, 20))
        .await?;
    Ok(Json(incidents_to_dto(&incidents)))
}

/// `POST /api/v1/monitors/{id}/channels`.
///
/// # Errores
/// 404 si el monitor o el canal no existen en la cuenta.
pub async fn link_channel(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(request): Json<LinkChannelRequest>,
) -> JsonResult<OkResponse> {
    let monitor = owned_monitor(&state, &ctx.account, id).await?;
    let channel = owned_channel(&state, &ctx.account, request.channel_id).await?;
    state.store.link_channel(monitor.id, channel.id).await?;
    Ok(Json(OkResponse {
        message: format!(
            "canal «{}» asociado al monitor «{}»",
            channel.name, monitor.name
        ),
    }))
}

/// `GET /api/v1/incidents`.
///
/// # Errores
/// 500 si falla la BD.
pub async fn list_incidents(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Query(query): Query<LimitQuery>,
) -> JsonResult<Vec<IncidentDto>> {
    let incidents = state
        .store
        .list_incidents(ctx.account.id, clamp_limit(query.limit, 20))
        .await?;
    Ok(Json(incidents_to_dto(&incidents)))
}

/// `GET /api/v1/channels`.
///
/// # Errores
/// 500 si falla la BD.
pub async fn list_channels(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> JsonResult<Vec<ChannelDto>> {
    let channels = state.store.list_channels(ctx.account.id).await?;
    Ok(Json(channels.iter().map(ChannelDto::from).collect()))
}

/// `POST /api/v1/channels`.
///
/// El secreto se cifra antes de guardarse y nunca se devuelve.
///
/// # Errores
/// 400 si la configuración o el secreto son inválidos; 402 si se agotó la cuota.
pub async fn create_channel(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(request): Json<CreateChannelRequest>,
) -> JsonResult<ChannelDto> {
    let plan = state.store.plan(&ctx.account.plan_code).await?;
    let current = state.store.count_channels(ctx.account.id).await?;
    ensure_quota("channels", plan.max_channels, current)?;
    let new_channel = NewChannel {
        account_id: ctx.account.id,
        name: request.name,
        config: request.config,
    };
    new_channel
        .validate()
        .map_err(|error| ApiError::validation(error.to_string()))?;
    request
        .secret
        .validate()
        .map_err(|error| ApiError::validation(error.to_string()))?;
    let secret_json = serde_json::to_vec(&request.secret)
        .map_err(|error| ApiError::internal(format!("secreto: {error}")))?;
    let secret_enc = state.cipher.encrypt(&secret_json)?;
    let channel = state
        .store
        .create_channel(&new_channel, Some(&secret_enc))
        .await?;
    Ok(Json(ChannelDto::from(&channel)))
}

/// `PATCH /api/v1/channels/{id}`.
///
/// # Errores
/// 404 si el canal no es de la cuenta.
pub async fn update_channel(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(request): Json<UpdateChannelRequest>,
) -> JsonResult<ChannelDto> {
    let channel = owned_channel(&state, &ctx.account, id).await?;
    if let Some(enabled) = request.enabled {
        state.store.set_channel_enabled(channel.id, enabled).await?;
    }
    let updated = state.store.channel(channel.id).await?;
    Ok(Json(ChannelDto::from(&updated)))
}

/// `DELETE /api/v1/channels/{id}`.
///
/// # Errores
/// 404 si el canal no es de la cuenta.
pub async fn delete_channel(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let channel = owned_channel(&state, &ctx.account, id).await?;
    state.store.delete_channel(channel.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/channels/{id}/test`.
///
/// # Errores
/// 404 si el canal no es de la cuenta; 502 si el canal externo falla.
pub async fn test_channel(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> JsonResult<OkResponse> {
    let channel = owned_channel(&state, &ctx.account, id).await?;
    let secret_enc = state
        .store
        .channel_secret(channel.id)
        .await?
        .ok_or_else(|| ApiError::validation("el canal no tiene secreto"))?;
    let plaintext = state.cipher.decrypt(&secret_enc)?;
    let secret: ChannelSecret = serde_json::from_slice(&plaintext)
        .map_err(|error| ApiError::internal(format!("secreto corrupto: {error}")))?;
    let notifier = monitex_notify::notifier_for(&channel, &secret)?;
    notifier.send(&render_test()).await?;
    Ok(Json(OkResponse {
        message: format!("prueba enviada por «{}»", channel.name),
    }))
}

// --------------------------------------------------------------------------
// Helpers
// --------------------------------------------------------------------------

fn incidents_to_dto(incidents: &[IncidentSummary]) -> Vec<IncidentDto> {
    let now = unix_ms();
    incidents
        .iter()
        .map(|summary| incident_dto(&summary.incident, &summary.monitor_name, now))
        .collect()
}

async fn plan_info(state: &AppState, account: &Account) -> Result<PlanInfoDto, ApiError> {
    let plan = state.store.plan(&account.plan_code).await?;
    let usage = UsageDto {
        projects: state.store.count_projects(account.id).await?,
        monitors: state.store.count_monitors(account.id).await?,
        channels: state.store.count_channels(account.id).await?,
    };
    Ok(PlanInfoDto {
        plan: PlanDto::from(&plan),
        usage,
    })
}

fn ensure_quota(limit: &str, allowed: i64, current: i64) -> Result<(), ApiError> {
    if allowed >= 0 && current >= allowed {
        return Err(ApiError::plan_limit(limit, allowed, current));
    }
    Ok(())
}

async fn owned_project(
    state: &AppState,
    account: &Account,
    id: i64,
) -> Result<monitex_core::Project, ApiError> {
    let project = state.store.project(ProjectId::new(id)).await?;
    if project.account_id != account.id {
        return Err(ApiError::not_found("proyecto"));
    }
    Ok(project)
}

async fn owned_monitor(state: &AppState, account: &Account, id: i64) -> Result<Monitor, ApiError> {
    let monitor = state.store.monitor(MonitorId::new(id)).await?;
    if monitor.account_id != account.id {
        return Err(ApiError::not_found("monitor"));
    }
    Ok(monitor)
}

async fn owned_channel(state: &AppState, account: &Account, id: i64) -> Result<Channel, ApiError> {
    let channel = state.store.channel(ChannelId::new(id)).await?;
    if channel.account_id != account.id {
        return Err(ApiError::not_found("canal"));
    }
    Ok(channel)
}

async fn monitor_dto(state: &AppState, monitor: &Monitor) -> Result<MonitorDto, ApiError> {
    let last = state.store.latest_check(monitor.id).await?;
    Ok(MonitorDto::new(monitor, last.as_ref()))
}

fn new_monitor_from(monitor: &Monitor) -> NewMonitor {
    NewMonitor {
        account_id: monitor.account_id,
        project_id: monitor.project_id,
        name: monitor.name.clone(),
        kind: monitor.kind,
        target: monitor.target.clone(),
        method: monitor.method,
        headers: monitor.headers.clone(),
        expected_status: monitor.expected_status,
        keyword: monitor.keyword.clone(),
        interval_s: monitor.interval_s,
        timeout_ms: monitor.timeout_ms,
        retries_down: monitor.retries_down,
        retries_up: monitor.retries_up,
        enabled: monitor.enabled,
    }
}

// --- Seguridad de la cuenta -------------------------------------------------

/// Envía un código de seguridad al email del propio usuario usando el primer
/// canal de email activo de la cuenta como servidor SMTP.
async fn send_auth_email(
    state: &AppState,
    account: AccountId,
    user_email: &str,
    subject: &str,
    code: &str,
) -> Result<(), ApiError> {
    let channels = state.store.list_channels(account).await?;
    let channel = channels
        .into_iter()
        .find(|channel| channel.enabled && channel.kind() == ChannelKind::Email)
        .ok_or_else(|| {
            ApiError::Validation(
                "no hay un canal de email activo; créalo en Canales para recibir códigos"
                    .to_owned(),
            )
        })?;
    let ChannelConfig::Email {
        host,
        port,
        tls,
        from,
        username,
        ..
    } = channel.config.clone()
    else {
        return Err(ApiError::Validation("canal de email inválido".to_owned()));
    };
    let secret_enc = state
        .store
        .channel_secret(channel.id)
        .await?
        .ok_or_else(|| ApiError::Validation("el canal de email no tiene contraseña".to_owned()))?;
    let plaintext = state.cipher.decrypt(&secret_enc)?;
    let secret: ChannelSecret = serde_json::from_slice(&plaintext)
        .map_err(|error| ApiError::internal(format!("secreto de canal corrupto: {error}")))?;
    let ChannelSecret::Email { password } = secret else {
        return Err(ApiError::Validation("secreto de canal inválido".to_owned()));
    };
    // El código va SIEMPRE al email del usuario, no a los destinatarios de alertas.
    let notifier = EmailNotifier::new(
        host,
        port,
        tls,
        from,
        vec![user_email.to_owned()],
        username,
        password,
    );
    let body = format!(
        "Tu código de seguridad de Monitex es: {code}\n\nCaduca en 15 minutos. Si no lo pediste, ignora este correo."
    );
    notifier
        .send_text(subject, &body)
        .await
        .map_err(|error| ApiError::BadGateway(format!("no se pudo enviar el correo: {error}")))
}

/// Secreto TOTP descifrado si el 2FA está activo.
async fn enabled_totp_secret(state: &AppState, user_id: i64) -> Result<Option<String>, ApiError> {
    let Some((secret_enc, enabled)) = state.store.user_totp(user_id).await? else {
        return Ok(None);
    };
    if !enabled {
        return Ok(None);
    }
    let plaintext = state.cipher.decrypt(&secret_enc)?;
    let secret = String::from_utf8(plaintext)
        .map_err(|error| ApiError::internal(format!("secreto 2FA corrupto: {error}")))?;
    Ok(Some(secret))
}

fn bad_code() -> ApiError {
    ApiError::Validation("código inválido o vencido".to_owned())
}

/// Comprueba el código de email pendiente (hash, expiración e intentos).
async fn check_email_code(
    state: &AppState,
    user_id: i64,
    purpose: &str,
    code: &str,
) -> Result<(), ApiError> {
    let Some(stored) = state.store.auth_code(user_id, purpose).await? else {
        return Err(bad_code());
    };
    if stored.expires_at < unix_ms() || stored.attempts >= 5 {
        state.store.delete_auth_codes(user_id).await?;
        return Err(bad_code());
    }
    if hash_token(code.trim()) != stored.code_hash {
        state.store.bump_auth_code_attempts(stored.id).await?;
        return Err(bad_code());
    }
    Ok(())
}

/// `POST /api/v1/auth/forgot-password`.
///
/// Si el usuario tiene 2FA activo responde `totp` (no envía correo); si no,
/// genera un código de 6 dígitos y lo envía al email del usuario.
///
/// # Errores
/// 429 si se piden demasiados códigos; no revela si el correo existe.
pub async fn forgot_password(
    State(state): State<AppState>,
    Json(request): Json<ForgotPasswordRequest>,
) -> JsonResult<ForgotPasswordResponse> {
    let email = request.email.trim().to_ascii_lowercase();
    if email.is_empty() {
        return Err(ApiError::Validation("indica tu email".to_owned()));
    }
    if let Err(retry_after_s) = state.code_limiter.allow(&format!("forgot:{email}")) {
        return Err(ApiError::TooManyRequests { retry_after_s });
    }
    let Some(user) = state.store.user_by_email(&email).await? else {
        // Respuesta genérica para no filtrar qué correos existen.
        return Ok(Json(ForgotPasswordResponse {
            method: "email".to_owned(),
            message: "Si el correo existe, te enviamos un código.".to_owned(),
        }));
    };
    if enabled_totp_secret(&state, user.id).await?.is_some() {
        return Ok(Json(ForgotPasswordResponse {
            method: "totp".to_owned(),
            message: "Introduce el código de tu app de autenticación.".to_owned(),
        }));
    }
    let code = random_code();
    let now = unix_ms();
    state
        .store
        .replace_auth_code(user.id, "reset", &hash_token(&code), now + 15 * 60_000, now)
        .await?;
    send_auth_email(
        &state,
        user.account_id,
        &user.email,
        "Código para recuperar tu contraseña de Monitex",
        &code,
    )
    .await?;
    Ok(Json(ForgotPasswordResponse {
        method: "email".to_owned(),
        message: "Te enviamos un código al correo. Caduca en 15 minutos.".to_owned(),
    }))
}

/// `POST /api/v1/auth/reset-password`.
///
/// # Errores
/// 400 si el código/2FA no vale o la contraseña es corta.
pub async fn reset_password(
    State(state): State<AppState>,
    Json(request): Json<ResetPasswordRequest>,
) -> JsonResult<OkResponse> {
    validate_password(&request.new_password)?;
    let email = request.email.trim().to_ascii_lowercase();
    let Some(user) = state.store.user_by_email(&email).await? else {
        return Err(bad_code());
    };
    if let Some(secret) = enabled_totp_secret(&state, user.id).await? {
        if !verify_totp(&secret, &request.code) {
            return Err(bad_code());
        }
    } else {
        check_email_code(&state, user.id, "reset", &request.code).await?;
    }
    let hash = hash_password(&request.new_password)?;
    state.store.set_user_password(&user.email, &hash).await?;
    state.store.delete_auth_codes(user.id).await?;
    state.store.delete_user_sessions(user.id).await?;
    Ok(Json(OkResponse {
        message: "contraseña actualizada; vuelve a entrar".to_owned(),
    }))
}

/// `GET /api/v1/auth/security` (usuario autenticado).
pub async fn security_info(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> JsonResult<SecurityInfoResponse> {
    let enabled = enabled_totp_secret(&state, ctx.user.id).await?.is_some();
    Ok(Json(SecurityInfoResponse {
        email: ctx.user.email,
        two_factor_enabled: enabled,
    }))
}

/// `POST /api/v1/auth/change-password/code` (usuario autenticado).
pub async fn change_password_code(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(request): Json<ChangePasswordCodeRequest>,
) -> JsonResult<OkResponse> {
    match request.method.as_str() {
        "totp" => {
            if enabled_totp_secret(&state, ctx.user.id).await?.is_none() {
                return Err(ApiError::Validation(
                    "2FA no está activo; elige el código por email".to_owned(),
                ));
            }
            Ok(Json(OkResponse {
                message: "introduce el código de tu app de autenticación".to_owned(),
            }))
        }
        "email" => {
            if let Err(retry_after_s) = state.code_limiter.allow(&format!("change:{}", ctx.user.id))
            {
                return Err(ApiError::TooManyRequests { retry_after_s });
            }
            let code = random_code();
            let now = unix_ms();
            state
                .store
                .replace_auth_code(
                    ctx.user.id,
                    "change",
                    &hash_token(&code),
                    now + 15 * 60_000,
                    now,
                )
                .await?;
            send_auth_email(
                &state,
                ctx.account.id,
                &ctx.user.email,
                "Código para cambiar tu contraseña de Monitex",
                &code,
            )
            .await?;
            Ok(Json(OkResponse {
                message: "te enviamos un código al correo".to_owned(),
            }))
        }
        _ => Err(ApiError::Validation("método inválido".to_owned())),
    }
}

/// `POST /api/v1/auth/change-password` (usuario autenticado).
///
/// Invalida todas las sesiones: hay que volver a entrar.
pub async fn change_password(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(request): Json<ChangePasswordRequest>,
) -> JsonResult<OkResponse> {
    validate_password(&request.new_password)?;
    let Some((_user, password_hash)) = state.store.user_credentials(&ctx.user.email).await? else {
        return Err(ApiError::unauthorized());
    };
    if !verify_password(&request.current_password, &password_hash) {
        return Err(ApiError::Validation(
            "la contraseña actual no es correcta".to_owned(),
        ));
    }
    match request.method.as_str() {
        "totp" => {
            let Some(secret) = enabled_totp_secret(&state, ctx.user.id).await? else {
                return Err(ApiError::Validation(
                    "2FA no está activo; elige el código por email".to_owned(),
                ));
            };
            if !verify_totp(&secret, &request.code) {
                return Err(bad_code());
            }
        }
        "email" => {
            check_email_code(&state, ctx.user.id, "change", &request.code).await?;
        }
        _ => return Err(ApiError::Validation("método inválido".to_owned())),
    }
    let hash = hash_password(&request.new_password)?;
    state
        .store
        .set_user_password(&ctx.user.email, &hash)
        .await?;
    state.store.delete_auth_codes(ctx.user.id).await?;
    state.store.delete_user_sessions(ctx.user.id).await?;
    Ok(Json(OkResponse {
        message: "contraseña cambiada; vuelve a entrar".to_owned(),
    }))
}

/// `POST /api/v1/auth/2fa/setup` (usuario autenticado).
///
/// Genera el secreto y lo guarda desactivado hasta confirmar un código.
pub async fn two_factor_setup(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> JsonResult<TwoFactorSetupResponse> {
    if enabled_totp_secret(&state, ctx.user.id).await?.is_some() {
        return Err(ApiError::Validation(
            "2FA ya está activo; desactívalo antes de configurarlo de nuevo".to_owned(),
        ));
    }
    let secret = new_totp_secret();
    let encrypted = state.cipher.encrypt(secret.as_bytes())?;
    state
        .store
        .set_user_totp(ctx.user.id, Some(&encrypted), false)
        .await?;
    Ok(Json(TwoFactorSetupResponse {
        otpauth_uri: totp_uri(&ctx.user.email, &secret),
        secret,
    }))
}

/// `POST /api/v1/auth/2fa/enable` (usuario autenticado).
pub async fn two_factor_enable(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(request): Json<TwoFactorCodeRequest>,
) -> JsonResult<OkResponse> {
    let Some((secret_enc, enabled)) = state.store.user_totp(ctx.user.id).await? else {
        return Err(ApiError::Validation("primero configura el 2FA".to_owned()));
    };
    if enabled {
        return Err(ApiError::Validation("2FA ya está activo".to_owned()));
    }
    let plaintext = state.cipher.decrypt(&secret_enc)?;
    let secret = String::from_utf8(plaintext)
        .map_err(|error| ApiError::internal(format!("secreto 2FA corrupto: {error}")))?;
    if !verify_totp(&secret, &request.code) {
        return Err(bad_code());
    }
    state
        .store
        .set_user_totp(ctx.user.id, Some(&secret_enc), true)
        .await?;
    Ok(Json(OkResponse {
        message: "2FA activado".to_owned(),
    }))
}

/// `POST /api/v1/auth/2fa/disable` (usuario autenticado).
pub async fn two_factor_disable(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(request): Json<TwoFactorDisableRequest>,
) -> JsonResult<OkResponse> {
    let Some((_user, password_hash)) = state.store.user_credentials(&ctx.user.email).await? else {
        return Err(ApiError::unauthorized());
    };
    if !verify_password(&request.password, &password_hash) {
        return Err(ApiError::Validation(
            "la contraseña no es correcta".to_owned(),
        ));
    }
    let Some(secret) = enabled_totp_secret(&state, ctx.user.id).await? else {
        return Err(ApiError::Validation("2FA no está activo".to_owned()));
    };
    if !verify_totp(&secret, &request.code) {
        return Err(bad_code());
    }
    state.store.set_user_totp(ctx.user.id, None, false).await?;
    Ok(Json(OkResponse {
        message: "2FA desactivado".to_owned(),
    }))
}
