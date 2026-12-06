//! Resultado de un chequeo y clasificación de fallos.

use serde::{Deserialize, Serialize};

use crate::ids::MonitorId;
use crate::time::Timestamp;

/// Por qué falló un chequeo (o `None` si fue bien).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// No respondió dentro del timeout.
    Timeout,
    /// No se pudo establecer la conexión.
    Connect,
    /// Falló la resolución DNS.
    Dns,
    /// Certificado TLS inválido o handshake fallido.
    Tls,
    /// Respondió, pero con un status no esperado.
    BadStatus,
    /// Respondió bien, pero el body no contiene la keyword.
    BodyMismatch,
    /// El target configurado no es válido para el tipo de monitor.
    InvalidTarget,
    /// Tipo de monitor que este motor no puede ejecutar todavía.
    Unsupported,
}

impl ErrorKind {
    /// Representación estable para la BD (no cambiar: rompe datos).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Connect => "connect",
            Self::Dns => "dns",
            Self::Tls => "tls",
            Self::BadStatus => "bad_status",
            Self::BodyMismatch => "body_mismatch",
            Self::InvalidTarget => "invalid_target",
            Self::Unsupported => "unsupported",
        }
    }

    /// Texto humano para logs y UI.
    pub const fn human(self) -> &'static str {
        match self {
            Self::Timeout => "sin respuesta (timeout)",
            Self::Connect => "no se pudo conectar",
            Self::Dns => "error de DNS",
            Self::Tls => "error de TLS",
            Self::BadStatus => "status inesperado",
            Self::BodyMismatch => "keyword no encontrada",
            Self::InvalidTarget => "target inválido",
            Self::Unsupported => "tipo de chequeo no soportado",
        }
    }

    /// Parsea un valor guardado en BD. Desconocido → `None`.
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value {
            "timeout" => Some(Self::Timeout),
            "connect" => Some(Self::Connect),
            "dns" => Some(Self::Dns),
            "tls" => Some(Self::Tls),
            "bad_status" => Some(Self::BadStatus),
            "body_mismatch" => Some(Self::BodyMismatch),
            "invalid_target" => Some(Self::InvalidTarget),
            "unsupported" => Some(Self::Unsupported),
            _ => None,
        }
    }
}

impl std::fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lo que devuelve un probe (sin conocer la BD ni el reloj).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// ¿El chequeo fue exitoso?
    pub ok: bool,
    /// Latencia medida (TTFB en HTTP, tiempo de conexión en TCP).
    pub latency_ms: u32,
    /// Status HTTP, si aplica.
    pub status_code: Option<u16>,
    /// Clasificación del fallo, si aplica.
    pub error: Option<ErrorKind>,
}

impl ProbeOutcome {
    /// Chequeo exitoso.
    pub fn success(latency_ms: u32, status_code: Option<u16>) -> Self {
        Self {
            ok: true,
            latency_ms,
            status_code,
            error: None,
        }
    }

    /// Chequeo fallido.
    pub fn failure(error: ErrorKind, latency_ms: u32, status_code: Option<u16>) -> Self {
        Self {
            ok: false,
            latency_ms,
            status_code,
            error: Some(error),
        }
    }
}

/// Chequeo ya persistible, con su monitor y su instante.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    /// Monitor chequeado.
    pub monitor_id: MonitorId,
    /// Instante del chequeo.
    pub checked_at: Timestamp,
    /// ¿OK?
    pub ok: bool,
    /// Latencia en ms.
    pub latency_ms: u32,
    /// Status HTTP.
    pub status_code: Option<u16>,
    /// Fallo clasificado.
    pub error_kind: Option<ErrorKind>,
    /// Días hasta expirar el certificado TLS (si se pudo medir).
    pub tls_days: Option<u16>,
}

/// Vista mínima de un chequeo para evaluar incidentes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckSnapshot {
    /// ¿OK?
    pub ok: bool,
    /// Error del chequeo (si falló).
    pub error: Option<ErrorKind>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_kind_ida_y_vuelta() {
        for kind in [
            ErrorKind::Timeout,
            ErrorKind::Connect,
            ErrorKind::Dns,
            ErrorKind::Tls,
            ErrorKind::BadStatus,
            ErrorKind::BodyMismatch,
            ErrorKind::InvalidTarget,
            ErrorKind::Unsupported,
        ] {
            assert_eq!(ErrorKind::from_str_lossy(kind.as_str()), Some(kind));
        }
        assert_eq!(ErrorKind::from_str_lossy("desconocido"), None);
    }

    #[test]
    fn outcome_helpers() {
        let ok = ProbeOutcome::success(120, Some(200));
        assert!(ok.ok);
        assert!(ok.error.is_none());
        let fail = ProbeOutcome::failure(ErrorKind::BadStatus, 300, Some(503));
        assert!(!fail.ok);
        assert_eq!(fail.error, Some(ErrorKind::BadStatus));
    }
}
