//! Formato universal de exportación/importación de proyectos y monitores.
//!
//! El JSON de `monitex.projects` v1 es independiente de la base de datos y de
//! los IDs internos: describe proyectos con sus monitores anidados y puede
//! generarlo o consumirlo cualquier herramienta. Es el contrato que usan la
//! CLI (`projects export`/`projects import`), la API
//! (`GET /projects/export`, `POST /projects/import`) y la UI.
//!
//! ```json
//! {
//!   "format": "monitex.projects",
//!   "version": 1,
//!   "exported_at": 1790000000000,
//!   "projects": [
//!     {
//!       "name": "APIs Laravel",
//!       "color": null,
//!       "monitors": [
//!         {
//!           "name": "api-pagos",
//!           "kind": "http",
//!           "target": "https://api.ejemplo.com/health",
//!           "method": "GET",
//!           "headers": {"Authorization": "Bearer ..."},
//!           "expected_status": 200,
//!           "keyword": null,
//!           "interval_s": 60,
//!           "timeout_ms": 10000,
//!           "retries_down": 3,
//!           "retries_up": 2,
//!           "enabled": true
//!         }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! # Seguridad
//!
//! El archivo incluye los **headers** de cada monitor, que pueden contener
//! tokens (`Authorization: Bearer ...`). Es material sensible: no lo compartas
//! ni lo subas a repositorios. El export de la CLI lo escribe con permisos
//! `0600`.
//!
//! # Compatibilidad
//!
//! Al importar, los campos opcionales de un monitor tienen valores por defecto
//! sensatos (método `GET`, sin headers, intervalo 60 s, timeout 10 000 ms,
//! reintentos 3/2 y monitor activo), de modo que un archivo mínimo con
//! `name`, `kind` y `target` también es válido. Los campos desconocidos se
//! ignoran para no romper con extensiones de otras herramientas.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Identificador del formato (`format` en el JSON).
pub const FORMAT: &str = "monitex.projects";

/// Versión del formato que entiende esta build.
pub const VERSION: u32 = 1;

fn default_method() -> Option<String> {
    Some("GET".to_owned())
}

fn default_interval_s() -> u32 {
    60
}

fn default_timeout_ms() -> u64 {
    10_000
}

fn default_retries_down() -> u8 {
    3
}

fn default_retries_up() -> u8 {
    2
}

fn default_enabled() -> bool {
    true
}

/// Archivo completo de exportación/importación.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectsExport {
    /// Identificador del formato: siempre [`FORMAT`].
    pub format: String,
    /// Versión del formato: siempre [`VERSION`].
    pub version: u32,
    /// Instante de la exportación (ms desde epoch UTC).
    #[serde(default)]
    pub exported_at: i64,
    /// Proyectos, cada uno con sus monitores anidados.
    #[serde(default)]
    pub projects: Vec<ProjectExport>,
}

impl ProjectsExport {
    /// Número total de monitores del archivo (sumando todos los proyectos).
    pub fn monitor_count(&self) -> usize {
        self.projects
            .iter()
            .map(|project| project.monitors.len())
            .sum()
    }
}

/// Proyecto exportado con sus monitores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectExport {
    /// Nombre visible del proyecto.
    pub name: String,
    /// Color de acento opcional (`#RRGGBB`).
    #[serde(default)]
    pub color: Option<String>,
    /// Monitores del proyecto (lista anidada, no plana).
    #[serde(default)]
    pub monitors: Vec<MonitorExport>,
}

/// Monitor exportado.
///
/// Los campos con `#[serde(default)]` permiten importar archivos mínimos;
/// ver las funciones `default_*` de este módulo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorExport {
    /// Nombre visible.
    pub name: String,
    /// Tipo de chequeo: `http`, `tcp` o `heartbeat`.
    pub kind: String,
    /// URL (`http`/`heartbeat`) o `host:puerto` (`tcp`).
    pub target: String,
    /// Método HTTP (`GET`, `HEAD`, `POST`); `None` equivale a `GET`.
    #[serde(default = "default_method")]
    pub method: Option<String>,
    /// Headers extra. **Pueden contener tokens**: trátalos como secretos.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Status HTTP exacto esperado (`None` = cualquier 2xx/3xx).
    #[serde(default)]
    pub expected_status: Option<u16>,
    /// Texto que debe aparecer en el body.
    #[serde(default)]
    pub keyword: Option<String>,
    /// Frecuencia de chequeo en segundos.
    #[serde(default = "default_interval_s")]
    pub interval_s: u32,
    /// Timeout por chequeo en milisegundos.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    /// Fallos consecutivos para abrir un incidente.
    #[serde(default = "default_retries_down")]
    pub retries_down: u8,
    /// Éxitos consecutivos para resolver un incidente.
    #[serde(default = "default_retries_up")]
    pub retries_up: u8,
    /// ¿Monitor activo?
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

/// Resumen de una importación.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Proyectos creados (en dry-run: los que se crearían).
    pub projects_created: u64,
    /// Proyectos omitidos (ya existentes, duplicados en el archivo o sin nombre).
    pub projects_skipped: u64,
    /// Monitores creados (en dry-run: los que se crearían).
    pub monitors_created: u64,
    /// Monitores omitidos (inválidos para el plan o con tipo/método inválido).
    pub monitors_skipped: u64,
    /// Avisos legibles: nombres omitidos y motivos, sin datos sensibles.
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_export() -> ProjectsExport {
        ProjectsExport {
            format: FORMAT.to_owned(),
            version: VERSION,
            exported_at: 1_790_000_000_000,
            projects: vec![
                ProjectExport {
                    name: "APIs Laravel".to_owned(),
                    color: Some("#ff6600".to_owned()),
                    monitors: vec![
                        MonitorExport {
                            name: "api-pagos".to_owned(),
                            kind: "http".to_owned(),
                            target: "https://api.ejemplo.com/health".to_owned(),
                            method: Some("GET".to_owned()),
                            headers: BTreeMap::from([(
                                "Authorization".to_owned(),
                                "Bearer token".to_owned(),
                            )]),
                            expected_status: Some(200),
                            keyword: Some("ok".to_owned()),
                            interval_s: 60,
                            timeout_ms: 10_000,
                            retries_down: 3,
                            retries_up: 2,
                            enabled: true,
                        },
                        MonitorExport {
                            name: "db".to_owned(),
                            kind: "tcp".to_owned(),
                            target: "db.ejemplo.com:5432".to_owned(),
                            method: None,
                            headers: BTreeMap::new(),
                            expected_status: None,
                            keyword: None,
                            interval_s: 120,
                            timeout_ms: 5_000,
                            retries_down: 5,
                            retries_up: 2,
                            enabled: false,
                        },
                    ],
                },
                ProjectExport {
                    name: "Web".to_owned(),
                    color: None,
                    monitors: vec![],
                },
            ],
        }
    }

    #[test]
    fn constantes_estables() {
        assert_eq!(FORMAT, "monitex.projects");
        assert_eq!(VERSION, 1);
    }

    #[test]
    fn json_roundtrip() {
        let export = full_export();
        let json = serde_json::to_string(&export).expect("serializar");
        let back: ProjectsExport = serde_json::from_str(&json).expect("deserializar");
        assert_eq!(back, export);

        let value: serde_json::Value = serde_json::from_str(&json).expect("valor");
        assert_eq!(value["format"], "monitex.projects");
        assert_eq!(value["version"], 1);
        assert_eq!(value["exported_at"], 1_790_000_000_000_i64);
        assert_eq!(value["projects"][0]["name"], "APIs Laravel");
        assert_eq!(value["projects"][0]["color"], "#ff6600");
        assert_eq!(
            value["projects"][0]["monitors"][0]["headers"]["Authorization"],
            "Bearer token"
        );
        // Los campos opcionales viajan como `null` explícito: el contrato es
        // estable y otras herramientas pueden contar con las claves.
        assert!(value["projects"][1]["color"].is_null());
        assert!(value["projects"][0]["monitors"][1]["keyword"].is_null());
    }

    #[test]
    fn monitor_minimo_usa_defaults() {
        let json = r#"{
            "name": "api-pagos",
            "kind": "http",
            "target": "https://api.ejemplo.com/health"
        }"#;
        let monitor: MonitorExport = serde_json::from_str(json).expect("monitor mínimo");
        assert_eq!(monitor.name, "api-pagos");
        assert_eq!(monitor.method.as_deref(), Some("GET"));
        assert!(monitor.headers.is_empty());
        assert_eq!(monitor.expected_status, None);
        assert_eq!(monitor.keyword, None);
        assert_eq!(monitor.interval_s, 60);
        assert_eq!(monitor.timeout_ms, 10_000);
        assert_eq!(monitor.retries_down, 3);
        assert_eq!(monitor.retries_up, 2);
        assert!(monitor.enabled);
    }

    #[test]
    fn proyecto_y_archivo_minimos_usan_defaults() {
        let json = r#"{
            "format": "monitex.projects",
            "version": 1,
            "projects": [{"name": "solo un proyecto"}]
        }"#;
        let export: ProjectsExport = serde_json::from_str(json).expect("archivo mínimo");
        assert_eq!(export.exported_at, 0);
        assert_eq!(export.projects.len(), 1);
        assert_eq!(export.projects[0].color, None);
        assert!(export.projects[0].monitors.is_empty());
    }

    #[test]
    fn cuenta_monitores_del_archivo() {
        assert_eq!(full_export().monitor_count(), 2);
        let empty = ProjectsExport {
            format: FORMAT.to_owned(),
            version: VERSION,
            exported_at: 0,
            projects: vec![],
        };
        assert_eq!(empty.monitor_count(), 0);
    }

    #[test]
    fn import_report_roundtrip() {
        let report = ImportReport {
            projects_created: 2,
            projects_skipped: 1,
            monitors_created: 3,
            monitors_skipped: 0,
            warnings: vec!["proyecto «Web» ya existe en la cuenta: omitido".to_owned()],
        };
        let json = serde_json::to_string(&report).expect("serializar");
        let back: ImportReport = serde_json::from_str(&json).expect("deserializar");
        assert_eq!(back, report);
    }
}
