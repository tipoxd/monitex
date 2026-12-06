//! Outbox de notificaciones: estructura de la cola persistente.

use serde::{Deserialize, Serialize};

use crate::ids::ChannelId;
use crate::time::Timestamp;

/// Estado de una notificación en el outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxStatus {
    /// Pendiente de envío.
    Pending,
    /// Enviada.
    Sent,
    /// Descartada tras agotar reintentos o por error permanente.
    Failed,
}

impl OutboxStatus {
    /// Texto estable para BD.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sent => "sent",
            Self::Failed => "failed",
        }
    }

    /// Parsea el valor de la BD.
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "sent" => Some(Self::Sent),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

impl std::fmt::Display for OutboxStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Notificación pendiente que el worker debe intentar enviar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxItem {
    /// Identificador.
    pub id: i64,
    /// Canal destino.
    pub channel_id: ChannelId,
    /// Mensaje ya renderizado (JSON de `RenderedMessage`).
    pub payload_json: String,
    /// Intentos previos.
    pub attempts: i64,
}

/// Fila del outbox para inspección (CLI/UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEntry {
    /// Identificador.
    pub id: i64,
    /// Canal destino.
    pub channel_id: ChannelId,
    /// Nombre del canal.
    pub channel_name: String,
    /// Estado.
    pub status: OutboxStatus,
    /// Intentos.
    pub attempts: i64,
    /// Próximo intento (o último, si terminó).
    pub next_attempt_at: Timestamp,
    /// Último error, si lo hubo.
    pub last_error: Option<String>,
}

/// Reintentos máximos antes de descartar una notificación.
pub const MAX_ATTEMPTS: i64 = 10;

/// Retraso base (ms) según el número de intentos ya hechos (1..=10).
///
/// 30 s → 1 min → 5 min → 15 min → 30 min (y luego cada 30 min).
pub fn retry_delay_ms(attempts: i64) -> Timestamp {
    match attempts {
        0 | 1 => 30_000,
        2 => 60_000,
        3 => 300_000,
        4 => 900_000,
        _ => 1_800_000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_progresivo() {
        assert_eq!(retry_delay_ms(1), 30_000);
        assert_eq!(retry_delay_ms(3), 300_000);
        assert_eq!(retry_delay_ms(5), 1_800_000);
        assert_eq!(retry_delay_ms(9), 1_800_000);
    }

    #[test]
    fn status_ida_y_vuelta() {
        for status in [
            OutboxStatus::Pending,
            OutboxStatus::Sent,
            OutboxStatus::Failed,
        ] {
            assert_eq!(OutboxStatus::from_str_lossy(status.as_str()), Some(status));
        }
        assert_eq!(OutboxStatus::from_str_lossy("otro"), None);
    }
}
