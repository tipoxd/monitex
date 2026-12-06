//! Worker del outbox: envía notificaciones pendientes con reintentos.
//!
//! - Toma lotes de `notification_outbox` cuyo `next_attempt_at` ya venció.
//! - Descifra el secreto del canal, construye el notifier y envía.
//! - Reintentos con backoff; `retry_after` de Telegram manda sobre el backoff.
//! - Errores permanentes (token inválido, canal deshabilitado) descartan el
//!   aviso de inmediato para no reintentar en vano.
//!
//! Ver `docs/architecture/notifications.md`.

use std::time::Duration;

use monitex_core::channel::{Channel, ChannelSecret};
use monitex_core::notification::RenderedMessage;
use monitex_core::outbox::{MAX_ATTEMPTS, OutboxItem, retry_delay_ms};
use monitex_core::repo::Store;
use monitex_core::time::{Clock, SystemClock};
use monitex_notify::{Cipher, Notifier, NotifyError, notifier_for};

use crate::EngineError;

/// Tamaño del lote por pasada.
const BATCH: u32 = 20;
/// Cada cuánto revisa la cola `run_forever`.
const POLL: Duration = Duration::from_secs(2);

/// Construye notifiers a partir de canal y secreto. Inyectable para tests.
pub trait NotifierFactory: Send + Sync + Clone + 'static {
    /// Construye el notifier del canal.
    ///
    /// # Errores
    /// Devuelve [`NotifyError`] si la configuración no es válida.
    fn build(
        &self,
        channel: &Channel,
        secret: &ChannelSecret,
    ) -> Result<Box<dyn Notifier>, NotifyError>;
}

/// Fábrica real: usa los adaptadores de `monitex-notify`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultFactory;

impl NotifierFactory for DefaultFactory {
    fn build(
        &self,
        channel: &Channel,
        secret: &ChannelSecret,
    ) -> Result<Box<dyn Notifier>, NotifyError> {
        notifier_for(channel, secret)
    }
}

/// Procesa el outbox.
#[derive(Debug)]
pub struct OutboxWorker<
    S: Store,
    F: NotifierFactory = DefaultFactory,
    C: Clock + Clone = SystemClock,
> {
    store: S,
    cipher: Cipher,
    factory: F,
    clock: C,
}

impl<S: Store> OutboxWorker<S> {
    /// Worker con reloj del sistema y adaptadores reales.
    pub fn new(store: S, cipher: Cipher) -> Self {
        Self {
            store,
            cipher,
            factory: DefaultFactory,
            clock: SystemClock,
        }
    }
}

impl<S: Store, F: NotifierFactory, C: Clock + Clone> OutboxWorker<S, F, C> {
    /// Worker con piezas inyectadas (tests, proxies).
    pub fn with_parts(store: S, cipher: Cipher, factory: F, clock: C) -> Self {
        Self {
            store,
            cipher,
            factory,
            clock,
        }
    }

    /// Envía todas las notificaciones vencidas y devuelve cuántas se enviaron.
    ///
    /// # Errores
    /// Devuelve [`EngineError`] si falla la persistencia.
    pub async fn dispatch_due(&self) -> Result<usize, EngineError> {
        let now = self.clock.now();
        let items = self.store.due_notifications(now, BATCH).await?;
        let mut sent = 0;
        for item in items {
            match self.try_send(&item).await {
                Ok(()) => {
                    self.store
                        .mark_notification_sent(item.id, self.clock.now())
                        .await?;
                    sent += 1;
                }
                Err(error) => self.handle_failure(&item, &error).await?,
            }
        }
        Ok(sent)
    }

    /// Bucle infinito de envío (se cancela con `tokio::select!`).
    pub async fn run_forever(&self) -> ! {
        loop {
            match self.dispatch_due().await {
                Ok(0) => {}
                Ok(sent) => tracing::info!(enviadas = sent, "notificaciones entregadas"),
                Err(error) => tracing::error!(%error, "error procesando el outbox"),
            }
            tokio::time::sleep(POLL).await;
        }
    }

    /// Envía una notificación pendiente instrumentando métricas Prometheus.
    ///
    /// La etiqueta `channel` se deriva del [`Channel`] cargado (tipos acotados:
    /// telegram/email/webhook); nunca se usan ids, correos ni tokens.
    async fn try_send(&self, item: &OutboxItem) -> Result<(), NotifyError> {
        let channel = self
            .store
            .channel(item.channel_id)
            .await
            .map_err(|error| NotifyError::InvalidConfig(format!("canal: {error}")))?;
        let channel_kind = channel_label(&channel);

        let started = std::time::Instant::now();
        let result = self.send_with_channel(&channel, item).await;
        let elapsed = started.elapsed().as_secs_f64();

        match &result {
            Ok(()) => {
                metrics::counter!(
                    "monitex_notifications_total",
                    "channel" => channel_kind,
                    "outcome" => "success"
                )
                .increment(1);
            }
            Err(_) => {
                metrics::counter!(
                    "monitex_notifications_total",
                    "channel" => channel_kind,
                    "outcome" => "failure"
                )
                .increment(1);
                metrics::counter!("monitex_notifications_failed_total", "channel" => channel_kind)
                    .increment(1);
            }
        }
        metrics::histogram!(
            "monitex_notification_duration_seconds",
            "channel" => channel_kind
        )
        .record(elapsed);

        result
    }

    async fn send_with_channel(
        &self,
        channel: &Channel,
        item: &OutboxItem,
    ) -> Result<(), NotifyError> {
        if !channel.enabled {
            return Err(NotifyError::InvalidConfig("canal deshabilitado".to_owned()));
        }
        let secret_enc = self
            .store
            .channel_secret(item.channel_id)
            .await
            .map_err(|error| NotifyError::InvalidConfig(format!("secreto: {error}")))?
            .ok_or(NotifyError::MissingSecret)?;
        let plaintext = self.cipher.decrypt(&secret_enc)?;
        let secret: ChannelSecret = serde_json::from_slice(&plaintext)
            .map_err(|error| NotifyError::Cipher(format!("secreto corrupto: {error}")))?;
        let notifier = self.factory.build(channel, &secret)?;
        let message: RenderedMessage = serde_json::from_str(&item.payload_json)
            .map_err(|error| NotifyError::Cipher(format!("payload inválido: {error}")))?;
        notifier.send(&message).await
    }

    async fn handle_failure(
        &self,
        item: &OutboxItem,
        error: &NotifyError,
    ) -> Result<(), EngineError> {
        let attempts = item.attempts + 1;
        let error_text = error.to_string();
        let permanent = matches!(
            error,
            NotifyError::Telegram(_)
                | NotifyError::InvalidConfig(_)
                | NotifyError::Unsupported(_)
                | NotifyError::MissingSecret
        );
        if permanent || attempts >= MAX_ATTEMPTS {
            self.store
                .mark_notification_dead(item.id, &error_text)
                .await?;
            tracing::error!(
                outbox = item.id,
                canal = item.channel_id.as_i64(),
                intentos = attempts,
                %error_text,
                "notificación descartada"
            );
            return Ok(());
        }
        let delay = match error {
            NotifyError::TelegramRateLimited { retry_after_s } => i64::try_from(*retry_after_s)
                .unwrap_or(30)
                .saturating_mul(1_000),
            _ => retry_delay_ms(attempts),
        };
        let next_attempt_at = self.clock.now() + delay;
        self.store
            .mark_notification_failed(item.id, attempts, next_attempt_at, &error_text)
            .await?;
        tracing::warn!(
            outbox = item.id,
            canal = item.channel_id.as_i64(),
            intentos = attempts,
            reintento_en_ms = delay,
            %error_text,
            "envío fallido; se reintentará"
        );
        Ok(())
    }
}

/// Etiqueta `channel` de las métricas a partir del canal cargado.
///
/// Solo devuelve valores acotados por el tipo de canal (`telegram`, `email`,
/// `webhook`); nunca ids, correos ni tokens.
fn channel_label(channel: &Channel) -> &'static str {
    channel.config.kind().as_str()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use monitex_core::channel::{ChannelConfig, NewChannel, TlsMode};
    use monitex_core::incident::{IncidentEvent, IncidentEventKind};
    use monitex_core::monitor::{HttpMethod, MonitorKind, NewMonitor};
    use monitex_core::notification::{RenderedMessage, render_test};
    use monitex_core::project::NewProject;
    use monitex_store::SqliteStore;

    use super::*;

    #[derive(Debug, Clone, Default)]
    struct RecordingFactory {
        sent: Arc<Mutex<Vec<RenderedMessage>>>,
        failure: Arc<Mutex<Option<NotifyError>>>,
    }

    impl NotifierFactory for RecordingFactory {
        fn build(
            &self,
            _channel: &Channel,
            _secret: &ChannelSecret,
        ) -> Result<Box<dyn Notifier>, NotifyError> {
            Ok(Box::new(RecordingNotifier {
                sent: self.sent.clone(),
                failure: self.failure.clone(),
            }))
        }
    }

    struct RecordingNotifier {
        sent: Arc<Mutex<Vec<RenderedMessage>>>,
        failure: Arc<Mutex<Option<NotifyError>>>,
    }

    #[async_trait]
    impl Notifier for RecordingNotifier {
        async fn send(&self, message: &RenderedMessage) -> Result<(), NotifyError> {
            if let Some(error) = self.failure.lock().expect("lock").clone() {
                return Err(error);
            }
            self.sent.lock().expect("lock").push(message.clone());
            Ok(())
        }
    }

    #[derive(Debug, Clone, Copy)]
    struct FixedClock(i64);

    impl Clock for FixedClock {
        fn now(&self) -> i64 {
            self.0
        }
    }

    struct Fixture {
        store: SqliteStore,
        channel_id: monitex_core::ids::ChannelId,
        cipher: Cipher,
        clock: FixedClock,
    }

    async fn fixture() -> Fixture {
        let store = SqliteStore::open_in_memory().await.expect("store");
        store.migrate().await.expect("migrate");
        let account = store.bootstrap().await.expect("account");
        let project = store
            .create_project(&NewProject {
                account_id: account.id,
                name: "APIs".into(),
                slug: "apis".into(),
                color: None,
            })
            .await
            .expect("project");
        let monitor = store
            .create_monitor(&NewMonitor {
                account_id: account.id,
                project_id: project.id,
                name: "api".into(),
                kind: MonitorKind::Http,
                target: "https://api.ejemplo.com".into(),
                method: HttpMethod::Get,
                headers: vec![],
                expected_status: None,
                keyword: None,
                interval_s: 60,
                timeout_ms: 10_000,
                retries_down: 3,
                retries_up: 2,
                enabled: true,
            })
            .await
            .expect("monitor");

        let cipher = Cipher::from_key_bytes(&[42_u8; 32]).expect("cipher");
        let secret = ChannelSecret::Telegram {
            bot_token: "123:abc".into(),
        };
        let secret_enc = cipher
            .encrypt(&serde_json::to_vec(&secret).expect("json"))
            .expect("encrypt");
        let channel = store
            .create_channel(
                &NewChannel {
                    account_id: account.id,
                    name: "Telegram".into(),
                    config: ChannelConfig::Telegram {
                        chat_id: "42".into(),
                        silent: false,
                    },
                },
                Some(&secret_enc),
            )
            .await
            .expect("channel");
        store
            .link_channel(monitor.id, channel.id)
            .await
            .expect("link");

        let incident = store
            .insert_incident(monitor.id, None, 1_000)
            .await
            .expect("incident");
        let event = store
            .insert_event(
                incident.id,
                &IncidentEvent {
                    kind: IncidentEventKind::Opened,
                    message: None,
                    created_at: 1_000,
                },
            )
            .await
            .expect("event");
        let payload = serde_json::to_string(&render_test()).expect("payload");
        store
            .enqueue_notification(account.id, event, channel.id, &payload, 1_000)
            .await
            .expect("enqueue");

        Fixture {
            store,
            channel_id: channel.id,
            cipher,
            clock: FixedClock(2_000),
        }
    }

    #[tokio::test]
    async fn envia_y_marca_enviada() {
        let fixture = fixture().await;
        let factory = RecordingFactory::default();
        let worker = OutboxWorker::with_parts(
            fixture.store.clone(),
            fixture.cipher.clone(),
            factory.clone(),
            fixture.clock,
        );
        let sent = worker.dispatch_due().await.expect("dispatch");
        assert_eq!(sent, 1);
        assert_eq!(factory.sent.lock().unwrap().len(), 1);

        let account = fixture.store.bootstrap().await.unwrap();
        let entries = fixture.store.outbox_entries(account.id, 10).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, monitex_core::OutboxStatus::Sent);
        assert!(entries[0].last_error.is_none());
    }

    #[tokio::test]
    async fn error_transitorio_reprograma() {
        let fixture = fixture().await;
        let factory = RecordingFactory::default();
        *factory.failure.lock().unwrap() = Some(NotifyError::Http("conexión rechazada".into()));
        let worker = OutboxWorker::with_parts(
            fixture.store.clone(),
            fixture.cipher.clone(),
            factory,
            fixture.clock,
        );
        let sent = worker.dispatch_due().await.expect("dispatch");
        assert_eq!(sent, 0);

        let account = fixture.store.bootstrap().await.unwrap();
        let entries = fixture.store.outbox_entries(account.id, 10).await.unwrap();
        assert_eq!(entries[0].status, monitex_core::OutboxStatus::Pending);
        assert_eq!(entries[0].attempts, 1);
        assert_eq!(entries[0].next_attempt_at, 2_000 + 30_000);
        assert!(entries[0].last_error.is_some());
        // Ya no está vencida; sí lo estará 30 s después.
        assert!(
            fixture
                .store
                .due_notifications(2_000, 10)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fixture
                .store
                .due_notifications(32_000, 10)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(fixture.channel_id.as_i64(), 1);
    }

    #[tokio::test]
    async fn error_permanente_descarta() {
        let fixture = fixture().await;
        let factory = RecordingFactory::default();
        *factory.failure.lock().unwrap() = Some(NotifyError::Telegram("401: Unauthorized".into()));
        let worker = OutboxWorker::with_parts(
            fixture.store.clone(),
            fixture.cipher.clone(),
            factory,
            fixture.clock,
        );
        worker.dispatch_due().await.expect("dispatch");

        let account = fixture.store.bootstrap().await.unwrap();
        let entries = fixture.store.outbox_entries(account.id, 10).await.unwrap();
        assert_eq!(entries[0].status, monitex_core::OutboxStatus::Failed);
        assert!(entries[0].last_error.as_deref().unwrap().contains("401"));
    }

    #[tokio::test]
    async fn rate_limit_usa_retry_after() {
        let fixture = fixture().await;
        let factory = RecordingFactory::default();
        *factory.failure.lock().unwrap() =
            Some(NotifyError::TelegramRateLimited { retry_after_s: 7 });
        let worker = OutboxWorker::with_parts(
            fixture.store.clone(),
            fixture.cipher.clone(),
            factory,
            fixture.clock,
        );
        worker.dispatch_due().await.expect("dispatch");

        let account = fixture.store.bootstrap().await.unwrap();
        let entries = fixture.store.outbox_entries(account.id, 10).await.unwrap();
        assert_eq!(entries[0].status, monitex_core::OutboxStatus::Pending);
        assert_eq!(entries[0].next_attempt_at, 2_000 + 7_000);
    }

    fn channel_with(config: ChannelConfig) -> Channel {
        Channel {
            id: monitex_core::ids::ChannelId::new(1),
            account_id: monitex_core::ids::AccountId::new(1),
            name: "prueba".into(),
            config,
            has_secret: true,
            enabled: true,
            created_at: 0,
        }
    }

    #[test]
    fn etiqueta_de_canal_esta_acotada() {
        let telegram = channel_with(ChannelConfig::Telegram {
            chat_id: "42".into(),
            silent: false,
        });
        assert_eq!(channel_label(&telegram), "telegram");

        let email = channel_with(ChannelConfig::Email {
            host: "smtp.ejemplo.com".into(),
            port: 587,
            tls: TlsMode::StartTls,
            from: "alertas@ejemplo.com".into(),
            to: vec!["yo@ejemplo.com".into()],
            username: "alertas@ejemplo.com".into(),
        });
        assert_eq!(channel_label(&email), "email");

        let webhook = channel_with(ChannelConfig::Webhook {
            url: "https://ejemplo.com/hook".into(),
        });
        assert_eq!(channel_label(&webhook), "webhook");
    }
}
