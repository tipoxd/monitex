//! Probes: cómo se ejecuta cada tipo de chequeo.
//!
//! Los probes no conocen la BD ni el reloj: devuelven un
//! [`ProbeOutcome`] y el motor decide qué hacer con él. Así se pueden
//! intercambiar por dobles de test.

use std::time::{Duration, Instant};

use monitex_core::check::{ErrorKind, ProbeOutcome};
use monitex_core::monitor::{HttpMethod, Monitor, MonitorKind, parse_host_port};
use monitex_core::{BRANDING, VERSION};

/// Ejecuta un chequeo.
///
/// `async-trait` mantiene los futuros `Send` para poder lanzarlos con
/// `tokio::spawn`.
#[async_trait::async_trait]
pub trait Probe: Send + Sync + Clone {
    /// Ejecuta el chequeo del monitor.
    async fn check(&self, monitor: &Monitor) -> ProbeOutcome;
}

/// Conjunto de probes por tipo de monitor.
#[derive(Debug, Clone)]
pub struct Probes {
    http: HttpProbe,
}

impl Probes {
    /// Crea el conjunto con un cliente HTTP reutilizable.
    pub fn new() -> Self {
        Self {
            http: HttpProbe::new(),
        }
    }
}

impl Default for Probes {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl Probe for Probes {
    async fn check(&self, monitor: &Monitor) -> ProbeOutcome {
        match monitor.kind {
            MonitorKind::Http => self.http.check(monitor).await,
            MonitorKind::Tcp => tcp_check(monitor).await,
            MonitorKind::Heartbeat => {
                // El heartbeat se valida por API (F3): aquí no hay nada que
                // consultar todavía.
                ProbeOutcome::failure(ErrorKind::Unsupported, 0, None)
            }
        }
    }
}

/// Probe HTTP(S).
#[derive(Debug, Clone)]
pub struct HttpProbe {
    client: reqwest::Client,
}

impl HttpProbe {
    /// Crea el cliente con user-agent identificable y redirects limitados.
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(format!("{}/{}", BRANDING.product_slug, VERSION))
            .redirect(reqwest::redirect::Policy::limited(3))
            .build()
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "no se pudo configurar el cliente HTTP; usando defaults");
                reqwest::Client::new()
            });
        Self { client }
    }
}

impl Default for HttpProbe {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl Probe for HttpProbe {
    async fn check(&self, monitor: &Monitor) -> ProbeOutcome {
        let start = Instant::now();
        let method = match monitor.method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Head => reqwest::Method::HEAD,
            HttpMethod::Post => reqwest::Method::POST,
        };
        let mut request = self
            .client
            .request(method, monitor.target.trim())
            .timeout(Duration::from_millis(monitor.timeout_ms));
        for (name, value) in &monitor.headers {
            let (Ok(name), Ok(value)) = (
                reqwest::header::HeaderName::from_bytes(name.as_bytes()),
                reqwest::header::HeaderValue::from_str(value),
            ) else {
                return ProbeOutcome::failure(ErrorKind::InvalidTarget, elapsed_ms(start), None);
            };
            request = request.header(name, value);
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                return ProbeOutcome::failure(classify(&error), elapsed_ms(start), None);
            }
        };
        let status_code = response.status().as_u16();
        let latency = elapsed_ms(start);

        if let Some(keyword) = &monitor.keyword {
            let body = match read_limited(response, 256 * 1024).await {
                Ok(body) => body,
                Err(error) => {
                    return ProbeOutcome::failure(classify(&error), latency, Some(status_code));
                }
            };
            let text = String::from_utf8_lossy(&body);
            if !text.contains(keyword.as_str()) {
                return ProbeOutcome::failure(ErrorKind::BodyMismatch, latency, Some(status_code));
            }
        }

        let status_ok = match monitor.expected_status {
            Some(expected) => status_code == expected,
            None => (200..400).contains(&status_code),
        };
        if status_ok {
            ProbeOutcome::success(latency, Some(status_code))
        } else {
            ProbeOutcome::failure(ErrorKind::BadStatus, latency, Some(status_code))
        }
    }
}

/// Clasifica un error de `reqwest` en el dominio.
fn classify(error: &reqwest::Error) -> ErrorKind {
    if error.is_timeout() {
        return ErrorKind::Timeout;
    }
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("tls") || text.contains("certificate") || text.contains("handshake") {
        ErrorKind::Tls
    } else if text.contains("dns") || text.contains("resolve") || text.contains("name or service") {
        ErrorKind::Dns
    } else {
        ErrorKind::Connect
    }
}

/// Lee el body como máximo `limit` bytes (no se guarda en la BD).
async fn read_limited(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, reqwest::Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() >= limit {
            break;
        }
    }
    Ok(body)
}

async fn tcp_check(monitor: &Monitor) -> ProbeOutcome {
    let Some((host, port)) = parse_host_port(&monitor.target) else {
        return ProbeOutcome::failure(ErrorKind::InvalidTarget, 0, None);
    };
    let address = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let start = Instant::now();
    match tokio::time::timeout(monitor.timeout(), tokio::net::TcpStream::connect(&address)).await {
        Err(_) => ProbeOutcome::failure(ErrorKind::Timeout, elapsed_ms(start), None),
        Ok(Err(error)) => ProbeOutcome::failure(classify_io(&error), elapsed_ms(start), None),
        Ok(Ok(stream)) => {
            drop(stream);
            ProbeOutcome::success(elapsed_ms(start), None)
        }
    }
}

fn classify_io(error: &std::io::Error) -> ErrorKind {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("dns") || text.contains("resolve") || text.contains("name or service") {
        ErrorKind::Dns
    } else {
        ErrorKind::Connect
    }
}

fn elapsed_ms(start: Instant) -> u32 {
    u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitex_core::ids::{AccountId, MonitorId, ProjectId};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn http_monitor(target: String) -> Monitor {
        Monitor {
            id: MonitorId::new(1),
            account_id: AccountId::new(1),
            project_id: ProjectId::new(1),
            name: "test".into(),
            kind: MonitorKind::Http,
            target,
            method: HttpMethod::Get,
            headers: vec![],
            expected_status: None,
            keyword: None,
            interval_s: 60,
            timeout_ms: 5_000,
            retries_down: 3,
            retries_up: 2,
            enabled: true,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn tcp_monitor(target: String) -> Monitor {
        let mut monitor = http_monitor(target);
        monitor.kind = MonitorKind::Tcp;
        monitor
    }

    /// Levanta un servidor HTTP mínimo que responde una vez.
    async fn serve_http(status: u16, body: &'static str) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buffer = [0_u8; 1024];
            let _ = socket.read(&mut buffer).await;
            let response = format!(
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        });
        port
    }

    #[tokio::test]
    async fn http_200_es_ok() {
        let port = serve_http(200, "ok").await;
        let probe = Probes::new();
        let outcome = probe
            .check(&http_monitor(format!("http://127.0.0.1:{port}/health")))
            .await;
        assert!(outcome.ok, "esperado OK, llegó {outcome:?}");
        assert_eq!(outcome.status_code, Some(200));
    }

    #[tokio::test]
    async fn http_503_es_bad_status() {
        let port = serve_http(503, "down").await;
        let probe = Probes::new();
        let outcome = probe
            .check(&http_monitor(format!("http://127.0.0.1:{port}/")))
            .await;
        assert!(!outcome.ok);
        assert_eq!(outcome.error, Some(ErrorKind::BadStatus));
    }

    #[tokio::test]
    async fn http_keyword() {
        let port = serve_http(200, "hola mundo").await;
        let probe = Probes::new();
        let mut monitor = http_monitor(format!("http://127.0.0.1:{port}/"));
        monitor.keyword = Some("hola".into());
        assert!(probe.check(&monitor).await.ok);

        let port = serve_http(200, "hola mundo").await;
        let mut monitor = http_monitor(format!("http://127.0.0.1:{port}/"));
        monitor.keyword = Some("adios".into());
        let outcome = probe.check(&monitor).await;
        assert_eq!(outcome.error, Some(ErrorKind::BodyMismatch));
    }

    #[tokio::test]
    async fn tcp_abierto_es_ok() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            let _ = listener.accept().await;
        });
        let probe = Probes::new();
        let outcome = probe.check(&tcp_monitor(format!("127.0.0.1:{port}"))).await;
        assert!(outcome.ok, "esperado OK, llegó {outcome:?}");
    }

    #[tokio::test]
    async fn tcp_cerrado_falla() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        let probe = Probes::new();
        let outcome = probe.check(&tcp_monitor(format!("127.0.0.1:{port}"))).await;
        assert!(!outcome.ok);
        assert_eq!(outcome.error, Some(ErrorKind::Connect));
    }
}
