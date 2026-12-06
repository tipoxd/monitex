//! Renderizado de mensajes de alerta.
//!
//! El mensaje se renderiza **una vez** (al encolar en el outbox) y se guarda
//! como JSON en `payload_json`: un reintento no depende del estado actual de
//! la BD. Ver `docs/architecture/notifications.md`.

use serde::{Deserialize, Serialize};

use crate::check::ErrorKind;
use crate::time::{Timestamp, format_duration_ms, format_timestamp};

/// Mensaje ya renderizado, listo para cualquier canal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedMessage {
    /// Título / asunto (<= 78 caracteres para email).
    pub title: String,
    /// Cuerpo del mensaje.
    pub body: String,
}

/// Minutos por defecto entre recordatorios de una caída.
pub const REMINDER_MINUTES_DEFAULT: u32 = 60;

/// Máximo de caracteres de Telegram (4096).
pub const TELEGRAM_MAX_CHARS: usize = 4096;

impl RenderedMessage {
    /// Trunca el cuerpo al límite de Telegram con `…`.
    pub fn for_telegram(&self) -> String {
        truncate(&self.body, TELEGRAM_MAX_CHARS)
    }

    /// Asunto saneado (sin saltos de línea) para email.
    pub fn email_subject(&self) -> String {
        self.title
            .replace(['\r', '\n'], " ")
            .chars()
            .take(78)
            .collect()
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut truncated: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    truncated.push('…');
    truncated
}

fn cause_text(cause: Option<ErrorKind>) -> &'static str {
    cause.map_or("desconocida", ErrorKind::human)
}

/// Mensaje de incidente abierto.
pub fn render_incident_opened(
    monitor_name: &str,
    project_name: &str,
    target: &str,
    cause: Option<ErrorKind>,
    started_at: Timestamp,
) -> RenderedMessage {
    RenderedMessage {
        title: format!("🔴 Caída: {monitor_name}"),
        body: format!(
            "🔴 Monitex · caída detectada\n\
             Monitor: {monitor_name} ({target})\n\
             Proyecto: {project_name}\n\
             Causa: {}\n\
             Desde: {}",
            cause_text(cause),
            format_timestamp(started_at)
        ),
    }
}

/// Mensaje de incidente resuelto.
pub fn render_incident_resolved(
    monitor_name: &str,
    project_name: &str,
    target: &str,
    cause: Option<ErrorKind>,
    failed_for_ms: Timestamp,
) -> RenderedMessage {
    RenderedMessage {
        title: format!("🟢 Recuperado: {monitor_name}"),
        body: format!(
            "🟢 Monitex · servicio recuperado\n\
             Monitor: {monitor_name} ({target})\n\
             Proyecto: {project_name}\n\
             Duración de la caída: {}\n\
             Causa probable: {}",
            format_duration_ms(failed_for_ms),
            cause_text(cause)
        ),
    }
}

/// Mensaje de recordatorio mientras sigue caído.
pub fn render_reminder(
    monitor_name: &str,
    project_name: &str,
    target: &str,
    failed_for_ms: Timestamp,
) -> RenderedMessage {
    RenderedMessage {
        title: format!("⏰ Sigue caído: {monitor_name}"),
        body: format!(
            "⏰ Monitex · recordatorio\n\
             Monitor: {monitor_name} ({target})\n\
             Proyecto: {project_name}\n\
             Lleva caído: {}",
            format_duration_ms(failed_for_ms)
        ),
    }
}

/// Mensaje de prueba (botón "Enviar prueba" / CLI `channels test`).
pub fn render_test() -> RenderedMessage {
    RenderedMessage {
        title: "✅ Prueba de Monitex".to_owned(),
        body: "✅ Prueba de Monitex\n\
              Si lees esto, el canal está bien configurado y las alertas van a llegar."
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mensaje_de_caida_incluye_datos() {
        let message = render_incident_opened(
            "api-pagos",
            "APIs Laravel",
            "https://api.ejemplo.com/health",
            Some(ErrorKind::BadStatus),
            1_767_000_000_000,
        );
        assert_eq!(message.title, "🔴 Caída: api-pagos");
        assert!(message.body.contains("APIs Laravel"));
        assert!(message.body.contains("https://api.ejemplo.com/health"));
        assert!(message.body.contains("status inesperado"));
        assert!(message.body.contains("2025-12-29T09:20:00Z"));
    }

    #[test]
    fn mensaje_resuelto_incluye_duracion() {
        let message = render_incident_resolved(
            "api-pagos",
            "APIs Laravel",
            "https://x.dev",
            Some(ErrorKind::Timeout),
            462_000,
        );
        assert!(message.body.contains("7 min 42 s"));
    }

    #[test]
    fn truncado_para_telegram() {
        let mut message = render_test();
        message.body = "x".repeat(TELEGRAM_MAX_CHARS + 100);
        let telegram = message.for_telegram();
        assert_eq!(telegram.chars().count(), TELEGRAM_MAX_CHARS);
        assert!(telegram.ends_with('…'));
    }

    #[test]
    fn asunto_sin_saltos() {
        let mut message = render_test();
        message.title = "hola\nmundo".to_owned();
        assert_eq!(message.email_subject(), "hola mundo");
    }
}
