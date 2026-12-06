//! Canales de notificación: configuración y secretos.
//!
//! Separación deliberada: [`ChannelConfig`] es lo que se guarda en claro
//! (`config_json`) y [`ChannelSecret`] lo sensible, que se guarda cifrado en
//! `secret_enc`. Así un volcado de la tabla no filtra tokens.

use serde::{Deserialize, Serialize};

use crate::ids::{AccountId, ChannelId};
use crate::time::Timestamp;

/// Tipo de canal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    /// Bot de Telegram (Bot API).
    Telegram,
    /// Correo por SMTP.
    Email,
    /// Webhook genérico (F8).
    Webhook,
}

impl ChannelKind {
    /// Texto estable para BD/API.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Email => "email",
            Self::Webhook => "webhook",
        }
    }

    /// Parsea el valor guardado en BD.
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value {
            "telegram" => Some(Self::Telegram),
            "email" => Some(Self::Email),
            "webhook" => Some(Self::Webhook),
            _ => None,
        }
    }
}

impl std::fmt::Display for ChannelKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Modo TLS del SMTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    /// Sin TLS (solo red local).
    None,
    /// STARTTLS (normalmente puerto 587).
    StartTls,
    /// TLS implícito (normalmente puerto 465).
    Implicit,
}

impl TlsMode {
    /// Texto estable para BD/CLI.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::StartTls => "starttls",
            Self::Implicit => "implicit",
        }
    }

    /// Parsea el valor de la CLI.
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "starttls" => Some(Self::StartTls),
            "implicit" | "implicit_tls" => Some(Self::Implicit),
            _ => None,
        }
    }
}

/// Configuración no secreta de un canal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChannelConfig {
    /// Telegram: a qué chat y si suena.
    Telegram {
        /// Id del chat/grupo (puede ser negativo).
        chat_id: String,
        /// Enviar sin sonido.
        silent: bool,
    },
    /// Email: servidor SMTP y destinatarios.
    Email {
        /// Host SMTP.
        host: String,
        /// Puerto.
        port: u16,
        /// Modo TLS.
        tls: TlsMode,
        /// Remitente (`Servicio <alertas@dominio>` o `alertas@dominio`).
        from: String,
        /// Destinatarios.
        to: Vec<String>,
        /// Usuario SMTP (puede ir vacío para relay sin auth).
        username: String,
    },
    /// Webhook genérico (F8).
    Webhook {
        /// URL destino.
        url: String,
    },
}

impl ChannelConfig {
    /// Tipo de canal que representa.
    pub const fn kind(&self) -> ChannelKind {
        match self {
            Self::Telegram { .. } => ChannelKind::Telegram,
            Self::Email { .. } => ChannelKind::Email,
            Self::Webhook { .. } => ChannelKind::Webhook,
        }
    }
}

/// Datos sensibles de un canal. Se serializa y cifra antes de tocar la BD.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChannelSecret {
    /// Token del bot de Telegram.
    Telegram {
        /// Token de BotFather.
        bot_token: String,
    },
    /// Contraseña SMTP (opcional en relays locales).
    Email {
        /// Contraseña o app-password.
        password: Option<String>,
    },
    /// Secreto compartido del webhook (F8).
    Webhook {
        /// Clave para firmar HMAC.
        secret: Option<String>,
    },
}

// Nunca imprimir credenciales en logs.
impl std::fmt::Debug for ChannelSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Telegram { .. } => f
                .debug_struct("ChannelSecret::Telegram")
                .field("bot_token", &"***")
                .finish(),
            Self::Email { .. } => f
                .debug_struct("ChannelSecret::Email")
                .field("password", &"***")
                .finish(),
            Self::Webhook { .. } => f
                .debug_struct("ChannelSecret::Webhook")
                .field("secret", &"***")
                .finish(),
        }
    }
}

impl ChannelSecret {
    /// Valida que el secreto tenga forma coherente.
    ///
    /// # Errores
    /// Devuelve [`SecretValidationError`] si falta o está mal formado.
    pub fn validate(&self) -> Result<(), SecretValidationError> {
        match self {
            Self::Telegram { bot_token } => {
                let trimmed = bot_token.trim();
                if trimmed.is_empty() || !trimmed.contains(':') {
                    return Err(SecretValidationError::InvalidBotToken);
                }
            }
            Self::Email { .. } | Self::Webhook { .. } => {}
        }
        Ok(())
    }
}

/// Errores de validación de un secreto.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretValidationError {
    /// El token no parece de BotFather (`123456:ABC...`).
    #[error("bot_token inválido: se esperaba el formato 123456:ABC-DEF...")]
    InvalidBotToken,
}

/// Canal persistido (sin secretos).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    /// Identificador.
    pub id: ChannelId,
    /// Cuenta dueña.
    pub account_id: AccountId,
    /// Nombre visible.
    pub name: String,
    /// Configuración no secreta.
    pub config: ChannelConfig,
    /// ¿Tiene secreto guardado?
    pub has_secret: bool,
    /// ¿Activo?
    pub enabled: bool,
    /// Creación.
    pub created_at: Timestamp,
}

impl Channel {
    /// Tipo de canal.
    pub const fn kind(&self) -> ChannelKind {
        self.config.kind()
    }
}

/// Datos para crear un canal (el secreto se cifra aparte).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewChannel {
    /// Cuenta dueña.
    pub account_id: AccountId,
    /// Nombre visible.
    pub name: String,
    /// Configuración no secreta.
    pub config: ChannelConfig,
}

/// Errores de validación de un canal.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChannelValidationError {
    /// Nombre vacío.
    #[error("el nombre del canal es obligatorio")]
    EmptyName,
    /// Nombre demasiado largo.
    #[error("el nombre no puede superar 120 caracteres")]
    NameTooLong,
    /// Falta el chat de Telegram.
    #[error("falta el chat_id de Telegram")]
    MissingChatId,
    /// Host SMTP vacío.
    #[error("falta el host SMTP")]
    MissingHost,
    /// Puerto SMTP inválido.
    #[error("puerto SMTP inválido (1-65535)")]
    InvalidPort,
    /// Remitente inválido.
    #[error("remitente inválido: se esperaba un email")]
    InvalidFrom,
    /// Sin destinatarios.
    #[error("hace falta al menos un destinatario")]
    MissingRecipients,
    /// Destinatario inválido.
    #[error("destinatario inválido: {0}")]
    InvalidRecipient(String),
    /// URL de webhook inválida.
    #[error("URL de webhook inválida (debe empezar por http:// o https://)")]
    InvalidWebhookUrl,
}

impl NewChannel {
    /// Valida la configuración del canal.
    ///
    /// # Errores
    /// Devuelve [`ChannelValidationError`] con el primer problema encontrado.
    pub fn validate(&self) -> Result<(), ChannelValidationError> {
        if self.name.trim().is_empty() {
            return Err(ChannelValidationError::EmptyName);
        }
        if self.name.chars().count() > 120 {
            return Err(ChannelValidationError::NameTooLong);
        }
        match &self.config {
            ChannelConfig::Telegram { chat_id, .. } => {
                if chat_id.trim().is_empty() {
                    return Err(ChannelValidationError::MissingChatId);
                }
            }
            ChannelConfig::Email {
                host,
                port,
                from,
                to,
                ..
            } => {
                if host.trim().is_empty() {
                    return Err(ChannelValidationError::MissingHost);
                }
                if *port == 0 {
                    return Err(ChannelValidationError::InvalidPort);
                }
                if !looks_like_email(from) {
                    return Err(ChannelValidationError::InvalidFrom);
                }
                if to.is_empty() {
                    return Err(ChannelValidationError::MissingRecipients);
                }
                for recipient in to {
                    if !looks_like_email(recipient) {
                        return Err(ChannelValidationError::InvalidRecipient(recipient.clone()));
                    }
                }
            }
            ChannelConfig::Webhook { url } => {
                let lowered = url.trim().to_ascii_lowercase();
                if !(lowered.starts_with("http://") || lowered.starts_with("https://")) {
                    return Err(ChannelValidationError::InvalidWebhookUrl);
                }
            }
        }
        Ok(())
    }
}

/// Validación laxa de email (suficiente para configuración; el SMTP decide).
fn looks_like_email(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.contains(['\r', '\n']) {
        return false;
    }
    // Acepta "Nombre <correo@dominio>" y "correo@dominio".
    let address = match trimmed.rsplit_once('<') {
        Some((_, rest)) => rest.trim_end_matches('>').trim(),
        None => trimmed,
    };
    if address.contains(' ') {
        return false;
    }
    match address.rsplit_once('@') {
        Some((user, domain)) => !user.is_empty() && !domain.is_empty() && domain.contains('.'),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn telegram_channel(chat_id: &str) -> NewChannel {
        NewChannel {
            account_id: AccountId::new(1),
            name: "Telegram alertas".into(),
            config: ChannelConfig::Telegram {
                chat_id: chat_id.into(),
                silent: false,
            },
        }
    }

    #[test]
    fn telegram_valido() {
        assert!(telegram_channel("-1001234567890").validate().is_ok());
        assert_eq!(
            telegram_channel("  ").validate(),
            Err(ChannelValidationError::MissingChatId)
        );
    }

    #[test]
    fn email_valido() {
        let channel = NewChannel {
            account_id: AccountId::new(1),
            name: "Correo".into(),
            config: ChannelConfig::Email {
                host: "smtp.ejemplo.com".into(),
                port: 587,
                tls: TlsMode::StartTls,
                from: "Monitex <alertas@ejemplo.com>".into(),
                to: vec!["yo@ejemplo.com".into()],
                username: "alertas@ejemplo.com".into(),
            },
        };
        assert!(channel.validate().is_ok());
    }

    #[test]
    fn email_sin_destinatarios_falla() {
        let channel = NewChannel {
            account_id: AccountId::new(1),
            name: "Correo".into(),
            config: ChannelConfig::Email {
                host: "smtp.ejemplo.com".into(),
                port: 587,
                tls: TlsMode::StartTls,
                from: "alertas@ejemplo.com".into(),
                to: vec![],
                username: String::new(),
            },
        };
        assert_eq!(
            channel.validate(),
            Err(ChannelValidationError::MissingRecipients)
        );
    }

    #[test]
    fn secreto_telegram_valida_formato() {
        let bad = ChannelSecret::Telegram {
            bot_token: "abc".into(),
        };
        assert!(bad.validate().is_err());
        let good = ChannelSecret::Telegram {
            bot_token: "123456:ABC-def".into(),
        };
        assert!(good.validate().is_ok());
    }

    #[test]
    fn debug_de_secretos_no_filtra() {
        let secret = ChannelSecret::Telegram {
            bot_token: "123456:SUPERSECRETO".into(),
        };
        let text = format!("{secret:?}");
        assert!(!text.contains("SUPERSECRETO"));
        assert!(text.contains("***"));
    }
}
