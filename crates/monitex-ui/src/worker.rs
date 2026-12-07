//! Hilo de trabajo HTTP: la UI (inmediate mode) nunca bloquea.
//!
//! Un hilo con un runtime Tokio propio ejecuta las peticiones en serie, manda
//! el resultado por canal y despierta a la UI con el [`Waker`] de CPUI.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use cpui::Waker;
use monitex_client::Client;
use monitex_core::api_types::{
    ChannelDto, CreateChannelRequest, CreateMonitorRequest, CreateProjectRequest,
    DailyReportResponse, HeartbeatDto, IncidentDto, MonitorDto, SummaryDto, UpdateMonitorRequest,
};
use monitex_core::transfer::{ImportReport, ProjectsExport};

use crate::session::Session;
use crate::update::{InstallOutcome, UpdateInfo};

/// A dónde volver después de guardar un formulario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedTarget {
    /// Panel principal.
    Dashboard,
    /// Canales.
    Channels,
    /// Quedarse donde está.
    Stay,
}

/// Órdenes de la UI al hilo HTTP.
#[derive(Debug)]
pub enum Command {
    /// Login contra un servidor y carga inicial del dashboard.
    Login {
        /// URL del servidor.
        server: String,
        /// Email.
        email: String,
        /// Contraseña.
        password: String,
    },
    /// Recargar el dashboard.
    Refresh {
        /// Sesión.
        session: Session,
    },
    /// Cargar chequeos e incidentes de un monitor.
    LoadDetail {
        /// Sesión.
        session: Session,
        /// Monitor.
        monitor_id: i64,
    },
    /// Cargar el reporte diario de los últimos `days` días.
    LoadReports {
        /// Sesión.
        session: Session,
        /// Días del periodo.
        days: u32,
    },
    /// Activar o pausar un monitor.
    ToggleMonitor {
        /// Sesión.
        session: Session,
        /// Monitor.
        monitor_id: i64,
        /// Nuevo estado.
        enabled: bool,
    },
    /// Duplicar un monitor.
    DuplicateMonitor {
        /// Sesión.
        session: Session,
        /// Monitor original.
        monitor_id: i64,
    },
    /// Editar un monitor.
    UpdateMonitor {
        /// Sesión.
        session: Session,
        /// Monitor.
        monitor_id: i64,
        /// Cambios.
        request: UpdateMonitorRequest,
    },
    /// Mover un monitor a otro proyecto (y opcionalmente borrar el proyecto que
    /// queda vacío).
    MoveMonitor {
        /// Sesión.
        session: Session,
        /// Monitor.
        monitor_id: i64,
        /// Proyecto destino.
        project_id: i64,
        /// Proyecto origen que quedará vacío (se borra si existe).
        delete_project: Option<i64>,
    },
    /// Borrar un proyecto (y sus monitores).
    DeleteProject {
        /// Sesión.
        session: Session,
        /// Proyecto.
        project_id: i64,
    },
    /// Borrar un monitor.
    DeleteMonitor {
        /// Sesión.
        session: Session,
        /// Monitor.
        monitor_id: i64,
    },
    /// Exportar todos los proyectos a un archivo JSON.
    ExportProjects {
        /// Sesión.
        session: Session,
        /// Ruta de destino.
        path: PathBuf,
    },
    /// Importar proyectos desde un archivo JSON.
    ImportProjects {
        /// Sesión.
        session: Session,
        /// Ruta de origen.
        path: PathBuf,
    },
    /// Crear un proyecto.
    CreateProject {
        /// Sesión.
        session: Session,
        /// Nombre.
        name: String,
    },
    /// Crear un monitor.
    CreateMonitor {
        /// Sesión.
        session: Session,
        /// Configuración.
        request: CreateMonitorRequest,
    },
    /// Comprobar si hay una actualización en GitHub.
    CheckUpdate,
    /// Descargar e instalar una actualización.
    InstallUpdate {
        /// Datos de la release.
        info: UpdateInfo,
    },
    /// Pedir un código de recuperación de contraseña.
    ForgotPassword {
        /// Servidor.
        server: String,
        /// Email.
        email: String,
    },
    /// Restablecer la contraseña con el código.
    ResetPassword {
        /// Servidor.
        server: String,
        /// Email.
        email: String,
        /// Código.
        code: String,
        /// Contraseña nueva.
        new_password: String,
    },
    /// Cargar el estado de seguridad de la cuenta.
    LoadSecurity {
        /// Sesión.
        session: Session,
    },
    /// Pedir código para cambiar la contraseña.
    RequestChangeCode {
        /// Sesión.
        session: Session,
        /// `email` o `totp`.
        method: String,
    },
    /// Cambiar la contraseña (autenticado).
    ChangePassword {
        /// Sesión.
        session: Session,
        /// Petición.
        request: monitex_core::api_types::ChangePasswordRequest,
    },
    /// Generar el secreto 2FA.
    TwoFactorSetup {
        /// Sesión.
        session: Session,
    },
    /// Activar 2FA con el código.
    TwoFactorEnable {
        /// Sesión.
        session: Session,
        /// Código TOTP.
        code: String,
    },
    /// Desactivar 2FA.
    TwoFactorDisable {
        /// Sesión.
        session: Session,
        /// Contraseña.
        password: String,
        /// Código TOTP.
        code: String,
    },
    /// Cargar el favicon de un monitor.
    LoadMonitorIcon {
        /// Sesión.
        session: Session,
        /// Monitor.
        monitor_id: i64,
    },
    /// Cargar canales.
    LoadChannels {
        /// Sesión.
        session: Session,
    },
    /// Crear un canal.
    CreateChannel {
        /// Sesión.
        session: Session,
        /// Configuración + secreto.
        request: CreateChannelRequest,
    },
    /// Activar o pausar un canal.
    SetChannelEnabled {
        /// Sesión.
        session: Session,
        /// Canal.
        channel_id: i64,
        /// Nuevo estado.
        enabled: bool,
    },
    /// Borrar un canal.
    DeleteChannel {
        /// Sesión.
        session: Session,
        /// Canal.
        channel_id: i64,
    },
    /// Enviar un mensaje de prueba por un canal.
    TestChannel {
        /// Sesión.
        session: Session,
        /// Canal.
        channel_id: i64,
    },
    /// Revocar la sesión en el servidor (mejor esfuerzo).
    Logout {
        /// Sesión.
        session: Session,
    },
}

/// Eventos del hilo HTTP hacia la UI.
#[derive(Debug)]
pub enum Event {
    /// Login correcto con el dashboard inicial.
    LoggedIn {
        /// Sesión nueva.
        session: Session,
        /// Datos del dashboard.
        summary: SummaryDto,
    },
    /// Dashboard recargado.
    Summary(SummaryDto),
    /// Detalle de monitor cargado.
    Detail {
        /// Monitor.
        monitor_id: i64,
        /// Chequeos.
        checks: Vec<HeartbeatDto>,
        /// Incidentes.
        incidents: Vec<IncidentDto>,
        /// Estadísticas agregadas (si se pudieron cargar).
        stats: Option<monitex_core::api_types::MonitorStatsDto>,
    },
    /// Monitor actualizado (pausa rápida).
    MonitorUpdated(MonitorDto),
    /// Favicon de un monitor (PNG normalizado o `None` si no hay).
    MonitorIcon {
        /// Monitor.
        monitor_id: i64,
        /// PNG.
        png: Option<Vec<u8>>,
    },
    /// Canales cargados.
    Channels(Vec<ChannelDto>),
    /// Proyectos exportados a un archivo.
    ProjectsExported {
        /// Ruta escrita.
        path: PathBuf,
        /// Proyectos exportados.
        projects: usize,
        /// Monitores exportados.
        monitors: usize,
    },
    /// Proyectos importados desde un archivo.
    ProjectsImported(ImportReport),
    /// Reporte diario cargado.
    DailyReport(DailyReportResponse),
    /// Mensaje de resultado para mostrar.
    Feedback {
        /// ¿Fue bien?
        ok: bool,
        /// Texto.
        message: String,
    },
    /// Operación guardada: mensaje y a dónde volver.
    Saved {
        /// Texto.
        message: String,
        /// Destino.
        go: SavedTarget,
    },
    /// Respuesta a la recuperación de contraseña.
    ForgotPassword(monitex_core::api_types::ForgotPasswordResponse),
    /// Contraseña restablecida (hay que volver a entrar).
    PasswordReset(String),
    /// Contraseña cambiada (sesiones invalidadas).
    PasswordChanged(String),
    /// Estado de seguridad de la cuenta.
    SecurityInfo(monitex_core::api_types::SecurityInfoResponse),
    /// Secreto 2FA generado para activar.
    TwoFactorSetup(monitex_core::api_types::TwoFactorSetupResponse),
    /// Actualización disponible.
    UpdateAvailable(UpdateInfo),
    /// Actualización aplicada (o instalador abierto en Android).
    UpdateInstalled {
        /// Mensaje para mostrar.
        message: String,
        /// ¿La app se reiniciará sola? (Linux/Windows)
        restart: bool,
    },
    /// Fallo al actualizar.
    UpdateFailed(String),
    /// Error general.
    Error(String),
    /// Login fallido (se muestra en la pantalla de login).
    LoginFailed(String),
}

/// Arranca el hilo HTTP y devuelve los extremos de comunicación.
pub fn spawn() -> (Sender<Command>, Receiver<Event>, Arc<Mutex<Option<Waker>>>) {
    let (command_tx, command_rx) = mpsc::channel::<Command>();
    let (event_tx, event_rx) = mpsc::channel::<Event>();
    let waker_slot: Arc<Mutex<Option<Waker>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&waker_slot);

    let builder = std::thread::Builder::new().name("monitex-http".to_owned());
    builder
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = event_tx.send(Event::Error(format!("runtime HTTP: {error}")));
                    return;
                }
            };
            runtime.block_on(worker_loop(command_rx, event_tx, slot));
        })
        .expect("no se pudo crear el hilo HTTP");

    (command_tx, event_rx, waker_slot)
}

async fn worker_loop(
    commands: Receiver<Command>,
    events: Sender<Event>,
    waker: Arc<Mutex<Option<Waker>>>,
) {
    while let Ok(command) = commands.recv() {
        for event in execute(command).await {
            let _ = events.send(event);
        }
        if let Ok(slot) = waker.lock()
            && let Some(waker) = slot.as_ref()
        {
            waker.wake();
        }
    }
}

fn client(session: &Session) -> Client {
    Client::new(&session.server).with_token(&session.token)
}

async fn execute(command: Command) -> Vec<Event> {
    match command {
        Command::Login {
            server,
            email,
            password,
        } => {
            let api = Client::new(&server);
            match api.login(&email, &password).await {
                Ok(login) => {
                    let session = Session {
                        server,
                        token: login.token,
                        email: login.user.email,
                    };
                    match client(&session).summary().await {
                        Ok(summary) => vec![Event::LoggedIn { session, summary }],
                        Err(error) => vec![Event::LoginFailed(format!(
                            "entraste, pero no se pudo cargar el panel: {error}"
                        ))],
                    }
                }
                Err(error) => vec![Event::LoginFailed(format!("no se pudo entrar: {error}"))],
            }
        }
        Command::Refresh { session } => match client(&session).summary().await {
            Ok(summary) => vec![Event::Summary(summary)],
            Err(error) => vec![Event::Error(format!("no se pudo actualizar: {error}"))],
        },
        Command::LoadDetail {
            session,
            monitor_id,
        } => {
            let api = client(&session);
            let checks = api.checks(monitor_id, 60).await;
            let incidents = api.monitor_incidents(monitor_id, 20).await;
            let stats = api.monitor_stats(monitor_id).await.ok();
            match (checks, incidents) {
                (Ok(checks), Ok(incidents)) => vec![Event::Detail {
                    monitor_id,
                    checks,
                    incidents,
                    stats,
                }],
                (Err(error), _) | (_, Err(error)) => {
                    vec![Event::Error(format!(
                        "no se pudo cargar el detalle: {error}"
                    ))]
                }
            }
        }
        Command::LoadReports { session, days } => match client(&session).daily_report(days).await {
            Ok(report) => vec![Event::DailyReport(report)],
            Err(error) => vec![Event::Error(format!(
                "no se pudo cargar el reporte: {error}"
            ))],
        },
        Command::ToggleMonitor {
            session,
            monitor_id,
            enabled,
        } => {
            let request = UpdateMonitorRequest {
                project_id: None,
                name: None,
                enabled: Some(enabled),
                interval_s: None,
                timeout_ms: None,
                retries_down: None,
                retries_up: None,
            };
            match client(&session).update_monitor(monitor_id, &request).await {
                Ok(monitor) => vec![Event::MonitorUpdated(monitor)],
                Err(error) => vec![Event::Error(format!(
                    "no se pudo cambiar el monitor: {error}"
                ))],
            }
        }
        Command::UpdateMonitor {
            session,
            monitor_id,
            request,
        } => {
            let api = client(&session);
            match api.update_monitor(monitor_id, &request).await {
                Ok(_) => refresh_dashboard(&api, "cambios guardados").await,
                Err(error) => vec![Event::Error(format!("no se pudo guardar: {error}"))],
            }
        }
        Command::MoveMonitor {
            session,
            monitor_id,
            project_id,
            delete_project,
        } => {
            let api = client(&session);
            let request = UpdateMonitorRequest {
                project_id: Some(project_id),
                name: None,
                enabled: None,
                interval_s: None,
                timeout_ms: None,
                retries_down: None,
                retries_up: None,
            };
            match api.update_monitor(monitor_id, &request).await {
                Ok(_) => {
                    let mut message = "monitor movido".to_owned();
                    if let Some(project) = delete_project
                        && api.delete_project(project, true).await.is_ok()
                    {
                        message = "monitor movido y proyecto vacío eliminado".to_owned();
                    }
                    refresh_dashboard(&api, &message).await
                }
                Err(error) => vec![Event::Error(format!("no se pudo mover: {error}"))],
            }
        }
        Command::DeleteProject {
            session,
            project_id,
        } => {
            let api = client(&session);
            match api.delete_project(project_id, true).await {
                Ok(()) => refresh_dashboard(&api, "proyecto eliminado").await,
                Err(error) => {
                    vec![Event::Error(format!(
                        "no se pudo eliminar el proyecto: {error}"
                    ))]
                }
            }
        }
        Command::DuplicateMonitor {
            session,
            monitor_id,
        } => {
            let api = client(&session);
            match api.duplicate_monitor(monitor_id).await {
                Ok(_) => refresh_dashboard(&api, "monitor duplicado").await,
                Err(error) => vec![Event::Error(format!("no se pudo duplicar: {error}"))],
            }
        }
        Command::DeleteMonitor {
            session,
            monitor_id,
        } => {
            let api = client(&session);
            match api.delete_monitor(monitor_id).await {
                Ok(()) => refresh_dashboard(&api, "monitor borrado").await,
                Err(error) => vec![Event::Error(format!("no se pudo borrar: {error}"))],
            }
        }
        Command::CreateProject { session, name } => {
            let api = client(&session);
            let request = CreateProjectRequest {
                name,
                slug: None,
                color: None,
            };
            match api.create_project(&request).await {
                Ok(_) => refresh_dashboard(&api, "proyecto creado").await,
                Err(error) => vec![Event::Error(format!("no se pudo crear: {error}"))],
            }
        }
        Command::CreateMonitor { session, request } => {
            let api = client(&session);
            match api.create_monitor(&request).await {
                Ok(_) => refresh_dashboard(&api, "monitor creado").await,
                Err(error) => vec![Event::Error(format!("no se pudo crear: {error}"))],
            }
        }
        Command::ExportProjects { session, path } => {
            let api = client(&session);
            match api.export_projects().await {
                Ok(export) => match write_export_file(&path, &export) {
                    Ok(()) => {
                        let projects = export.projects.len();
                        let monitors = export.monitor_count();
                        vec![Event::ProjectsExported {
                            path,
                            projects,
                            monitors,
                        }]
                    }
                    Err(message) => vec![Event::Error(message)],
                },
                Err(error) => vec![Event::Error(format!(
                    "no se pudieron exportar los proyectos: {error}"
                ))],
            }
        }
        Command::ImportProjects { session, path } => match read_export_file(&path) {
            Ok(export) => match client(&session).import_projects(&export).await {
                Ok(report) => vec![Event::ProjectsImported(report)],
                Err(error) => vec![Event::Error(format!(
                    "no se pudieron importar los proyectos: {error}"
                ))],
            },
            Err(message) => vec![Event::Error(message)],
        },
        Command::CheckUpdate => {
            let current = std::env::var("MONITEX_UPDATE_CURRENT")
                .unwrap_or_else(|_| monitex_core::VERSION.to_owned());
            match crate::update::check(&current).await {
                Ok(Some(info)) => vec![Event::UpdateAvailable(info)],
                Ok(None) => Vec::new(),
                Err(error) => {
                    eprintln!("monitex: comprobar actualización: {error}");
                    Vec::new()
                }
            }
        }
        Command::InstallUpdate { info } => match crate::update::install(&info).await {
            Ok(InstallOutcome::Restarted) => vec![Event::UpdateInstalled {
                message: "actualización aplicada; reiniciando…".to_owned(),
                restart: true,
            }],
            Ok(InstallOutcome::InstallerOpened) => vec![Event::UpdateInstalled {
                message: "instalador abierto: confirma la instalación del APK".to_owned(),
                restart: false,
            }],
            Err(error) => vec![Event::UpdateFailed(error)],
        },
        Command::ForgotPassword { server, email } => {
            let api = Client::new(server);
            match api.forgot_password(&email).await {
                Ok(response) => vec![Event::ForgotPassword(response)],
                Err(error) => vec![Event::Error(format!(
                    "no se pudo enviar el código: {error}"
                ))],
            }
        }
        Command::ResetPassword {
            server,
            email,
            code,
            new_password,
        } => {
            let api = Client::new(server);
            match api.reset_password(&email, &code, &new_password).await {
                Ok(response) => vec![Event::PasswordReset(response.message)],
                Err(error) => vec![Event::Error(format!(
                    "no se pudo cambiar la clave: {error}"
                ))],
            }
        }
        Command::LoadSecurity { session } => {
            let api = client(&session);
            match api.security_info().await {
                Ok(info) => vec![Event::SecurityInfo(info)],
                Err(error) => vec![Event::Error(format!(
                    "no se pudo cargar la seguridad: {error}"
                ))],
            }
        }
        Command::RequestChangeCode { session, method } => {
            let api = client(&session);
            match api.change_password_code(&method).await {
                Ok(response) => vec![Event::Feedback {
                    ok: true,
                    message: response.message,
                }],
                Err(error) => vec![Event::Feedback {
                    ok: false,
                    message: format!("no se pudo pedir el código: {error}"),
                }],
            }
        }
        Command::ChangePassword { session, request } => {
            let api = client(&session);
            match api.change_password(&request).await {
                Ok(response) => vec![Event::PasswordChanged(response.message)],
                Err(error) => vec![Event::Feedback {
                    ok: false,
                    message: format!("no se pudo cambiar la clave: {error}"),
                }],
            }
        }
        Command::TwoFactorSetup { session } => {
            let api = client(&session);
            match api.two_factor_setup().await {
                Ok(setup) => vec![Event::TwoFactorSetup(setup)],
                Err(error) => vec![Event::Feedback {
                    ok: false,
                    message: format!("no se pudo configurar 2FA: {error}"),
                }],
            }
        }
        Command::TwoFactorEnable { session, code } => {
            let api = client(&session);
            match api.two_factor_enable(&code).await {
                Ok(response) => vec![Event::Feedback {
                    ok: true,
                    message: response.message,
                }],
                Err(error) => vec![Event::Feedback {
                    ok: false,
                    message: format!("código 2FA inválido: {error}"),
                }],
            }
        }
        Command::TwoFactorDisable {
            session,
            password,
            code,
        } => {
            let api = client(&session);
            match api.two_factor_disable(&password, &code).await {
                Ok(response) => vec![Event::Feedback {
                    ok: true,
                    message: response.message,
                }],
                Err(error) => vec![Event::Feedback {
                    ok: false,
                    message: format!("no se pudo desactivar 2FA: {error}"),
                }],
            }
        }
        Command::LoadMonitorIcon {
            session,
            monitor_id,
        } => {
            let api = client(&session);
            match api.monitor_icon(monitor_id).await {
                Ok(png) => vec![Event::MonitorIcon { monitor_id, png }],
                Err(_) => vec![Event::MonitorIcon {
                    monitor_id,
                    png: None,
                }],
            }
        }
        Command::LoadChannels { session } => match client(&session).channels().await {
            Ok(channels) => vec![Event::Channels(channels)],
            Err(error) => vec![Event::Error(format!(
                "no se pudieron cargar los canales: {error}"
            ))],
        },
        Command::CreateChannel { session, request } => {
            let api = client(&session);
            match api.create_channel(&request).await {
                Ok(_) => refresh_channels(&api, "canal creado").await,
                Err(error) => vec![Event::Error(format!("no se pudo crear: {error}"))],
            }
        }
        Command::SetChannelEnabled {
            session,
            channel_id,
            enabled,
        } => {
            let api = client(&session);
            match api.set_channel_enabled(channel_id, enabled).await {
                Ok(channel) => {
                    refresh_channels(
                        &api,
                        if channel.enabled {
                            "canal activado"
                        } else {
                            "canal pausado"
                        },
                    )
                    .await
                }
                Err(error) => vec![Event::Error(format!("no se pudo cambiar: {error}"))],
            }
        }
        Command::DeleteChannel {
            session,
            channel_id,
        } => {
            let api = client(&session);
            match api.delete_channel(channel_id).await {
                Ok(()) => refresh_channels(&api, "canal borrado").await,
                Err(error) => vec![Event::Error(format!("no se pudo borrar: {error}"))],
            }
        }
        Command::TestChannel {
            session,
            channel_id,
        } => match client(&session).test_channel(channel_id).await {
            Ok(response) => vec![Event::Feedback {
                ok: true,
                message: response.message,
            }],
            Err(error) => vec![Event::Feedback {
                ok: false,
                message: format!("la prueba falló: {error}"),
            }],
        },
        Command::Logout { session } => {
            let _ = client(&session).logout().await;
            vec![Event::Feedback {
                ok: true,
                message: "sesión cerrada".to_owned(),
            }]
        }
    }
}

/// Tamaño máximo que se acepta al importar (5 MB).
const MAX_IMPORT_BYTES: u64 = 5 * 1024 * 1024;

/// Serializa la exportación como JSON legible y la guarda con permisos `0600`.
fn write_export_file(path: &Path, export: &ProjectsExport) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "no se pudo crear el directorio de «{}»: {error}",
                path.display()
            )
        })?;
    }
    let bytes = serde_json::to_vec_pretty(export)
        .map_err(|error| format!("no se pudo serializar la exportación: {error}"))?;
    std::fs::write(path, bytes)
        .map_err(|error| format!("no se pudo escribir «{}»: {error}", path.display()))?;
    restrict_export_file(path)
}

/// Deja el archivo exportado solo para el usuario actual (Unix).
#[cfg(unix)]
fn restrict_export_file(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|error| {
        format!(
            "no se pudieron ajustar los permisos de «{}»: {error}",
            path.display()
        )
    })
}

/// En el resto de plataformas no hay permisos POSIX que ajustar.
#[cfg(not(unix))]
fn restrict_export_file(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Lee y valida un archivo de importación sin cargar más de 5 MB.
///
/// Los errores solo describen el problema (tamaño, JSON inválido): nunca
/// incluyen el contenido del archivo, que puede traer cabeceras con tokens.
fn read_export_file(path: &Path) -> Result<ProjectsExport, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("no se pudo abrir «{}»: {error}", path.display()))?;
    if metadata.len() > MAX_IMPORT_BYTES {
        return Err(format!(
            "«{}» es demasiado grande: el máximo son 5 MB",
            path.display()
        ));
    }
    let bytes = std::fs::read(path)
        .map_err(|error| format!("no se pudo leer «{}»: {error}", path.display()))?;
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        return Err(format!(
            "«{}» es demasiado grande: el máximo son 5 MB",
            path.display()
        ));
    }
    serde_json::from_slice::<ProjectsExport>(&bytes).map_err(|error| {
        format!(
            "«{}» no es una exportación de proyectos válida: {error}",
            path.display()
        )
    })
}

async fn refresh_dashboard(api: &Client, message: &str) -> Vec<Event> {
    match api.summary().await {
        Ok(summary) => vec![
            Event::Summary(summary),
            Event::Saved {
                message: message.to_owned(),
                go: SavedTarget::Dashboard,
            },
        ],
        Err(error) => vec![Event::Error(format!(
            "guardado, pero no se pudo recargar: {error}"
        ))],
    }
}

async fn refresh_channels(api: &Client, message: &str) -> Vec<Event> {
    match api.channels().await {
        Ok(channels) => vec![
            Event::Channels(channels),
            Event::Saved {
                message: message.to_owned(),
                go: SavedTarget::Channels,
            },
        ],
        Err(error) => vec![Event::Error(format!(
            "guardado, pero no se pudo recargar: {error}"
        ))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "format": "monitex.projects",
        "version": 1,
        "exported_at": 1790000000000,
        "projects": [{
            "name": "APIs Laravel",
            "color": null,
            "monitors": [{
                "name": "api-pagos",
                "kind": "http",
                "target": "https://api.ejemplo.com/health"
            }]
        }]
    }"#;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "monitex-transfer-{}-{}-{name}",
            std::process::id(),
            monitex_core::time::unix_ms()
        ));
        std::fs::create_dir_all(&dir).expect("carpeta temporal");
        dir
    }

    #[test]
    fn export_crea_padre_y_escribe_json_legible() {
        let dir = scratch("export");
        let path = dir.join("anidado").join("monitex-proyectos.json");
        let export: ProjectsExport = serde_json::from_str(SAMPLE).expect("muestra");
        write_export_file(&path, &export).expect("exportar");
        let text = std::fs::read_to_string(&path).expect("leer");
        assert!(text.contains("\"format\": \"monitex.projects\""));
        assert!(text.contains("\n  \"version\": 1"), "JSON pretty");
        assert_eq!(export.monitor_count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "el archivo es sensible");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_lee_el_formato_y_rechaza_lo_invalido() {
        let dir = scratch("import");
        let path = dir.join("proyectos.json");
        std::fs::write(&path, SAMPLE).expect("escribir");
        let export = read_export_file(&path).expect("leer");
        assert_eq!(export.projects.len(), 1);
        assert_eq!(export.monitor_count(), 1);

        std::fs::write(&path, b"no es json").expect("escribir");
        let error = read_export_file(&path).expect_err("JSON inválido");
        assert!(error.contains("no es una exportación"), "{error}");

        let big = vec![b' '; usize::try_from(MAX_IMPORT_BYTES).expect("cabe") + 1];
        std::fs::write(&path, big).expect("escribir grande");
        let error = read_export_file(&path).expect_err("demasiado grande");
        assert!(error.contains("5 MB"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
