//! Monitores: qué se vigila y cómo.
//!
//! Un [`Monitor`] es la configuración persistida; [`NewMonitor`] es lo que
//! entra desde la API/CLI y pasa por [`NewMonitor::validate`] antes de tocar
//! la base de datos.

use serde::{Deserialize, Serialize};

use crate::ids::{AccountId, MonitorId, ProjectId};
use crate::plan::Plan;
use crate::time::Timestamp;

/// Tipo de chequeo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorKind {
    /// Petición HTTP(S).
    Http,
    /// Conexión TCP a `host:puerto`.
    Tcp,
    /// Latido pasivo: un cron llama a la URL de heartbeat (F3).
    Heartbeat,
}

impl MonitorKind {
    /// Texto estable para BD/API.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Tcp => "tcp",
            Self::Heartbeat => "heartbeat",
        }
    }

    /// Parsea el valor guardado en BD.
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value {
            "http" => Some(Self::Http),
            "tcp" => Some(Self::Tcp),
            "heartbeat" => Some(Self::Heartbeat),
            _ => None,
        }
    }
}

impl std::fmt::Display for MonitorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Método HTTP del chequeo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpMethod {
    /// GET.
    Get,
    /// HEAD.
    Head,
    /// POST.
    Post,
}

impl HttpMethod {
    /// Texto estable para BD/API.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
        }
    }

    /// Parsea el valor guardado en BD.
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value.to_ascii_uppercase().as_str() {
            "GET" => Some(Self::Get),
            "HEAD" => Some(Self::Head),
            "POST" => Some(Self::Post),
            _ => None,
        }
    }
}

/// Límites de configuración aceptados.
pub mod limits {
    /// Intervalo mínimo absoluto (segundos).
    pub const MIN_INTERVAL_S: u32 = 30;
    /// Intervalo máximo (1 día).
    pub const MAX_INTERVAL_S: u32 = 86_400;
    /// Timeout mínimo de chequeo (ms).
    pub const MIN_TIMEOUT_MS: u64 = 1_000;
    /// Timeout máximo de chequeo (ms).
    pub const MAX_TIMEOUT_MS: u64 = 60_000;
    /// Reintentos máximos antes de abrir/resolver incidente.
    pub const MAX_RETRIES: u8 = 10;
    /// Longitud máxima del nombre.
    pub const MAX_NAME_LEN: usize = 120;
    /// Longitud máxima de la keyword.
    pub const MAX_KEYWORD_LEN: usize = 512;
}

/// Monitor configurado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Monitor {
    /// Identificador.
    pub id: MonitorId,
    /// Cuenta dueña.
    pub account_id: AccountId,
    /// Proyecto al que pertenece.
    pub project_id: ProjectId,
    /// Nombre visible.
    pub name: String,
    /// Tipo de chequeo.
    pub kind: MonitorKind,
    /// URL (`http`/`heartbeat`) o `host:puerto` (`tcp`).
    pub target: String,
    /// Método HTTP.
    pub method: HttpMethod,
    /// Headers extra (tokens Bearer de APIs propias).
    pub headers: Vec<(String, String)>,
    /// Status HTTP exacto esperado; `None` = cualquier 2xx/3xx.
    pub expected_status: Option<u16>,
    /// Texto que debe aparecer en el body.
    pub keyword: Option<String>,
    /// Frecuencia de chequeo (segundos).
    pub interval_s: u32,
    /// Timeout por chequeo (ms).
    pub timeout_ms: u64,
    /// Fallos consecutivos para abrir incidente.
    pub retries_down: u8,
    /// Éxitos consecutivos para resolver incidente.
    pub retries_up: u8,
    /// ¿Activo?
    pub enabled: bool,
    /// Creación.
    pub created_at: Timestamp,
    /// Última modificación.
    pub updated_at: Timestamp,
}

impl Monitor {
    /// Intervalo como `Duration`.
    pub fn interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(u64::from(self.interval_s))
    }

    /// Timeout como `Duration`.
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.timeout_ms)
    }
}

/// Datos para crear un monitor (validados antes de persistir).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMonitor {
    /// Cuenta dueña.
    pub account_id: AccountId,
    /// Proyecto.
    pub project_id: ProjectId,
    /// Nombre visible.
    pub name: String,
    /// Tipo de chequeo.
    pub kind: MonitorKind,
    /// URL o `host:puerto`.
    pub target: String,
    /// Método HTTP.
    pub method: HttpMethod,
    /// Headers extra.
    pub headers: Vec<(String, String)>,
    /// Status exacto esperado.
    pub expected_status: Option<u16>,
    /// Keyword en el body.
    pub keyword: Option<String>,
    /// Frecuencia (segundos).
    pub interval_s: u32,
    /// Timeout (ms).
    pub timeout_ms: u64,
    /// Fallos para abrir incidente.
    pub retries_down: u8,
    /// Éxitos para resolver incidente.
    pub retries_up: u8,
    /// ¿Activo al crear?
    pub enabled: bool,
}

/// Errores de validación de un monitor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    /// Falta el nombre.
    #[error("el nombre es obligatorio")]
    EmptyName,
    /// Nombre demasiado largo.
    #[error("el nombre no puede superar {} caracteres", limits::MAX_NAME_LEN)]
    NameTooLong,
    /// Falta el target.
    #[error("el target es obligatorio")]
    EmptyTarget,
    /// URL sin esquema válido.
    #[error("URL inválida: debe empezar por http:// o https://")]
    InvalidHttpTarget,
    /// Target TCP inválido.
    #[error("target TCP inválido: se esperaba host:puerto")]
    InvalidTcpTarget,
    /// Intervalo por debajo del plan.
    #[error("el intervalo mínimo de tu plan es {min} s (recibido {got})")]
    IntervalBelowPlan {
        /// Mínimo del plan.
        min: u32,
        /// Valor recibido.
        got: u32,
    },
    /// Intervalo por encima del máximo.
    #[error("el intervalo máximo es {} s", limits::MAX_INTERVAL_S)]
    IntervalTooLarge,
    /// Timeout fuera de rango.
    #[error(
        "el timeout debe estar entre {} y {} ms",
        limits::MIN_TIMEOUT_MS,
        limits::MAX_TIMEOUT_MS
    )]
    InvalidTimeout,
    /// Reintentos fuera de rango.
    #[error("los reintentos deben estar entre 1 y {}", limits::MAX_RETRIES)]
    InvalidRetries,
    /// Status esperado fuera de rango.
    #[error("expected_status debe estar entre 100 y 599")]
    InvalidExpectedStatus,
    /// Header mal formado (posible inyección).
    #[error("header inválido: {0}")]
    InvalidHeader(String),
    /// Keyword demasiado larga.
    #[error("la keyword no puede superar {} caracteres", limits::MAX_KEYWORD_LEN)]
    KeywordTooLong,
}

impl NewMonitor {
    /// Valida el monitor contra los límites absolutos y los del plan.
    ///
    /// # Errores
    /// Devuelve [`ValidationError`] con el primer problema encontrado.
    pub fn validate(&self, plan: &Plan) -> Result<(), ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::EmptyName);
        }
        if self.name.chars().count() > limits::MAX_NAME_LEN {
            return Err(ValidationError::NameTooLong);
        }
        if self.target.trim().is_empty() {
            return Err(ValidationError::EmptyTarget);
        }
        match self.kind {
            MonitorKind::Http | MonitorKind::Heartbeat => {
                let target = self.target.trim().to_ascii_lowercase();
                if !(target.starts_with("http://") || target.starts_with("https://")) {
                    return Err(ValidationError::InvalidHttpTarget);
                }
            }
            MonitorKind::Tcp => {
                if parse_host_port(&self.target).is_none() {
                    return Err(ValidationError::InvalidTcpTarget);
                }
            }
        }
        if self.interval_s < plan.min_interval_s {
            return Err(ValidationError::IntervalBelowPlan {
                min: plan.min_interval_s,
                got: self.interval_s,
            });
        }
        if self.interval_s > limits::MAX_INTERVAL_S {
            return Err(ValidationError::IntervalTooLarge);
        }
        if self.timeout_ms < limits::MIN_TIMEOUT_MS || self.timeout_ms > limits::MAX_TIMEOUT_MS {
            return Err(ValidationError::InvalidTimeout);
        }
        if self.retries_down == 0
            || self.retries_down > limits::MAX_RETRIES
            || self.retries_up == 0
            || self.retries_up > limits::MAX_RETRIES
        {
            return Err(ValidationError::InvalidRetries);
        }
        if let Some(status) = self.expected_status
            && !(100..=599).contains(&status)
        {
            return Err(ValidationError::InvalidExpectedStatus);
        }
        for (name, value) in &self.headers {
            if name.trim().is_empty()
                || name.contains(':')
                || name.contains(['\r', '\n'])
                || value.contains(['\r', '\n'])
            {
                return Err(ValidationError::InvalidHeader(name.clone()));
            }
        }
        if let Some(keyword) = &self.keyword
            && keyword.chars().count() > limits::MAX_KEYWORD_LEN
        {
            return Err(ValidationError::KeywordTooLong);
        }
        Ok(())
    }
}

/// Parsea `host:puerto` (acepta `[::1]:80` para IPv6).
pub fn parse_host_port(target: &str) -> Option<(&str, u16)> {
    let trimmed = target.trim();
    let (host, port_text) = if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = tail.strip_prefix(':')?;
        (host, port)
    } else {
        trimmed.rsplit_once(':')?
    };
    if host.is_empty() {
        return None;
    }
    let port: u16 = port_text.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        Plan {
            code: "selfhosted".into(),
            name: "Self-hosted".into(),
            max_projects: -1,
            max_monitors: -1,
            min_interval_s: 30,
            max_channels: -1,
            retention_days: 14,
            features: vec![],
            price_cents: 0,
            currency: "USD".into(),
            is_public: false,
        }
    }

    fn valid_http() -> NewMonitor {
        NewMonitor {
            account_id: AccountId::new(1),
            project_id: ProjectId::new(1),
            name: "api-pagos".into(),
            kind: MonitorKind::Http,
            target: "https://api.ejemplo.com/health".into(),
            method: HttpMethod::Get,
            headers: vec![],
            expected_status: Some(200),
            keyword: None,
            interval_s: 60,
            timeout_ms: 10_000,
            retries_down: 3,
            retries_up: 2,
            enabled: true,
        }
    }

    #[test]
    fn monitor_valido() {
        assert!(valid_http().validate(&plan()).is_ok());
    }

    #[test]
    fn rechaza_url_sin_esquema() {
        let mut monitor = valid_http();
        monitor.target = "api.ejemplo.com".into();
        assert_eq!(
            monitor.validate(&plan()),
            Err(ValidationError::InvalidHttpTarget)
        );
    }

    #[test]
    fn respeta_intervalo_minimo_del_plan() {
        let mut monitor = valid_http();
        monitor.interval_s = 10;
        assert_eq!(
            monitor.validate(&plan()),
            Err(ValidationError::IntervalBelowPlan { min: 30, got: 10 })
        );
    }

    #[test]
    fn rechaza_headers_con_saltos_de_linea() {
        let mut monitor = valid_http();
        monitor
            .headers
            .push(("Authorization".into(), "Bearer x\r\nX-Evil: 1".into()));
        assert!(matches!(
            monitor.validate(&plan()),
            Err(ValidationError::InvalidHeader(_))
        ));
    }

    #[test]
    fn target_tcp_debe_traer_puerto() {
        let mut monitor = valid_http();
        monitor.kind = MonitorKind::Tcp;
        monitor.target = "db.ejemplo.com".into();
        assert_eq!(
            monitor.validate(&plan()),
            Err(ValidationError::InvalidTcpTarget)
        );
        monitor.target = "db.ejemplo.com:5432".into();
        assert!(monitor.validate(&plan()).is_ok());
        monitor.target = "[::1]:443".into();
        assert!(monitor.validate(&plan()).is_ok());
    }

    #[test]
    fn limites_de_reintentos() {
        let mut monitor = valid_http();
        monitor.retries_down = 0;
        assert_eq!(
            monitor.validate(&plan()),
            Err(ValidationError::InvalidRetries)
        );
        monitor.retries_down = 3;
        monitor.retries_up = 11;
        assert_eq!(
            monitor.validate(&plan()),
            Err(ValidationError::InvalidRetries)
        );
    }

    #[test]
    fn parse_host_port_variantes() {
        assert_eq!(
            parse_host_port("db.ejemplo.com:5432"),
            Some(("db.ejemplo.com", 5432))
        );
        assert_eq!(parse_host_port("[::1]:443"), Some(("::1", 443)));
        assert_eq!(parse_host_port("db.ejemplo.com"), None);
        assert_eq!(parse_host_port(":80"), None);
        assert_eq!(parse_host_port("host:0"), None);
    }
}
