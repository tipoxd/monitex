//! Comprobación y aplicación de actualizaciones desde GitHub Releases.
//!
//! - Consulta `releases/latest` (repo público; token opcional por env para repos
//!   privados). - Compara semver con la versión local.
//! - Elige el asset por plataforma y verifica el SHA-256 (`digest` del asset).
//! - Linux: reemplaza el ejecutable/AppImage y relanza con un script.
//! - Windows: ZIP + script `.cmd` que espera al cierre, reemplaza y relanza.
//! - Android: delega en `CpuiActivity.installApkFromUrl` (PackageInstaller).
//!
//! Prácticas: comprobar sin bloquear la UI, pedir confirmación, verificar el
//! digest y nunca actualizar paquetes del sistema (`.deb`) por nuestra cuenta.

use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Repositorio de releases.
const REPO: &str = "tipoxd/monitex";
/// Listado de releases; se elige la versión semver más alta publicada (el flag
/// `latest` de GitHub depende de `published_at` y puede quedar desordenado si
/// dos releases terminan en orden inverso).
const RELEASES_URL: &str = "https://api.github.com/repos/tipoxd/monitex/releases?per_page=20";

/// Actualización disponible.
#[derive(Debug, Clone)]
pub struct UpdateInfo {
    /// Versión nueva sin `v` (p. ej. `0.1.1`).
    pub version: String,
    /// Tag original.
    pub tag: String,
    /// Notas de la release.
    pub notes: String,
    /// Nombre del asset elegido.
    pub asset: String,
    /// URL de descarga.
    pub url: String,
    /// SHA-256 esperado (`sha256:<hex>` del API), si existe.
    pub digest: Option<String>,
}

/// Resultado de aplicar una actualización.
#[derive(Debug, Clone)]
pub enum InstallOutcome {
    /// Se relanzará la app (Linux/Windows).
    Restarted,
    /// Se abrió el instalador del sistema (Android).
    InstallerOpened,
}

/// Consulta GitHub y devuelve la actualización si es más nueva que `current`.
///
/// # Errores
/// Devuelve un texto para mostrar si no se pudo consultar.
pub async fn check(current: &str) -> Result<Option<UpdateInfo>, String> {
    let mut request = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(format!("Monitex/{current} (auto-update)"))
        .build()
        .map_err(|error| error.to_string())?
        .get(RELEASES_URL)
        .header("Accept", "application/vnd.github+json");
    if let Ok(token) = std::env::var("MONITEX_GITHUB_TOKEN")
        && !token.trim().is_empty()
    {
        request = request.bearer_auth(token.trim());
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("GitHub respondió {}", response.status()));
    }
    let releases: Vec<Value> = response.json().await.map_err(|error| error.to_string())?;
    let Some(release) = releases
        .iter()
        .filter(|release| {
            !release
                .get("draft")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                && !release
                    .get("prerelease")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
        })
        .filter_map(|release| {
            let tag = release.get("tag_name").and_then(Value::as_str)?;
            Some((tag, release))
        })
        .max_by(|(left, _), (right, _)| version_cmp(left, right))
        .map(|(_, release)| release.clone())
    else {
        return Ok(None);
    };
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let version = tag.trim_start_matches('v').to_owned();
    if version.is_empty() || !is_newer(&version, current) {
        return Ok(None);
    }
    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(asset) = pick_asset(&assets) else {
        return Ok(None);
    };
    Ok(Some(UpdateInfo {
        version,
        tag,
        notes: clean_notes(release.get("body").and_then(Value::as_str).unwrap_or("")),
        asset: asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        url: asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        digest: asset
            .get("digest")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }))
}

/// Limpia las notas de GitHub (quita el enlace "Full Changelog" y markdown
/// básico) para mostrarlas en el diálogo.
fn clean_notes(body: &str) -> String {
    let mut notes = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.to_lowercase().contains("full changelog") {
            continue;
        }
        let line = line.replace("**", "").replace("`", "");
        notes.push(line);
    }
    let text = notes.join("\n").trim().to_owned();
    if text.is_empty() {
        "Mejoras y correcciones.".to_owned()
    } else if text.chars().count() > 1200 {
        let mut short: String = text.chars().take(1200).collect();
        short.push('…');
        short
    } else {
        text
    }
}

fn parts(version: &str) -> Vec<u64> {
    version
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

/// Compara dos versiones numéricas (`0.1.8` > `0.1.7`).
fn version_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    let (a, b) = (parts(left), parts(right));
    for index in 0..a.len().max(b.len()) {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            std::cmp::Ordering::Equal => {}
            ordering => return ordering,
        }
    }
    std::cmp::Ordering::Equal
}

/// ¿`candidate` es más nueva que `current`? (semver numérico simple).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    version_cmp(candidate, current) == std::cmp::Ordering::Greater
}

fn pick_asset(assets: &[Value]) -> Option<Value> {
    let name = |asset: &Value| {
        asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    #[cfg(target_os = "android")]
    let matcher = |name: &str| name.ends_with(".apk");
    #[cfg(target_os = "windows")]
    let matcher = |name: &str| name.contains("windows") && name.ends_with(".zip");
    #[cfg(all(unix, not(target_os = "android"), not(target_vendor = "apple")))]
    let matcher = |name: &str| {
        let appimage = std::env::var_os("APPIMAGE").is_some();
        if appimage {
            name.ends_with(".AppImage") && !name.starts_with("appimagetool")
        } else {
            name.contains("linux") && name.ends_with(".tar.gz")
        }
    };
    #[cfg(target_vendor = "apple")]
    let matcher = |name: &str| name.contains("macos") && name.ends_with(".tar.gz");
    assets.iter().find(|asset| matcher(&name(asset))).cloned()
}

fn verify_digest(bytes: &[u8], digest: Option<&str>) -> Result<(), String> {
    let Some(expected) = digest.and_then(|value| value.strip_prefix("sha256:")) else {
        return Ok(());
    };
    let actual = format!("{:x}", Sha256::digest(bytes));
    if actual.eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err("el SHA-256 del archivo no coincide".to_owned())
    }
}

async fn download(info: &UpdateInfo) -> Result<Vec<u8>, String> {
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .user_agent(format!(
            "Monitex/{} (auto-update)",
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .map_err(|error| error.to_string())?
        .get(&info.url)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("descarga falló: HTTP {}", response.status()));
    }
    let bytes = response.bytes().await.map_err(|error| error.to_string())?;
    verify_digest(&bytes, info.digest.as_deref())?;
    Ok(bytes.to_vec())
}

fn temp_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("monitex-update-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|error| format!("no se pudo crear temp: {error}"))?;
    Ok(dir)
}

fn check_writable(path: &std::path::Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "ruta de instalación inválida".to_owned())?;
    let probe = parent.join(".monitex-update-probe");
    match std::fs::write(&probe, b"probe") {
        Ok(()) => {
            let _ = std::fs::remove_file(probe);
            Ok(())
        }
        Err(_) => Err(format!(
            "la carpeta {} no es escribible: si instalaste con .deb, descarga la nueva release",
            parent.display()
        )),
    }
}

#[cfg(all(unix, not(target_os = "android"), not(target_vendor = "apple")))]
fn extract_tar_member(bytes: &[u8], wanted: &str) -> Result<Vec<u8>, String> {
    let decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    for entry in archive.entries().map_err(|error| error.to_string())? {
        let mut entry = entry.map_err(|error| error.to_string())?;
        let path = entry
            .path()
            .map_err(|error| error.to_string())?
            .into_owned();
        if path.file_name().and_then(|name| name.to_str()) == Some(wanted) {
            let mut content = Vec::new();
            entry
                .read_to_end(&mut content)
                .map_err(|error| error.to_string())?;
            return Ok(content);
        }
    }
    Err(format!("no se encontró «{wanted}» en el tar.gz"))
}

#[cfg(unix)]
fn write_restart_script(new: &std::path::Path, exe: &std::path::Path) -> Result<PathBuf, String> {
    let dir = temp_dir()?;
    let script = dir.join("restart.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\nsleep 1\ncp \"$1\" \"$2\" || mv \"$1\" \"$2\"\nchmod +x \"$2\"\nexec \"$2\"\n",
    )
    .map_err(|error| error.to_string())?;
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(&script)
        .map_err(|error| error.to_string())?
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).map_err(|error| error.to_string())?;
    let _ = new;
    let _ = exe;
    Ok(script)
}

#[cfg(unix)]
fn launch_restart(
    script: &std::path::Path,
    new: &std::path::Path,
    exe: &std::path::Path,
) -> Result<(), String> {
    use std::process::{Command, Stdio};
    Command::new("sh")
        .arg(script)
        .arg(new)
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("no se pudo lanzar el reinicio: {error}"))?;
    Ok(())
}

/// Aplica la actualización.
///
/// # Errores
/// Devuelve un mensaje para el usuario si no se puede actualizar (p. ej. .deb).
pub async fn install(info: &UpdateInfo) -> Result<InstallOutcome, String> {
    #[cfg(target_os = "android")]
    {
        let bytes = download(info).await?;
        let dir = cpui::files_dir()
            .ok_or_else(|| "no se pudo obtener el directorio de la app".to_owned())?;
        let path = PathBuf::from(dir).join("monitex-update.apk");
        std::fs::write(&path, &bytes)
            .map_err(|error| format!("no se pudo guardar el APK: {error}"))?;
        if cpui::install_apk_file(&path.to_string_lossy()) {
            return Ok(InstallOutcome::InstallerOpened);
        }
        return Err(
            "no se pudo abrir el instalador; revisa el permiso de apps desconocidas".to_owned(),
        );
    }
    #[cfg(not(target_os = "android"))]
    {
        let bytes = download(info).await?;
        let dir = temp_dir()?;
        #[cfg(target_os = "windows")]
        {
            let mut archive =
                zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
            let mut content = Vec::new();
            let mut found = false;
            for index in 0..archive.len() {
                let mut file = archive.by_index(index).map_err(|error| error.to_string())?;
                if file.name().ends_with("monitex.exe") {
                    file.read_to_end(&mut content)
                        .map_err(|error| error.to_string())?;
                    found = true;
                    break;
                }
            }
            if !found {
                return Err("el ZIP no contiene monitex.exe".to_owned());
            }
            let new = dir.join("monitex.exe");
            std::fs::write(&new, &content).map_err(|error| error.to_string())?;
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            check_writable(&exe)?;
            let script = dir.join("restart.cmd");
            let body = format!(
                "@echo off\r\n:wait\r\ntimeout /t 1 /nobreak >nul\r\ntasklist /FI \"PID eq {pid}\" | find \"{pid}\" >nul && goto wait\r\nmove /Y \"{new}\" \"{exe}\" >nul 2>&1 || copy /Y \"{new}\" \"{exe}\" >nul\r\nstart \"\" \"{exe}\"\r\ndel \"%~f0\"\r\n",
                pid = std::process::id(),
                new = new.display(),
                exe = exe.display(),
            );
            std::fs::write(&script, body).map_err(|error| error.to_string())?;
            use std::process::{Command, Stdio};
            Command::new("cmd")
                .args(["/C", &script.to_string_lossy()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| format!("no se pudo lanzar el reinicio: {error}"))?;
            return Ok(InstallOutcome::Restarted);
        }
        #[cfg(all(unix, not(target_vendor = "apple")))]
        {
            if let Some(appimage) = std::env::var_os("APPIMAGE") {
                let exe = PathBuf::from(appimage);
                check_writable(&exe)?;
                let new = exe.with_extension("new");
                std::fs::write(&new, &bytes).map_err(|error| error.to_string())?;
                use std::os::unix::fs::PermissionsExt;
                let mut permissions = std::fs::metadata(&new)
                    .map_err(|error| error.to_string())?
                    .permissions();
                permissions.set_mode(0o755);
                std::fs::set_permissions(&new, permissions).map_err(|error| error.to_string())?;
                let script = write_restart_script(&new, &exe)?;
                launch_restart(&script, &new, &exe)?;
                return Ok(InstallOutcome::Restarted);
            }
            let content = extract_tar_member(&bytes, "monitex")?;
            let new = dir.join("monitex");
            std::fs::write(&new, &content).map_err(|error| error.to_string())?;
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = std::fs::metadata(&new)
                .map_err(|error| error.to_string())?
                .permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(&new, permissions).map_err(|error| error.to_string())?;
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            check_writable(&exe)?;
            let script = write_restart_script(&new, &exe)?;
            launch_restart(&script, &new, &exe)?;
            return Ok(InstallOutcome::Restarted);
        }
        #[allow(unreachable_code)]
        Err(format!(
            "actualización no soportada en esta plataforma; descarga desde https://github.com/{REPO}/releases"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn notas_limpias() {
        let notes =
            super::clean_notes("**Full Changelog**: https://x/y\n- Arreglo **importante**\n");
        assert_eq!(notes, "- Arreglo importante");
        assert_eq!(super::clean_notes(""), "Mejoras y correcciones.");
    }

    #[test]
    fn semver() {
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("0.2", "0.1.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.1"));
    }
}
