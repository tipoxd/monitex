//! Tiempo e inyección de reloj.
//!
//! Toda la persistencia usa `i64`: milisegundos desde UNIX epoch en UTC. La
//! conversión a hora local ocurre solo en la UI.

use std::time::{SystemTime, UNIX_EPOCH};

/// Instante en milisegundos desde 1970-01-01T00:00:00Z.
pub type Timestamp = i64;

/// Fuente de tiempo inyectable (tests deterministas).
pub trait Clock: Send + Sync {
    /// Instante actual.
    fn now(&self) -> Timestamp;
}

/// Reloj del sistema.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        unix_ms()
    }
}

/// Milisegundos actuales desde UNIX epoch (0 si el reloj está antes de 1970).
pub fn unix_ms() -> Timestamp {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// Formatea un instante como RFC 3339 UTC, p. ej. `2026-12-06T03:12:00Z`.
pub fn format_timestamp(ts: Timestamp) -> String {
    let nanos = i128::from(ts) * 1_000_000;
    match time::OffsetDateTime::from_unix_timestamp_nanos(nanos) {
        Ok(datetime) => datetime
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|_| ts.to_string()),
        Err(_) => ts.to_string(),
    }
}

/// Duración legible en español: `850 ms`, `42 s`, `7 min 42 s`, `2 h 5 min`,
/// `3 d 4 h`.
pub fn format_duration_ms(ms: Timestamp) -> String {
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let total_seconds = ms / 1000;
    let days = total_seconds / 86_400;
    let hours = (total_seconds % 86_400) / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    if days > 0 {
        format!("{days} d {hours} h")
    } else if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min {seconds} s")
    } else {
        format!("{seconds} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duraciones_legibles() {
        assert_eq!(format_duration_ms(850), "850 ms");
        assert_eq!(format_duration_ms(42_000), "42 s");
        assert_eq!(format_duration_ms(462_000), "7 min 42 s");
        assert_eq!(format_duration_ms(7_500_000), "2 h 5 min");
        assert_eq!(format_duration_ms(273_600_000), "3 d 4 h");
    }

    #[test]
    fn timestamp_es_rfc3339() {
        assert_eq!(format_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_timestamp(1_767_000_000_000), "2025-12-29T09:20:00Z");
    }
}
