//! # monitex-core
//!
//! Núcleo del dominio de Monitex: tipos, reglas de negocio y marca.
//!
//! Reglas de este crate (se revisan en PR):
//!
//! - **Sin IO**: nada de `tokio`, `sqlx`, `reqwest`, `cpui`. Es lógica pura y
//!   testeable en milisegundos.
//! - **Reloj inyectado**: los casos de uso reciben un [`Clock`] para que los
//!   tests sean deterministas.
//! - **Sin secretos**: este crate no conoce credenciales; viven cifradas en la
//!   capa de almacenamiento.
//! - **Puertos**: los traits que implementa la infraestructura
//!   ([`Store`]) viven aquí, no en los crates de adaptadores.
//!
//! La estructura de crates y el porqué están en `docs/architecture/overview.md`
//! y `docs/adr/0001-workspace-y-hexagonal.md`.

pub mod account;
pub mod api_types;
pub mod branding;
pub mod channel;
pub mod check;
pub mod ids;
pub mod incident;
pub mod monitor;
pub mod notification;
pub mod outbox;
pub mod plan;
pub mod project;
pub mod repo;
pub mod time;
pub mod transfer;
pub mod uptime;
pub mod user;

pub use account::Account;
pub use branding::BRANDING;
pub use channel::{
    Channel, ChannelConfig, ChannelKind, ChannelSecret, ChannelValidationError, NewChannel,
    SecretValidationError, TlsMode,
};
pub use check::{CheckResult, CheckSnapshot, ErrorKind, ProbeOutcome};
pub use ids::{AccountId, ChannelId, CheckId, EventId, IncidentId, MonitorId, ProjectId};
pub use incident::{
    Incident, IncidentEvent, IncidentEventKind, IncidentSummary, Transition, decide,
};
pub use monitor::{HttpMethod, Monitor, MonitorKind, NewMonitor, ValidationError};
pub use notification::{
    REMINDER_MINUTES_DEFAULT, RenderedMessage, render_incident_opened, render_incident_resolved,
    render_reminder, render_test,
};
pub use outbox::{MAX_ATTEMPTS, OutboxEntry, OutboxItem, OutboxStatus, retry_delay_ms};
pub use plan::Plan;
pub use project::{NewProject, Project, slugify};
pub use repo::{MonitorFilter, StorageError, Store};
pub use time::{Clock, SystemClock, Timestamp, format_duration_ms, format_timestamp};
pub use user::{ROLE_OWNER, SessionContext, User};

/// Versión semver del producto (la del workspace).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branding_esta_completa() {
        assert!(!BRANDING.product_name.trim().is_empty());
        assert_eq!(BRANDING.product_slug, BRANDING.product_slug.to_lowercase());
        assert!(BRANDING.identifier.contains('.'));
        assert!(BRANDING.version.starts_with('0'));
    }

    #[test]
    fn color_de_acento_es_valido() {
        let (r, g, b) = BRANDING.accent_rgb;
        assert_ne!((r, g, b), (0, 0, 0));
    }
}
