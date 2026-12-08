//! Preferencias locales de la interfaz (tema claro/oscuro/sistema).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Apariencia elegida por el usuario.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    /// Sigue el tema del sistema operativo (valor por defecto).
    #[default]
    System,
    /// Tema claro.
    Light,
    /// Tema oscuro.
    Dark,
}

impl ThemePreference {
    /// Todas las opciones, en el orden del menú.
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// Nombre visible.
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Sistema",
            Self::Light => "Claro",
            Self::Dark => "Oscuro",
        }
    }

    /// Apariencia de CPUI correspondiente.
    pub fn appearance(self) -> cpui::Appearance {
        match self {
            Self::System => cpui::Appearance::System,
            Self::Light => cpui::Appearance::Light,
            Self::Dark => cpui::Appearance::Dark,
        }
    }

    /// Icono del botón/menú.
    pub fn icon(self) -> cpui::IconName {
        match self {
            Self::System => cpui::IconName::Laptop,
            Self::Light => cpui::IconName::Sun,
            Self::Dark => cpui::IconName::Moon,
        }
    }
}

/// Archivo de preferencias.
#[derive(Debug, Default, Serialize, Deserialize)]
struct PreferencesFile {
    #[serde(default)]
    theme: ThemePreference,
}

/// Ruta de `preferences.json`, junto a `session.json`.
fn path() -> PathBuf {
    crate::session::config_path().with_file_name("preferences.json")
}

/// Carga la preferencia guardada; si no existe o falla, usa el sistema.
pub fn load_theme() -> ThemePreference {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str::<PreferencesFile>(&text).ok())
        .map(|file| file.theme)
        .unwrap_or_default()
}

/// Guarda la preferencia. Los errores se ignoran: la UI sigue funcionando con
/// el tema actual aunque no se pueda escribir el archivo.
pub fn save_theme(theme: ThemePreference) {
    let file = PreferencesFile { theme };
    let Ok(text) = serde_json::to_string_pretty(&file) else {
        return;
    };
    let path = path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, text);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferencia_ida_y_vuelta() {
        for theme in ThemePreference::ALL {
            let file = PreferencesFile { theme };
            let text = serde_json::to_string(&file).unwrap();
            let parsed: PreferencesFile = serde_json::from_str(&text).unwrap();
            assert_eq!(parsed.theme, theme);
        }
    }

    #[test]
    fn por_defecto_es_sistema() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
    }
}
