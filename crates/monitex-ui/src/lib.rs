//! # monitex-ui
//!
//! Pantallas CPUI de Monitex (compartidas entre escritorio y, en el futuro,
//! móvil). La UI es *inmediate mode*: `ui()` describe la interfaz de cada
//! frame a partir del estado; las peticiones HTTP las hace un hilo aparte
//! ([`worker`]) y despierta la ventana con el `Waker` de CPUI.
//!
//! Pantallas: login, dashboard, detalle de monitor y canales.
//!
//! ```no_run
//! use cpui::Options;
//! use monitex_core::BRANDING;
//! use monitex_ui::MonitexApp;
//!
//! fn main() -> Result<(), cpui::Error> {
//!     cpui::run(
//!         Options::new(BRANDING.product_name).size(1100, 760),
//!         MonitexApp::new(),
//!     )
//! }
//! ```

pub mod format;
pub mod screens;
pub mod session;
pub mod widgets;
pub mod worker;

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpui::{App, Ui, Waker};
use monitex_core::api_types::{ChannelDto, HeartbeatDto, IncidentDto, MonitorDto, SummaryDto};

use session::Session;
use worker::{Command, Event};

/// Pantalla visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Login / conexión al servidor.
    Login,
    /// Panel principal.
    Dashboard,
    /// Detalle de un monitor.
    Detail,
    /// Canales de notificación.
    Channels,
}

/// Acciones que la UI pide y se aplican tras dibujar (evita préstamos dobles).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// Enviar el formulario de login.
    SubmitLogin,
    /// Recargar el dashboard.
    Refresh,
    /// Ir a canales.
    OpenChannels,
    /// Abrir el detalle de un monitor.
    OpenMonitor(i64),
    /// Volver al dashboard.
    BackToDashboard,
    /// Activar/pausar un monitor.
    ToggleMonitor {
        /// Monitor.
        id: i64,
        /// Nuevo estado.
        enabled: bool,
    },
    /// Recargar el detalle actual.
    RefreshDetail,
    /// Recargar canales.
    RefreshChannels,
    /// Enviar prueba por un canal.
    TestChannel(i64),
    /// Cerrar la sesión local y volver al login.
    Logout,
}

/// Estado del formulario de login.
#[derive(Debug)]
pub(crate) struct LoginState {
    pub server: String,
    pub email: String,
    pub password: String,
    pub loading: bool,
    pub error: Option<String>,
}

impl Default for LoginState {
    fn default() -> Self {
        Self {
            server: "http://127.0.0.1:8787".to_owned(),
            email: String::new(),
            password: String::new(),
            loading: false,
            error: None,
        }
    }
}

/// Estado del dashboard.
#[derive(Debug, Default)]
pub(crate) struct DashboardState {
    pub summary: Option<SummaryDto>,
    pub loading: bool,
}

/// Estado del detalle de monitor.
#[derive(Debug, Default)]
pub(crate) struct DetailState {
    pub monitor: Option<MonitorDto>,
    pub checks: Vec<HeartbeatDto>,
    pub incidents: Vec<IncidentDto>,
    pub loading: bool,
}

/// Estado de canales.
#[derive(Debug, Default)]
pub(crate) struct ChannelsState {
    pub channels: Vec<ChannelDto>,
    pub loading: bool,
}

/// Aplicación de Monitex.
pub struct MonitexApp {
    pub(crate) screen: Screen,
    pub(crate) session: Option<Session>,
    pub(crate) login: LoginState,
    pub(crate) dash: DashboardState,
    pub(crate) detail: DetailState,
    pub(crate) channels: ChannelsState,
    pub(crate) banner: Option<(String, bool)>,
    command_tx: Sender<Command>,
    event_rx: Receiver<Event>,
    waker_slot: Arc<Mutex<Option<Waker>>>,
    last_auto_refresh: Instant,
}

impl std::fmt::Debug for MonitexApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonitexApp")
            .field("screen", &self.screen)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl Default for MonitexApp {
    fn default() -> Self {
        Self::new()
    }
}

impl MonitexApp {
    /// Crea la app, arranca el hilo HTTP y restaura la sesión guardada.
    pub fn new() -> Self {
        let (command_tx, event_rx, waker_slot) = worker::spawn();
        let mut app = Self {
            screen: Screen::Login,
            session: None,
            login: LoginState::default(),
            dash: DashboardState::default(),
            detail: DetailState::default(),
            channels: ChannelsState::default(),
            banner: None,
            command_tx,
            event_rx,
            waker_slot,
            last_auto_refresh: Instant::now(),
        };
        if let Some(session) = session::load() {
            app.session = Some(session.clone());
            app.screen = Screen::Dashboard;
            app.dash.loading = true;
            app.send(Command::Refresh { session });
        }
        app
    }

    fn send(&self, command: Command) {
        let _ = self.command_tx.send(command);
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.event_rx.try_recv() {
            self.handle_event(event);
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::LoggedIn { session, summary } => {
                if session::save(&session).is_err() {
                    self.banner = Some((
                        "aviso: no se pudo guardar la sesión en disco".to_owned(),
                        false,
                    ));
                }
                self.session = Some(session);
                self.screen = Screen::Dashboard;
                self.dash.summary = Some(summary);
                self.dash.loading = false;
                self.last_auto_refresh = Instant::now();
                self.banner = Some(("conectado".to_owned(), true));
            }
            Event::Summary(summary) => {
                self.dash.summary = Some(summary);
                self.dash.loading = false;
                self.last_auto_refresh = Instant::now();
            }
            Event::Detail {
                monitor_id,
                checks,
                incidents,
            } => {
                if self.detail.monitor.as_ref().map(|monitor| monitor.id) == Some(monitor_id) {
                    self.detail.checks = checks;
                    self.detail.incidents = incidents;
                }
                self.detail.loading = false;
            }
            Event::MonitorUpdated(monitor) => {
                if let Some(summary) = &mut self.dash.summary
                    && let Some(existing) = summary
                        .monitors
                        .iter_mut()
                        .find(|existing| existing.id == monitor.id)
                {
                    *existing = monitor.clone();
                }
                if self.detail.monitor.as_ref().map(|current| current.id) == Some(monitor.id) {
                    self.detail.monitor = Some(monitor);
                }
                self.banner = Some(("monitor actualizado".to_owned(), true));
            }
            Event::Channels(channels) => {
                self.channels.channels = channels;
                self.channels.loading = false;
            }
            Event::Feedback { ok, message } => {
                self.banner = Some((message, ok));
            }
            Event::Error(message) => {
                self.dash.loading = false;
                self.detail.loading = false;
                self.channels.loading = false;
                if message.contains("sesión no válida") {
                    session::clear();
                    self.session = None;
                    self.screen = Screen::Login;
                    self.login.error = Some("la sesión venció: vuelve a entrar".to_owned());
                    return;
                }
                self.banner = Some((message, false));
            }
            Event::LoginFailed(message) => {
                self.login.loading = false;
                self.login.error = Some(message);
            }
        }
        self.maybe_dev_screen();
    }

    /// Solo en builds de desarrollo: permite abrir una pantalla concreta al
    /// cargar (`MONITEX_DEV_SCREEN=detail|channels`) para capturas y pruebas.
    #[cfg(debug_assertions)]
    fn maybe_dev_screen(&mut self) {
        let Ok(target) = std::env::var("MONITEX_DEV_SCREEN") else {
            return;
        };
        if self.screen != Screen::Dashboard {
            return;
        }
        match target.as_str() {
            "detail" => {
                if let Some(monitor) = self
                    .dash
                    .summary
                    .as_ref()
                    .and_then(|summary| summary.monitors.first())
                    .map(|monitor| monitor.id)
                {
                    self.handle_action(Action::OpenMonitor(monitor));
                }
            }
            "channels" => self.handle_action(Action::OpenChannels),
            _ => {}
        }
    }

    #[cfg(not(debug_assertions))]
    fn maybe_dev_screen(&mut self) {}

    fn refresh_dashboard(&mut self) {
        let Some(session) = self.session.clone() else {
            return;
        };
        self.dash.loading = true;
        self.last_auto_refresh = Instant::now();
        self.send(Command::Refresh { session });
    }

    pub(crate) fn handle_action(&mut self, action: Action) {
        match action {
            Action::SubmitLogin => {
                let server = self.login.server.trim().to_owned();
                let email = self.login.email.trim().to_owned();
                let password = self.login.password.clone();
                if server.is_empty() || email.is_empty() || password.is_empty() {
                    self.login.error = Some("completa servidor, email y contraseña".to_owned());
                    return;
                }
                self.login.loading = true;
                self.login.error = None;
                self.send(Command::Login {
                    server,
                    email,
                    password,
                });
            }
            Action::Refresh => self.refresh_dashboard(),
            Action::OpenChannels => {
                let Some(session) = self.session.clone() else {
                    return;
                };
                self.screen = Screen::Channels;
                self.channels.loading = true;
                self.banner = None;
                self.send(Command::LoadChannels { session });
            }
            Action::OpenMonitor(id) => {
                let Some(session) = self.session.clone() else {
                    return;
                };
                if let Some(summary) = &self.dash.summary {
                    self.detail.monitor = summary
                        .monitors
                        .iter()
                        .find(|monitor| monitor.id == id)
                        .cloned();
                }
                self.detail.checks.clear();
                self.detail.incidents.clear();
                self.detail.loading = true;
                self.screen = Screen::Detail;
                self.banner = None;
                self.send(Command::LoadDetail {
                    session,
                    monitor_id: id,
                });
            }
            Action::BackToDashboard => {
                self.screen = Screen::Dashboard;
                self.banner = None;
                if self.dash.summary.is_none() {
                    self.refresh_dashboard();
                }
            }
            Action::ToggleMonitor { id, enabled } => {
                let Some(session) = self.session.clone() else {
                    return;
                };
                self.send(Command::ToggleMonitor {
                    session,
                    monitor_id: id,
                    enabled,
                });
            }
            Action::RefreshDetail => {
                let (Some(session), Some(monitor)) =
                    (self.session.clone(), self.detail.monitor.clone())
                else {
                    return;
                };
                self.detail.loading = true;
                self.send(Command::LoadDetail {
                    session,
                    monitor_id: monitor.id,
                });
            }
            Action::RefreshChannels => {
                let Some(session) = self.session.clone() else {
                    return;
                };
                self.channels.loading = true;
                self.send(Command::LoadChannels { session });
            }
            Action::TestChannel(id) => {
                let Some(session) = self.session.clone() else {
                    return;
                };
                self.banner = None;
                self.send(Command::TestChannel {
                    session,
                    channel_id: id,
                });
            }
            Action::Logout => {
                if let Some(session) = self.session.take() {
                    self.send(Command::Logout { session });
                }
                session::clear();
                self.screen = Screen::Login;
                self.login.password.clear();
                self.login.loading = false;
                self.dash = DashboardState::default();
                self.detail = DetailState::default();
                self.channels = ChannelsState::default();
                self.banner = None;
            }
        }
    }
}

impl App for MonitexApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Ok(mut slot) = self.waker_slot.lock() {
            *slot = Some(ui.waker());
        }
        self.drain_events();

        match self.screen {
            Screen::Login => self.login_ui(ui),
            Screen::Dashboard => self.dashboard_ui(ui),
            Screen::Detail => self.detail_ui(ui),
            Screen::Channels => self.channels_ui(ui),
        }

        if self.screen == Screen::Dashboard
            && self.session.is_some()
            && !self.dash.loading
            && self.last_auto_refresh.elapsed() >= Duration::from_secs(30)
        {
            self.refresh_dashboard();
        }
    }
}
