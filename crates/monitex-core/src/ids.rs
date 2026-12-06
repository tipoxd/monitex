//! Identificadores tipados (newtypes sobre `i64`).
//!
//! Evitar `i64` suelto por todo el código: un `MonitorId` no se puede pasar
//! donde se espera un `ProjectId`.

use serde::{Deserialize, Serialize};

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub i64);

        impl $name {
            /// Crea el identificador a partir del valor crudo de la BD.
            pub const fn new(value: i64) -> Self {
                Self(value)
            }

            /// Valor crudo para persistir o comparar.
            pub const fn as_i64(self) -> i64 {
                self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

id_type!(
    /// Cuenta (tenant): en self-hosted hay una sola.
    AccountId
);
id_type!(
    /// Proyecto que agrupa monitores.
    ProjectId
);
id_type!(
    /// Monitor (endpoint vigilado).
    MonitorId
);
id_type!(
    /// Incidente (corte de servicio).
    IncidentId
);
id_type!(
    /// Canal de notificación.
    ChannelId
);
id_type!(
    /// Resultado de un chequeo.
    CheckId
);
id_type!(
    /// Evento dentro de un incidente.
    EventId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_ids_son_transparentes_en_serde() {
        let id = MonitorId::new(42);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, "42");
        assert_eq!(serde_json::from_str::<MonitorId>(&json).unwrap(), id);
        assert_eq!(id.as_i64(), 42);
        assert_eq!(id.to_string(), "42");
    }
}
