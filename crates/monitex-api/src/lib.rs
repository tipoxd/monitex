//! # monitex-api
//!
//! API HTTP JSON de Monitex (`/api/v1`) construida con axum.
//!
//! - Autenticación con token opaco (`Authorization: Bearer ...`), sesiones
//!   hasheadas en BD y contraseñas con argon2id.
//! - CRUD de proyectos, monitores y canales; consultas de la UI (summary,
//!   heartbeats, incidentes).
//! - Cuotas por plan validadas en servidor (`402 plan_limit`).
//!
//! El servidor la monta con [`router`]; los tests usan `tower::ServiceExt`.

pub mod auth;
pub mod error;
pub mod metrics;
pub mod rate_limit;
pub mod routes;
pub mod transfer;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, patch, post};
use monitex_notify::Cipher;
use monitex_store::SqliteStore;
use rate_limit::{CodeLimiter, LoginLimiter};

/// Estado compartido de la API.
#[derive(Debug, Clone)]
pub struct AppState {
    /// Almacenamiento.
    pub store: SqliteStore,
    /// Cifrador de secretos de canales.
    pub cipher: Arc<Cipher>,
    /// Limitador de intentos de login.
    pub login_limiter: Arc<LoginLimiter>,
    /// Limitador de envío de códigos por email.
    pub code_limiter: Arc<CodeLimiter>,
}

impl AppState {
    /// Construye el estado.
    pub fn new(store: SqliteStore, cipher: Cipher) -> Self {
        Self {
            store,
            cipher: Arc::new(cipher),
            login_limiter: Arc::new(LoginLimiter::new()),
            code_limiter: Arc::new(CodeLimiter::new()),
        }
    }
}

/// Construye el router completo de la API.
pub fn router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/api/v1/auth/me", get(routes::me))
        .route("/api/v1/auth/security", get(routes::security_info))
        .route(
            "/api/v1/auth/change-password/code",
            post(routes::change_password_code),
        )
        .route(
            "/api/v1/auth/change-password",
            post(routes::change_password),
        )
        .route("/api/v1/auth/2fa/setup", post(routes::two_factor_setup))
        .route("/api/v1/auth/2fa/enable", post(routes::two_factor_enable))
        .route("/api/v1/auth/2fa/disable", post(routes::two_factor_disable))
        .route("/api/v1/auth/logout", post(routes::logout))
        .route("/api/v1/plan", get(routes::plan))
        .route("/api/v1/summary", get(routes::summary))
        .route(
            "/api/v1/projects",
            get(routes::list_projects).post(routes::create_project),
        )
        .route(
            "/api/v1/projects/export",
            get(transfer::export_projects_handler),
        )
        .route(
            "/api/v1/projects/import",
            post(transfer::import_projects_handler)
                .layer(DefaultBodyLimit::max(transfer::MAX_IMPORT_BODY_BYTES)),
        )
        .route("/api/v1/projects/{id}", delete(routes::delete_project))
        .route(
            "/api/v1/monitors",
            get(routes::list_monitors).post(routes::create_monitor),
        )
        .route(
            "/api/v1/monitors/{id}",
            patch(routes::update_monitor).delete(routes::delete_monitor),
        )
        .route("/api/v1/monitors/{id}/icon", get(routes::monitor_icon))
        .route(
            "/api/v1/monitors/{id}/duplicate",
            post(routes::duplicate_monitor),
        )
        .route("/api/v1/monitors/{id}/checks", get(routes::monitor_checks))
        .route("/api/v1/monitors/{id}/stats", get(routes::monitor_stats))
        .route(
            "/api/v1/monitors/{id}/incidents",
            get(routes::monitor_incidents),
        )
        .route("/api/v1/monitors/{id}/channels", post(routes::link_channel))
        .route("/api/v1/incidents", get(routes::list_incidents))
        .route("/api/v1/reports/daily", get(routes::daily_report))
        .route(
            "/api/v1/channels",
            get(routes::list_channels).post(routes::create_channel),
        )
        .route(
            "/api/v1/channels/{id}",
            patch(routes::update_channel).delete(routes::delete_channel),
        )
        .route("/api/v1/channels/{id}/test", post(routes::test_channel))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::require,
        ));

    Router::new()
        .route("/api/v1/health", get(routes::health))
        .route("/api/v1/auth/login", post(routes::login))
        .route(
            "/api/v1/auth/forgot-password",
            post(routes::forgot_password),
        )
        .route("/api/v1/auth/reset-password", post(routes::reset_password))
        .merge(protected)
        .with_state(state)
}
