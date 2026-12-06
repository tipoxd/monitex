//! Persistencia local de la sesión (servidor + token) para no pedir login en
//! cada arranque. El token es un secreto: el archivo se escribe con `0600`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Sesión guardada por la app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// URL del servidor (p. ej. `http://127.0.0.1:8787`).
    pub server: String,
    /// Token opaco de la API.
    pub token: String,
    /// Email del usuario (para mostrarlo).
    pub email: String,
}

/// Ruta del archivo de sesión (`~/.config/monitex/session.json` en Linux,
/// `getFilesDir()/session.json` en Android).
pub fn config_path() -> PathBuf {
    #[cfg(target_os = "android")]
    if let Some(dir) = cpui::files_dir() {
        return PathBuf::from(dir).join("session.json");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("monitex").join("session.json");
    }
    if cfg!(windows)
        && let Ok(appdata) = std::env::var("APPDATA")
    {
        return PathBuf::from(appdata).join("monitex").join("session.json");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
    PathBuf::from(home)
        .join(".config")
        .join("monitex")
        .join("session.json")
}

/// Carga la sesión si existe y es válida.
pub fn load() -> Option<Session> {
    let path = config_path();
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Guarda la sesión creando el directorio si hace falta.
///
/// En Android el archivo va al directorio privado de la app (sandbox).
///
/// # Errores
/// Devuelve el error de E/S si no se puede escribir.
pub fn save(session: &Session) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(session)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    std::fs::write(&path, text)?;
    restrict(&path)?;
    Ok(())
}

/// Borra la sesión guardada (logout).
pub fn clear() {
    let _ = std::fs::remove_file(config_path());
}

#[cfg(unix)]
fn restrict(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn restrict(_path: &std::path::Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sesion_ida_y_vuelta() {
        let session = Session {
            server: "http://127.0.0.1:8787".into(),
            token: "abc".into(),
            email: "yo@ejemplo.com".into(),
        };
        let text = serde_json::to_string(&session).unwrap();
        let parsed: Session = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, session);
    }
}
