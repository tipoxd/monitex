//! Incidentes: cuándo se considera que algo "está caído" y cuándo se recuperó.
//!
//! La decisión es lógica pura ([`decide`]) para poder testearla con reloj y
//! resultados falsos. La persistencia la hace `monitex-engine` a través del
//! puerto [`crate::repo::Store`].

use serde::{Deserialize, Serialize};

use crate::check::{CheckSnapshot, ErrorKind};
use crate::ids::{IncidentId, MonitorId};
use crate::monitor::Monitor;
use crate::time::Timestamp;

/// Corte de servicio de un monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    /// Identificador.
    pub id: IncidentId,
    /// Monitor afectado.
    pub monitor_id: MonitorId,
    /// Inicio de la caída.
    pub started_at: Timestamp,
    /// Fin de la caída (`None` = sigue abierta).
    pub resolved_at: Option<Timestamp>,
    /// Causa probable (último fallo antes de abrir).
    pub cause: Option<ErrorKind>,
    /// Reconocido por el usuario (silencia recordatorios).
    pub acknowledged_at: Option<Timestamp>,
}

impl Incident {
    /// ¿Sigue abierta?
    pub const fn is_open(&self) -> bool {
        self.resolved_at.is_none()
    }

    /// Duración de la caída (usa `now` si sigue abierta).
    pub fn duration_ms(&self, now: Timestamp) -> Timestamp {
        (self.resolved_at.unwrap_or(now) - self.started_at).max(0)
    }
}

/// Tipo de evento de un incidente (bitácora y base de las notificaciones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentEventKind {
    /// Se abrió el incidente.
    Opened,
    /// Recordatorio mientras sigue caído.
    Reminded,
    /// Se resolvió.
    Resolved,
    /// El usuario lo reconoció.
    Acknowledged,
}

impl IncidentEventKind {
    /// Representación estable para la BD.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Opened => "opened",
            Self::Reminded => "reminded",
            Self::Resolved => "resolved",
            Self::Acknowledged => "acknowledged",
        }
    }

    /// Parsea el valor guardado en BD.
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value {
            "opened" => Some(Self::Opened),
            "reminded" => Some(Self::Reminded),
            "resolved" => Some(Self::Resolved),
            "acknowledged" => Some(Self::Acknowledged),
            _ => None,
        }
    }
}

impl std::fmt::Display for IncidentEventKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Evento de un incidente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentEvent {
    /// Tipo.
    pub kind: IncidentEventKind,
    /// Detalle humano opcional.
    pub message: Option<String>,
    /// Instante.
    pub created_at: Timestamp,
}

/// Incidente junto al nombre de su monitor (listados de API/UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentSummary {
    /// Incidente.
    pub incident: Incident,
    /// Nombre del monitor afectado.
    pub monitor_name: String,
}

/// Qué hacer tras registrar un chequeo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transition {
    /// Nada: el estado no cambió.
    NoChange,
    /// Abrir incidente.
    Open {
        /// Causa probable (error del chequeo más reciente que falló).
        cause: Option<ErrorKind>,
    },
    /// Resolver el incidente abierto.
    Resolve {
        /// Duración total de la caída.
        failed_for_ms: Timestamp,
    },
}

/// Fallos consecutivos, empezando por el chequeo más reciente.
pub fn consecutive_failures(recent_newest_first: &[CheckSnapshot]) -> u32 {
    recent_newest_first
        .iter()
        .take_while(|snapshot| !snapshot.ok)
        .count() as u32
}

/// Éxitos consecutivos, empezando por el chequeo más reciente.
pub fn consecutive_successes(recent_newest_first: &[CheckSnapshot]) -> u32 {
    recent_newest_first
        .iter()
        .take_while(|snapshot| snapshot.ok)
        .count() as u32
}

/// Decide la transición de estado del monitor.
///
/// - Sin incidente abierto: abre cuando hay `retries_down` fallos seguidos.
/// - Con incidente abierto: resuelve cuando hay `retries_up` éxitos seguidos.
/// - Monitor deshabilitado: no cambia nada.
pub fn decide(
    monitor: &Monitor,
    open_incident: Option<&Incident>,
    recent_newest_first: &[CheckSnapshot],
    now: Timestamp,
) -> Transition {
    if !monitor.enabled {
        return Transition::NoChange;
    }
    match open_incident {
        None => {
            if consecutive_failures(recent_newest_first) >= u32::from(monitor.retries_down) {
                Transition::Open {
                    cause: recent_newest_first
                        .iter()
                        .find(|snapshot| !snapshot.ok)
                        .and_then(|snapshot| snapshot.error),
                }
            } else {
                Transition::NoChange
            }
        }
        Some(incident) => {
            if consecutive_successes(recent_newest_first) >= u32::from(monitor.retries_up) {
                Transition::Resolve {
                    failed_for_ms: (now - incident.started_at).max(0),
                }
            } else {
                Transition::NoChange
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{AccountId, MonitorId, ProjectId};
    use crate::monitor::{HttpMethod, MonitorKind};
    use crate::plan::Plan;

    fn monitor(retries_down: u8, retries_up: u8) -> Monitor {
        Monitor {
            id: MonitorId::new(1),
            account_id: AccountId::new(1),
            project_id: ProjectId::new(1),
            name: "api".into(),
            kind: MonitorKind::Http,
            target: "https://example.com".into(),
            method: HttpMethod::Get,
            headers: vec![],
            expected_status: None,
            keyword: None,
            interval_s: 60,
            timeout_ms: 10_000,
            retries_down,
            retries_up,
            enabled: true,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn fail(error: ErrorKind) -> CheckSnapshot {
        CheckSnapshot {
            ok: false,
            error: Some(error),
        }
    }

    fn ok() -> CheckSnapshot {
        CheckSnapshot {
            ok: true,
            error: None,
        }
    }

    fn incident(started_at: Timestamp) -> Incident {
        Incident {
            id: IncidentId::new(10),
            monitor_id: MonitorId::new(1),
            started_at,
            resolved_at: None,
            cause: Some(ErrorKind::Timeout),
            acknowledged_at: None,
        }
    }

    #[test]
    fn tres_fallos_abren_incidente() {
        let monitor = monitor(3, 2);
        let recent = vec![fail(ErrorKind::BadStatus), fail(ErrorKind::Timeout)];
        assert_eq!(decide(&monitor, None, &recent, 1_000), Transition::NoChange);
        let recent = vec![fail(ErrorKind::BadStatus); 3];
        assert_eq!(
            decide(&monitor, None, &recent, 1_000),
            Transition::Open {
                cause: Some(ErrorKind::BadStatus)
            }
        );
    }

    #[test]
    fn dos_exitos_resuelven_incidente() {
        let monitor = monitor(3, 2);
        let open = incident(1_000);
        let recent = vec![ok()];
        assert_eq!(
            decide(&monitor, Some(&open), &recent, 5_000),
            Transition::NoChange
        );
        let recent = vec![ok(), ok(), fail(ErrorKind::Timeout)];
        assert_eq!(
            decide(&monitor, Some(&open), &recent, 5_000),
            Transition::Resolve {
                failed_for_ms: 4_000
            }
        );
    }

    #[test]
    fn un_exito_corta_la_racha_de_fallos() {
        let monitor = monitor(3, 2);
        let recent = vec![
            fail(ErrorKind::Timeout),
            ok(),
            fail(ErrorKind::Timeout),
            fail(ErrorKind::Timeout),
        ];
        assert_eq!(consecutive_failures(&recent), 1);
        assert_eq!(decide(&monitor, None, &recent, 0), Transition::NoChange);
    }

    #[test]
    fn monitor_pausado_no_cambia_nada() {
        let mut monitor = monitor(1, 1);
        monitor.enabled = false;
        let recent = vec![fail(ErrorKind::Timeout); 5];
        assert_eq!(decide(&monitor, None, &recent, 0), Transition::NoChange);
    }

    #[test]
    fn duracion_de_incidente() {
        let incident = incident(1_000);
        assert_eq!(incident.duration_ms(4_500), 3_500);
        assert!(incident.is_open());
    }

    // Compila igual con un Plan de ejemplo: el dominio no depende de la BD.
    #[allow(dead_code)]
    fn _plan_de_referencia() -> Plan {
        Plan {
            code: "pro".into(),
            name: "Pro".into(),
            max_projects: 10,
            max_monitors: 100,
            min_interval_s: 60,
            max_channels: 5,
            retention_days: 90,
            features: vec![],
            price_cents: 0,
            currency: "USD".into(),
            is_public: true,
        }
    }
}
