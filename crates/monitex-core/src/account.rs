//! Cuentas (tenants).
//!
//! En modo self-hosted existe una sola cuenta creada en el primer arranque;
//! en modo cloud hay una por cliente. Toda fila de negocio lleva `account_id`
//! (ver `docs/architecture/data-model.md`).

use serde::{Deserialize, Serialize};

use crate::ids::AccountId;
use crate::plan::Plan;
use crate::time::Timestamp;

/// Cuenta: dueña de proyectos, monitores y canales.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Identificador.
    pub id: AccountId,
    /// Nombre visible.
    pub name: String,
    /// Slug único.
    pub slug: String,
    /// Código del plan contratado (ver [`Plan`]).
    pub plan_code: String,
    /// Creación.
    pub created_at: Timestamp,
}

impl Account {
    /// ¿El plan permite crear otro proyecto? `max_projects < 0` = ilimitado.
    pub fn allows_project_count(plan: &Plan, current: i64) -> bool {
        plan.max_projects < 0 || current < plan.max_projects
    }

    /// ¿El plan permite crear otro monitor? `max_monitors < 0` = ilimitado.
    pub fn allows_monitor_count(plan: &Plan, current: i64) -> bool {
        plan.max_monitors < 0 || current < plan.max_monitors
    }
}
