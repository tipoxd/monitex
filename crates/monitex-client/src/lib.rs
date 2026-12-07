//! # monitex-client
//!
//! Cliente HTTP tipado de la API `/api/v1`. Usa los DTOs compartidos de
//! `monitex-core::api_types`, así que la UI no duplica el contrato.
//!
//! El cliente no guarda sesiones: quien lo usa crea uno por petición con
//! [`Client::with_token`] o usa el login para obtener el token.

use std::time::Duration;

use monitex_core::api_types::{
    ChangePasswordRequest, ChannelDto, CreateChannelRequest, CreateMonitorRequest,
    CreateProjectRequest, DailyReportResponse, ForgotPasswordResponse, HealthResponse,
    HeartbeatDto, IncidentDto, LoginResponse, MeResponse, MonitorDto, MonitorStatsDto, OkResponse,
    PlanInfoDto, ProjectDto, SecurityInfoResponse, SummaryDto, TwoFactorSetupResponse,
    UpdateMonitorRequest,
};
use monitex_core::transfer::{ImportReport, ProjectsExport};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;

/// Error del cliente.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ClientError {
    /// El token no vale (vencido o revocado): hay que volver a entrar.
    #[error("sesión no válida: vuelve a entrar")]
    Unauthorized,
    /// Error devuelto por la API.
    #[error("API {status}: {message}")]
    Api {
        /// Código HTTP.
        status: u16,
        /// Mensaje de la API.
        message: String,
    },
    /// No se pudo conectar.
    #[error("sin conexión: {0}")]
    Network(String),
    /// Respuesta que no se pudo interpretar.
    #[error("respuesta inválida: {0}")]
    Decode(String),
}

/// Cliente de la API de Monitex.
#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl Client {
    /// Cliente para el servidor indicado (p. ej. `http://127.0.0.1:8787`).
    pub fn new(base: impl Into<String>) -> Self {
        let base = base.into().trim_end_matches('/').to_owned();
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_default();
        Self {
            http,
            base,
            token: None,
        }
    }

    /// Añade el token de sesión.
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// URL base configurada.
    pub fn base(&self) -> &str {
        &self.base
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{path}", self.base)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<T, ClientError> {
        let mut request = self.http.request(method, self.url(path));
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| ClientError::Network(error.to_string()))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(ClientError::Unauthorized);
        }
        if !status.is_success() {
            return Err(api_error(response).await);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| ClientError::Network(error.to_string()))?;
        serde_json::from_slice(&bytes).map_err(|error| ClientError::Decode(error.to_string()))
    }

    async fn call_empty(&self, method: Method, path: &str) -> Result<(), ClientError> {
        let mut request = self.http.request(method, self.url(path));
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request
            .send()
            .await
            .map_err(|error| ClientError::Network(error.to_string()))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(ClientError::Unauthorized);
        }
        if status.is_success() {
            Ok(())
        } else {
            Err(api_error(response).await)
        }
    }

    /// `GET /monitors/{id}/icon` (PNG normalizado) o `None` si aún no hay.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión o la sesión no vale.
    pub async fn monitor_icon(&self, id: i64) -> Result<Option<Vec<u8>>, ClientError> {
        let mut request = self.http.get(self.url(&format!("/monitors/{id}/icon")));
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request
            .send()
            .await
            .map_err(|error| ClientError::Network(error.to_string()))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(ClientError::Unauthorized);
        }
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(api_error(response).await);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| ClientError::Network(error.to_string()))?;
        Ok(Some(bytes.to_vec()))
    }

    /// `POST /auth/forgot-password`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión o hay rate limit.
    pub async fn forgot_password(
        &self,
        email: &str,
    ) -> Result<ForgotPasswordResponse, ClientError> {
        self.call(
            Method::POST,
            "/auth/forgot-password",
            Some(serde_json::json!({ "email": email })),
        )
        .await
    }

    /// `POST /auth/reset-password`.
    ///
    /// # Errores
    /// Devuelve [`ClientError::Api`] si el código no vale.
    pub async fn reset_password(
        &self,
        email: &str,
        code: &str,
        new_password: &str,
    ) -> Result<OkResponse, ClientError> {
        self.call(
            Method::POST,
            "/auth/reset-password",
            Some(serde_json::json!({
                "email": email,
                "code": code,
                "new_password": new_password
            })),
        )
        .await
    }

    /// `GET /auth/security`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión o la sesión no vale.
    pub async fn security_info(&self) -> Result<SecurityInfoResponse, ClientError> {
        self.call(Method::GET, "/auth/security", None).await
    }

    /// `POST /auth/change-password/code`.
    pub async fn change_password_code(&self, method: &str) -> Result<OkResponse, ClientError> {
        self.call(
            Method::POST,
            "/auth/change-password/code",
            Some(serde_json::json!({ "method": method })),
        )
        .await
    }

    /// `POST /auth/change-password`.
    pub async fn change_password(
        &self,
        request: &ChangePasswordRequest,
    ) -> Result<OkResponse, ClientError> {
        self.call(
            Method::POST,
            "/auth/change-password",
            Some(serde_json::to_value(request).map_err(|e| ClientError::Decode(e.to_string()))?),
        )
        .await
    }

    /// `POST /auth/2fa/setup`.
    pub async fn two_factor_setup(&self) -> Result<TwoFactorSetupResponse, ClientError> {
        self.call(Method::POST, "/auth/2fa/setup", Some(serde_json::json!({})))
            .await
    }

    /// `POST /auth/2fa/enable`.
    pub async fn two_factor_enable(&self, code: &str) -> Result<OkResponse, ClientError> {
        self.call(
            Method::POST,
            "/auth/2fa/enable",
            Some(serde_json::json!({ "code": code })),
        )
        .await
    }

    /// `POST /auth/2fa/disable`.
    pub async fn two_factor_disable(
        &self,
        password: &str,
        code: &str,
    ) -> Result<OkResponse, ClientError> {
        self.call(
            Method::POST,
            "/auth/2fa/disable",
            Some(serde_json::json!({ "password": password, "code": code })),
        )
        .await
    }

    /// `GET /health`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión o la respuesta es inválida.
    pub async fn health(&self) -> Result<HealthResponse, ClientError> {
        self.call(Method::GET, "/health", None).await
    }

    /// Login; devuelve el token de sesión.
    ///
    /// # Errores
    /// Devuelve [`ClientError::Api`] con 401 si las credenciales son malas.
    pub async fn login(&self, email: &str, password: &str) -> Result<LoginResponse, ClientError> {
        self.call(
            Method::POST,
            "/auth/login",
            Some(serde_json::json!({ "email": email, "password": password })),
        )
        .await
    }

    /// `GET /auth/me`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn me(&self) -> Result<MeResponse, ClientError> {
        self.call(Method::GET, "/auth/me", None).await
    }

    /// `GET /plan`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn plan(&self) -> Result<PlanInfoDto, ClientError> {
        self.call(Method::GET, "/plan", None).await
    }

    /// `GET /summary`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn summary(&self) -> Result<SummaryDto, ClientError> {
        self.call(Method::GET, "/summary", None).await
    }

    /// `GET /projects`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn projects(&self) -> Result<Vec<ProjectDto>, ClientError> {
        self.call(Method::GET, "/projects", None).await
    }

    /// `POST /projects`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no vale o el plan no permite más.
    pub async fn create_project(
        &self,
        request: &CreateProjectRequest,
    ) -> Result<ProjectDto, ClientError> {
        self.call(
            Method::POST,
            "/projects",
            Some(
                serde_json::to_value(request)
                    .map_err(|error| ClientError::Decode(error.to_string()))?,
            ),
        )
        .await
    }

    /// `DELETE /projects/{id}` (solo si no tiene monitores).
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el proyecto tiene monitores o no existe.
    pub async fn delete_project(&self, id: i64, with_monitors: bool) -> Result<(), ClientError> {
        let path = if with_monitors {
            format!("/projects/{id}?with_monitors=true")
        } else {
            format!("/projects/{id}")
        };
        self.call_empty(Method::DELETE, &path).await
    }

    /// `GET /projects/export`.
    ///
    /// Devuelve todos los proyectos y monitores de la cuenta en el formato
    /// universal `monitex.projects` v1. **Incluye los headers de los monitores**
    /// (pueden contener tokens): trátalo como material sensible.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión o la sesión no vale.
    pub async fn export_projects(&self) -> Result<ProjectsExport, ClientError> {
        self.call(Method::GET, "/projects/export", None).await
    }

    /// `POST /projects/import`.
    ///
    /// Importa un archivo `monitex.projects` v1. La respuesta indica lo creado,
    /// lo omitido (proyectos ya existentes/duplicados y monitores inválidos) y
    /// avisos. El servidor valida formato, versión, límites y cuotas del plan
    /// antes de crear nada.
    ///
    /// # Errores
    /// Devuelve [`ClientError::Api`] con 400 si el archivo no vale o 402 si no
    /// cabe en la cuota del plan.
    pub async fn import_projects(
        &self,
        export: &ProjectsExport,
    ) -> Result<ImportReport, ClientError> {
        self.call(
            Method::POST,
            "/projects/import",
            Some(serde_json::to_value(export).map_err(|error| {
                ClientError::Decode(format!("no se pudo serializar el archivo: {error}"))
            })?),
        )
        .await
    }

    /// `GET /monitors`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn monitors(&self) -> Result<Vec<MonitorDto>, ClientError> {
        self.call(Method::GET, "/monitors", None).await
    }

    /// `POST /monitors`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la configuración es inválida o se agotó la cuota.
    pub async fn create_monitor(
        &self,
        request: &CreateMonitorRequest,
    ) -> Result<MonitorDto, ClientError> {
        self.call(
            Method::POST,
            "/monitors",
            Some(
                serde_json::to_value(request)
                    .map_err(|error| ClientError::Decode(error.to_string()))?,
            ),
        )
        .await
    }

    /// `PATCH /monitors/{id}`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el monitor no existe en la cuenta.
    pub async fn update_monitor(
        &self,
        id: i64,
        request: &UpdateMonitorRequest,
    ) -> Result<MonitorDto, ClientError> {
        self.call(
            Method::PATCH,
            &format!("/monitors/{id}"),
            Some(
                serde_json::to_value(request)
                    .map_err(|error| ClientError::Decode(error.to_string()))?,
            ),
        )
        .await
    }

    /// `DELETE /monitors/{id}`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el monitor no existe en la cuenta.
    pub async fn delete_monitor(&self, id: i64) -> Result<(), ClientError> {
        self.call_empty(Method::DELETE, &format!("/monitors/{id}"))
            .await
    }

    /// `GET /monitors/{id}/checks`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el monitor no existe en la cuenta.
    pub async fn checks(&self, id: i64, limit: u32) -> Result<Vec<HeartbeatDto>, ClientError> {
        self.call(
            Method::GET,
            &format!("/monitors/{id}/checks?limit={limit}"),
            None,
        )
        .await
    }

    /// `GET /monitors/{id}/incidents`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el monitor no existe en la cuenta.
    /// `POST /monitors/{id}/duplicate`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión, cuota o no autorizado.
    pub async fn duplicate_monitor(&self, id: i64) -> Result<MonitorDto, ClientError> {
        self.call(Method::POST, &format!("/monitors/{id}/duplicate"), None)
            .await
    }

    /// `GET /monitors/{id}/stats`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión o no autorizado.
    pub async fn monitor_stats(&self, id: i64) -> Result<MonitorStatsDto, ClientError> {
        self.call(Method::GET, &format!("/monitors/{id}/stats"), None)
            .await
    }

    pub async fn monitor_incidents(
        &self,
        id: i64,
        limit: u32,
    ) -> Result<Vec<IncidentDto>, ClientError> {
        self.call(
            Method::GET,
            &format!("/monitors/{id}/incidents?limit={limit}"),
            None,
        )
        .await
    }

    /// `GET /reports/daily?days=N`.
    ///
    /// Reporte diario de la cuenta autenticada. `days` se recorta en el
    /// servidor a `1..=365` (por defecto 30).
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn daily_report(&self, days: u32) -> Result<DailyReportResponse, ClientError> {
        self.call(Method::GET, &format!("/reports/daily?days={days}"), None)
            .await
    }

    /// `GET /incidents`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn incidents(&self, limit: u32) -> Result<Vec<IncidentDto>, ClientError> {
        self.call(Method::GET, &format!("/incidents?limit={limit}"), None)
            .await
    }

    /// `GET /channels`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la sesión no es válida.
    pub async fn channels(&self) -> Result<Vec<ChannelDto>, ClientError> {
        self.call(Method::GET, "/channels", None).await
    }

    /// `POST /channels`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si la configuración es inválida o se agotó la cuota.
    pub async fn create_channel(
        &self,
        request: &CreateChannelRequest,
    ) -> Result<ChannelDto, ClientError> {
        self.call(
            Method::POST,
            "/channels",
            Some(
                serde_json::to_value(request)
                    .map_err(|error| ClientError::Decode(error.to_string()))?,
            ),
        )
        .await
    }

    /// `PATCH /channels/{id}` (activar/pausar).
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el canal no existe en la cuenta.
    pub async fn set_channel_enabled(
        &self,
        id: i64,
        enabled: bool,
    ) -> Result<ChannelDto, ClientError> {
        self.call(
            Method::PATCH,
            &format!("/channels/{id}"),
            Some(serde_json::json!({ "enabled": enabled })),
        )
        .await
    }

    /// `DELETE /channels/{id}`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el canal no existe en la cuenta.
    pub async fn delete_channel(&self, id: i64) -> Result<(), ClientError> {
        self.call_empty(Method::DELETE, &format!("/channels/{id}"))
            .await
    }

    /// `POST /channels/{id}/test`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el canal falla (502) o no existe.
    pub async fn test_channel(&self, id: i64) -> Result<OkResponse, ClientError> {
        self.call(Method::POST, &format!("/channels/{id}/test"), None)
            .await
    }

    /// `POST /monitors/{id}/channels`.
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si el monitor o canal no existen en la cuenta.
    pub async fn link_channel(
        &self,
        monitor_id: i64,
        channel_id: i64,
    ) -> Result<OkResponse, ClientError> {
        self.call(
            Method::POST,
            &format!("/monitors/{monitor_id}/channels"),
            Some(serde_json::json!({ "channel_id": channel_id })),
        )
        .await
    }

    /// `POST /auth/logout` (revoca el token).
    ///
    /// # Errores
    /// Devuelve [`ClientError`] si no hay conexión.
    pub async fn logout(&self) -> Result<(), ClientError> {
        self.call_empty(Method::POST, "/auth/logout").await
    }
}

async fn api_error(response: reqwest::Response) -> ClientError {
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    let message = serde_json::from_str::<monitex_core::api_types::ApiErrorBody>(&text)
        .map(|body| body.message)
        .unwrap_or_else(|_| {
            if text.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                text
            }
        });
    ClientError::Api { status, message }
}
