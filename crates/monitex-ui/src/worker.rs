//! Hilo de trabajo HTTP: la UI (inmediate mode) nunca bloquea.
//!
//! Un hilo con un runtime Tokio propio ejecuta las peticiones en serie, manda
//! el resultado por canal y despierta a la UI con el [`Waker`] de CPUI.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use cpui::Waker;
use monitex_client::Client;
use monitex_core::api_types::{
    ChannelDto, CreateChannelRequest, CreateMonitorRequest, CreateProjectRequest, HeartbeatDto,
    IncidentDto, MonitorDto, SummaryDto, UpdateMonitorRequest,
};

use crate::session::Session;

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
    /// Activar o pausar un monitor.
    ToggleMonitor {
        /// Sesión.
        session: Session,
        /// Monitor.
        monitor_id: i64,
        /// Nuevo estado.
        enabled: bool,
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
            match (checks, incidents) {
                (Ok(checks), Ok(incidents)) => vec![Event::Detail {
                    monitor_id,
                    checks,
                    incidents,
                }],
                (Err(error), _) | (_, Err(error)) => {
                    vec![Event::Error(format!(
                        "no se pudo cargar el detalle: {error}"
                    ))]
                }
            }
        }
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
