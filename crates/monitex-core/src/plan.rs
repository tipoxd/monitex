//! Planes y cuotas.
//!
//! Los límites son **datos** (tabla `plans`), no código: se ajustan sin
//! recompilar. `max_*` negativo significa ilimitado (self-hosted).
//! Ver `docs/architecture/modos-y-planes.md`.

use serde::{Deserialize, Serialize};

/// Plan contratado por una cuenta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// Código estable (`free`, `pro`, `business`, `selfhosted`).
    pub code: String,
    /// Nombre visible.
    pub name: String,
    /// Máximo de proyectos (`-1` = ilimitado).
    pub max_projects: i64,
    /// Máximo de monitores (`-1` = ilimitado).
    pub max_monitors: i64,
    /// Intervalo mínimo de chequeo en segundos.
    pub min_interval_s: u32,
    /// Máximo de canales de notificación (`-1` = ilimitado).
    pub max_channels: i64,
    /// Retención de chequeos crudos en días (`-1` = configurable).
    pub retention_days: i64,
    /// Features habilitadas (`status_page`, `webhooks`, ...).
    pub features: Vec<String>,
    /// Precio en céntimos.
    pub price_cents: i64,
    /// Moneda ISO-4217.
    pub currency: String,
    /// ¿Visible en la página de precios?
    pub is_public: bool,
}

impl Plan {
    /// Código del plan self-hosted (sin límites de negocio).
    pub const SELFHOSTED: &'static str = "selfhosted";

    /// ¿El plan tiene tope de proyectos?
    pub const fn has_project_limit(&self) -> bool {
        self.max_projects >= 0
    }

    /// ¿El plan tiene tope de monitores?
    pub const fn has_monitor_limit(&self) -> bool {
        self.max_monitors >= 0
    }

    /// ¿Está habilitada una feature por nombre?
    pub fn has_feature(&self, feature: &str) -> bool {
        self.features.iter().any(|item| item == feature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(max_projects: i64, max_monitors: i64) -> Plan {
        Plan {
            code: "test".into(),
            name: "Test".into(),
            max_projects,
            max_monitors,
            min_interval_s: 30,
            max_channels: 1,
            retention_days: 14,
            features: vec!["status_page".into()],
            price_cents: 0,
            currency: "USD".into(),
            is_public: true,
        }
    }

    #[test]
    fn limites_negativos_son_ilimitados() {
        let selfhosted = plan(-1, -1);
        assert!(!selfhosted.has_project_limit());
        assert!(!selfhosted.has_monitor_limit());

        let free = plan(1, 5);
        assert!(free.has_project_limit());
        assert!(free.has_monitor_limit());
    }

    #[test]
    fn features_por_nombre() {
        let plan = plan(1, 5);
        assert!(plan.has_feature("status_page"));
        assert!(!plan.has_feature("webhooks"));
    }
}
