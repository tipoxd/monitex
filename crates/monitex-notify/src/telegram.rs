//! Canal Telegram (Bot API).
//!
//! El token se toma del secreto cifrado del canal; aquí nunca se escribe en
//! logs. `MONITEX_TELEGRAM_API_BASE` permite apuntar a un proxy/mock (tests o
//! redes restringidas).

use async_trait::async_trait;
use monitex_core::RenderedMessage;
use serde_json::Value;

use crate::{Notifier, NotifyError};

/// Base de la Bot API (se puede sobreescribir con `MONITEX_TELEGRAM_API_BASE`).
pub const DEFAULT_API_BASE: &str = "https://api.telegram.org";

/// Notifier de Telegram.
pub struct TelegramNotifier {
    client: reqwest::Client,
    bot_token: String,
    chat_id: String,
    silent: bool,
    api_base: String,
}

impl std::fmt::Debug for TelegramNotifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramNotifier")
            .field("bot_token", &"***")
            .field("chat_id", &self.chat_id)
            .field("silent", &self.silent)
            .field("api_base", &self.api_base)
            .finish()
    }
}

impl TelegramNotifier {
    /// Crea el notifier con la API oficial (o la de `MONITEX_TELEGRAM_API_BASE`).
    pub fn new(bot_token: impl Into<String>, chat_id: impl Into<String>, silent: bool) -> Self {
        let api_base = std::env::var("MONITEX_TELEGRAM_API_BASE")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE.to_owned());
        Self::with_api_base(bot_token, chat_id, silent, api_base)
    }

    /// Crea el notifier apuntando a una base concreta (tests, proxy).
    pub fn with_api_base(
        bot_token: impl Into<String>,
        chat_id: impl Into<String>,
        silent: bool,
        api_base: impl Into<String>,
    ) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .unwrap_or_default(),
            bot_token: bot_token.into(),
            chat_id: chat_id.into(),
            silent,
            api_base: api_base.into(),
        }
    }

    fn endpoint(&self) -> String {
        format!(
            "{}/bot{}/sendMessage",
            self.api_base.trim_end_matches('/'),
            self.bot_token
        )
    }
}

#[async_trait]
impl Notifier for TelegramNotifier {
    async fn send(&self, message: &RenderedMessage) -> Result<(), NotifyError> {
        let payload = serde_json::json!({
            "chat_id": self.chat_id,
            "text": message.for_telegram(),
            "disable_notification": self.silent,
        });
        let response = self
            .client
            .post(self.endpoint())
            .json(&payload)
            .send()
            .await
            .map_err(|error| NotifyError::Http(error.to_string()))?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);

        if status.is_success() && body.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            return Ok(());
        }
        if status.as_u16() == 429 {
            let retry_after_s = body
                .pointer("/parameters/retry_after")
                .and_then(Value::as_u64)
                .unwrap_or(30);
            return Err(NotifyError::TelegramRateLimited { retry_after_s });
        }
        let description = body
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("error desconocido");
        Err(NotifyError::Telegram(format!("{status}: {description}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitex_core::render_test;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_json(status: u16, body: &'static str) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buffer = [0_u8; 4096];
            let _ = socket.read(&mut buffer).await;
            let response = format!(
                "HTTP/1.1 {status} Test\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        });
        port
    }

    #[tokio::test]
    async fn envia_y_respeta_ok() {
        let port = serve_json(200, r#"{"ok":true,"result":{}}"#).await;
        let notifier = TelegramNotifier::with_api_base(
            "123:abc",
            "-100123",
            false,
            format!("http://127.0.0.1:{port}"),
        );
        notifier.send(&render_test()).await.expect("enviar");
    }

    #[tokio::test]
    async fn rate_limit_expone_retry_after() {
        let port = serve_json(
            429,
            r#"{"ok":false,"error_code":429,"description":"Too Many Requests","parameters":{"retry_after":7}}"#,
        )
        .await;
        let notifier = TelegramNotifier::with_api_base(
            "123:abc",
            "42",
            false,
            format!("http://127.0.0.1:{port}"),
        );
        let error = notifier.send(&render_test()).await.expect_err("429");
        assert_eq!(error, NotifyError::TelegramRateLimited { retry_after_s: 7 });
    }

    #[tokio::test]
    async fn token_invalido_es_error_permanente() {
        let port = serve_json(
            401,
            r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#,
        )
        .await;
        let notifier = TelegramNotifier::with_api_base(
            "mal:token",
            "42",
            false,
            format!("http://127.0.0.1:{port}"),
        );
        let error = notifier.send(&render_test()).await.expect_err("401");
        assert!(matches!(error, NotifyError::Telegram(_)));
    }

    #[test]
    fn debug_no_filtra_token() {
        let notifier = TelegramNotifier::with_api_base("123:SUPER", "42", true, "http://x");
        let text = format!("{notifier:?}");
        assert!(!text.contains("SUPER"));
        assert!(text.contains("***"));
    }
}
