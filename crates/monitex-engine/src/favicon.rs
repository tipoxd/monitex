//! Descarga del favicon de la página de un monitor y normalización a PNG 32×32.
//!
//! Se intenta `/favicon.ico`, `/favicon.png`, `/apple-touch-icon.png` y, si no,
//! el `<link rel="icon" href="…">` del HTML. La imagen se reduce a 32×32 y se
//! guarda como PNG en la BD (una sola vez por monitor, con reintento espaciado).

use std::io::Cursor;
use std::time::Duration;

use image::ImageFormat;
use monitex_core::monitor::{Monitor, MonitorKind};
use tracing::debug;
use url::Url;

/// Tamaño del icono normalizado.
const ICON_SIZE: u32 = 32;
/// Tamaño máximo de la imagen descargada.
const MAX_BYTES: usize = 512 * 1024;
/// Tiempo máximo por descarga.
const TIMEOUT: Duration = Duration::from_secs(4);

/// Descarga y normaliza el icono del monitor (solo HTTP). `None` si no hay.
pub async fn fetch(monitor: &Monitor) -> Option<Vec<u8>> {
    if monitor.kind != MonitorKind::Http {
        return None;
    }
    let base = Url::parse(&monitor.target).ok()?;
    let origin = base.origin().ascii_serialization();
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent("Monitex/0.1 (favicon)")
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .ok()?;

    for name in ["favicon.ico", "favicon.png", "apple-touch-icon.png"] {
        if let Ok(url) = Url::parse(&format!("{origin}/{name}"))
            && let Some(png) = try_fetch(&client, &url).await
        {
            debug!(monitor = %monitor.name, %url, "icono descargado");
            return Some(png);
        }
    }

    if let Some(href) = icon_link(&client, &base).await
        && let Ok(url) = base.join(&href)
        && let Some(png) = try_fetch(&client, &url).await
    {
        debug!(monitor = %monitor.name, %url, "icono descargado (link)");
        return Some(png);
    }
    None
}

async fn try_fetch(client: &reqwest::Client, url: &Url) -> Option<Vec<u8>> {
    let response = client.get(url.clone()).send().await.ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|len| len as usize > MAX_BYTES)
    {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    normalize(&bytes)
}

fn normalize(bytes: &[u8]) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?;
    let thumbnail = image.thumbnail(ICON_SIZE, ICON_SIZE);
    let rgba = thumbnail.to_rgba8();
    let mut png = Vec::new();
    rgba.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .ok()?;
    Some(png)
}

/// Busca `<link rel="icon" href="…">` en el HTML de la página.
async fn icon_link(client: &reqwest::Client, base: &Url) -> Option<String> {
    let response = client.get(base.clone()).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let html = response.text().await.ok()?;
    let lower = html.to_ascii_lowercase();
    let mut search = 0;
    while let Some(position) = lower[search..].find("<link") {
        let start = search + position;
        let end = lower[start..].find('>').map(|offset| start + offset)?;
        let tag = &html[start..=end];
        let tag_lower = &lower[start..=end];
        if tag_lower.contains("rel")
            && tag_lower.contains("icon")
            && let Some(href) = attribute(tag, "href")
        {
            return Some(href);
        }
        search = end + 1;
    }
    None
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let index = lower.find(&format!("{name}="))?;
    let rest = tag[index + name.len() + 1..].trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let end = rest[1..].find(quote)? + 1;
        Some(rest[1..end].to_owned())
    } else {
        let end = rest
            .find(|character: char| character.is_whitespace() || character == '>')
            .unwrap_or(rest.len());
        Some(rest[..end].to_owned())
    }
}
