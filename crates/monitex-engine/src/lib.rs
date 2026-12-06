//! # monitex-engine
//!
//! Motor de chequeos: ejecuta probes, persiste resultados y aplica la máquina
//! de incidentes del dominio.
//!
//! - [`Probe`]: puerto de ejecución (HTTP, TCP); inyectable para tests.
//! - [`Engine`]: orquesta probe → store → [`monitex_core::decide`].
//! - [`Engine::run_forever`]: scheduler 24/7 con jitter y concurrencia limitada.
//!
//! Diseño y reglas: `docs/architecture/engine.md`.

pub mod favicon;
pub mod probe;

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use monitex_core::check::{CheckResult, ErrorKind};
use monitex_core::ids::{EventId, MonitorId};
use monitex_core::incident::{IncidentEvent, IncidentEventKind, Transition, decide};
use monitex_core::monitor::{Monitor, MonitorKind};
use monitex_core::notification::{
    REMINDER_MINUTES_DEFAULT, RenderedMessage, render_incident_opened, render_incident_resolved,
    render_reminder,
};
use monitex_core::repo::{MonitorFilter, StorageError, Store};
use monitex_core::time::{Clock, Timestamp};
use tokio::sync::Semaphore;

pub mod outbox;
pub use outbox::{DefaultFactory, NotifierFactory, OutboxWorker};
pub use probe::{Probe, Probes};

/// Errores del motor.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Falla de persistencia.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Falla al preparar/enviar una notificación.
    #[error(transparent)]
    Notify(#[from] monitex_notify::NotifyError),
    /// Payload de notificación inválido en el outbox.
    #[error("payload inválido: {0}")]
    Payload(String),
}

/// Chequeos simultáneos máximos en `run_forever`.
const MAX_IN_FLIGHT: usize = 32;
/// Cada cuánto se recargan monitores/proyectos en `run_forever`.
const REFRESH_MS: Timestamp = 60_000;
/// Retraso (ms) a partir del cual un tick del scheduler cuenta como perdido.
const MISSED_TICK_MS: Timestamp = 5_000;

/// Resultado de un chequeo, listo para mostrar/loguear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    /// Monitor chequeado.
    pub monitor_id: MonitorId,
    /// Nombre del monitor.
    pub name: String,
    /// ¿OK?
    pub ok: bool,
    /// Latencia.
    pub latency_ms: u32,
    /// Status HTTP.
    pub status_code: Option<u16>,
    /// Fallo clasificado.
    pub error: Option<ErrorKind>,
    /// Transición de incidente provocada.
    pub transition: Transition,
}

/// Motor de chequeos.
#[derive(Debug, Clone)]
pub struct Engine<S: Store, P: Probe, C: Clock> {
    store: S,
    probe: P,
    clock: C,
    reminder_minutes: u32,
    fetch_icons: bool,
    icon_attempts: Arc<std::sync::Mutex<HashMap<i64, std::time::Instant>>>,
}

impl<S: Store, P: Probe + 'static, C: Clock + Clone + 'static> Engine<S, P, C> {
    /// Crea un motor con almacenamiento, probe y reloj.
    pub fn new(store: S, probe: P, clock: C) -> Self {
        Self {
            store,
            probe,
            clock,
            reminder_minutes: REMINDER_MINUTES_DEFAULT,
            fetch_icons: true,
            icon_attempts: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    /// Activa o desactiva la descarga de favicons (los tests la desactivan).
    pub fn with_icons(mut self, enabled: bool) -> Self {
        self.fetch_icons = enabled;
        self
    }

    /// Cambia los minutos entre recordatorios de una caída abierta.
    pub fn with_reminder_minutes(mut self, minutes: u32) -> Self {
        self.reminder_minutes = minutes.max(1);
        self
    }

    /// Acceso al almacenamiento (para la CLI y tests).
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Monitores que este motor puede ejecutar hoy.
    ///
    /// Los `heartbeat` necesitan la API (F3), así que se excluyen para no
    /// generar falsos incidentes.
    pub async fn list_checkable(&self) -> Result<Vec<Monitor>, EngineError> {
        let mut monitors = self.store.list_monitors(&MonitorFilter::enabled()).await?;
        monitors.retain(|monitor| monitor.kind != MonitorKind::Heartbeat);
        Ok(monitors)
    }

    /// Ejecuta un chequeo de un monitor y persiste el resultado.
    ///
    /// Instrumenta métricas Prometheus desde el inicio hasta el resultado: gauge
    /// de inflight, histograma de duración y contadores por `kind`/`outcome`,
    /// incluso si el probe falla o el motor devuelve error (no hay `?` antes de
    /// registrar).
    ///
    /// # Errores
    /// Devuelve [`EngineError::Storage`] si no se puede persistir.
    pub async fn check_monitor(&self, monitor: &Monitor) -> Result<CheckReport, EngineError> {
        let kind = check_kind_label(monitor);
        let started = std::time::Instant::now();
        let inflight = InflightGuard::new(kind);

        let result = self.check_monitor_inner(monitor).await;

        drop(inflight);
        metrics::histogram!("monitex_check_duration_seconds", "kind" => kind)
            .record(started.elapsed().as_secs_f64());

        let outcome = match &result {
            Ok(report) => outcome_label(report.ok, report.error),
            Err(error) => engine_error_outcome_label(error),
        };
        metrics::counter!(
            "monitex_checks_total",
            "kind" => kind,
            "outcome" => outcome
        )
        .increment(1);
        if outcome == "timeout" {
            metrics::counter!("monitex_check_timeouts_total", "kind" => kind).increment(1);
        }

        result
    }

    /// Cuerpo real del chequeo, separado para medir todo el trabajo en
    /// [`Engine::check_monitor`] sin instrumentación intermedia.
    async fn check_monitor_inner(&self, monitor: &Monitor) -> Result<CheckReport, EngineError> {
        let checked_at = self.clock.now();
        let outcome = self.probe.check(monitor).await;
        let result = CheckResult {
            monitor_id: monitor.id,
            checked_at,
            ok: outcome.ok,
            latency_ms: outcome.latency_ms,
            status_code: outcome.status_code,
            error_kind: outcome.error,
            tls_days: None,
        };
        self.store.insert_check(&result).await?;

        let recent = self.store.recent_checks(monitor.id, 10).await?;
        let open = self.store.find_open_incident(monitor.id).await?;
        let transition = decide(monitor, open.as_ref(), &recent, checked_at);

        match &transition {
            Transition::Open { cause } => {
                let incident = self
                    .store
                    .insert_incident(monitor.id, *cause, checked_at)
                    .await?;
                let event = self
                    .store
                    .insert_event(
                        incident.id,
                        &IncidentEvent {
                            kind: IncidentEventKind::Opened,
                            message: None,
                            created_at: checked_at,
                        },
                    )
                    .await?;
                tracing::warn!(
                    monitor = %monitor.name,
                    incident = %incident.id,
                    cause = %cause.map(ErrorKind::as_str).unwrap_or("desconocido"),
                    "incidente abierto"
                );
                let project_name = self.project_name(monitor).await;
                let message = render_incident_opened(
                    &monitor.name,
                    &project_name,
                    &monitor.target,
                    *cause,
                    checked_at,
                );
                self.enqueue_for_event(monitor, &message, event).await?;
            }
            Transition::Resolve { failed_for_ms } => {
                if let Some(incident) = &open {
                    self.store.resolve_incident(incident.id, checked_at).await?;
                    let event = self
                        .store
                        .insert_event(
                            incident.id,
                            &IncidentEvent {
                                kind: IncidentEventKind::Resolved,
                                message: None,
                                created_at: checked_at,
                            },
                        )
                        .await?;
                    tracing::info!(
                        monitor = %monitor.name,
                        incident = %incident.id,
                        duracion = %monitex_core::format_duration_ms(*failed_for_ms),
                        "incidente resuelto"
                    );
                    let project_name = self.project_name(monitor).await;
                    let message = render_incident_resolved(
                        &monitor.name,
                        &project_name,
                        &monitor.target,
                        incident.cause,
                        *failed_for_ms,
                    );
                    self.enqueue_for_event(monitor, &message, event).await?;
                }
            }
            Transition::NoChange => {}
        }

        self.maybe_remind(monitor, checked_at).await?;
        if result.ok {
            self.maybe_fetch_icon(monitor).await;
        }

        Ok(CheckReport {
            monitor_id: monitor.id,
            name: monitor.name.clone(),
            ok: result.ok,
            latency_ms: result.latency_ms,
            status_code: result.status_code,
            error: result.error_kind,
            transition,
        })
    }

    /// Descarga el favicon una vez si el monitor aún no tiene icono.
    ///
    /// Reintenta como mucho una vez por hora y monitor.
    async fn maybe_fetch_icon(&self, monitor: &Monitor) {
        if !self.fetch_icons {
            return;
        }
        let due = {
            let mut attempts = self
                .icon_attempts
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let now = std::time::Instant::now();
            match attempts.get(&monitor.id.as_i64()) {
                Some(last) if now.duration_since(*last) < Duration::from_secs(3600) => false,
                _ => {
                    attempts.insert(monitor.id.as_i64(), now);
                    true
                }
            }
        };
        if !due {
            return;
        }
        match self.store.monitor_icon(monitor.id).await {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(monitor = %monitor.name, %error, "no se pudo leer el icono");
                return;
            }
        }
        let Some(png) = favicon::fetch(monitor).await else {
            return;
        };
        let fetched_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        if let Err(error) = self
            .store
            .set_monitor_icon(monitor.id, &png, fetched_at)
            .await
        {
            tracing::warn!(monitor = %monitor.name, %error, "no se pudo guardar el icono");
        } else {
            tracing::info!(monitor = %monitor.name, "icono guardado");
        }
    }

    /// Nombre del proyecto para los mensajes ("—" si no se puede leer).
    async fn project_name(&self, monitor: &Monitor) -> String {
        match self.store.project(monitor.project_id).await {
            Ok(project) => project.name,
            Err(error) => {
                tracing::debug!(%error, monitor = %monitor.id, "no se pudo leer el proyecto");
                "—".to_owned()
            }
        }
    }

    /// Encola el mensaje para todos los canales asociados al monitor.
    async fn enqueue_for_event(
        &self,
        monitor: &Monitor,
        message: &RenderedMessage,
        event: EventId,
    ) -> Result<(), EngineError> {
        let channels = self.store.channels_for_monitor(monitor.id).await?;
        if channels.is_empty() {
            tracing::debug!(monitor = %monitor.name, "sin canales: no se encola notificación");
            return Ok(());
        }
        let channel_count = channels.len();
        let payload = serde_json::to_string(message)
            .map_err(|error| EngineError::Payload(error.to_string()))?;
        let now = self.clock.now();
        for channel in channels {
            self.store
                .enqueue_notification(monitor.account_id, event, channel, &payload, now)
                .await?;
        }
        tracing::debug!(
            monitor = %monitor.name,
            canales = channel_count,
            "notificación encolada"
        );
        Ok(())
    }

    /// Encola un recordatorio si el incidente lleva abierto el tiempo mínimo.
    async fn maybe_remind(&self, monitor: &Monitor, now: Timestamp) -> Result<(), EngineError> {
        let Some(incident) = self.store.find_open_incident(monitor.id).await? else {
            return Ok(());
        };
        let channels = self.store.channels_for_monitor(monitor.id).await?;
        if channels.is_empty() {
            return Ok(());
        }
        let last = self
            .store
            .last_event_at(incident.id, IncidentEventKind::Reminded)
            .await?
            .unwrap_or(incident.started_at);
        let interval_ms = i64::from(self.reminder_minutes) * 60_000;
        if now - last < interval_ms {
            return Ok(());
        }
        let project_name = self.project_name(monitor).await;
        let failed_for_ms = (now - incident.started_at).max(0);
        let message = render_reminder(&monitor.name, &project_name, &monitor.target, failed_for_ms);
        let event = self
            .store
            .insert_event(
                incident.id,
                &IncidentEvent {
                    kind: IncidentEventKind::Reminded,
                    message: None,
                    created_at: now,
                },
            )
            .await?;
        tracing::info!(
            monitor = %monitor.name,
            incident = %incident.id,
            "recordatorio de caída encolado"
        );
        self.enqueue_for_event(monitor, &message, event).await
    }

    /// Un pase de chequeos secuencial sobre todos los monitores ejecutables.
    ///
    /// # Errores
    /// Devuelve [`EngineError`] si falla la persistencia.
    pub async fn run_once(&self) -> Result<Vec<CheckReport>, EngineError> {
        let mut reports = Vec::new();
        for monitor in self.list_checkable().await? {
            reports.push(self.check_monitor(&monitor).await?);
        }
        Ok(reports)
    }

    /// Bucle 24/7: agenda cada monitor según su intervalo.
    ///
    /// Usa un único scheduler (heap de próximos chequeos) con jitter inicial y
    /// un semáforo de concurrencia, tal como describe
    /// `docs/architecture/engine.md`.
    ///
    /// # Errores
    /// Devuelve [`EngineError`] si falla la carga inicial de monitores.
    pub async fn run_forever(&self) -> Result<(), EngineError> {
        let mut heap: BinaryHeap<Reverse<(Timestamp, i64)>> = BinaryHeap::new();
        let mut monitors: HashMap<i64, Monitor> = HashMap::new();
        let mut next_refresh: Timestamp = 0;
        let semaphore = Arc::new(Semaphore::new(MAX_IN_FLIGHT));

        loop {
            let now = self.clock.now();
            if now >= next_refresh {
                let latest = self.list_checkable().await?;
                let mut fresh = HashMap::new();
                for monitor in latest {
                    let id = monitor.id.as_i64();
                    if !monitors.contains_key(&id) {
                        heap.push(Reverse((now + jitter_ms(&monitor, now), id)));
                    }
                    fresh.insert(id, monitor);
                }
                monitors = fresh;
                metrics::gauge!("monitex_scheduler_monitors").set(monitors.len() as f64);
                next_refresh = now + REFRESH_MS;
                tracing::debug!(monitores = monitors.len(), "agenda recargada");
            }

            let Some(&Reverse((due, id))) = heap.peek() else {
                tokio::time::sleep(Duration::from_millis(REFRESH_MS as u64)).await;
                continue;
            };

            if due > now {
                let wake = due.min(next_refresh);
                let wait_ms = (wake - now).max(1) as u64;
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                continue;
            }

            heap.pop();
            let Some(monitor) = monitors.get(&id).cloned() else {
                continue;
            };
            let delay_ms = (now - due).max(0);
            metrics::gauge!("monitex_scheduler_tick_delay_seconds").set(delay_ms as f64 / 1_000.0);
            if is_missed_tick(delay_ms) {
                metrics::counter!("monitex_scheduler_missed_ticks_total").increment(1);
            }
            let next_due = now + i64::from(monitor.interval_s) * 1_000;
            heap.push(Reverse((next_due, id)));

            let permit = match semaphore.clone().acquire_owned().await {
                Ok(permit) => permit,
                Err(_) => break,
            };
            let engine = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                match engine.check_monitor(&monitor).await {
                    Ok(report) => log_report(&report),
                    Err(error) => {
                        tracing::error!(monitor = %monitor.name, %error, "no se pudo registrar el chequeo");
                    }
                }
            });
        }
        Ok(())
    }
}

/// Etiqueta `kind` de las métricas de chequeo (cardinalidad acotada).
fn check_kind_label(monitor: &Monitor) -> &'static str {
    monitor.kind.as_str()
}

/// Etiqueta `outcome` a partir del resultado del probe.
fn outcome_label(ok: bool, error: Option<ErrorKind>) -> &'static str {
    if ok {
        return "success";
    }
    match error {
        Some(ErrorKind::Timeout) => "timeout",
        Some(ErrorKind::Connect) => "connect",
        Some(ErrorKind::Dns) => "dns",
        Some(ErrorKind::Tls) => "tls",
        Some(ErrorKind::InvalidTarget) => "invalid_target",
        Some(ErrorKind::Unsupported) => "unsupported",
        // `BadStatus`/`BodyMismatch` no tienen etiqueta propia en el contrato.
        Some(ErrorKind::BadStatus | ErrorKind::BodyMismatch) | None => "failure",
    }
}

/// Etiqueta `outcome` cuando el motor falla antes de producir un
/// [`CheckReport`] (persistencia, notificación o payload).
fn engine_error_outcome_label(error: &EngineError) -> &'static str {
    match error {
        EngineError::Storage(_) | EngineError::Notify(_) | EngineError::Payload(_) => "failure",
    }
}

/// ¿El tick llegó con más de [`MISSED_TICK_MS`] de retraso?
fn is_missed_tick(delay_ms: Timestamp) -> bool {
    delay_ms > MISSED_TICK_MS
}

/// Mantiene `monitex_checks_inflight` coherente incluso si el chequeo entra en
/// pánico (el `Drop` siempre decrementa).
struct InflightGuard {
    kind: &'static str,
}

impl InflightGuard {
    fn new(kind: &'static str) -> Self {
        metrics::gauge!("monitex_checks_inflight", "kind" => kind).increment(1.0);
        Self { kind }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        metrics::gauge!("monitex_checks_inflight", "kind" => self.kind).decrement(1.0);
    }
}

/// Jitter determinista (no criptográfico) para repartir chequeos.
fn jitter_ms(monitor: &Monitor, now: Timestamp) -> Timestamp {
    let interval_ms = i64::from(monitor.interval_s) * 1_000;
    let max = (interval_ms / 10).max(1) as u64;
    let seed = (now as u64) ^ (monitor.id.as_i64() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    i64::try_from(seed % max).unwrap_or(0)
}

fn log_report(report: &CheckReport) {
    if report.ok {
        tracing::info!(
            monitor = %report.name,
            id = %report.monitor_id,
            latency_ms = report.latency_ms,
            status = ?report.status_code,
            "chequeo OK"
        );
    } else {
        tracing::warn!(
            monitor = %report.name,
            id = %report.monitor_id,
            error = %report.error.map(ErrorKind::as_str).unwrap_or("desconocido"),
            "chequeo FALLIDO"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, Ordering};

    use monitex_core::channel::{ChannelConfig, NewChannel};
    use monitex_core::check::ProbeOutcome;
    use monitex_core::ids::AccountId;
    use monitex_core::incident::Transition;
    use monitex_core::monitor::{HttpMethod, NewMonitor};
    use monitex_core::notification::RenderedMessage;
    use monitex_core::plan::Plan;
    use monitex_core::project::NewProject;
    use monitex_core::time::Timestamp;
    use monitex_store::SqliteStore;

    #[derive(Debug, Clone, Default)]
    struct FakeClock {
        now: Arc<AtomicI64>,
    }

    impl FakeClock {
        fn new(start: Timestamp) -> Self {
            Self {
                now: Arc::new(AtomicI64::new(start)),
            }
        }

        fn advance(&self, millis: Timestamp) {
            self.now.fetch_add(millis, Ordering::SeqCst);
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Timestamp {
            self.now.load(Ordering::SeqCst)
        }
    }

    #[derive(Debug, Clone, Default)]
    struct ScriptedProbe {
        queue: Arc<Mutex<Vec<ProbeOutcome>>>,
    }

    impl ScriptedProbe {
        fn with(outcomes: Vec<ProbeOutcome>) -> Self {
            Self {
                queue: Arc::new(Mutex::new(outcomes)),
            }
        }
    }

    #[async_trait::async_trait]
    impl Probe for ScriptedProbe {
        async fn check(&self, _monitor: &Monitor) -> ProbeOutcome {
            let mut queue = self.queue.lock().expect("lock");
            if queue.is_empty() {
                ProbeOutcome::success(10, Some(200))
            } else {
                queue.remove(0)
            }
        }
    }

    async fn fixture() -> (
        SqliteStore,
        Monitor,
        FakeClock,
        Engine<SqliteStore, ScriptedProbe, FakeClock>,
    ) {
        fixture_with(vec![
            ProbeOutcome::failure(ErrorKind::Timeout, 500, None),
            ProbeOutcome::failure(ErrorKind::Connect, 400, None),
            ProbeOutcome::success(120, Some(200)),
        ])
        .await
    }

    async fn fixture_with(
        outcomes: Vec<ProbeOutcome>,
    ) -> (
        SqliteStore,
        Monitor,
        FakeClock,
        Engine<SqliteStore, ScriptedProbe, FakeClock>,
    ) {
        let store = SqliteStore::open_in_memory().await.expect("store");
        store.migrate().await.expect("migrate");
        let account = store.bootstrap().await.expect("account");
        let project = store
            .create_project(&NewProject {
                account_id: account.id,
                name: "APIs Laravel".into(),
                slug: "apis-laravel".into(),
                color: None,
            })
            .await
            .expect("project");
        let monitor = store
            .create_monitor(&NewMonitor {
                account_id: account.id,
                project_id: project.id,
                name: "api-pagos".into(),
                kind: MonitorKind::Http,
                target: "https://api.ejemplo.com/health".into(),
                method: HttpMethod::Get,
                headers: vec![],
                expected_status: Some(200),
                keyword: None,
                interval_s: 60,
                timeout_ms: 10_000,
                retries_down: 2,
                retries_up: 1,
                enabled: true,
            })
            .await
            .expect("monitor");
        let probe = ScriptedProbe::with(outcomes);
        let clock = FakeClock::new(1_000);
        let engine = Engine::new(store.clone(), probe, clock.clone()).with_icons(false);
        (store, monitor, clock, engine)
    }

    #[tokio::test]
    async fn abre_y_resuelve_incidente() {
        let (store, monitor, clock, engine) = fixture().await;

        let first = engine.check_monitor(&monitor).await.expect("check 1");
        assert!(!first.ok);
        assert_eq!(first.transition, Transition::NoChange);
        assert!(
            store
                .find_open_incident(monitor.id)
                .await
                .unwrap()
                .is_none()
        );

        let second = engine.check_monitor(&monitor).await.expect("check 2");
        assert!(matches!(second.transition, Transition::Open { .. }));

        let open = store
            .find_open_incident(monitor.id)
            .await
            .unwrap()
            .expect("incidente abierto");
        assert_eq!(open.cause, Some(ErrorKind::Connect));

        clock.advance(30_000);
        let third = engine.check_monitor(&monitor).await.expect("check 3");
        assert!(third.ok);
        assert_eq!(
            third.transition,
            Transition::Resolve {
                failed_for_ms: 30_000
            }
        );
        assert!(
            store
                .find_open_incident(monitor.id)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn run_once_respeta_monitores_activos() {
        let (_store, monitor, _clock, engine) = fixture().await;
        let reports = engine.run_once().await.expect("run_once");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].monitor_id, monitor.id);
    }

    #[tokio::test]
    async fn heartbeat_no_genera_incidentes() {
        let store = SqliteStore::open_in_memory().await.expect("store");
        store.migrate().await.expect("migrate");
        let account = store.bootstrap().await.expect("account");
        let project = store
            .create_project(&NewProject {
                account_id: account.id,
                name: "Crons".into(),
                slug: "crons".into(),
                color: None,
            })
            .await
            .expect("project");
        store
            .create_monitor(&NewMonitor {
                account_id: account.id,
                project_id: project.id,
                name: "cron-limpieza".into(),
                kind: MonitorKind::Heartbeat,
                target: "https://monitor.ejemplo.com/hb/abc".into(),
                method: HttpMethod::Get,
                headers: vec![],
                expected_status: None,
                keyword: None,
                interval_s: 300,
                timeout_ms: 10_000,
                retries_down: 2,
                retries_up: 1,
                enabled: true,
            })
            .await
            .expect("heartbeat");
        let engine = Engine::new(
            store.clone(),
            ScriptedProbe::default(),
            FakeClock::new(1_000),
        );
        let reports = engine.run_once().await.expect("run_once");
        assert!(reports.is_empty(), "los heartbeat se saltan hasta F3");
        assert!(engine.list_checkable().await.unwrap().is_empty());
    }

    #[test]
    fn plan_de_referencia_compila() {
        let plan = Plan {
            code: "free".into(),
            name: "Gratis".into(),
            max_projects: 1,
            max_monitors: 5,
            min_interval_s: 300,
            max_channels: 1,
            retention_days: 14,
            features: vec![],
            price_cents: 0,
            currency: "USD".into(),
            is_public: true,
        };
        assert_eq!(plan.code, "free");
        let _ = AccountId::new(1);
    }

    #[tokio::test]
    async fn transiciones_encolan_notificaciones() {
        let (store, monitor, _clock, engine) = fixture().await;
        let account = store.bootstrap().await.expect("account");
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
                Some(&[1_u8, 2, 3]),
            )
            .await
            .expect("canal");
        store.link_channel(monitor.id, channel.id).await.unwrap();

        // Primer fallo: aún no hay incidente ni aviso.
        engine.check_monitor(&monitor).await.unwrap();
        assert!(store.due_notifications(1_000, 10).await.unwrap().is_empty());

        // Segundo fallo: abre incidente y encola la alerta.
        engine.check_monitor(&monitor).await.unwrap();
        let due = store.due_notifications(1_000, 10).await.unwrap();
        assert_eq!(due.len(), 1);
        let message: RenderedMessage = serde_json::from_str(&due[0].payload_json).unwrap();
        assert!(message.title.contains("Caída"), "{:?}", message.title);

        // Éxito: resuelve y encola la recuperación.
        engine.check_monitor(&monitor).await.unwrap();
        let due = store.due_notifications(1_000, 10).await.unwrap();
        assert_eq!(due.len(), 2);
        let titles: Vec<String> = due
            .iter()
            .map(|item| {
                serde_json::from_str::<RenderedMessage>(&item.payload_json)
                    .unwrap()
                    .title
            })
            .collect();
        assert!(titles.iter().any(|title| title.contains("Recuperado")));
    }

    #[tokio::test]
    async fn recordatorio_mientras_sigue_caido() {
        let (store, monitor, clock, engine) = fixture_with(vec![
            ProbeOutcome::failure(ErrorKind::Timeout, 500, None),
            ProbeOutcome::failure(ErrorKind::Connect, 400, None),
            ProbeOutcome::failure(ErrorKind::Timeout, 500, None),
            ProbeOutcome::failure(ErrorKind::Timeout, 500, None),
        ])
        .await;
        let engine = engine.with_reminder_minutes(1);
        let account = store.bootstrap().await.expect("account");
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
                Some(&[1_u8, 2, 3]),
            )
            .await
            .expect("canal");
        store.link_channel(monitor.id, channel.id).await.unwrap();

        engine.check_monitor(&monitor).await.unwrap();
        engine.check_monitor(&monitor).await.unwrap();
        assert_eq!(store.due_notifications(1_000, 10).await.unwrap().len(), 1);

        clock.advance(61_000);
        engine.check_monitor(&monitor).await.unwrap();
        let due = store.due_notifications(62_000, 10).await.unwrap();
        assert_eq!(due.len(), 2);
        let titles: Vec<String> = due
            .iter()
            .map(|item| {
                serde_json::from_str::<RenderedMessage>(&item.payload_json)
                    .unwrap()
                    .title
            })
            .collect();
        assert!(titles.iter().any(|title| title.contains("Sigue caído")));
    }

    #[test]
    fn outcome_label_esta_acotado_por_error() {
        assert_eq!(outcome_label(true, None), "success");
        assert_eq!(outcome_label(false, Some(ErrorKind::Timeout)), "timeout");
        assert_eq!(outcome_label(false, Some(ErrorKind::Connect)), "connect");
        assert_eq!(outcome_label(false, Some(ErrorKind::Dns)), "dns");
        assert_eq!(outcome_label(false, Some(ErrorKind::Tls)), "tls");
        assert_eq!(
            outcome_label(false, Some(ErrorKind::InvalidTarget)),
            "invalid_target"
        );
        assert_eq!(
            outcome_label(false, Some(ErrorKind::Unsupported)),
            "unsupported"
        );
        assert_eq!(outcome_label(false, Some(ErrorKind::BadStatus)), "failure");
        assert_eq!(
            outcome_label(false, Some(ErrorKind::BodyMismatch)),
            "failure"
        );
        assert_eq!(outcome_label(false, None), "failure");
    }

    #[test]
    fn outcome_de_error_del_motor_es_failure() {
        let error = EngineError::Payload("payload roto".into());
        assert_eq!(engine_error_outcome_label(&error), "failure");
    }

    #[test]
    fn umbral_de_tick_perdido_es_5s() {
        assert!(!is_missed_tick(0));
        assert!(!is_missed_tick(MISSED_TICK_MS));
        assert!(is_missed_tick(MISSED_TICK_MS + 1));
    }
}
