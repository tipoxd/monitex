//! Puertos de persistencia: lo que el dominio necesita de la infraestructura.
//!
//! La implementación real está en `monitex-store` (SQLite). Al ser traits,
//! cambiar a Postgres más adelante es un adaptador nuevo (ADR 0003).

use crate::account::Account;
use crate::check::{CheckResult, CheckSnapshot, ErrorKind};
use crate::ids::{AccountId, IncidentId, MonitorId, ProjectId};
use crate::incident::{Incident, IncidentEvent};
use crate::monitor::{Monitor, NewMonitor};
use crate::plan::Plan;
use crate::project::{NewProject, Project};
use crate::time::Timestamp;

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

    /// Añade un evento a la bitácora del incidente.
    async fn insert_event(
        &self,
        incident: IncidentId,
        event: &IncidentEvent,
    ) -> Result<(), StorageError>;
}
