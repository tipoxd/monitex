//! Canal email por SMTP (lettre).
//!
//! Soporta STARTTLS (587), TLS implícito (465) y sin TLS (solo red local).

use async_trait::async_trait;
use lettre::message::{Mailbox, Message};
use lettre::transport::smtp::AsyncSmtpTransport;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncTransport, Tokio1Executor};
use monitex_core::{RenderedMessage, TlsMode};

use crate::{Notifier, NotifyError};

/// Notifier de email.
pub struct EmailNotifier {
    host: String,
    port: u16,
    tls: TlsMode,
    from: String,
    to: Vec<String>,
    username: String,
    password: Option<String>,
}

impl std::fmt::Debug for EmailNotifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmailNotifier")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("from", &self.from)
            .field("to", &self.to)
            .field("username", &self.username)
            .field("password", &"***")
            .finish()
    }
}

impl EmailNotifier {
    /// Crea el notifier SMTP.
    pub fn new(
        host: String,
        port: u16,
        tls: TlsMode,
        from: String,
        to: Vec<String>,
        username: String,
        password: Option<String>,
    ) -> Self {
        Self {
            host,
            port,
            tls,
            from,
            to,
            username,
            password,
        }
    }

    /// Construye el mensaje (separado para poder testearlo sin red).
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Smtp`] si el remitente/destinatario no es válido.
    pub fn build_message(&self, message: &RenderedMessage) -> Result<Message, NotifyError> {
        let from: Mailbox = self
            .from
            .parse()
            .map_err(|error| NotifyError::Smtp(format!("remitente inválido: {error}")))?;
        let mut builder = Message::builder()
            .from(from)
            .subject(message.email_subject());
        for recipient in &self.to {
            let mailbox: Mailbox = recipient
                .parse()
                .map_err(|error| NotifyError::Smtp(format!("destinatario inválido: {error}")))?;
            builder = builder.to(mailbox);
        }
        builder
            .body(message.body.clone())
            .map_err(|error| NotifyError::Smtp(error.to_string()))
    }

    /// Envía un correo de texto plano (códigos de seguridad, avisos de cuenta).
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Smtp`] si el remitente/destinatario o el envío fallan.
    pub async fn send_text(&self, subject: &str, body: &str) -> Result<(), NotifyError> {
        let from: Mailbox = self
            .from
            .parse()
            .map_err(|error| NotifyError::Smtp(format!("remitente inválido: {error}")))?;
        let mut builder = Message::builder().from(from).subject(subject);
        for recipient in &self.to {
            let mailbox: Mailbox = recipient
                .parse()
                .map_err(|error| NotifyError::Smtp(format!("destinatario inválido: {error}")))?;
            builder = builder.to(mailbox);
        }
        let email = builder
            .body(body.to_owned())
            .map_err(|error| NotifyError::Smtp(error.to_string()))?;
        self.transport()?
            .send(email)
            .await
            .map_err(|error| NotifyError::Smtp(error.to_string()))?;
        Ok(())
    }

    fn transport(&self) -> Result<AsyncSmtpTransport<Tokio1Executor>, NotifyError> {
        let builder = match self.tls {
            TlsMode::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&self.host)
                .map_err(|error| NotifyError::Smtp(error.to_string()))?,
            TlsMode::Implicit => AsyncSmtpTransport::<Tokio1Executor>::relay(&self.host)
                .map_err(|error| NotifyError::Smtp(error.to_string()))?,
            TlsMode::None => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&self.host),
        };
        let builder = builder.port(self.port);
        let builder = if self.username.trim().is_empty() {
            builder
        } else {
            builder.credentials(Credentials::new(
                self.username.clone(),
                self.password.clone().unwrap_or_default(),
            ))
        };
        Ok(builder.build())
    }
}

#[async_trait]
impl Notifier for EmailNotifier {
    async fn send(&self, message: &RenderedMessage) -> Result<(), NotifyError> {
        let email = self.build_message(message)?;
        let transport = self.transport()?;
        transport
            .send(email)
            .await
            .map_err(|error| NotifyError::Smtp(error.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitex_core::render_test;

    fn notifier(from: &str, to: Vec<&str>) -> EmailNotifier {
        EmailNotifier::new(
            "smtp.ejemplo.com".into(),
            587,
            TlsMode::StartTls,
            from.into(),
            to.into_iter().map(str::to_owned).collect(),
            "alertas@ejemplo.com".into(),
            Some("secreto".into()),
        )
    }

    #[test]
    fn construye_mensaje_con_asunto_y_destinatarios() {
        let notifier = notifier("Monitex <alertas@ejemplo.com>", vec!["yo@ejemplo.com"]);
        let message = notifier.build_message(&render_test()).expect("mensaje");
        let raw = String::from_utf8_lossy(&message.formatted()).to_string();
        assert!(raw.contains("Subject:"));
        assert!(raw.contains("yo@ejemplo.com"));
        assert!(raw.contains("alertas@ejemplo.com"));
    }

    #[test]
    fn remitente_invalido_falla() {
        let notifier = notifier("no-es-email", vec!["yo@ejemplo.com"]);
        assert!(matches!(
            notifier.build_message(&render_test()),
            Err(NotifyError::Smtp(_))
        ));
    }

    #[test]
    fn debug_no_filtra_password() {
        let text = format!(
            "{:?}",
            notifier("alertas@ejemplo.com", vec!["yo@ejemplo.com"])
        );
        assert!(!text.contains("secreto"));
        assert!(text.contains("***"));
    }
}
