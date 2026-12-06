//! Proyectos: agrupación de monitores ("APIs Laravel", "webs", etc.).

use serde::{Deserialize, Serialize};

use crate::ids::{AccountId, ProjectId};
use crate::time::Timestamp;

/// Proyecto que agrupa monitores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Identificador.
    pub id: ProjectId,
    /// Cuenta dueña.
    pub account_id: AccountId,
    /// Nombre visible.
    pub name: String,
    /// Slug único dentro de la cuenta (URLs, CLI).
    pub slug: String,
    /// Color de acento opcional (`#RRGGBB`).
    pub color: Option<String>,
    /// Creación.
    pub created_at: Timestamp,
}

/// Datos para crear un proyecto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    /// Cuenta dueña.
    pub account_id: AccountId,
    /// Nombre visible.
    pub name: String,
    /// Slug (se valida `^[a-z0-9-]+$`).
    pub slug: String,
    /// Color de acento opcional.
    pub color: Option<String>,
}

/// Convierte un nombre en slug ASCII: minúsculas, espacios → `-`.
pub fn slugify(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut last_was_dash = false;
    for character in name.chars() {
        let lowered = character.to_ascii_lowercase();
        if lowered.is_ascii_alphanumeric() {
            slug.push(lowered);
            last_was_dash = false;
        } else if !last_was_dash && !slug.is_empty() {
            slug.push('-');
            last_was_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "proyecto".to_owned()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_predecibles() {
        assert_eq!(slugify("APIs Laravel"), "apis-laravel");
        assert_eq!(slugify("  Web  Landing  "), "web-landing");
        assert_eq!(slugify("proyecto_personal.v2"), "proyecto-personal-v2");
        assert_eq!(slugify("###"), "proyecto");
        assert_eq!(slugify("Ñandú y Álvaro"), "and-y-lvaro");
    }
}
