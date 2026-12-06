//! Hilo de trabajo HTTP: la UI (inmediate mode) nunca bloquea.
//!
//! Un hilo con un runtime Tokio propio ejecuta las peticiones en serie, manda
//! el resultado por canal y despierta a la UI con el [`Waker`] de CPUI.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use cpui::Waker;
use monitex_client::Client;
use monitex_core::api_types::{
    ChannelDto, HeartbeatDto, IncidentDto, MonitorDto, SummaryDto, UpdateMonitorRequest,
};

use crate::session::Session;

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
    /// Cargar canales.
    LoadChannels {
        /// Sesión.
        session: Session,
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
    /// Monitor actualizado.
    MonitorUpdated(MonitorDto),
    /// Canales cargados.
    Channels(Vec<ChannelDto>),
    /// Mensaje de resultado para mostrar.
    Feedback {
        /// ¿Fue bien?
        ok: bool,
        /// Texto.
        message: String,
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
        let event = execute(command).await;
        let _ = events.send(event);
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

async fn execute(command: Command) -> Event {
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
                        Ok(summary) => Event::LoggedIn { session, summary },
                        Err(error) => Event::LoginFailed(format!(
                            "entraste, pero no se pudo cargar el panel: {error}"
                        )),
                    }
                }
                Err(error) => Event::LoginFailed(format!("no se pudo entrar: {error}")),
            }
        }
        Command::Refresh { session } => match client(&session).summary().await {
            Ok(summary) => Event::Summary(summary),
            Err(error) => Event::Error(format!("no se pudo actualizar: {error}")),
        },
        Command::LoadDetail {
            session,
            monitor_id,
        } => {
            let api = client(&session);
            let checks = api.checks(monitor_id, 60).await;
            let incidents = api.monitor_incidents(monitor_id, 20).await;
            match (checks, incidents) {
                (Ok(checks), Ok(incidents)) => Event::Detail {
                    monitor_id,
                    checks,
                    incidents,
                },
                (Err(error), _) | (_, Err(error)) => {
                    Event::Error(format!("no se pudo cargar el detalle: {error}"))
                }
            }
        }
        Command::ToggleMonitor {
            session,
            monitor_id,
            enabled,
        } => {
            let request = UpdateMonitorRequest {
                name: None,
                enabled: Some(enabled),
                interval_s: None,
                timeout_ms: None,
                retries_down: None,
                retries_up: None,
            };
            match client(&session).update_monitor(monitor_id, &request).await {
                Ok(monitor) => Event::MonitorUpdated(monitor),
                Err(error) => Event::Error(format!("no se pudo cambiar el monitor: {error}")),
            }
        }
        Command::LoadChannels { session } => match client(&session).channels().await {
            Ok(channels) => Event::Channels(channels),
            Err(error) => Event::Error(format!("no se pudieron cargar los canales: {error}")),
        },
        Command::TestChannel {
            session,
            channel_id,
        } => match client(&session).test_channel(channel_id).await {
            Ok(response) => Event::Feedback {
                ok: true,
                message: response.message,
            },
            Err(error) => Event::Feedback {
                ok: false,
                message: format!("la prueba falló: {error}"),
            },
        },
        Command::Logout { session } => {
            let _ = client(&session).logout().await;
            Event::Feedback {
                ok: true,
                message: "sesión cerrada".to_owned(),
            }
        }
    }
}
