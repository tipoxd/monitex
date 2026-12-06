//! Métricas Prometheus de Monitex.
//!
//! El servidor instala un [`metrics_exporter_prometheus`] global (si
//! `MONITEX_METRICS_ENABLED=true`), alimenta un snapshot periódico del store y
//! sirve un listener **separado** del público con `/metrics`, `/healthz` y
//! `/readyz` (ver [`Metrics::router`]). El middleware [`track_http`] mide la API
//! pública y nunca se aplica al listener de métricas.
//!
//! Seguridad: por defecto las métricas solo escuchan en loopback. Si el bind no
//! es loopback es obligatorio configurar un token (`MONITEX_METRICS_TOKEN` o
//! `MONITEX_METRICS_TOKEN_FILE`); el [`MetricsConfig::from_env`] falla en otro
//! caso para no exponer métricas anónimas en la red. La comprobación del token
//! es en tiempo constante sobre el SHA-256 de ambos valores.

use std::env;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{FromFnLayer, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use metrics::{counter, describe_counter, describe_gauge, describe_histogram, gauge, histogram};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use monitex_core::repo::MetricsSnapshot;

/// Bind por defecto de las métricas (solo loopback).
pub const DEFAULT_BIND: &str = "127.0.0.1:9100";

/// Intervalo de refresco del snapshot por defecto (15 s).
pub const DEFAULT_CACHE_MS: u64 = 15_000;

/// Mínimo de `MONITEX_METRICS_CACHE_MS` para no castigar SQLite.
pub const MIN_CACHE_MS: u64 = 100;

/// Longitud mínima del token de scrape (≈128 bits en hex/base64).
pub const MIN_TOKEN_LEN: usize = 16;

/// `Content-Type` que exige el formato de exposición de Prometheus.
const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// Cada cuánto se ejecuta el upkeep del recorder (limpieza de histogramas).
const UPKEEP_INTERVAL: Duration = Duration::from_secs(5);

/// Buckets de `monitex_check_duration_seconds` (0.05 s .. 60 s).
const CHECK_DURATION_BUCKETS: [f64; 10] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0];

/// Buckets de `monitex_http_request_duration_seconds` (0.005 s .. 10 s).
const HTTP_REQUEST_BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

/// Buckets de `monitex_notification_duration_seconds` (0.1 s .. 30 s).
const NOTIFICATION_BUCKETS: [f64; 8] = [0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0];

/// Configuración de las métricas Prometheus, leída del entorno.
#[derive(Clone)]
pub struct MetricsConfig {
    /// Si el endpoint está activo. `MONITEX_METRICS_ENABLED` (por defecto `false`).
    pub enabled: bool,
    /// Dirección de escucha del listener de métricas. `MONITEX_METRICS_BIND`.
    pub bind: SocketAddr,
    /// Token opcional de `Authorization: Bearer`. Se imprime como `<redacted>`.
    pub token: Option<String>,
    /// Cada cuántos milisegundos se refresca el snapshot. `MONITEX_METRICS_CACHE_MS`.
    pub cache_ms: u64,
}

impl std::fmt::Debug for MetricsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetricsConfig")
            .field("enabled", &self.enabled)
            .field("bind", &self.bind)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("cache_ms", &self.cache_ms)
            .finish()
    }
}

impl MetricsConfig {
    /// Lee la configuración del entorno y la valida.
    ///
    /// Variables:
    /// - `MONITEX_METRICS_ENABLED` (`true`/`false`, por defecto `false`)
    /// - `MONITEX_METRICS_BIND` (por defecto [`DEFAULT_BIND`])
    /// - `MONITEX_METRICS_TOKEN` **o** `MONITEX_METRICS_TOKEN_FILE`
    /// - `MONITEX_METRICS_CACHE_MS` (por defecto [`DEFAULT_CACHE_MS`])
    ///
    /// # Errors
    ///
    /// Devuelve un mensaje claro si una variable tiene un valor inválido, si se
    /// definen las dos fuentes de token a la vez o si el bind no es loopback y
    /// no hay token.
    pub fn from_env() -> Result<Self, String> {
        let enabled = parse_bool(
            "MONITEX_METRICS_ENABLED",
            env::var("MONITEX_METRICS_ENABLED").ok(),
        )?;
        let bind = env::var("MONITEX_METRICS_BIND").unwrap_or_else(|_| DEFAULT_BIND.to_owned());
        let cache_ms = match env::var("MONITEX_METRICS_CACHE_MS") {
            Ok(raw) => raw.trim().parse::<u64>().map_err(|_| {
                format!(
                    "MONITEX_METRICS_CACHE_MS inválido: «{raw}» (usa milisegundos, p. ej. 15000)"
                )
            })?,
            Err(_) => DEFAULT_CACHE_MS,
        };
        // Con las métricas desactivadas no se lee el token: un archivo ausente
        // no debe impedir arrancar el servidor.
        let token = if enabled { token_from_env()? } else { None };
        Self::from_parts(enabled, &bind, token, cache_ms)
    }

    /// Construye y valida la configuración a partir de valores ya leídos.
    ///
    /// Es la parte pura de [`Self::from_env`], útil en tests. Normaliza el
    /// token (recorta espacios y trata la cadena vacía como ausente) y eleva el
    /// cache a [`MIN_CACHE_MS`] como mínimo.
    ///
    /// # Errors
    ///
    /// Si `bind` no es `IP:puerto`, si `enabled` y el bind no es loopback y no
    /// hay token.
    pub fn from_parts(
        enabled: bool,
        bind: &str,
        token: Option<String>,
        cache_ms: u64,
    ) -> Result<Self, String> {
        let bind = bind.trim().parse::<SocketAddr>().map_err(|_| {
            format!(
                "MONITEX_METRICS_BIND inválido: «{bind}» (usa IP:puerto, p. ej. {DEFAULT_BIND})"
            )
        })?;
        let token = token.and_then(|value| {
            let value = value.trim().to_owned();
            (!value.is_empty()).then_some(value)
        });
        let config = Self {
            enabled,
            bind,
            token,
            cache_ms: cache_ms.max(MIN_CACHE_MS),
        };
        config.validate()
    }

    /// Indica si el listener escucha solo en loopback (`127.0.0.0/8` o `::1`).
    #[must_use]
    pub fn is_loopback(&self) -> bool {
        self.bind.ip().is_loopback()
    }

    /// Valida la combinación de bind y token.
    ///
    /// # Errors
    ///
    /// Si está habilitado, el bind no es loopback y no hay token.
    pub fn validate(self) -> Result<Self, String> {
        if self.enabled && !self.is_loopback() && self.token.is_none() {
            return Err(format!(
                "MONITEX_METRICS_BIND={} no es loopback y no hay token: define \
                 MONITEX_METRICS_TOKEN o MONITEX_METRICS_TOKEN_FILE, o vuelve a {DEFAULT_BIND}",
                self.bind
            ));
        }
        if let Some(token) = &self.token
            && token.chars().count() < MIN_TOKEN_LEN
        {
            return Err(format!(
                "el token de métricas es demasiado corto ({} caracteres); usa al menos {MIN_TOKEN_LEN} (idealmente 32+ aleatorios)",
                token.chars().count()
            ));
        }
        Ok(self)
    }
}

fn parse_bool(name: &str, raw: Option<String>) -> Result<bool, String> {
    let Some(raw) = raw else {
        return Ok(false);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "false" | "no" | "off" => Ok(false),
        "1" | "true" | "yes" | "on" => Ok(true),
        other => Err(format!("{name} inválido: «{other}» (usa true o false)")),
    }
}

fn token_from_env() -> Result<Option<String>, String> {
    let direct = env::var("MONITEX_METRICS_TOKEN")
        .ok()
        .and_then(|value| (!value.trim().is_empty()).then(|| value.trim().to_owned()));
    let file = env::var("MONITEX_METRICS_TOKEN_FILE")
        .ok()
        .and_then(|value| (!value.trim().is_empty()).then(|| value.trim().to_owned()));
    match (direct, file) {
        (Some(_), Some(_)) => {
            Err("define MONITEX_METRICS_TOKEN o MONITEX_METRICS_TOKEN_FILE, no ambos".to_owned())
        }
        (Some(token), None) => Ok(Some(token)),
        (None, Some(path)) => {
            let contents = std::fs::read_to_string(&path).map_err(|error| {
                format!("no se pudo leer MONITEX_METRICS_TOKEN_FILE ({path}): {error}")
            })?;
            let token = contents.trim();
            if token.is_empty() {
                return Err(format!("MONITEX_METRICS_TOKEN_FILE ({path}) está vacío"));
            }
            Ok(Some(token.to_owned()))
        }
        (None, None) => Ok(None),
    }
}

/// Métricas Prometheus ya instaladas.
///
/// Es `Clone` (comparte el handle y el snapshot) para poder pasarlo al router y
/// a la tarea de refresco.
#[derive(Debug, Clone)]
pub struct Metrics {
    /// Configuración validada (el token se muestra redactado en `Debug`).
    config: MetricsConfig,
    /// Handle del recorder global desde el que se renderiza el exposition.
    handle: PrometheusHandle,
    /// Último snapshot del store; lo refresca el servidor cada `cache_ms`.
    snapshot: Arc<RwLock<Option<MetricsSnapshot>>>,
    /// ¿Se ha leído al menos un snapshot? `/readyz` devuelve 503 hasta entonces.
    ready: Arc<AtomicBool>,
}

/// Instala el recorder Prometheus global y devuelve el estado de métricas.
///
/// Devuelve `Ok(None)` si `config.enabled` es `false` (no toca el recorder
/// global). Si ya hay un recorder instalado en el proceso devuelve un error en
/// vez de entrar en pánico. Lanza una tarea de upkeep cuando hay runtime de
/// Tokio disponible.
///
/// # Errors
///
/// Configuración inválida, buckets imposibles o recorder global ya instalado.
pub fn init(config: MetricsConfig) -> Result<Option<Metrics>, String> {
    let config = config.validate()?;
    if !config.enabled {
        tracing::debug!("métricas Prometheus deshabilitadas (MONITEX_METRICS_ENABLED=false)");
        return Ok(None);
    }

    let builder = PrometheusBuilder::new()
        .set_buckets_for_metric(
            Matcher::Full("monitex_check_duration_seconds".to_owned()),
            &CHECK_DURATION_BUCKETS,
        )
        .map_err(|error| format!("buckets de monitex_check_duration_seconds: {error}"))?
        .set_buckets_for_metric(
            Matcher::Full("monitex_http_request_duration_seconds".to_owned()),
            &HTTP_REQUEST_BUCKETS,
        )
        .map_err(|error| format!("buckets de monitex_http_request_duration_seconds: {error}"))?
        .set_buckets_for_metric(
            Matcher::Full("monitex_notification_duration_seconds".to_owned()),
            &NOTIFICATION_BUCKETS,
        )
        .map_err(|error| format!("buckets de monitex_notification_duration_seconds: {error}"))?;

    let recorder = builder.build_recorder();
    let handle = recorder.handle();
    // `install()` exigiría un exporter propio (listener/push gateway, features
    // desactivadas); el recorder se instala a mano y el listener lo monta axum.
    metrics::set_global_recorder(recorder).map_err(|error| {
        format!("ya hay un recorder de métricas instalado en este proceso: {error}")
    })?;

    describe_metrics();

    if tokio::runtime::Handle::try_current().is_ok() {
        let upkeep = handle.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(UPKEEP_INTERVAL).await;
                upkeep.run_upkeep();
            }
        });
    } else {
        tracing::debug!("sin runtime de Tokio: upkeep de métricas deshabilitado");
    }

    Ok(Some(Metrics {
        config,
        handle,
        snapshot: Arc::new(RwLock::new(None)),
        ready: Arc::new(AtomicBool::new(false)),
    }))
}

fn describe_metrics() {
    describe_gauge!(
        "monitex_monitors",
        "Monitores por estado: total, enabled, up y down."
    );
    describe_gauge!("monitex_incidents_open", "Incidentes abiertos.");
    describe_gauge!(
        "monitex_outbox_pending",
        "Notificaciones pendientes de envío."
    );
    describe_gauge!(
        "monitex_outbox_oldest_age_seconds",
        "Antigüedad de la notificación pendiente más antigua (segundos)."
    );
    describe_gauge!("monitex_db_size_bytes", "Tamaño del archivo SQLite.");
    describe_gauge!("monitex_db_wal_bytes", "Tamaño del WAL de SQLite.");
    describe_gauge!("monitex_build_info", "Versión del binario en ejecución.");
    describe_counter!(
        "monitex_http_requests_total",
        "Peticiones HTTP a la API pública."
    );
    describe_histogram!(
        "monitex_http_request_duration_seconds",
        "Duración de las peticiones HTTP a la API pública."
    );
    describe_histogram!(
        "monitex_check_duration_seconds",
        "Duración de los chequeos del motor."
    );
    describe_histogram!(
        "monitex_notification_duration_seconds",
        "Duración de los envíos de notificación."
    );
    describe_gauge!(
        "monitex_http_requests_in_flight",
        "Peticiones HTTP en vuelo en la API pública."
    );
}

impl Metrics {
    /// Sustituye el snapshot cacheado por el último leído del store.
    pub fn set_snapshot(&self, snapshot: MetricsSnapshot) {
        match self.snapshot.write() {
            Ok(mut guard) => *guard = Some(snapshot),
            Err(poisoned) => *poisoned.into_inner() = Some(snapshot),
        }
        self.ready.store(true, Ordering::Relaxed);
    }

    /// Snapshot cacheado actual (copia), si ya se refrescó alguna vez.
    #[must_use]
    pub fn snapshot(&self) -> Option<MetricsSnapshot> {
        match self.snapshot.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Configuración validada con la que se inicializó.
    #[must_use]
    pub fn config(&self) -> &MetricsConfig {
        &self.config
    }

    /// Vuelca los gauges del snapshot y renderiza el exposition de Prometheus.
    ///
    /// Se llama en cada scrape de `/metrics`; los gauges se actualizan antes de
    /// renderizar para no servir valores de hace varios minutos (el snapshot en
    /// sí se refresca en segundo plano cada `cache_ms`).
    #[must_use]
    pub fn render(&self) -> String {
        self.record_gauges();
        self.handle.render()
    }

    fn record_gauges(&self) {
        if let Some(snapshot) = self.snapshot() {
            for (status, value) in [
                ("total", snapshot.monitors_total),
                ("enabled", snapshot.monitors_enabled),
                ("up", snapshot.monitors_up),
                ("down", snapshot.monitors_down),
            ] {
                gauge!("monitex_monitors", "status" => status).set(value as f64);
            }
            gauge!("monitex_incidents_open").set(snapshot.incidents_open as f64);
            gauge!("monitex_outbox_pending").set(snapshot.outbox_pending as f64);
            if let Some(oldest_ms) = snapshot.outbox_oldest_ms {
                gauge!("monitex_outbox_oldest_age_seconds").set(oldest_ms as f64 / 1000.0);
            }
            gauge!("monitex_db_size_bytes").set(snapshot.db_size_bytes as f64);
            gauge!("monitex_db_wal_bytes").set(snapshot.db_wal_bytes as f64);
        }
        gauge!("monitex_build_info", "version" => env!("CARGO_PKG_VERSION")).set(1.0);
    }

    /// Router axum del listener de métricas: `/metrics`, `/healthz` y `/readyz`.
    ///
    /// `/metrics` solo admite `GET`/`HEAD`, exige el token si está configurado y
    /// no se cachea. `/healthz` y `/readyz` responden `200` sin token (pensados
    /// para sondas de contenedor).
    pub fn router(&self) -> Router {
        Router::new()
            .route("/metrics", get(metrics_endpoint).head(metrics_endpoint))
            .route("/healthz", get(healthz))
            .route("/readyz", get(readyz))
            .with_state(self.clone())
    }
}

async fn metrics_endpoint(State(metrics): State<Metrics>, headers: HeaderMap) -> Response {
    if let Some(expected) = metrics.config.token.as_deref() {
        if !check_token(bearer_token(&headers), expected) {
            return unauthorized_response();
        }
    } else if !host_allowed(&headers) {
        // Sin token solo se permite un Host de loopback: evita DNS rebinding
        // contra 127.0.0.1 desde una web maliciosa.
        return text_response(
            StatusCode::FORBIDDEN,
            "forbidden: Host no permitido\n".to_owned(),
        );
    }
    text_response(StatusCode::OK, metrics.render())
}

/// ¿El `Host` recibido es loopback/localhost? (sin token).
fn host_allowed(headers: &HeaderMap) -> bool {
    let Some(value) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let host = host_without_port(value);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Quita el puerto de un `Host` (soporta `[::1]:9100`).
fn host_without_port(value: &str) -> &str {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('[')
        && let Some((host, _)) = rest.split_once(']')
    {
        return host;
    }
    value.split(':').next().unwrap_or(value)
}

async fn healthz() -> (StatusCode, &'static str) {
    (StatusCode::OK, "ok\n")
}

async fn readyz(State(metrics): State<Metrics>) -> (StatusCode, &'static str) {
    if metrics.ready.load(Ordering::Relaxed) {
        (StatusCode::OK, "ready\n")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "starting\n")
    }
}

fn text_response(status: StatusCode, body: String) -> Response {
    let mut response = (status, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn unauthorized_response() -> Response {
    let mut response = text_response(StatusCode::UNAUTHORIZED, "unauthorized\n".to_owned());
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

/// Extrae el token de `Authorization: Bearer <token>`.
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

/// Compara el token recibido con el esperado en tiempo constante.
///
/// Se comparan los SHA-256 de ambos para que la comparación no dependa de la
/// longitud ni del contenido. Devuelve `false` si no se recibió token.
#[must_use]
pub fn check_token(provided: Option<&str>, expected: &str) -> bool {
    let expected = Sha256::digest(expected.as_bytes());
    let provided = Sha256::digest(provided.unwrap_or_default().as_bytes());
    provided.ct_eq(&expected).into()
}

/// Middleware que mide las peticiones de la API pública.
///
/// Etiquetas: `endpoint` (la ruta plantilla de [`MatchedPath`], o `unmatched`
/// si ninguna casó), `method` y `status` (código exacto). Emite
/// `monitex_http_requests_total`, `monitex_http_request_duration_seconds` y el
/// gauge `monitex_http_requests_in_flight`.
pub async fn track_http(request: Request, next: Next) -> Response {
    let started = std::time::Instant::now();
    let method = method_label(request.method().as_str());
    let endpoint = request
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |path| path.as_str().to_owned());
    let in_flight = InFlightGuard::new(endpoint.clone(), method);

    let response = next.run(request).await;

    let status = response.status().as_u16().to_string();
    counter!(
        "monitex_http_requests_total",
        "endpoint" => endpoint.clone(),
        "method" => method,
        "status" => status.clone()
    )
    .increment(1);
    histogram!(
        "monitex_http_request_duration_seconds",
        "endpoint" => endpoint,
        "method" => method,
        "status" => status
    )
    .record(started.elapsed().as_secs_f64());
    drop(in_flight);
    response
}

/// Etiqueta `method` acotada: métodos desconocidos se agrupan en `other` para
/// que un cliente no pueda crear series arbitrarias.
fn method_label(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        _ => "other",
    }
}

/// Future de [`track_http`] con tipo concreto para poder nombrar la capa.
type BoxFuture = Pin<Box<dyn Future<Output = Response> + Send + 'static>>;

/// Tipo concreto de la capa devuelta por [`http_layer`].
pub type HttpLayer = FromFnLayer<fn(Request, Next) -> BoxFuture, (), (Request,)>;

/// Capa de axum equivalente a `from_fn(track_http)`.
///
/// Se usa desde el servidor como
/// `monitex_api::router(...).layer(monitex_api::metrics::http_layer())`.
pub fn http_layer() -> HttpLayer {
    axum::middleware::from_fn(track_http_boxed as fn(Request, Next) -> BoxFuture)
}

fn track_http_boxed(request: Request, next: Next) -> BoxFuture {
    Box::pin(track_http(request, next))
}

/// Gauge de peticiones en vuelo: lo decrementa su `Drop` aunque se cancele la
/// petición.
struct InFlightGuard {
    endpoint: String,
    method: &'static str,
}

impl InFlightGuard {
    fn new(endpoint: String, method: &'static str) -> Self {
        gauge!(
            "monitex_http_requests_in_flight",
            "endpoint" => endpoint.clone(),
            "method" => method
        )
        .increment(1.0);
        Self { endpoint, method }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        gauge!(
            "monitex_http_requests_in_flight",
            "endpoint" => self.endpoint.clone(),
            "method" => self.method
        )
        .decrement(1.0);
    }
}

#[cfg(test)]
mod tests {
    use metrics::with_local_recorder;
    use metrics_exporter_prometheus::PrometheusBuilder;

    use super::*;

    fn config(enabled: bool, bind: &str, token: Option<&str>) -> Result<MetricsConfig, String> {
        MetricsConfig::from_parts(enabled, bind, token.map(str::to_owned), DEFAULT_CACHE_MS)
    }

    fn snapshot() -> MetricsSnapshot {
        MetricsSnapshot {
            monitors_total: 3,
            monitors_enabled: 2,
            monitors_up: 1,
            monitors_down: 1,
            incidents_open: 0,
            outbox_pending: 4,
            outbox_oldest_ms: Some(1500),
            db_size_bytes: 4096,
            db_wal_bytes: 512,
        }
    }

    /// Metrics con un recorder local (nunca instala el global).
    fn local_metrics(recorder: &metrics_exporter_prometheus::PrometheusRecorder) -> Metrics {
        Metrics {
            config: config(true, DEFAULT_BIND, None).expect("config"),
            handle: recorder.handle(),
            snapshot: Arc::new(RwLock::new(None)),
            ready: Arc::new(AtomicBool::new(false)),
        }
    }

    #[test]
    fn config_loopback_sin_token_es_valida() {
        let config = config(true, "127.0.0.1:9100", None).expect("loopback sin token");
        assert!(config.enabled);
        assert!(config.is_loopback());
        assert_eq!(config.token, None);
        assert_eq!(config.cache_ms, DEFAULT_CACHE_MS);
    }

    #[test]
    fn config_no_loopback_sin_token_falla() {
        for bind in ["0.0.0.0:9100", "[::]:9100", "192.0.2.10:9100"] {
            let error = config(true, bind, None).expect_err("no loopback sin token");
            assert!(error.contains("token"), "mensaje poco claro: {error}");
            assert!(
                error.contains(bind),
                "el mensaje debe nombrar el bind: {error}"
            );
        }
    }

    #[test]
    fn config_no_loopback_con_token_es_valida() {
        let config =
            config(true, "0.0.0.0:9100", Some("s3creto-de-32-bytes-seguro")).expect("con token");
        assert!(!config.is_loopback());
        assert_eq!(config.token.as_deref(), Some("s3creto-de-32-bytes-seguro"));
    }

    #[test]
    fn config_deshabilitada_ignora_bind_no_loopback() {
        let config = config(false, "0.0.0.0:9100", None).expect("deshabilitada");
        assert!(!config.enabled);
    }

    #[test]
    fn config_normaliza_token_vacio_y_cache() {
        let config = config(true, "127.0.0.1:9100", Some("   ")).expect("config");
        assert_eq!(config.token, None);
        let config = MetricsConfig::from_parts(true, "127.0.0.1:9100", None, 0).expect("cache 0");
        assert_eq!(config.cache_ms, MIN_CACHE_MS);
    }

    #[test]
    fn config_bind_invalido_falla() {
        let error = config(true, "9100", None).expect_err("bind inválido");
        assert!(error.contains("MONITEX_METRICS_BIND"), "{error}");
    }

    #[test]
    fn init_deshabilitado_devuelve_none() {
        let config = config(false, DEFAULT_BIND, None).expect("config");
        assert!(init(config).expect("init deshabilitado").is_none());
    }

    #[test]
    fn check_token_compara_en_tiempo_constante() {
        assert!(check_token(
            Some("s3creto-de-32-bytes-seguro"),
            "s3creto-de-32-bytes-seguro"
        ));
        assert!(!check_token(Some("s3cretO"), "s3creto-de-32-bytes-seguro"));
        assert!(!check_token(Some(""), "s3creto-de-32-bytes-seguro"));
        assert!(!check_token(None, "s3creto-de-32-bytes-seguro"));
    }

    #[test]
    fn bearer_token_parsea_el_header() {
        let mut headers = HeaderMap::new();
        assert_eq!(bearer_token(&headers), None);
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer abc.123"),
        );
        assert_eq!(bearer_token(&headers), Some("abc.123"));
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("bearer   otro  "),
        );
        assert_eq!(bearer_token(&headers), Some("otro"));
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert_eq!(bearer_token(&headers), None);
    }

    #[test]
    fn render_contiene_build_info_y_snapshot() {
        let recorder = PrometheusBuilder::new().build_recorder();
        let metrics = local_metrics(&recorder);
        metrics.set_snapshot(snapshot());
        let body = with_local_recorder(&recorder, || metrics.render());
        assert!(
            body.contains("monitex_build_info{version=\""),
            "falta build_info:\n{body}"
        );
        assert!(
            body.contains("monitex_monitors{status=\"total\"} 3"),
            "falta monitors total:\n{body}"
        );
        assert!(
            body.contains("monitex_monitors{status=\"up\"} 1"),
            "falta monitors up:\n{body}"
        );
        assert!(
            body.contains("monitex_incidents_open 0"),
            "falta incidents_open:\n{body}"
        );
        assert!(
            body.contains("monitex_outbox_pending 4"),
            "falta outbox_pending:\n{body}"
        );
        assert!(
            body.contains("monitex_outbox_oldest_age_seconds 1.5"),
            "falta outbox_oldest_age_seconds:\n{body}"
        );
        assert!(
            body.contains("monitex_db_size_bytes 4096"),
            "falta db_size_bytes:\n{body}"
        );
        assert!(
            body.contains("monitex_db_wal_bytes 512"),
            "falta db_wal_bytes:\n{body}"
        );
    }

    #[test]
    fn render_sin_snapshot_solo_build_info() {
        let recorder = PrometheusBuilder::new().build_recorder();
        let metrics = local_metrics(&recorder);
        let body = with_local_recorder(&recorder, || metrics.render());
        assert!(body.contains("monitex_build_info{version=\""));
        assert!(!body.contains("monitex_monitors{"));
    }

    #[test]
    fn set_snapshot_es_legible() {
        let recorder = PrometheusBuilder::new().build_recorder();
        let metrics = local_metrics(&recorder);
        assert!(metrics.snapshot().is_none());
        metrics.set_snapshot(snapshot());
        assert_eq!(metrics.snapshot(), Some(snapshot()));
    }
}
