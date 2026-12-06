//! # monitex-notify
//!
//! Envío de alertas y cifrado de secretos.
//!
//! - [`Cipher`]: XChaCha20-Poly1305 con clave maestra (32 bytes, base64).
//! - [`Notifier`]: puerto de envío; implementaciones [`TelegramNotifier`] y
//!   [`EmailNotifier`].
//! - [`notifier_for`]: construye el notifier a partir de un canal + su secreto.
//!
//! Los secretos se cifran aquí y se guardan como BLOB (`secret_enc`); la API y
//! la CLI nunca devuelven el valor en claro. Ver
//! `docs/architecture/notifications.md`.

pub mod cipher;
pub mod email;
pub mod telegram;

pub use cipher::Cipher;
pub use email::EmailNotifier;
pub use telegram::TelegramNotifier;

use async_trait::async_trait;
use monitex_core::{Channel, ChannelConfig, ChannelSecret, RenderedMessage};

/// Errores de notificación.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotifyError {
    /// Falla de cifrado/descifrado o clave maestra inválida.
    #[error("cifrado: {0}")]
    Cipher(String),
    /// El canal no tiene secreto guardado.
    #[error("el canal no tiene secreto configurado")]
    MissingSecret,
    /// Configuración incoherente entre canal y secreto.
    #[error("configuración inválida: {0}")]
    InvalidConfig(String),
    /// Error de Telegram (distinto de rate limit).
    #[error("telegram: {0}")]
    Telegram(String),
    /// Telegram pidió esperar antes de reintentar.
    #[error("telegram rate limit: reintentar en {retry_after_s}s")]
    TelegramRateLimited {
        /// Segundos que pide Telegram.
        retry_after_s: u64,
    },
    /// Error de SMTP.
    #[error("smtp: {0}")]
    Smtp(String),
    /// Error de red al enviar.
    #[error("red: {0}")]
    Http(String),
    /// Canal no soportado todavía.
    #[error("canal no soportado: {0}")]
    Unsupported(String),
}

/// Envía un mensaje ya renderizado por un canal concreto.
#[async_trait]
pub trait Notifier: Send + Sync {
    /// Envía el mensaje.
    ///
    /// # Errores
    /// Devuelve [`NotifyError`] si el canal falla.
    async fn send(&self, message: &RenderedMessage) -> Result<(), NotifyError>;
}

/// Construye el notifier adecuado para un canal.
///
/// # Errores
/// Devuelve [`NotifyError::InvalidConfig`] si canal y secreto no encajan, o
/// [`NotifyError::Unsupported`] para canales que llegan en fases posteriores.
pub fn notifier_for(
    channel: &Channel,
    secret: &ChannelSecret,
) -> Result<Box<dyn Notifier>, NotifyError> {
    match (&channel.config, secret) {
        (ChannelConfig::Telegram { chat_id, silent }, ChannelSecret::Telegram { bot_token }) => {
            Ok(Box::new(TelegramNotifier::new(
                bot_token.clone(),
                chat_id.clone(),
                *silent,
            )))
        }
        (
            ChannelConfig::Email {
                host,
                port,
                tls,
                from,
                to,
                username,
            },
            ChannelSecret::Email { password },
        ) => Ok(Box::new(EmailNotifier::new(
            host.clone(),
            *port,
            *tls,
            from.clone(),
            to.clone(),
            username.clone(),
            password.clone(),
        ))),
        (ChannelConfig::Webhook { .. }, _) => {
            Err(NotifyError::Unsupported("webhook (F8)".to_owned()))
        }
        _ => Err(NotifyError::InvalidConfig(
            "el secreto no corresponde al tipo de canal".to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitex_core::ids::{AccountId, ChannelId};
    use monitex_core::{ChannelKind, TlsMode};

    fn channel(config: ChannelConfig) -> Channel {
        Channel {
            id: ChannelId::new(1),
            account_id: AccountId::new(1),
            name: "canal".into(),
            config,
            has_secret: true,
            enabled: true,
            created_at: 0,
        }
    }

    #[test]
    fn construye_notifier_telegram() {
        let channel = channel(ChannelConfig::Telegram {
            chat_id: "42".into(),
            silent: true,
        });
        let secret = ChannelSecret::Telegram {
            bot_token: "123:abc".into(),
        };
        assert!(notifier_for(&channel, &secret).is_ok());
        assert_eq!(channel.kind(), ChannelKind::Telegram);
    }

    #[test]
    fn secreto_que_no_encaja_falla() {
        let channel = channel(ChannelConfig::Telegram {
            chat_id: "42".into(),
            silent: false,
        });
        let secret = ChannelSecret::Email { password: None };
        assert!(matches!(
            notifier_for(&channel, &secret),
            Err(NotifyError::InvalidConfig(_))
        ));
    }

    #[test]
    fn webhook_es_no_soportado() {
        let channel = channel(ChannelConfig::Webhook {
            url: "https://x.dev".into(),
        });
        let secret = ChannelSecret::Webhook { secret: None };
        assert!(matches!(
            notifier_for(&channel, &secret),
            Err(NotifyError::Unsupported(_))
        ));
    }

    #[test]
    fn tls_modes_ida_y_vuelta() {
        for mode in [TlsMode::None, TlsMode::StartTls, TlsMode::Implicit] {
            assert_eq!(TlsMode::from_str_lossy(mode.as_str()), Some(mode));
        }
    }
}
