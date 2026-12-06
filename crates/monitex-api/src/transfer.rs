//! Exportación e importación de proyectos y monitores (`monitex.projects` v1).
//!
//! La lógica es genérica sobre [`Store`] para poder probarla contra SQLite
//! (en memoria o no) sin pasar por HTTP. Los handlers axum de los endpoints
//! `GET /api/v1/projects/export` y `POST /api/v1/projects/import` viven aquí
//! mismo y se registran en [`crate::router`].
//!
//! # Seguridad
//!
//! El JSON **incluye los headers** de cada monitor, que suelen contener tokens
//! (`Authorization: Bearer ...`). El archivo exportado es sensible: la CLI lo
//! escribe con permisos `0600` y la API no lo cachea (nunca se sirve a terceros).
//!
//! La importación valida antes de escribir: formato/versión, tamaño máximo del
//! archivo y cuotas del plan. Después salta conflictos (proyecto ya existente,
//! nombre repetido en el archivo) y monitores inválidos, dejando el detalle en
//! [`ImportReport::warnings`] (solo nombres del propio archivo, nunca valores de
//! headers).

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use axum::Json;
use axum::extract::{Extension, State};

use monitex_core::Store;
use monitex_core::account::Account;
use monitex_core::ids::{AccountId, ProjectId};
use monitex_core::monitor::{HttpMethod, Monitor, MonitorKind, NewMonitor};
use monitex_core::plan::Plan;
use monitex_core::project::{NewProject, slugify};
use monitex_core::repo::{MonitorFilter, StorageError};
use monitex_core::time::unix_ms;
use monitex_core::transfer::{
    FORMAT, ImportReport, MonitorExport, ProjectExport, ProjectsExport, VERSION,
};

use crate::AppState;
use crate::auth::AuthCtx;
use crate::error::ApiError;

/// Cuerpo máximo aceptado por `POST /api/v1/projects/import` (5 MB).
pub const MAX_IMPORT_BODY_BYTES: usize = 5 * 1024 * 1024;
/// Máximo de proyectos que acepta un archivo importado (anti-DoS).
pub const MAX_IMPORT_PROJECTS: usize = 200;
/// Máximo de monitores que acepta un archivo importado (anti-DoS).
pub const MAX_IMPORT_MONITORS: usize = 5_000;

/// Fallo de una importación, tipado para mapearlo a un status HTTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportFailure {
    /// Datos inválidos (formato, versión, límites del archivo) → 400.
    Validation(String),
    /// La importación excede la cuota del plan → 402.
    Quota {
        /// Recurso limitado (`projects` o `monitors`).
        resource: String,
        /// Máximo permitido por el plan.
        allowed: i64,
        /// Consumo actual antes de importar.
        current: i64,
        /// Elementos que la importación añadiría.
        requested: i64,
    },
    /// Falla interna (base de datos) → 500.
    Internal(String),
}

impl ImportFailure {
    /// Mensaje legible, sin datos sensibles del archivo.
    pub fn message(&self) -> String {
        match self {
            Self::Validation(message) | Self::Internal(message) => message.clone(),
            Self::Quota {
                resource,
                allowed,
                current,
                requested,
            } => format!(
                "cuota del plan insuficiente: la importación crearía {requested} {} y el plan permite {allowed} (actuales: {current}). Mejora de plan o usa self-hosted.",
                resource_label(resource)
            ),
        }
    }
}

impl fmt::Display for ImportFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl From<StorageError> for ImportFailure {
    fn from(error: StorageError) -> Self {
        Self::Internal(format!("base de datos: {error}"))
    }
}

fn resource_label(resource: &str) -> &str {
    match resource {
        "projects" => "proyectos",
        "monitors" => "monitores",
        other => other,
    }
}

// --------------------------------------------------------------------------
// Endpoints
// --------------------------------------------------------------------------

/// `GET /api/v1/projects/export`: descarga la cuenta en JSON universal.
///
/// Incluye los headers de los monitores (pueden ser secretos) y **no** incluye
/// IDs internos, tokens de canales de notificación ni historial de chequeos.
///
/// # Errores
/// 500 si falla la base de datos.
pub async fn export_projects_handler(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> Result<Json<ProjectsExport>, ApiError> {
    export_projects(&state.store, ctx.account.id)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

/// `POST /api/v1/projects/import`: importa un JSON `monitex.projects` v1.
///
/// El cuerpo está limitado a 5 MB. Devuelve un [`ImportReport`] con lo creado,
/// lo omitido y los avisos.
///
/// # Errores
/// 400 si el formato/versión o los límites no valen; 402 si la cuota del plan
/// no permite la importación; 500 si falla la base de datos.
pub async fn import_projects_handler(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(export): Json<ProjectsExport>,
) -> Result<Json<ImportReport>, ApiError> {
    import_impl(&state.store, &ctx.account, &export, false)
        .await
        .map(Json)
        .map_err(import_failure_to_api)
}

fn import_failure_to_api(failure: ImportFailure) -> ApiError {
    match failure {
        ImportFailure::Validation(message) => ApiError::validation(message),
        ImportFailure::Quota {
            resource,
            allowed,
            current,
            ..
        } => ApiError::plan_limit(&resource, allowed, current),
        ImportFailure::Internal(message) => ApiError::internal(message),
    }
}

// --------------------------------------------------------------------------
// Exportación
// --------------------------------------------------------------------------

/// Exporta todos los proyectos y monitores de una cuenta.
///
/// Incluye los headers de cada monitor (material sensible) y no incluye IDs,
/// tokens de canales ni historial.
///
/// # Errores
/// Devuelve un mensaje legible si falla la base de datos.
pub async fn export_projects<S: Store>(
    store: &S,
    account: AccountId,
) -> Result<ProjectsExport, String> {
    let projects = store
        .list_projects(account)
        .await
        .map_err(|error| format!("no se pudieron leer los proyectos: {error}"))?;
    let monitors = store
        .list_monitors(&MonitorFilter {
            account: Some(account),
            ..MonitorFilter::default()
        })
        .await
        .map_err(|error| format!("no se pudieron leer los monitores: {error}"))?;

    let mut by_project: BTreeMap<i64, Vec<&Monitor>> = BTreeMap::new();
    for monitor in &monitors {
        by_project
            .entry(monitor.project_id.as_i64())
            .or_default()
            .push(monitor);
    }

    let exported = projects
        .iter()
        .map(|project| ProjectExport {
            name: project.name.clone(),
            color: project.color.clone(),
            monitors: by_project
                .get(&project.id.as_i64())
                .map(|list| list.iter().map(|monitor| monitor_export(monitor)).collect())
                .unwrap_or_default(),
        })
        .collect();

    Ok(ProjectsExport {
        format: FORMAT.to_owned(),
        version: VERSION,
        exported_at: unix_ms(),
        projects: exported,
    })
}

fn monitor_export(monitor: &Monitor) -> MonitorExport {
    MonitorExport {
        name: monitor.name.clone(),
        kind: monitor.kind.as_str().to_owned(),
        target: monitor.target.clone(),
        method: Some(monitor.method.as_str().to_owned()),
        headers: monitor.headers.iter().cloned().collect(),
        expected_status: monitor.expected_status,
        keyword: monitor.keyword.clone(),
        interval_s: monitor.interval_s,
        timeout_ms: monitor.timeout_ms,
        retries_down: monitor.retries_down,
        retries_up: monitor.retries_up,
        enabled: monitor.enabled,
    }
}

// --------------------------------------------------------------------------
// Importación
// --------------------------------------------------------------------------

/// Importa un archivo validado en la cuenta indicada.
///
/// No es atómico: los proyectos/monitores válidos se crean y los conflictos o
/// inválidos se saltan, quedando contados en [`ImportReport`]. Antes de crear
/// nada valida formato, versión, límites del archivo y cuotas del plan.
///
/// # Errores
/// Devuelve un mensaje legible (sin secretos) si el archivo no es válido, si no
/// cabe en la cuota del plan o si falla la base de datos.
pub async fn import_projects<S: Store>(
    store: &S,
    account: &Account,
    export: &ProjectsExport,
) -> Result<ImportReport, String> {
    import_impl(store, account, export, false)
        .await
        .map_err(|failure| failure.message())
}

/// Valida una importación **sin crear nada** (dry-run de la CLI).
///
/// Devuelve el mismo [`ImportReport`] que se obtendría al importar, pero con
/// los contadores `*_created` indicando lo que *se crearía*. Aplica las mismas
/// validaciones (formato, versión, límites, cuotas y monitores inválidos).
///
/// # Errores
/// Devuelve un mensaje legible si el archivo no se podría importar.
pub async fn validate_import<S: Store>(
    store: &S,
    account: &Account,
    export: &ProjectsExport,
) -> Result<ImportReport, String> {
    import_impl(store, account, export, true)
        .await
        .map_err(|failure| failure.message())
}

async fn import_impl<S: Store>(
    store: &S,
    account: &Account,
    export: &ProjectsExport,
    dry_run: bool,
) -> Result<ImportReport, ImportFailure> {
    validate_envelope(export)?;
    if export.projects.len() > MAX_IMPORT_PROJECTS {
        return Err(ImportFailure::Validation(format!(
            "el archivo trae {} proyectos y el máximo por importación es {MAX_IMPORT_PROJECTS}",
            export.projects.len()
        )));
    }
    let total_monitors = export.monitor_count();
    if total_monitors > MAX_IMPORT_MONITORS {
        return Err(ImportFailure::Validation(format!(
            "el archivo trae {total_monitors} monitores y el máximo por importación es {MAX_IMPORT_MONITORS}"
        )));
    }

    let plan = store.plan(&account.plan_code).await?;
    let existing = store.list_projects(account.id).await?;
    let existing_names: HashSet<String> = existing
        .iter()
        .map(|project| project.name.trim().to_owned())
        .collect();
    let mut used_slugs: HashSet<String> = existing
        .iter()
        .map(|project| project.slug.clone())
        .collect();

    let mut report = ImportReport::default();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut candidates: Vec<&ProjectExport> = Vec::with_capacity(export.projects.len());

    // Clasificar proyectos: omitir los que no se pueden crear (sin tocar sus
    // monitores) y detectar conflictos antes de comprobar cuotas.
    for project in &export.projects {
        let name = project.name.trim();
        if name.is_empty() {
            report.projects_skipped += 1;
            report
                .warnings
                .push("proyecto sin nombre: omitido".to_owned());
            continue;
        }
        if !seen_names.insert(name.to_owned()) {
            report.projects_skipped += 1;
            report.warnings.push(format!(
                "proyecto «{name}» duplicado en el archivo: omitido"
            ));
            continue;
        }
        if existing_names.contains(name) {
            report.projects_skipped += 1;
            report.warnings.push(format!(
                "el proyecto «{name}» ya existe en la cuenta: omitido"
            ));
            continue;
        }
        candidates.push(project);
    }

    let requested_projects = candidates.len();
    let requested_monitors: usize = candidates
        .iter()
        .map(|project| project.monitors.len())
        .sum();
    let current_projects = store.count_projects(account.id).await?;
    ensure_quota(
        "projects",
        plan.max_projects,
        current_projects,
        requested_projects,
    )?;
    let current_monitors = store.count_monitors(account.id).await?;
    ensure_quota(
        "monitors",
        plan.max_monitors,
        current_monitors,
        requested_monitors,
    )?;

    for project in candidates {
        let name = project.name.trim().to_owned();
        let slug = unique_slug(&name, &mut used_slugs);
        let project_id = if dry_run {
            // El id no se usa para validar el monitor; cualquiera vale.
            ProjectId::new(0)
        } else {
            store
                .create_project(&NewProject {
                    account_id: account.id,
                    name: name.clone(),
                    slug,
                    color: project.color.clone(),
                })
                .await?
                .id
        };
        report.projects_created += 1;

        for monitor in &project.monitors {
            match build_monitor(account.id, project_id, &plan, monitor) {
                Ok(new_monitor) => {
                    if !dry_run {
                        store.create_monitor(&new_monitor).await?;
                    }
                    report.monitors_created += 1;
                }
                Err(reason) => {
                    report.monitors_skipped += 1;
                    report.warnings.push(format!(
                        "monitor «{}» (proyecto «{name}»): {reason}",
                        monitor.name.trim()
                    ));
                }
            }
        }
    }

    Ok(report)
}

fn validate_envelope(export: &ProjectsExport) -> Result<(), ImportFailure> {
    if export.format != FORMAT {
        return Err(ImportFailure::Validation(format!(
            "formato no reconocido: se esperaba «{FORMAT}» y llegó «{}»",
            export.format
        )));
    }
    if export.version != VERSION {
        return Err(ImportFailure::Validation(format!(
            "versión no soportada: se esperaba {VERSION} y llegó {}",
            export.version
        )));
    }
    Ok(())
}

fn ensure_quota(
    resource: &str,
    allowed: i64,
    current: i64,
    requested: usize,
) -> Result<(), ImportFailure> {
    // Sin tope o sin nada que crear: la importación no puede empeorar la cuota
    // (una cuenta ya por encima del límite aún puede importar archivos cuyos
    // proyectos se saltan todos por conflicto).
    if allowed < 0 || requested == 0 {
        return Ok(());
    }
    let requested = i64::try_from(requested).unwrap_or(i64::MAX);
    if current.saturating_add(requested) > allowed {
        return Err(ImportFailure::Quota {
            resource: resource.to_owned(),
            allowed,
            current,
            requested,
        });
    }
    Ok(())
}

/// Construye y valida el `NewMonitor` de un monitor exportado.
///
/// Devuelve el motivo legible si el tipo/método no se reconoce o si no pasa
/// [`NewMonitor::validate`]. Nunca incluye valores de headers en el motivo.
fn build_monitor(
    account_id: AccountId,
    project_id: ProjectId,
    plan: &Plan,
    export: &MonitorExport,
) -> Result<NewMonitor, String> {
    let kind = MonitorKind::from_str_lossy(export.kind.trim()).ok_or_else(|| {
        format!(
            "tipo inválido «{}» (usa http, tcp o heartbeat)",
            export.kind
        )
    })?;
    let method = match export
        .method
        .as_deref()
        .map(str::trim)
        .filter(|method| !method.is_empty())
    {
        Some(raw) => HttpMethod::from_str_lossy(raw)
            .ok_or_else(|| format!("método HTTP inválido «{raw}» (usa GET, HEAD o POST)"))?,
        None => HttpMethod::Get,
    };
    let new_monitor = NewMonitor {
        account_id,
        project_id,
        name: export.name.trim().to_owned(),
        kind,
        target: export.target.trim().to_owned(),
        method,
        headers: export
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        expected_status: export.expected_status,
        keyword: export.keyword.clone(),
        interval_s: export.interval_s,
        timeout_ms: export.timeout_ms,
        retries_down: export.retries_down,
        retries_up: export.retries_up,
        enabled: export.enabled,
    };
    new_monitor
        .validate(plan)
        .map_err(|error| error.to_string())?;
    Ok(new_monitor)
}

/// Slug libre a partir del nombre: `apis-laravel`, `apis-laravel-2`, ...
fn unique_slug(name: &str, used: &mut HashSet<String>) -> String {
    let base = slugify(name);
    if used.insert(base.clone()) {
        return base;
    }
    let mut suffix = 2_u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitex_store::SqliteStore;

    async fn test_store() -> (SqliteStore, Account) {
        let store = SqliteStore::open_in_memory().await.expect("store");
        store.migrate().await.expect("migrate");
        let account = store.bootstrap().await.expect("bootstrap");
        (store, account)
    }

    fn monitor(name: &str, kind: &str, target: &str, headers: &[(&str, &str)]) -> MonitorExport {
        MonitorExport {
            name: name.to_owned(),
            kind: kind.to_owned(),
            target: target.to_owned(),
            method: Some("GET".to_owned()),
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            expected_status: Some(200),
            keyword: None,
            interval_s: 60,
            timeout_ms: 10_000,
            retries_down: 3,
            retries_up: 2,
            enabled: true,
        }
    }

    /// Dos proyectos con un monitor cada uno (el primero con header secreto).
    fn sample_export() -> ProjectsExport {
        ProjectsExport {
            format: FORMAT.to_owned(),
            version: VERSION,
            exported_at: 1_790_000_000_000,
            projects: vec![
                ProjectExport {
                    name: "APIs Laravel".to_owned(),
                    color: Some("#ff6600".to_owned()),
                    monitors: vec![monitor(
                        "api-pagos",
                        "http",
                        "https://api.ejemplo.com/health",
                        &[("Authorization", "Bearer token-secreto")],
                    )],
                },
                ProjectExport {
                    name: "Web".to_owned(),
                    color: None,
                    monitors: vec![monitor("web", "http", "https://web.ejemplo.com", &[])],
                },
            ],
        }
    }

    async fn create_monitor_direct(
        store: &SqliteStore,
        account: &Account,
        project_id: ProjectId,
        name: &str,
    ) {
        let plan = store.plan(&account.plan_code).await.expect("plan");
        let monitor = NewMonitor {
            account_id: account.id,
            project_id,
            name: name.to_owned(),
            kind: MonitorKind::Http,
            target: "https://api.ejemplo.com/health".to_owned(),
            method: HttpMethod::Get,
            headers: vec![(
                "Authorization".to_owned(),
                "Bearer token-secreto".to_owned(),
            )],
            expected_status: Some(200),
            keyword: None,
            interval_s: 60,
            timeout_ms: 10_000,
            retries_down: 3,
            retries_up: 2,
            enabled: true,
        };
        monitor.validate(&plan).expect("validar");
        store.create_monitor(&monitor).await.expect("monitor");
    }

    #[tokio::test]
    async fn exporta_dos_proyectos_con_sus_monitores() {
        let (store, account) = test_store().await;
        let first = store
            .create_project(&NewProject {
                account_id: account.id,
                name: "APIs Laravel".to_owned(),
                slug: "apis-laravel".to_owned(),
                color: Some("#ff6600".to_owned()),
            })
            .await
            .expect("proyecto 1");
        let second = store
            .create_project(&NewProject {
                account_id: account.id,
                name: "Web".to_owned(),
                slug: "web".to_owned(),
                color: None,
            })
            .await
            .expect("proyecto 2");
        create_monitor_direct(&store, &account, first.id, "api-pagos").await;
        create_monitor_direct(&store, &account, second.id, "web").await;

        let export = export_projects(&store, account.id).await.expect("export");
        assert_eq!(export.format, FORMAT);
        assert_eq!(export.version, VERSION);
        assert!(export.exported_at > 0);
        assert_eq!(export.projects.len(), 2);
        assert_eq!(export.monitor_count(), 2);

        assert_eq!(export.projects[0].name, "APIs Laravel");
        assert_eq!(export.projects[0].color.as_deref(), Some("#ff6600"));
        assert_eq!(export.projects[0].monitors.len(), 1);
        assert_eq!(
            export.projects[0].monitors[0].headers.get("Authorization"),
            Some(&"Bearer token-secreto".to_owned())
        );
        assert_eq!(
            export.projects[0].monitors[0].method.as_deref(),
            Some("GET")
        );
        assert_eq!(export.projects[1].name, "Web");
        assert_eq!(export.projects[1].monitors[0].name, "web");

        // Sin IDs internos ni historial en el JSON: es universal.
        let json = serde_json::to_string(&export).expect("json");
        assert!(!json.contains("account_id"));
        assert!(!json.contains("project_id"));
        assert!(!json.contains("created_at"));
    }

    #[tokio::test]
    async fn importa_todo_en_cuenta_vacia_con_headers() {
        let (store, account) = test_store().await;
        let report = import_projects(&store, &account, &sample_export())
            .await
            .expect("import");
        assert_eq!(report.projects_created, 2);
        assert_eq!(report.projects_skipped, 0);
        assert_eq!(report.monitors_created, 2);
        assert_eq!(report.monitors_skipped, 0);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        let monitors = store
            .list_monitors(&MonitorFilter {
                account: Some(account.id),
                ..MonitorFilter::default()
            })
            .await
            .expect("monitores");
        assert_eq!(monitors.len(), 2);
        let pagos = monitors
            .iter()
            .find(|monitor| monitor.name == "api-pagos")
            .expect("api-pagos");
        assert_eq!(
            pagos.headers,
            vec![(
                "Authorization".to_owned(),
                "Bearer token-secreto".to_owned()
            )]
        );
        assert_eq!(pagos.kind, MonitorKind::Http);
        assert_eq!(pagos.method, HttpMethod::Get);
        assert_eq!(pagos.expected_status, Some(200));

        // Y un export posterior reproduce lo importado.
        let exported = export_projects(&store, account.id).await.expect("export");
        assert_eq!(exported.projects.len(), 2);
        assert_eq!(exported.monitor_count(), 2);
    }

    #[tokio::test]
    async fn import_salta_proyecto_ya_existente_sin_tocar_sus_monitores() {
        let (store, account) = test_store().await;
        let existing = store
            .create_project(&NewProject {
                account_id: account.id,
                name: "APIs Laravel".to_owned(),
                slug: "apis-laravel".to_owned(),
                color: None,
            })
            .await
            .expect("proyecto existente");

        let report = import_projects(&store, &account, &sample_export())
            .await
            .expect("import");
        assert_eq!(report.projects_created, 1);
        assert_eq!(report.projects_skipped, 1);
        assert_eq!(report.monitors_created, 1);
        assert_eq!(report.monitors_skipped, 0);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("APIs Laravel")),
            "{:?}",
            report.warnings
        );

        let untouched = store
            .list_monitors(&MonitorFilter {
                account: Some(account.id),
                project: Some(existing.id),
                ..MonitorFilter::default()
            })
            .await
            .expect("monitores del existente");
        assert!(untouched.is_empty());
        assert_eq!(store.count_projects(account.id).await.expect("count"), 2);
    }

    #[tokio::test]
    async fn import_salta_duplicados_dentro_del_archivo() {
        let (store, account) = test_store().await;
        let mut export = sample_export();
        export.projects.push(ProjectExport {
            name: "Web".to_owned(),
            color: None,
            monitors: vec![monitor("web-2", "http", "https://web2.ejemplo.com", &[])],
        });

        let report = import_projects(&store, &account, &export)
            .await
            .expect("import");
        assert_eq!(report.projects_created, 2);
        assert_eq!(report.projects_skipped, 1);
        assert_eq!(report.monitors_created, 2);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("duplicado")),
            "{:?}",
            report.warnings
        );
    }

    #[tokio::test]
    async fn import_salta_monitores_invalidos_sin_abortar() {
        let (store, account) = test_store().await;
        let mut export = sample_export();
        // Tipo desconocido y target inválido: dos monitores omitidos.
        export.projects[1]
            .monitors
            .push(monitor("ftp", "ftp", "ftp://ejemplo.com", &[]));
        export.projects[1]
            .monitors
            .push(monitor("sin-esquema", "http", "api.ejemplo.com", &[]));

        let report = import_projects(&store, &account, &export)
            .await
            .expect("import");
        assert_eq!(report.projects_created, 2);
        assert_eq!(report.monitors_created, 2);
        assert_eq!(report.monitors_skipped, 2);
        assert_eq!(
            report
                .warnings
                .iter()
                .filter(|warning| warning.contains("monitor"))
                .count(),
            2
        );
    }

    #[tokio::test]
    async fn import_falla_si_el_plan_no_permite_los_proyectos() {
        let (store, account) = test_store().await;
        store
            .set_account_plan(account.id, "free")
            .await
            .expect("plan free");
        let account = store.account(account.id).await.expect("account");

        let error = import_projects(&store, &account, &sample_export())
            .await
            .expect_err("debe fallar por cuota");
        assert!(error.contains("cuota"), "{error}");
        // No se creó nada.
        assert_eq!(store.count_projects(account.id).await.expect("count"), 0);
        assert_eq!(store.count_monitors(account.id).await.expect("count"), 0);
    }

    #[tokio::test]
    async fn import_falla_si_el_plan_no_permite_los_monitores() {
        let (store, account) = test_store().await;
        store
            .set_account_plan(account.id, "free")
            .await
            .expect("plan free");
        let account = store.account(account.id).await.expect("account");

        // Un proyecto con 6 monitores: free permite 5.
        let mut export = sample_export();
        export.projects = vec![export.projects[0].clone()];
        for index in 0..5 {
            export.projects[0].monitors.push(monitor(
                &format!("extra-{index}"),
                "http",
                "https://extra.ejemplo.com",
                &[],
            ));
        }

        let error = import_projects(&store, &account, &export)
            .await
            .expect_err("debe fallar por cuota de monitores");
        assert!(error.contains("monitores"), "{error}");
        assert_eq!(store.count_projects(account.id).await.expect("count"), 0);
        assert_eq!(store.count_monitors(account.id).await.expect("count"), 0);
    }

    #[tokio::test]
    async fn import_rechaza_formato_y_version_invalidos() {
        let (store, account) = test_store().await;

        let mut export = sample_export();
        export.format = "otra.herramienta".to_owned();
        let error = import_projects(&store, &account, &export)
            .await
            .expect_err("formato inválido");
        assert!(error.contains("formato"), "{error}");

        let mut export = sample_export();
        export.version = 99;
        let error = import_projects(&store, &account, &export)
            .await
            .expect_err("versión inválida");
        assert!(error.contains("versión"), "{error}");

        assert_eq!(store.count_projects(account.id).await.expect("count"), 0);
    }

    #[tokio::test]
    async fn import_rechaza_archivos_demasiado_grandes() {
        let (store, account) = test_store().await;
        let mut export = sample_export();
        export.projects = (0..=MAX_IMPORT_PROJECTS)
            .map(|index| ProjectExport {
                name: format!("proyecto-{index}"),
                color: None,
                monitors: vec![],
            })
            .collect();
        let error = import_projects(&store, &account, &export)
            .await
            .expect_err("demasiados proyectos");
        assert!(error.contains("máximo"), "{error}");
        assert_eq!(store.count_projects(account.id).await.expect("count"), 0);
    }

    #[tokio::test]
    async fn validacion_previa_no_crea_nada() {
        let (store, account) = test_store().await;
        let preview = validate_import(&store, &account, &sample_export())
            .await
            .expect("validar");
        assert_eq!(preview.projects_created, 2);
        assert_eq!(preview.monitors_created, 2);
        assert_eq!(store.count_projects(account.id).await.expect("count"), 0);
        assert_eq!(store.count_monitors(account.id).await.expect("count"), 0);
    }

    #[tokio::test]
    async fn cuenta_por_encima_de_cuota_puede_importar_si_todo_se_salta() {
        let (store, account) = test_store().await;
        for (name, slug) in [("APIs Laravel", "apis-laravel"), ("Web", "web")] {
            store
                .create_project(&NewProject {
                    account_id: account.id,
                    name: name.to_owned(),
                    slug: slug.to_owned(),
                    color: None,
                })
                .await
                .expect("proyecto");
        }
        // La cuenta queda por encima de la cuota de `free` (2 > 1).
        store
            .set_account_plan(account.id, "free")
            .await
            .expect("plan free");
        let account = store.account(account.id).await.expect("account");

        let report = import_projects(&store, &account, &sample_export())
            .await
            .expect("no debe fallar: no se crearía nada");
        assert_eq!(report.projects_created, 0);
        assert_eq!(report.projects_skipped, 2);
        assert_eq!(report.monitors_created, 0);
    }

    #[tokio::test]
    async fn slug_colisiona_y_se_resuelve_con_sufijo() {
        let (store, account) = test_store().await;
        store
            .create_project(&NewProject {
                account_id: account.id,
                name: "Otra cosa".to_owned(),
                slug: "web".to_owned(),
                color: None,
            })
            .await
            .expect("proyecto con slug web");
        let mut export = sample_export();
        export.projects = vec![ProjectExport {
            name: "Web".to_owned(),
            color: None,
            monitors: vec![],
        }];
        let report = import_projects(&store, &account, &export)
            .await
            .expect("import");
        assert_eq!(report.projects_created, 1);
        let projects = store.list_projects(account.id).await.expect("proyectos");
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[1].slug, "web-2");
    }

    #[tokio::test]
    async fn reporte_de_importacion_indica_creados_y_omitidos() {
        let (store, account) = test_store().await;
        store
            .create_project(&NewProject {
                account_id: account.id,
                name: "Web".to_owned(),
                slug: "web".to_owned(),
                color: None,
            })
            .await
            .expect("proyecto existente");
        let report = import_projects(&store, &account, &sample_export())
            .await
            .expect("import");
        assert_eq!(report.projects_created, 1);
        assert_eq!(report.projects_skipped, 1);
        assert_eq!(report.monitors_created, 1);
        let json = serde_json::to_string(&report).expect("json");
        assert!(json.contains("\"projects_created\":1"));
    }
}
