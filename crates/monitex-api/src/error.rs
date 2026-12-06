//! Errores de la API y su traducción a respuestas HTTP.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use monitex_core::StorageError;
use monitex_core::api_types::ApiErrorBody;
use monitex_notify::NotifyError;

/// Error de la API.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ApiError {
    /// Token ausente, inválido o vencido.
    #[error("no autorizado")]
    Unauthorized,
    /// Recurso inexistente (o de otra cuenta: no se filtra su existencia).
    #[error("no encontrado: {0}")]
    NotFound(String),
    /// Datos inválidos.
    #[error("{0}")]
    Validation(String),
    /// Cuota del plan agotada.
    #[error("{message}")]
    PlanLimit {
        /// Recurso limitado (`projects`, `monitors`, `channels`).
        limit: String,
        /// Máximo permitido.
        allowed: i64,
        /// Valor actual.
        current: i64,
        /// Mensaje humano.
        message: String,
    },
    /// Conflicto de unicidad.
    #[error("{0}")]
    Conflict(String),
    /// Falla al contactar un servicio externo (Telegram/SMTP).
    #[error("{0}")]
    BadGateway(String),
    /// Demasiados intentos de login.
    #[error("demasiados intentos: espera {retry_after_s} s")]
    TooManyRequests {
        /// Segundos de espera.
        retry_after_s: u64,
    },
    /// Error inesperado.
    #[error("{0}")]
    Internal(String),
}

impl ApiError {
    /// 401.
    pub fn unauthorized() -> Self {
        Self::Unauthorized
    }

    /// 404.
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::NotFound(what.into())
    }

    /// 400.
    pub fn validation(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }

    /// 402 con el detalle de la cuota.
    pub fn plan_limit(limit: &str, allowed: i64, current: i64) -> Self {
        let message = format!(
            "límite del plan alcanzado: {limit} ({current}/{allowed}). Mejora de plan o usa self-hosted."
        );
        Self::PlanLimit {
            limit: limit.to_owned(),
            allowed,
            current,
            message,
        }
    }

    /// 500.
    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self::Internal(error.to_string())
    }

    /// 502.
    pub fn bad_gateway(error: impl std::fmt::Display) -> Self {
        Self::BadGateway(error.to_string())
    }

    fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            Self::Validation(_) => (StatusCode::BAD_REQUEST, "validation"),
            Self::PlanLimit { .. } => (StatusCode::PAYMENT_REQUIRED, "plan_limit"),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Self::BadGateway(_) => (StatusCode::BAD_GATEWAY, "bad_gateway"),
            Self::TooManyRequests { .. } => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }
}

impl From<StorageError> for ApiError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::NotFound => Self::not_found("recurso"),
            StorageError::Conflict(message) => Self::Conflict(message),
            StorageError::InvalidData(message) => Self::Validation(message),
            StorageError::Database(message) => Self::Internal(message),
        }
    }
}

impl From<NotifyError> for ApiError {
    fn from(error: NotifyError) -> Self {
        Self::BadGateway(error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.status_and_code();
        let (limit, allowed, current) = match &self {
            Self::PlanLimit {
                limit,
                allowed,
                current,
                ..
            } => (Some(limit.clone()), Some(*allowed), Some(*current)),
            _ => (None, None, None),
        };
        let body = ApiErrorBody {
            error: code.to_owned(),
            message: self.to_string(),
            limit,
            allowed,
            current,
        };
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = %body.message, "error interno de la API");
        }
        let mut response = (status, Json(body)).into_response();
        if let Self::TooManyRequests { retry_after_s } = &self
            && let Ok(value) = axum::http::HeaderValue::from_str(&retry_after_s.to_string())
        {
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, value);
        }
        response
    }
}
