//! # monitex-ui
//!
//! Pantallas CPUI de Monitex (compartidas entre escritorio y, en el futuro,
//! móvil). La UI es *inmediate mode*: `ui()` describe la interfaz de cada
//! frame a partir del estado; las peticiones HTTP las hace un hilo aparte
//! ([`worker`]) y despierta la ventana con el `Waker` de CPUI.
//!
//! Pantallas: login, dashboard, detalle de monitor, canales y formularios de
//! alta/edición.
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
pub mod preferences;
pub mod screens;
pub mod session;
pub mod update;
pub mod widgets;
pub mod worker;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpui::{App, Ui, Waker};
use monitex_core::api_types::{
    ChangePasswordRequest, ChannelDto, CreateChannelRequest, CreateMonitorRequest,
    DailyReportRowDto, HeartbeatDto, IncidentDto, MonitorDto, MonitorStatsDto,
    SecurityInfoResponse, SummaryDto, TwoFactorSetupResponse, UpdateMonitorRequest,
};
use monitex_core::transfer::ImportReport;

use preferences::ThemePreference;
use session::Session;
use update::UpdateInfo;
use worker::{Command, Event, SavedTarget};

/// Pantalla visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Login / conexión al servidor.
    Login,
    /// Panel principal.
    Dashboard,
    /// Detalle de un monitor.
    Detail,
    /// Recuperar la contraseña (sin sesión).
    ForgotPassword,
    /// Panel de cuenta: cambiar contraseña y 2FA.
    Account,
    /// Acerca de: autor, versión, enlaces y créditos.
    About,
    /// Canales de notificación.
    Channels,
    /// Reportes diarios de uptime y latencia.
    Reports,
    /// Formulario de proyecto.
    ProjectForm,
    /// Formulario de monitor (alta o edición).
    MonitorForm,
    /// Formulario de canal.
    ChannelForm,
}

impl Screen {
    fn is_form(self) -> bool {
        matches!(
            self,
            Screen::ProjectForm | Screen::MonitorForm | Screen::ChannelForm
        )
    }
}

/// Acciones que la UI pide y se aplican tras dibujar (evita préstamos dobles).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    SubmitLogin,
    Refresh,
    OpenChannels,
    /// Abrir la pantalla de reportes.
    OpenReports,
    /// Cargar el reporte de los últimos `days` días.
    LoadReports {
        /// Días del periodo (7, 30 o 90).
        days: u32,
    },
    OpenMonitor(i64),
    BackToDashboard,
    ToggleMonitor {
        id: i64,
        enabled: bool,
    },
    RefreshDetail,
    EditMonitor,
    /// Abrir la pantalla «Acerca de».
    OpenAbout,
    /// Cambiar el tema de la interfaz.
    SetTheme(ThemePreference),
    /// Editar un monitor directamente desde la lista.
    EditMonitorById(i64),
    /// Duplicar un monitor desde la lista.
    DuplicateMonitorById(i64),
    /// Pedir confirmación para borrar un monitor desde la lista.
    RequestDeleteMonitorById(i64),
    /// Confirmar el borrado del monitor pendiente.
    ConfirmDeleteMonitor {
        /// Monitor.
        id: i64,
    },
    NewProject,
    SaveProject,
    NewMonitor,
    SaveMonitor,
    RequestDeleteMonitor,
    NewChannel,
    SaveChannel,
    RefreshChannels,
    TestChannel(i64),
    ToggleChannel {
        id: i64,
        enabled: bool,
    },
    RequestDeleteChannel(i64),
    /// Mover un monitor a otro proyecto.
    MoveMonitor {
        monitor_id: i64,
        project_id: i64,
        delete_source: Option<i64>,
    },
    /// Confirmar mover el monitor pendiente y borrar el proyecto vacío.
    ConfirmPendingMove,
    /// Cancelar el movimiento pendiente.
    CancelPendingMove,
    /// Abrir la recuperación de contraseña.
    OpenForgot,
    /// Pedir el código de recuperación.
    SubmitForgot,
    /// Restablecer la contraseña con el código.
    SubmitForgotReset,
    /// Volver al login.
    BackToLogin,
    /// Abrir el panel de cuenta.
    OpenAccount,
    /// Recargar el estado de seguridad.
    RefreshSecurity,
    /// Pedir código para cambiar la contraseña.
    RequestChangeCode,
    /// Cambiar la contraseña.
    SubmitChangePassword,
    /// Generar secreto 2FA.
    StartTwoFactorSetup,
    /// Activar 2FA con el código.
    EnableTwoFactor,
    /// Desactivar 2FA.
    DisableTwoFactor,
    /// Descargar e instalar la actualización disponible.
    InstallUpdate,
    /// Cerrar el diálogo de actualización.
    DismissUpdate,
    /// Confirmar el borrado del proyecto pendiente.
    ConfirmDeleteProject,
    /// Exportar los proyectos al archivo elegido.
    ExportProjects {
        /// Ruta de destino.
        path: PathBuf,
    },
    /// Importar proyectos desde el archivo elegido.
    ImportProjects {
        /// Ruta de origen.
        path: PathBuf,
    },
    Logout,
}

/// Estado del formulario de login.
#[derive(Debug)]
pub(crate) struct LoginState {
    pub mode: ServerMode,
    pub server: String,
    pub email: String,
    pub password: String,
    pub loading: bool,
    pub error: Option<String>,
}

/// Modo de conexión elegido en el login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerMode {
    /// Servidor propio (self-hosted): se escribe la URL.
    #[default]
    SelfHosted,
    /// Monitex Cloud (pendiente, F8).
    Cloud,
}

impl Default for LoginState {
    fn default() -> Self {
        Self {
            mode: ServerMode::SelfHosted,
            // En Android no se asume localhost: el usuario escribe la URL del servidor.
            server: if cfg!(target_os = "android") {
                String::new()
            } else {
                "http://127.0.0.1:8787".to_owned()
            },
            email: String::new(),
            password: String::new(),
            loading: false,
            error: None,
        }
    }
}

/// Tipo de vista del dashboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DashboardView {
    /// Lista de tarjetas a ancho completo.
    #[default]
    List,
    /// Cuadrícula de tarjetas compactas.
    Grid,
}

impl MonitorSort {
    /// Todas las opciones, en el orden del menú.
    pub const ALL: [Self; 4] = [Self::Backend, Self::Name, Self::Status, Self::Latency];

    /// Nombre visible.
    pub fn label(self) -> &'static str {
        match self {
            Self::Backend => "Predeterminado",
            Self::Name => "Nombre",
            Self::Status => "Estado",
            Self::Latency => "Latencia",
        }
    }

    /// Icono del menú.
    pub fn icon(self) -> cpui::IconName {
        match self {
            Self::Backend => cpui::IconName::List,
            Self::Name => cpui::IconName::Sort,
            Self::Status => cpui::IconName::Alert,
            Self::Latency => cpui::IconName::Clock,
        }
    }
}

impl DashboardView {
    /// Alterna entre lista y cuadrícula.
    pub(crate) fn toggle(self) -> Self {
        match self {
            Self::List => Self::Grid,
            Self::Grid => Self::List,
        }
    }

    /// Icono del botón que ofrece el *otro* modo.
    pub(crate) fn toggle_icon(self) -> cpui::IconName {
        match self {
            Self::List => cpui::IconName::Modules,
            Self::Grid => cpui::IconName::List,
        }
    }

    /// Tooltip del botón que ofrece el *otro* modo.
    pub(crate) fn toggle_tooltip(self) -> &'static str {
        match self {
            Self::List => "Ver como cuadrícula",
            Self::Grid => "Ver como lista",
        }
    }
}

/// Orden de los monitores en el dashboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MonitorSort {
    /// Orden devuelto por el backend.
    #[default]
    Backend,
    /// Alfabético por nombre.
    Name,
    /// Caídos primero, luego pausados, sin datos y OK.
    Status,
    /// Mayor latencia primero.
    Latency,
}

/// Estado del dashboard.
#[derive(Debug, Default)]
pub(crate) struct DashboardState {
    pub summary: Option<SummaryDto>,
    pub loading: bool,
    /// Texto del buscador del dashboard.
    pub search: String,
    /// Filtro por proyecto (None = todos).
    pub project_filter: Option<i64>,
    /// Mostrar solo monitores con fallos o pausados.
    pub only_failures: bool,
    /// Vista actual (lista o cuadrícula).
    pub view: DashboardView,
    /// Orden de los monitores.
    pub sort: MonitorSort,
}

/// Estado del formulario de recuperación de contraseña.
#[derive(Debug, Default)]
pub(crate) struct ForgotState {
    pub server: String,
    pub email: String,
    pub code: String,
    pub new_password: String,
    pub method: Option<String>,
    pub message: Option<String>,
    pub error: Option<String>,
    pub loading: bool,
}

/// Estado del panel de cuenta (seguridad).
#[derive(Debug)]
pub(crate) struct AccountState {
    pub loading: bool,
    pub info: Option<SecurityInfoResponse>,
    pub current_password: String,
    pub method: String,
    pub code: String,
    pub new_password: String,
    pub setup: Option<TwoFactorSetupResponse>,
    pub setup_qr: Option<crate::widgets::QrMatrix>,
    pub setup_code: String,
    pub disable_password: String,
    pub disable_code: String,
}

impl Default for AccountState {
    fn default() -> Self {
        Self {
            loading: false,
            info: None,
            current_password: String::new(),
            method: "email".to_owned(),
            code: String::new(),
            new_password: String::new(),
            setup: None,
            setup_qr: None,
            setup_code: String::new(),
            disable_password: String::new(),
            disable_code: String::new(),
        }
    }
}

/// Estado del detalle de monitor.
#[derive(Debug, Default)]
pub(crate) struct DetailState {
    pub monitor: Option<MonitorDto>,
    pub checks: Vec<HeartbeatDto>,
    pub incidents: Vec<IncidentDto>,
    pub stats: Option<MonitorStatsDto>,
    pub loading: bool,
}

/// Estado de canales.
#[derive(Debug, Default)]
pub(crate) struct ChannelsState {
    pub channels: Vec<ChannelDto>,
    pub loading: bool,
    pub pending_delete: Option<i64>,
}

/// Estado de la pantalla de reportes.
#[derive(Debug)]
pub(crate) struct ReportsState {
    /// Días del periodo seleccionado (7, 30 o 90).
    pub days: u32,
    /// Filas del reporte diario.
    pub rows: Vec<DailyReportRowDto>,
    /// Hay una carga en curso.
    pub loading: bool,
}

impl Default for ReportsState {
    fn default() -> Self {
        Self {
            days: 30,
            rows: Vec::new(),
            loading: false,
        }
    }
}

/// Formulario de proyecto.
#[derive(Debug, Default)]
pub(crate) struct ProjectFormState {
    pub name: String,
    pub loading: bool,
    pub error: Option<String>,
}

/// Formulario de monitor.
#[derive(Debug)]
pub(crate) struct MonitorFormState {
    pub editing: Option<i64>,
    pub project_id: Option<i64>,
    pub name: String,
    pub kind: usize,
    pub target: String,
    pub method: usize,
    pub interval_s: u32,
    pub timeout_ms: u64,
    pub retries_down: u8,
    pub retries_up: u8,
    pub enabled: bool,
    pub channel_ids: Vec<i64>,
    pub loading: bool,
    pub error: Option<String>,
    pub pending_delete: bool,
}

impl Default for MonitorFormState {
    fn default() -> Self {
        Self {
            editing: None,
            project_id: None,
            name: String::new(),
            kind: 0,
            target: String::new(),
            method: 0,
            interval_s: 60,
            timeout_ms: 10_000,
            retries_down: 3,
            retries_up: 2,
            enabled: true,
            channel_ids: Vec::new(),
            loading: false,
            error: None,
            pending_delete: false,
        }
    }
}

impl MonitorFormState {
    fn from_monitor(monitor: &MonitorDto) -> Self {
        let kind = match monitor.kind.as_str() {
            "tcp" => 1,
            _ => 0,
        };
        let method = match monitor.method.as_str() {
            "HEAD" => 1,
            "POST" => 2,
            _ => 0,
        };
        Self {
            editing: Some(monitor.id),
            project_id: Some(monitor.project_id),
            name: monitor.name.clone(),
            kind,
            target: monitor.target.clone(),
            method,
            interval_s: monitor.interval_s,
            timeout_ms: monitor.timeout_ms,
            retries_down: monitor.retries_down,
            retries_up: monitor.retries_up,
            enabled: monitor.enabled,
            channel_ids: Vec::new(),
            loading: false,
            error: None,
            pending_delete: false,
        }
    }
}

/// Formulario de canal.
#[derive(Debug)]
pub(crate) struct ChannelFormState {
    pub kind: usize,
    pub name: String,
    pub chat_id: String,
    pub token: String,
    pub host: String,
    pub port: u16,
    pub tls: usize,
    pub from: String,
    pub to: String,
    pub username: String,
    pub password: String,
    pub loading: bool,
    pub error: Option<String>,
}

impl Default for ChannelFormState {
    fn default() -> Self {
        Self {
            kind: 0,
            name: String::new(),
            chat_id: String::new(),
            token: String::new(),
            host: String::new(),
            port: 587,
            tls: 0,
            from: String::new(),
            to: String::new(),
            username: String::new(),
            password: String::new(),
            loading: false,
            error: None,
        }
    }
}

/// Estado de un arrastre de monitor en el dashboard.
#[derive(Debug, Clone)]
pub(crate) struct DragState {
    pub monitor_id: i64,
    pub source_project: i64,
    pub start: (f32, f32),
    pub active: bool,
}

/// Borrado de proyecto pendiente de confirmación en el diálogo.
#[derive(Debug, Clone)]
pub(crate) struct PendingProjectDelete {
    pub project_id: i64,
    pub name: String,
    pub monitors: Vec<String>,
}

/// Movimiento pendiente de confirmar porque dejaría un proyecto vacío.
#[derive(Debug, Clone)]
pub(crate) struct PendingMove {
    pub monitor_id: i64,
    pub source_project: i64,
    pub target_project: i64,
    pub source_name: String,
    pub target_name: String,
}

/// Aplicación de Monitex.
pub struct MonitexApp {
    pub(crate) screen: Screen,
    pub(crate) session: Option<Session>,
    pub(crate) login: LoginState,
    pub(crate) forgot: ForgotState,
    pub(crate) account: AccountState,
    pub(crate) dash: DashboardState,
    pub(crate) detail: DetailState,
    pub(crate) channels: ChannelsState,
    pub(crate) reports: ReportsState,
    pub(crate) project_form: ProjectFormState,
    pub(crate) monitor_form: MonitorFormState,
    pub(crate) channel_form: ChannelFormState,
    pub(crate) channels_cache: Vec<ChannelDto>,
    pub(crate) banner: Option<(String, bool)>,
    pub(crate) collapsed_projects: BTreeSet<i64>,
    pub(crate) drag: Option<DragState>,
    pub(crate) pending_move: Option<PendingMove>,
    pub(crate) pending_project_delete: Option<PendingProjectDelete>,
    /// Monitor pendiente de confirmar borrado desde la lista.
    pub(crate) pending_monitor_delete: Option<(i64, String)>,
    /// Preferencia de tema (sistema por defecto).
    pub(crate) theme: ThemePreference,
    /// Avatar del autor para «Acerca de».
    pub(crate) author_avatar: Option<cpui::Bitmap>,
    /// Favicons ya cargados (o `None` si no tienen) por monitor.
    pub(crate) icons: HashMap<i64, Option<cpui::Bitmap>>,
    /// Peticiones de icono en curso.
    pub(crate) icons_loading: HashSet<i64>,
    /// Actualización disponible (si la hay).
    pub(crate) update: Option<UpdateInfo>,
    /// El diálogo de actualización está abierto.
    pub(crate) update_dialog: bool,
    /// Se está descargando/aplicando una actualización.
    pub(crate) update_installing: bool,
    /// Error de la última actualización.
    pub(crate) update_error: Option<String>,
    /// Última comprobación de actualización.
    pub(crate) last_update_check: Instant,
    /// ¿Ya se intentó restaurar la sesión en el primer frame? (en Android
    /// `files_dir()` no está disponible durante `new()`).
    pub(crate) session_restored: bool,
    pub(crate) dev_open_delete_dialog: bool,
    pub(crate) project_rects: Vec<(cpui::Rect, i64)>,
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
            forgot: ForgotState::default(),
            account: AccountState::default(),
            dash: DashboardState::default(),
            detail: DetailState::default(),
            channels: ChannelsState::default(),
            reports: ReportsState::default(),
            project_form: ProjectFormState::default(),
            monitor_form: MonitorFormState::default(),
            channel_form: ChannelFormState::default(),
            channels_cache: Vec::new(),
            banner: None,
            collapsed_projects: BTreeSet::new(),
            drag: None,
            pending_move: None,
            pending_project_delete: None,
            pending_monitor_delete: None,
            theme: preferences::load_theme(),
            author_avatar: cpui::Bitmap::from_png(include_bytes!(
                "../../../assets/branding/author.png"
            ))
            .ok(),
            icons: HashMap::new(),
            icons_loading: HashSet::new(),
            update: None,
            update_dialog: false,
            update_installing: false,
            update_error: None,
            last_update_check: Instant::now(),
            session_restored: false,
            dev_open_delete_dialog: false,
            project_rects: Vec::new(),
            command_tx,
            event_rx,
            waker_slot,
            last_auto_refresh: Instant::now(),
        };
        // Solo para capturas de desarrollo: fuerza el estado de carga inicial.
        #[cfg(not(target_os = "android"))]
        let skeleton = std::env::var_os("MONITEX_SKELETON").is_some();
        #[cfg(target_os = "android")]
        let skeleton = false;
        if skeleton {
            app.screen = Screen::Dashboard;
            app.dash.loading = true;
            app.dash.summary = None;
        } else if let Some(session) = session::load() {
            app.session = Some(session.clone());
            app.screen = Screen::Dashboard;
            app.dash.loading = true;
            app.send(Command::Refresh { session });
        }
        // Solo para capturas: muestra el QR de ejemplo de configuración 2FA.
        #[cfg(debug_assertions)]
        if std::env::var_os("MONITEX_DEV_2FA_QR").is_some() {
            let secret = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".to_owned();
            let uri = format!(
                "otpauth://totp/Monitex:glicht8k@proton.me?secret={secret}&issuer=Monitex&algorithm=SHA1&digits=6&period=30"
            );
            app.screen = Screen::Account;
            app.account.loading = false;
            app.account.info = Some(SecurityInfoResponse {
                email: "glicht8k@proton.me".to_owned(),
                two_factor_enabled: false,
            });
            app.account.setup_qr = crate::widgets::qr_matrix(&uri);
            app.account.setup = Some(TwoFactorSetupResponse {
                secret,
                otpauth_uri: uri,
            });
        }
        // Solo para capturas: abre el modal de borrado con datos de ejemplo.
        #[cfg(debug_assertions)]
        if std::env::var_os("MONITEX_DEV_DELETE_DIALOG").is_some() {
            app.screen = Screen::Dashboard;
            app.pending_project_delete = Some(PendingProjectDelete {
                project_id: 1,
                name: "APIs Laravel".to_owned(),
                monitors: vec!["api-pagos".to_owned(), "web-caida".to_owned()],
            });
            app.dev_open_delete_dialog = true;
        }
        // Solo para capturas: filtros del dashboard precargados.
        #[cfg(debug_assertions)]
        {
            if let Ok(search) = std::env::var("MONITEX_DEV_SEARCH") {
                app.dash.search = search;
            }
            if let Ok(project) = std::env::var("MONITEX_DEV_PROJECT_ID")
                && let Ok(project) = project.parse::<i64>()
            {
                app.dash.project_filter = Some(project);
            }
        }
        // Solo para capturas: vista de cuadrícula.
        #[cfg(debug_assertions)]
        if std::env::var_os("MONITEX_DEV_GRID").is_some() {
            app.dash.view = DashboardView::Grid;
        }
        #[cfg(debug_assertions)]
        if std::env::var_os("MONITEX_DEV_ABOUT").is_some() {
            app.screen = Screen::About;
        }
        #[cfg(debug_assertions)]
        if let Ok(theme) = std::env::var("MONITEX_DEV_THEME") {
            app.theme = match theme.as_str() {
                "light" => ThemePreference::Light,
                "dark" => ThemePreference::Dark,
                _ => ThemePreference::System,
            };
        }
        // Comprobación de actualización al arrancar (no bloquea la UI).
        app.last_update_check = Instant::now();
        app.send(Command::CheckUpdate);
        // Solo para capturas: diálogo de actualización con datos de ejemplo.
        #[cfg(debug_assertions)]
        if std::env::var_os("MONITEX_DEV_UPDATE").is_some() {
            app.update = Some(UpdateInfo {
                version: "0.1.1".to_owned(),
                tag: "v0.1.1".to_owned(),
                notes: "· QR para configurar 2FA\n· Aviso y actualización desde la app\n· Mejoras de seguridad".to_owned(),
                asset: "monitex-linux-0.1.1-x86_64.tar.gz".to_owned(),
                url: "https://github.com/tipoxd/monitex/releases".to_owned(),
                digest: None,
            });
            app.update_dialog = true;
        }
        // Solo para capturas: pantalla de reportes con datos de ejemplo
        // (`MONITEX_DEV_REPORTS=loading|empty|1`).
        #[cfg(debug_assertions)]
        if let Some(mode) = std::env::var_os("MONITEX_DEV_REPORTS") {
            app.screen = Screen::Reports;
            match mode.to_string_lossy().as_ref() {
                "loading" => {
                    app.reports.loading = true;
                    app.reports.rows.clear();
                }
                "empty" => {
                    app.reports.loading = false;
                    app.reports.rows.clear();
                }
                _ => {
                    app.reports.loading = false;
                    app.reports.rows = dev_report_rows();
                }
            }
        }
        #[cfg(feature = "android-demo")]
        if let (Some(server), Some(email), Some(password)) = (
            option_env!("MONITEX_DEMO_SERVER"),
            option_env!("MONITEX_DEMO_EMAIL"),
            option_env!("MONITEX_DEMO_PASSWORD"),
        ) {
            app.login.server = server.to_owned();
            app.login.email = email.to_owned();
            app.login.password = password.to_owned();
            app.login.loading = true;
            app.send(Command::Login {
                server: server.to_owned(),
                email: email.to_owned(),
                password: password.to_owned(),
            });
        }
        app
    }

    fn send(&self, command: Command) {
        let _ = self.command_tx.send(command);
    }

    /// Pide los favicons que falten de un resumen (una vez por monitor).
    fn request_icons(&mut self, session: &Session, summary: &SummaryDto) {
        for monitor in &summary.monitors {
            if self.icons.contains_key(&monitor.id) || self.icons_loading.contains(&monitor.id) {
                continue;
            }
            self.icons_loading.insert(monitor.id);
            self.send(Command::LoadMonitorIcon {
                session: session.clone(),
                monitor_id: monitor.id,
            });
        }
    }

    fn session(&self) -> Option<Session> {
        self.session.clone()
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.event_rx.try_recv() {
            self.handle_event(event);
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::LoggedIn { session, summary } => {
                self.request_icons(&session, &summary);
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
                if self.channels_cache.is_empty()
                    && let Some(session) = self.session()
                {
                    self.send(Command::LoadChannels { session });
                }
            }
            Event::Summary(summary) => {
                if let Some(session) = self.session.clone() {
                    self.request_icons(&session, &summary);
                }
                if let Some(current) = &self.detail.monitor
                    && let Some(updated) = summary
                        .monitors
                        .iter()
                        .find(|monitor| monitor.id == current.id)
                {
                    self.detail.monitor = Some(updated.clone());
                }
                self.dash.summary = Some(summary);
                self.dash.loading = false;
                self.last_auto_refresh = Instant::now();
            }
            Event::Detail {
                monitor_id,
                checks,
                incidents,
                stats,
            } => {
                if self.detail.monitor.as_ref().map(|monitor| monitor.id) == Some(monitor_id) {
                    self.detail.checks = checks;
                    self.detail.incidents = incidents;
                    self.detail.stats = stats;
                }
                self.detail.loading = false;
            }
            Event::MonitorIcon { monitor_id, png } => {
                self.icons_loading.remove(&monitor_id);
                let bitmap = png.and_then(|bytes| cpui::Bitmap::from_png(&bytes).ok());
                self.icons.insert(monitor_id, bitmap);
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
                self.channels_cache = channels.clone();
                self.channels.channels = channels;
                self.channels.loading = false;
            }
            Event::ProjectsExported {
                path,
                projects,
                monitors,
            } => {
                self.banner = Some((export_banner(&path, projects, monitors), true));
            }
            Event::ProjectsImported(report) => {
                self.banner = Some((import_banner(&report), true));
                // Los proyectos nuevos deben aparecer ya en el panel.
                self.refresh_dashboard();
            }
            Event::DailyReport(response) => {
                if self.screen == Screen::Reports {
                    self.reports.rows = response.rows;
                    self.reports.loading = false;
                }
            }
            Event::Feedback { ok, message } => {
                if ok
                    && self.screen == Screen::Account
                    && let Some(session) = self.session()
                {
                    self.account.loading = true;
                    self.send(Command::LoadSecurity { session });
                }
                self.banner = Some((message, ok));
            }
            Event::Saved { message, go } => {
                self.banner = Some((message, true));
                self.project_form.loading = false;
                self.monitor_form.loading = false;
                self.channel_form.loading = false;
                self.monitor_form.pending_delete = false;
                self.pending_monitor_delete = None;
                self.channels.pending_delete = None;
                self.drag = None;
                self.pending_move = None;
                self.screen = match go {
                    SavedTarget::Dashboard => {
                        self.detail = DetailState::default();
                        Screen::Dashboard
                    }
                    SavedTarget::Channels => Screen::Channels,
                    SavedTarget::Stay => self.screen,
                };
            }
            Event::Error(message) => {
                self.dash.loading = false;
                self.detail.loading = false;
                self.channels.loading = false;
                self.reports.loading = false;
                if message.contains("sesión no válida") {
                    session::clear();
                    self.session = None;
                    self.screen = Screen::Login;
                    self.login.error = Some("la sesión venció: vuelve a entrar".to_owned());
                    return;
                }
                if self.screen.is_form() {
                    match self.screen {
                        Screen::ProjectForm => {
                            self.project_form.error = Some(message.clone());
                            self.project_form.loading = false;
                        }
                        Screen::MonitorForm => {
                            self.monitor_form.error = Some(message.clone());
                            self.monitor_form.loading = false;
                        }
                        Screen::ChannelForm => {
                            self.channel_form.error = Some(message.clone());
                            self.channel_form.loading = false;
                        }
                        _ => {}
                    }
                }
                self.banner = Some((message, false));
            }
            Event::ForgotPassword(response) => {
                self.forgot.loading = false;
                self.forgot.method = Some(response.method);
                self.forgot.message = Some(response.message);
            }
            Event::PasswordReset(message) => {
                self.forgot = ForgotState::default();
                self.screen = Screen::Login;
                self.login.password.clear();
                self.login.loading = false;
                self.login.error = Some(message);
            }
            Event::PasswordChanged(message) => {
                self.session = None;
                self.screen = Screen::Login;
                self.login.password.clear();
                self.login.loading = false;
                self.login.error = Some(message);
                self.account = AccountState::default();
                self.dash = DashboardState::default();
                self.reports = ReportsState::default();
                self.icons.clear();
                self.icons_loading.clear();
                self.banner = None;
            }
            Event::UpdateAvailable(info) => {
                if !self.update_installing {
                    self.update = Some(info);
                    self.update_dialog = true;
                }
            }
            Event::UpdateInstalled { message, restart } => {
                self.update_installing = false;
                self.update_error = None;
                self.banner = Some((message, true));
                if restart {
                    std::process::exit(0);
                }
            }
            Event::UpdateFailed(message) => {
                self.update_installing = false;
                self.update_error = Some(message.clone());
                self.banner = Some((message, false));
            }
            Event::SecurityInfo(info) => {
                self.account.loading = false;
                self.account.info = Some(info);
            }
            Event::TwoFactorSetup(setup) => {
                self.account.loading = false;
                self.account.setup_qr = crate::widgets::qr_matrix(&setup.otpauth_uri);
                self.account.setup = Some(setup);
            }
            Event::LoginFailed(message) => {
                self.login.loading = false;
                self.login.error = Some(message);
            }
        }
        self.maybe_dev_screen();
    }

    /// Solo en builds de desarrollo: permite abrir una pantalla concreta al
    /// cargar (`MONITEX_DEV_SCREEN=detail|channels|new-monitor|new-channel`).
    #[cfg(debug_assertions)]
    fn maybe_dev_screen(&mut self) {
        let target = std::env::var("MONITEX_DEV_SCREEN").ok();
        #[cfg(feature = "android-demo")]
        let target = target.or_else(|| option_env!("MONITEX_DEMO_SCREEN").map(ToOwned::to_owned));
        let Some(target) = target else {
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
            "reports" => self.handle_action(Action::OpenReports),
            "new-monitor" => self.handle_action(Action::NewMonitor),
            "new-channel" => self.handle_action(Action::NewChannel),
            "new-project" => self.handle_action(Action::NewProject),
            "account" => self.handle_action(Action::OpenAccount),
            "forgot" => self.handle_action(Action::OpenForgot),
            _ => {}
        }
    }

    #[cfg(not(debug_assertions))]
    fn maybe_dev_screen(&mut self) {}

    fn refresh_dashboard(&mut self) {
        let Some(session) = self.session() else {
            return;
        };
        self.dash.loading = true;
        self.last_auto_refresh = Instant::now();
        self.send(Command::Refresh { session });
    }

    fn open_channels(&mut self) {
        let Some(session) = self.session() else {
            return;
        };
        self.screen = Screen::Channels;
        self.channels.loading = true;
        self.banner = None;
        self.send(Command::LoadChannels { session });
    }

    fn open_reports(&mut self) {
        let Some(session) = self.session() else {
            return;
        };
        let days = self.reports.days;
        self.screen = Screen::Reports;
        self.reports.rows.clear();
        self.reports.loading = true;
        self.banner = None;
        self.send(Command::LoadReports { session, days });
    }

    fn open_monitor(&mut self, id: i64) {
        let Some(session) = self.session() else {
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

    pub(crate) fn handle_action(&mut self, action: Action) {
        match action {
            Action::SubmitLogin => {
                if self.login.mode == ServerMode::Cloud {
                    self.login.error = Some(
                        "Monitex Cloud estará disponible en F8: elige self-hosted por ahora"
                            .to_owned(),
                    );
                    return;
                }
                let server = self.login.server.trim().trim_end_matches('/').to_owned();
                let email = self.login.email.trim().to_owned();
                let password = self.login.password.clone();
                if server.is_empty() || email.is_empty() || password.is_empty() {
                    self.login.error = Some("completa servidor, email y contraseña".to_owned());
                    return;
                }
                if !(server.starts_with("http://") || server.starts_with("https://")) {
                    self.login.error =
                        Some("la URL debe empezar por http:// o https://".to_owned());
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
            Action::OpenChannels => self.open_channels(),
            Action::OpenReports => self.open_reports(),
            Action::LoadReports { days } => {
                let Some(session) = self.session() else {
                    return;
                };
                self.reports.days = days;
                self.reports.loading = true;
                self.banner = None;
                self.send(Command::LoadReports { session, days });
            }
            Action::OpenMonitor(id) => self.open_monitor(id),
            Action::BackToDashboard => {
                self.screen = Screen::Dashboard;
                self.banner = None;
                if self.dash.summary.is_none() {
                    self.refresh_dashboard();
                }
            }
            Action::ToggleMonitor { id, enabled } => {
                let Some(session) = self.session() else {
                    return;
                };
                self.send(Command::ToggleMonitor {
                    session,
                    monitor_id: id,
                    enabled,
                });
            }
            Action::RefreshDetail => {
                let (Some(session), Some(monitor)) = (self.session(), self.detail.monitor.clone())
                else {
                    return;
                };
                self.detail.loading = true;
                self.send(Command::LoadDetail {
                    session,
                    monitor_id: monitor.id,
                });
            }
            Action::EditMonitor => {
                let Some(monitor) = self.detail.monitor.clone() else {
                    return;
                };
                self.monitor_form = MonitorFormState::from_monitor(&monitor);
                self.screen = Screen::MonitorForm;
                self.banner = None;
            }
            Action::EditMonitorById(monitor_id) => {
                let Some(monitor) = self.dash.summary.as_ref().and_then(|summary| {
                    summary
                        .monitors
                        .iter()
                        .find(|monitor| monitor.id == monitor_id)
                        .cloned()
                }) else {
                    return;
                };
                self.detail.monitor = Some(monitor.clone());
                self.monitor_form = MonitorFormState::from_monitor(&monitor);
                self.screen = Screen::MonitorForm;
                self.banner = None;
            }
            Action::DuplicateMonitorById(monitor_id) => {
                let Some(session) = self.session() else {
                    return;
                };
                self.send(Command::DuplicateMonitor {
                    session,
                    monitor_id,
                });
            }
            Action::RequestDeleteMonitorById(monitor_id) => {
                let name = self
                    .dash
                    .summary
                    .as_ref()
                    .and_then(|summary| {
                        summary
                            .monitors
                            .iter()
                            .find(|monitor| monitor.id == monitor_id)
                            .map(|monitor| monitor.name.clone())
                    })
                    .unwrap_or_else(|| format!("monitor #{monitor_id}"));
                self.pending_monitor_delete = Some((monitor_id, name));
            }
            Action::ConfirmDeleteMonitor { id } => {
                self.pending_monitor_delete = None;
                let Some(session) = self.session() else {
                    return;
                };
                self.send(Command::DeleteMonitor {
                    session,
                    monitor_id: id,
                });
            }
            Action::NewProject => {
                self.project_form = ProjectFormState::default();
                self.screen = Screen::ProjectForm;
                self.banner = None;
            }
            Action::SaveProject => {
                let name = self.project_form.name.trim().to_owned();
                if name.is_empty() {
                    self.project_form.error = Some("el nombre es obligatorio".to_owned());
                    return;
                }
                let Some(session) = self.session() else {
                    return;
                };
                self.project_form.loading = true;
                self.project_form.error = None;
                self.send(Command::CreateProject { session, name });
            }
            Action::NewMonitor => {
                let Some(summary) = &self.dash.summary else {
                    return;
                };
                let project_id = summary.projects.first().map(|project| project.id);
                self.monitor_form = MonitorFormState {
                    project_id,
                    ..MonitorFormState::default()
                };
                self.screen = Screen::MonitorForm;
                self.banner = None;
                if self.channels_cache.is_empty()
                    && let Some(session) = self.session()
                {
                    self.send(Command::LoadChannels { session });
                }
            }
            Action::SaveMonitor => {
                let Some(session) = self.session() else {
                    return;
                };
                let form = &mut self.monitor_form;
                let name = form.name.trim().to_owned();
                if name.is_empty() {
                    form.error = Some("el nombre es obligatorio".to_owned());
                    return;
                }
                if form.editing.is_some() {
                    let request = UpdateMonitorRequest {
                        project_id: None,
                        name: Some(name),
                        enabled: Some(form.enabled),
                        interval_s: Some(form.interval_s),
                        timeout_ms: Some(form.timeout_ms),
                        retries_down: Some(form.retries_down),
                        retries_up: Some(form.retries_up),
                    };
                    let Some(monitor_id) = form.editing else {
                        return;
                    };
                    form.loading = true;
                    form.error = None;
                    self.send(Command::UpdateMonitor {
                        session,
                        monitor_id,
                        request,
                    });
                } else {
                    let target = form.target.trim().to_owned();
                    if target.is_empty() {
                        form.error = Some("el target es obligatorio".to_owned());
                        return;
                    }
                    let Some(project_id) = form.project_id else {
                        form.error = Some("selecciona un proyecto".to_owned());
                        return;
                    };
                    let kind = match form.kind {
                        1 => monitex_core::MonitorKind::Tcp,
                        _ => monitex_core::MonitorKind::Http,
                    };
                    let method = match form.method {
                        1 => monitex_core::HttpMethod::Head,
                        2 => monitex_core::HttpMethod::Post,
                        _ => monitex_core::HttpMethod::Get,
                    };
                    let request = CreateMonitorRequest {
                        project_id,
                        name,
                        kind: kind.as_str().to_owned(),
                        target,
                        method: Some(method.as_str().to_owned()),
                        headers: None,
                        expected_status: None,
                        keyword: None,
                        interval_s: Some(form.interval_s),
                        timeout_ms: Some(form.timeout_ms),
                        retries_down: Some(form.retries_down),
                        retries_up: Some(form.retries_up),
                        enabled: Some(form.enabled),
                        channel_ids: Some(form.channel_ids.clone()),
                    };
                    form.loading = true;
                    form.error = None;
                    self.send(Command::CreateMonitor { session, request });
                }
            }
            Action::RequestDeleteMonitor => {
                let Some(monitor_id) = self.monitor_form.editing else {
                    return;
                };
                if !self.monitor_form.pending_delete {
                    self.monitor_form.pending_delete = true;
                    self.banner =
                        Some(("pulsa «Borrar» otra vez para confirmar".to_owned(), false));
                    return;
                }
                let Some(session) = self.session() else {
                    return;
                };
                self.monitor_form.loading = true;
                self.send(Command::DeleteMonitor {
                    session,
                    monitor_id,
                });
            }
            Action::NewChannel => {
                self.channel_form = ChannelFormState::default();
                self.screen = Screen::ChannelForm;
                self.banner = None;
            }
            Action::SaveChannel => {
                let Some(session) = self.session() else {
                    return;
                };
                let request = match build_channel_request(&self.channel_form) {
                    Ok(request) => request,
                    Err(error) => {
                        self.channel_form.error = Some(error);
                        return;
                    }
                };
                self.channel_form.loading = true;
                self.channel_form.error = None;
                self.send(Command::CreateChannel { session, request });
            }
            Action::RefreshChannels => {
                let Some(session) = self.session() else {
                    return;
                };
                self.channels.loading = true;
                self.send(Command::LoadChannels { session });
            }
            Action::TestChannel(id) => {
                let Some(session) = self.session() else {
                    return;
                };
                self.banner = None;
                self.send(Command::TestChannel {
                    session,
                    channel_id: id,
                });
            }
            Action::ToggleChannel { id, enabled } => {
                let Some(session) = self.session() else {
                    return;
                };
                self.channels.pending_delete = None;
                self.send(Command::SetChannelEnabled {
                    session,
                    channel_id: id,
                    enabled,
                });
            }
            Action::RequestDeleteChannel(id) => {
                if self.channels.pending_delete != Some(id) {
                    self.channels.pending_delete = Some(id);
                    self.banner =
                        Some(("pulsa «Borrar» otra vez para confirmar".to_owned(), false));
                    return;
                }
                let Some(session) = self.session() else {
                    return;
                };
                self.channels.pending_delete = None;
                self.send(Command::DeleteChannel {
                    session,
                    channel_id: id,
                });
            }
            Action::MoveMonitor {
                monitor_id,
                project_id,
                delete_source,
            } => {
                let Some(session) = self.session() else {
                    return;
                };
                self.banner = Some(("moviendo monitor…".to_owned(), true));
                self.send(Command::MoveMonitor {
                    session,
                    monitor_id,
                    project_id,
                    delete_project: delete_source,
                });
            }
            Action::ConfirmPendingMove => {
                let Some(pending) = self.pending_move.take() else {
                    return;
                };
                self.handle_action(Action::MoveMonitor {
                    monitor_id: pending.monitor_id,
                    project_id: pending.target_project,
                    delete_source: Some(pending.source_project),
                });
            }
            Action::CancelPendingMove => {
                self.pending_move = None;
                self.banner = None;
            }
            Action::ConfirmDeleteProject => {
                let Some(pending) = self.pending_project_delete.take() else {
                    return;
                };
                let Some(session) = self.session() else {
                    return;
                };
                self.banner = Some((format!("eliminando «{}»…", pending.name), true));
                self.send(Command::DeleteProject {
                    session,
                    project_id: pending.project_id,
                });
            }
            Action::ExportProjects { path } => {
                let Some(session) = self.session() else {
                    return;
                };
                self.banner = Some(("exportando proyectos…".to_owned(), true));
                self.send(Command::ExportProjects { session, path });
            }
            Action::ImportProjects { path } => {
                let Some(session) = self.session() else {
                    return;
                };
                self.banner = Some(("importando proyectos…".to_owned(), true));
                self.send(Command::ImportProjects { session, path });
            }
            Action::OpenForgot => {
                self.forgot = ForgotState {
                    server: self.login.server.clone(),
                    email: self.login.email.clone(),
                    ..ForgotState::default()
                };
                self.screen = Screen::ForgotPassword;
            }
            Action::SubmitForgot => {
                let email = self.forgot.email.trim().to_owned();
                if email.is_empty() || self.forgot.server.trim().is_empty() {
                    self.forgot.error = Some("indica tu email y el servidor".to_owned());
                    return;
                }
                self.forgot.loading = true;
                self.forgot.error = None;
                self.forgot.message = None;
                self.send(Command::ForgotPassword {
                    server: self.forgot.server.trim().trim_end_matches('/').to_owned(),
                    email,
                });
            }
            Action::SubmitForgotReset => {
                let email = self.forgot.email.trim().to_owned();
                let code = self.forgot.code.trim().to_owned();
                let password = self.forgot.new_password.clone();
                if email.is_empty() || code.is_empty() || password.is_empty() {
                    self.forgot.error = Some("completa email, código y contraseña".to_owned());
                    return;
                }
                self.forgot.loading = true;
                self.forgot.error = None;
                self.send(Command::ResetPassword {
                    server: self.forgot.server.trim().trim_end_matches('/').to_owned(),
                    email,
                    code,
                    new_password: password,
                });
            }
            Action::BackToLogin => {
                self.screen = Screen::Login;
                self.forgot = ForgotState::default();
                self.login.loading = false;
            }
            Action::SetTheme(theme) => {
                self.theme = theme;
                preferences::save_theme(theme);
            }
            Action::OpenAbout => {
                self.screen = Screen::About;
                self.banner = None;
            }
            Action::OpenAccount => {
                let Some(session) = self.session() else {
                    return;
                };
                self.screen = Screen::Account;
                self.account = AccountState {
                    loading: true,
                    ..AccountState::default()
                };
                self.banner = None;
                self.send(Command::LoadSecurity { session });
            }
            Action::RefreshSecurity => {
                let Some(session) = self.session() else {
                    return;
                };
                self.account.loading = true;
                self.send(Command::LoadSecurity { session });
            }
            Action::RequestChangeCode => {
                let Some(session) = self.session() else {
                    return;
                };
                self.account.loading = true;
                let method = self.account.method.clone();
                self.send(Command::RequestChangeCode { session, method });
            }
            Action::SubmitChangePassword => {
                let Some(session) = self.session() else {
                    return;
                };
                let request = ChangePasswordRequest {
                    current_password: self.account.current_password.clone(),
                    method: self.account.method.clone(),
                    code: self.account.code.trim().to_owned(),
                    new_password: self.account.new_password.clone(),
                };
                if request.current_password.is_empty()
                    || request.code.is_empty()
                    || request.new_password.is_empty()
                {
                    self.banner = Some(("completa todos los campos".to_owned(), false));
                    return;
                }
                self.account.loading = true;
                self.send(Command::ChangePassword { session, request });
            }
            Action::StartTwoFactorSetup => {
                let Some(session) = self.session() else {
                    return;
                };
                self.account.loading = true;
                self.send(Command::TwoFactorSetup { session });
            }
            Action::EnableTwoFactor => {
                let Some(session) = self.session() else {
                    return;
                };
                let code = self.account.setup_code.trim().to_owned();
                if code.is_empty() {
                    self.banner = Some(("introduce el código de la app".to_owned(), false));
                    return;
                }
                self.send(Command::TwoFactorEnable { session, code });
            }
            Action::DisableTwoFactor => {
                let Some(session) = self.session() else {
                    return;
                };
                self.send(Command::TwoFactorDisable {
                    session,
                    password: self.account.disable_password.clone(),
                    code: self.account.disable_code.trim().to_owned(),
                });
            }
            Action::InstallUpdate => {
                let Some(info) = self.update.clone() else {
                    return;
                };
                self.update_installing = true;
                self.update_error = None;
                self.banner = Some(("descargando actualización…".to_owned(), true));
                self.send(Command::InstallUpdate { info });
            }
            Action::DismissUpdate => {
                self.update_dialog = false;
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
                self.reports = ReportsState::default();
                self.channels_cache.clear();
                self.collapsed_projects.clear();
                self.drag = None;
                self.pending_move = None;
                self.pending_project_delete = None;
                self.project_rects.clear();
                self.banner = None;
            }
        }
    }
}

fn build_channel_request(form: &ChannelFormState) -> Result<CreateChannelRequest, String> {
    let name = form.name.trim();
    if name.is_empty() {
        return Err("el nombre del canal es obligatorio".to_owned());
    }
    if form.kind == 0 {
        if form.chat_id.trim().is_empty() {
            return Err("falta el chat_id de Telegram".to_owned());
        }
        if !form.token.contains(':') {
            return Err("el token de Telegram debe ser 123456:ABC...".to_owned());
        }
        Ok(CreateChannelRequest {
            name: name.to_owned(),
            config: monitex_core::ChannelConfig::Telegram {
                chat_id: form.chat_id.trim().to_owned(),
                silent: false,
            },
            secret: monitex_core::ChannelSecret::Telegram {
                bot_token: form.token.trim().to_owned(),
            },
        })
    } else {
        let to: Vec<String> = form
            .to
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect();
        if form.host.trim().is_empty() || form.from.trim().is_empty() || to.is_empty() {
            return Err("completa host, remitente y destinatarios".to_owned());
        }
        let tls = match form.tls {
            1 => monitex_core::TlsMode::Implicit,
            2 => monitex_core::TlsMode::None,
            _ => monitex_core::TlsMode::StartTls,
        };
        Ok(CreateChannelRequest {
            name: name.to_owned(),
            config: monitex_core::ChannelConfig::Email {
                host: form.host.trim().to_owned(),
                port: form.port,
                tls,
                from: form.from.trim().to_owned(),
                to,
                username: form.username.trim().to_owned(),
            },
            secret: monitex_core::ChannelSecret::Email {
                password: if form.password.is_empty() {
                    None
                } else {
                    Some(form.password.clone())
                },
            },
        })
    }
}

/// Texto del banner tras exportar proyectos a un archivo.
fn export_banner(path: &std::path::Path, projects: usize, monitors: usize) -> String {
    format!(
        "proyectos exportados en {} ({projects} proyectos, {monitors} monitores)",
        path.display()
    )
}

/// Texto del banner tras importar, con los avisos del servidor si los hay.
///
/// Solo se muestran conteos y avisos: nunca se imprimen valores de cabeceras,
/// que pueden contener tokens.
fn import_banner(report: &ImportReport) -> String {
    let base = format!(
        "{} proyecto{} y {} monitor{} importados ({} saltados)",
        report.projects_created,
        if report.projects_created == 1 {
            ""
        } else {
            "s"
        },
        report.monitors_created,
        if report.monitors_created == 1 {
            ""
        } else {
            "es"
        },
        report.projects_skipped + report.monitors_skipped,
    );
    if report.warnings.is_empty() {
        base
    } else {
        format!("{base} · avisos: {}", report.warnings.join("; "))
    }
}

impl App for MonitexApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_appearance(self.theme.appearance());
        if let Ok(mut slot) = self.waker_slot.lock() {
            *slot = Some(ui.waker());
        }
        self.drain_events();
        if !self.session_restored {
            self.session_restored = true;
            if self.session.is_none()
                && self.screen == Screen::Login
                && let Some(session) = session::load()
            {
                self.session = Some(session.clone());
                self.screen = Screen::Dashboard;
                self.dash.loading = true;
                self.send(Command::Refresh { session });
            }
        }
        if self.update.is_none()
            && !self.update_installing
            && self.last_update_check.elapsed() >= Duration::from_secs(6 * 3600)
        {
            self.last_update_check = Instant::now();
            self.send(Command::CheckUpdate);
        }
        if self.update_dialog
            && let Some(info) = self.update.clone()
        {
            ui.open_dialog("update");
            let mut action = None;
            ui.dialog("update")
                .title("Actualización disponible")
                .children(|ui| {
                    ui.text(format_args!(
                        "Monitex {} → {}",
                        monitex_core::VERSION,
                        info.version
                    ));
                    if let Some(error) = &self.update_error {
                        ui.alert(error).danger();
                    }
                    ui.text("Novedades:").text_sm().muted();
                    ui.scroll().w_fill().max_h(240).children(|ui| {
                        ui.text(&info.notes);
                    });
                    if ui
                        .button("Actualizar ahora")
                        .primary()
                        .w_fill()
                        .loading(self.update_installing)
                        .disabled(self.update_installing)
                        .clicked()
                    {
                        action = Some(Action::InstallUpdate);
                    }
                    if ui.button("Más tarde").ghost().w_fill().clicked() {
                        action = Some(Action::DismissUpdate);
                    }
                });
            if !ui.is_dialog_open("update") {
                self.update_dialog = false;
            }
            if let Some(action) = action {
                self.handle_action(action);
            }
        }

        match self.screen {
            Screen::Login => self.login_ui(ui),
            Screen::ForgotPassword => self.forgot_password_ui(ui),
            Screen::Account => self.account_ui(ui),
            Screen::About => self.about_ui(ui),
            Screen::Dashboard => self.dashboard_ui(ui),
            Screen::Detail => self.detail_ui(ui),
            Screen::Channels => self.channels_ui(ui),
            Screen::Reports => self.reports_ui(ui),
            Screen::ProjectForm => self.project_form_ui(ui),
            Screen::MonitorForm => self.monitor_form_ui(ui),
            Screen::ChannelForm => self.channel_form_ui(ui),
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

/// Solo para capturas: filas de ejemplo de la pantalla de reportes.
#[cfg(debug_assertions)]
fn dev_report_rows() -> Vec<DailyReportRowDto> {
    const DAY: i64 = 86_400_000;
    let today = monitex_core::time::unix_ms().div_euclid(DAY) * DAY;
    let data = [
        (
            1_i64,
            "api-pagos",
            "APIs Laravel",
            today,
            2_870_i64,
            10_i64,
            Some(182_i64),
            Some(420_i64),
        ),
        (
            2_i64,
            "web-caida",
            "APIs Laravel",
            today,
            2_880_i64,
            0_i64,
            Some(96_i64),
            Some(210_i64),
        ),
        (
            3_i64,
            "db-principal",
            "Infraestructura",
            today,
            1_440_i64,
            0_i64,
            Some(12_i64),
            Some(38_i64),
        ),
        (
            1_i64,
            "api-pagos",
            "APIs Laravel",
            today - DAY,
            2_800_i64,
            80_i64,
            Some(210_i64),
            Some(780_i64),
        ),
        (
            2_i64,
            "web-caida",
            "APIs Laravel",
            today - DAY,
            2_880_i64,
            0_i64,
            None,
            None,
        ),
        (
            3_i64,
            "db-principal",
            "Infraestructura",
            today - DAY,
            1_430_i64,
            10_i64,
            Some(15_i64),
            Some(44_i64),
        ),
    ];
    data.into_iter()
        .map(
            |(monitor_id, monitor_name, project_name, day_start, up, down, p50, p95)| {
                let checks = up + down;
                DailyReportRowDto {
                    monitor_id,
                    monitor_name: monitor_name.to_owned(),
                    project_name: project_name.to_owned(),
                    day_start,
                    checks_up: up,
                    checks_down: down,
                    uptime_percent: (checks > 0).then(|| up as f64 / checks as f64 * 100.0),
                    latency_p50_ms: p50,
                    latency_p95_ms: p95,
                }
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(
        projects_created: u64,
        projects_skipped: u64,
        monitors_created: u64,
        monitors_skipped: u64,
        warnings: &[&str],
    ) -> ImportReport {
        ImportReport {
            projects_created,
            projects_skipped,
            monitors_created,
            monitors_skipped,
            warnings: warnings
                .iter()
                .map(|warning| (*warning).to_owned())
                .collect(),
        }
    }

    #[test]
    fn resumen_de_importacion() {
        let report = report(2, 1, 3, 2, &[]);
        assert_eq!(
            import_banner(&report),
            "2 proyectos y 3 monitores importados (3 saltados)"
        );
    }

    #[test]
    fn resumen_de_importacion_en_singular() {
        let report = report(1, 0, 1, 0, &[]);
        assert_eq!(
            import_banner(&report),
            "1 proyecto y 1 monitor importados (0 saltados)"
        );
    }

    #[test]
    fn resumen_de_importacion_con_avisos() {
        let report = report(1, 0, 2, 1, &["proyecto duplicado", "monitor sin target"]);
        let banner = import_banner(&report);
        assert!(banner.contains("1 proyecto y 2 monitores importados (1 saltados)"));
        assert!(banner.contains("avisos: proyecto duplicado; monitor sin target"));
    }
}

#[cfg(test)]
mod view_tests {
    use super::DashboardView;

    #[test]
    fn la_vista_del_dashboard_alterna() {
        assert_eq!(DashboardView::List.toggle(), DashboardView::Grid);
        assert_eq!(DashboardView::Grid.toggle(), DashboardView::List);
        assert_eq!(DashboardView::default(), DashboardView::List);
        assert_eq!(DashboardView::List.toggle_tooltip(), "Ver como cuadrícula");
        assert_eq!(DashboardView::Grid.toggle_tooltip(), "Ver como lista");
    }
}
