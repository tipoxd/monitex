//! # monitex-server
//!
//! Binario headless de Monitex. En F1 es una CLI que gestiona proyectos y
//! monitores, ejecuta un pase de chequeos (`check`) o corre el motor 24/7
//! (`run`). La API HTTP llega en F3.
//!
//! ```text
//! monitex-server --db ./monitex.db projects add --name "APIs Laravel"
//! monitex-server --db ./monitex.db monitors add --project apis-laravel \
//!     --name api-pagos --url https://api.ejemplo.com/health
//! monitex-server --db ./monitex.db check
//! monitex-server --db ./monitex.db db maintain --retention-days 30 --dry-run
//! monitex-server --db ./monitex.db db report --days 30 --json
//! monitex-server --db ./monitex.db run
//! ```

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use monitex_api::AppState;
use monitex_api::metrics::MetricsConfig;
use monitex_core::api_types::{DailyReportResponse, DailyReportRowDto};
use monitex_core::channel::{ChannelConfig, ChannelSecret, NewChannel, TlsMode};
use monitex_core::ids::ChannelId;
use monitex_core::monitor::{HttpMethod, MonitorKind, NewMonitor};
use monitex_core::project::NewProject;
use monitex_core::time::{format_duration_ms, format_timestamp};
use monitex_core::transfer::{ImportReport, ProjectsExport};
use monitex_core::{Account, BRANDING, MonitorId, Store, Transition, VERSION, slugify};
use monitex_engine::{CheckReport, Engine, OutboxWorker, Probes};
use monitex_notify::Cipher;
use monitex_store::{SqliteStore, run_maintenance};

#[derive(Debug, Parser)]
#[command(
    name = "monitex-server",
    version = VERSION,
    about = "Servidor de Monitex: motor de chequeos de uptime"
)]
struct Cli {
    /// Ruta de la base de datos SQLite.
    #[arg(
        long,
        env = "MONITEX_DB",
        default_value = "./monitex.db",
        global = true
    )]
    db: PathBuf,

    /// Nivel de log: error, warn, info, debug, trace.
    #[arg(long, env = "MONITEX_LOG", default_value = "info", global = true)]
    log: String,

    /// Clave maestra de secretos (por defecto `<dir de la BD>/secrets.key`).
    #[arg(long, env = "MONITEX_SECRET_KEY_FILE", global = true)]
    secret_key: Option<PathBuf>,

    /// Dirección de escucha de la API HTTP.
    #[arg(
        long,
        env = "MONITEX_BIND",
        default_value = "127.0.0.1:8787",
        global = true
    )]
    bind: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Base de datos: inicializar y ver planes.
    Db {
        #[command(subcommand)]
        cmd: DbCommand,
    },
    /// Proyectos.
    Projects {
        #[command(subcommand)]
        cmd: ProjectsCommand,
    },
    /// Monitores.
    Monitors {
        #[command(subcommand)]
        cmd: MonitorsCommand,
    },
    /// Ejecuta un pase de chequeos y termina (ideal para cron).
    Check {
        /// Solo este monitor (id).
        #[arg(long)]
        monitor: Option<i64>,
    },
    /// Arranca el motor en bucle (24/7).
    Run,
    /// Canales de notificación (Telegram, email).
    Channels {
        #[command(subcommand)]
        cmd: ChannelsCommand,
    },
    /// Cola de notificaciones.
    Outbox {
        #[command(subcommand)]
        cmd: OutboxCommand,
    },
    /// Usuarios de la API.
    Users {
        #[command(subcommand)]
        cmd: UsersCommand,
    },
    /// Cuenta y plan.
    Accounts {
        #[command(subcommand)]
        cmd: AccountsCommand,
    },
    /// Estado del servidor: BD, cuenta, plan y cuotas.
    Health,
}

#[derive(Debug, Subcommand)]
enum ChannelsCommand {
    /// Crea un canal de Telegram.
    AddTelegram {
        /// Nombre visible.
        #[arg(long)]
        name: String,
        /// Id del chat o grupo (puede ser negativo, p. ej. -1001234567890).
        #[arg(long, allow_hyphen_values = true)]
        chat_id: String,
        /// Token del bot (BotFather).
        #[arg(long, env = "MONITEX_TELEGRAM_BOT_TOKEN")]
        token: String,
        /// Enviar sin sonido.
        #[arg(long)]
        silent: bool,
    },
    /// Crea un canal de email (SMTP).
    AddEmail {
        /// Nombre visible.
        #[arg(long)]
        name: String,
        /// Host SMTP.
        #[arg(long)]
        host: String,
        /// Puerto SMTP.
        #[arg(long, default_value_t = 587)]
        port: u16,
        /// TLS: starttls (587), implicit (465) o none.
        #[arg(long, default_value = "starttls")]
        tls: String,
        /// Remitente.
        #[arg(long)]
        from: String,
        /// Destinatario (repetible).
        #[arg(long = "to", required = true)]
        to: Vec<String>,
        /// Usuario SMTP.
        #[arg(long, default_value = "")]
        username: String,
        /// Contraseña SMTP (mejor usar MONITEX_SMTP_PASSWORD).
        #[arg(long, env = "MONITEX_SMTP_PASSWORD")]
        password: Option<String>,
    },
    /// Lista canales.
    List,
    /// Envía un mensaje de prueba por un canal.
    Test {
        /// Id del canal.
        id: i64,
    },
    /// Asocia un canal a un monitor.
    Link {
        /// Id del canal.
        channel: i64,
        /// Id del monitor.
        monitor: i64,
    },
    /// Rota el secreto de un canal (token de Telegram o contraseña SMTP).
    SetSecret {
        /// Id del canal.
        id: i64,
        /// Token nuevo del bot (solo Telegram).
        #[arg(long)]
        bot_token: Option<String>,
        /// Contraseña nueva de SMTP (solo email).
        #[arg(long)]
        smtp_password: Option<String>,
    },
    /// Activa un canal.
    Enable {
        /// Id del canal.
        id: i64,
    },
    /// Desactiva un canal.
    Disable {
        /// Id del canal.
        id: i64,
    },
}

#[derive(Debug, Subcommand)]
enum UsersCommand {
    /// Crea un usuario para entrar a la API.
    Add {
        /// Email.
        #[arg(long)]
        email: String,
        /// Contraseña (mínimo 8 caracteres).
        #[arg(long, env = "MONITEX_PASSWORD")]
        password: String,
        /// Rol (owner en v1).
        #[arg(long, default_value = "owner")]
        role: String,
    },
    /// Lista usuarios.
    List,
    /// Cambia la contraseña de un usuario.
    SetPassword {
        /// Email.
        #[arg(long)]
        email: String,
        /// Contraseña nueva.
        #[arg(long, env = "MONITEX_PASSWORD")]
        password: String,
    },
}

#[derive(Debug, Subcommand)]
enum AccountsCommand {
    /// Muestra cuenta, plan y consumo.
    Show,
    /// Cambia el plan de la cuenta (administración).
    SetPlan {
        /// Código: free, pro, business, selfhosted.
        #[arg(long)]
        code: String,
    },
}

#[derive(Debug, Subcommand)]
enum OutboxCommand {
    /// Procesa ahora las notificaciones pendientes.
    Drain,
    /// Muestra las últimas entradas de la cola.
    List {
        /// Cuántas entradas mostrar.
        #[arg(long, default_value_t = 20)]
        limit: u32,
        /// Filtrar por estado: pending, sent, failed.
        #[arg(long)]
        status: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum DbCommand {
    /// Crea la base de datos y aplica migraciones.
    Init,
    /// Lista los planes y sus límites.
    Plans,
    /// Ejecuta una pasada de rollups y retención.
    Maintain {
        /// Días de retención de los chequeos crudos (por defecto 30).
        ///
        /// También se puede fijar con `MONITEX_RETENTION_DAYS`.
        #[arg(long, env = "MONITEX_RETENTION_DAYS")]
        retention_days: Option<u32>,
        /// Solo informa lo que se haría, sin escribir ni borrar nada.
        #[arg(long)]
        dry_run: bool,
    },
    /// Muestra el reporte diario de uptime y latencias.
    Report {
        /// Días a incluir (1..=365, por defecto 30).
        #[arg(long, default_value_t = DEFAULT_REPORT_DAYS)]
        days: u32,
        /// Imprime el JSON de `DailyReportResponse` en vez de la tabla.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ProjectsCommand {
    /// Crea un proyecto.
    Add {
        /// Nombre visible.
        #[arg(long)]
        name: String,
        /// Slug para URLs/CLI (por defecto se deriva del nombre).
        #[arg(long)]
        slug: Option<String>,
    },
    /// Lista proyectos.
    List,
    /// Exporta proyectos y monitores a JSON (`monitex.projects` v1).
    ///
    /// Incluye los headers de los monitores, que pueden contener tokens: el
    /// archivo es sensible (con --output se escribe con permisos 0600).
    Export {
        /// Archivo de salida (por defecto, JSON por stdout).
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Importa proyectos y monitores desde un JSON (`monitex.projects` v1).
    Import {
        /// Archivo JSON a importar.
        file: PathBuf,
        /// Valida y muestra el resumen sin crear nada.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
enum MonitorsCommand {
    /// Crea un monitor.
    Add {
        /// Proyecto por id o slug.
        #[arg(long)]
        project: String,
        /// Nombre visible.
        #[arg(long)]
        name: String,
        /// URL http(s) o target `host:puerto` para TCP.
        #[arg(long)]
        url: String,
        /// Tipo: http, tcp o heartbeat.
        #[arg(long, default_value = "http")]
        kind: String,
        /// Método HTTP: GET, HEAD o POST.
        #[arg(long, default_value = "GET")]
        method: String,
        /// Header extra, repetible: --header "Authorization: Bearer ...".
        #[arg(long = "header")]
        headers: Vec<String>,
        /// Status HTTP exacto esperado (por defecto, cualquier 2xx/3xx).
        #[arg(long)]
        expect: Option<u16>,
        /// Texto que debe aparecer en el body.
        #[arg(long)]
        keyword: Option<String>,
        /// Intervalo de chequeo en segundos.
        #[arg(long, default_value_t = 60)]
        interval: u32,
        /// Timeout por chequeo en milisegundos.
        #[arg(long, default_value_t = 10_000)]
        timeout: u64,
        /// Fallos consecutivos para abrir incidente.
        #[arg(long, default_value_t = 3)]
        retries_down: u8,
        /// Éxitos consecutivos para resolver incidente.
        #[arg(long, default_value_t = 2)]
        retries_up: u8,
    },
    /// Lista monitores con su último estado.
    List,
    /// Activa un monitor.
    Enable {
        /// Id del monitor.
        id: i64,
    },
    /// Pausa un monitor.
    Disable {
        /// Id del monitor.
        id: i64,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let Cli {
        db,
        log,
        secret_key,
        bind,
        command,
    } = Cli::parse();
    init_tracing(&log);
    let store = open_store(&db).await?;

    match command {
        Command::Db { cmd } => match cmd {
            DbCommand::Init => {
                println!(
                    "base de datos lista: {} ({})",
                    db.display(),
                    format_timestamp(monitex_core::time::unix_ms())
                );
            }
            DbCommand::Plans => list_plans(&store).await?,
            DbCommand::Maintain {
                retention_days,
                dry_run,
            } => {
                let retention_days = retention_days.unwrap_or(DEFAULT_RETENTION_DAYS);
                if retention_days < MIN_RETENTION_DAYS {
                    bail!(
                        "--retention-days debe ser al menos {MIN_RETENTION_DAYS} (recibido {retention_days})"
                    );
                }
                db_maintain(&store, retention_days, dry_run).await?;
            }
            DbCommand::Report { days, json } => {
                if !(MIN_REPORT_DAYS..=MAX_REPORT_DAYS).contains(&days) {
                    bail!(
                        "--days debe estar entre {MIN_REPORT_DAYS} y {MAX_REPORT_DAYS} (recibido {days})"
                    );
                }
                db_report(&store, days, json).await?;
            }
        },
        Command::Projects { cmd } => match cmd {
            ProjectsCommand::Add { name, slug } => project_add(&store, &name, slug).await?,
            ProjectsCommand::List => project_list(&store).await?,
            ProjectsCommand::Export { output } => {
                project_export(&store, output.as_deref()).await?;
            }
            ProjectsCommand::Import { file, dry_run } => {
                project_import(&store, &file, dry_run).await?;
            }
        },
        Command::Monitors { cmd } => match cmd {
            MonitorsCommand::Add {
                project,
                name,
                url,
                kind,
                method,
                headers,
                expect,
                keyword,
                interval,
                timeout,
                retries_down,
                retries_up,
            } => {
                monitor_add(
                    &store,
                    monitor_args(
                        project,
                        name,
                        url,
                        kind,
                        method,
                        headers,
                        expect,
                        keyword,
                        interval,
                        timeout,
                        retries_down,
                        retries_up,
                    ),
                )
                .await?;
            }
            MonitorsCommand::List => monitor_list(&store).await?,
            MonitorsCommand::Enable { id } => set_enabled(&store, id, true).await?,
            MonitorsCommand::Disable { id } => set_enabled(&store, id, false).await?,
        },
        Command::Check { monitor } => {
            check_once(&store, monitor, &db, secret_key.as_deref()).await?;
        }
        Command::Run => {
            run_forever(&store, &db, secret_key.as_deref(), &bind).await?;
        }
        Command::Channels { cmd } => {
            channels_command(&store, &db, secret_key.as_deref(), cmd).await?;
        }
        Command::Outbox { cmd } => {
            outbox_command(&store, &db, secret_key.as_deref(), cmd).await?;
        }
        Command::Users { cmd } => {
            users_command(&store, cmd).await?;
        }
        Command::Accounts { cmd } => {
            accounts_command(&store, cmd).await?;
        }
        Command::Health => health(&store, &db).await?,
    }
    Ok(())
}

#[derive(Debug)]
struct MonitorAddArgs {
    project: String,
    name: String,
    url: String,
    kind: String,
    method: String,
    headers: Vec<String>,
    expect: Option<u16>,
    keyword: Option<String>,
    interval: u32,
    timeout: u64,
    retries_down: u8,
    retries_up: u8,
}

#[allow(clippy::too_many_arguments)]
fn monitor_args(
    project: String,
    name: String,
    url: String,
    kind: String,
    method: String,
    headers: Vec<String>,
    expect: Option<u16>,
    keyword: Option<String>,
    interval: u32,
    timeout: u64,
    retries_down: u8,
    retries_up: u8,
) -> MonitorAddArgs {
    MonitorAddArgs {
        project,
        name,
        url,
        kind,
        method,
        headers,
        expect,
        keyword,
        interval,
        timeout,
        retries_down,
        retries_up,
    }
}

fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_new(level)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

async fn open_store(path: &Path) -> Result<SqliteStore> {
    let store = SqliteStore::open(path)
        .await
        .with_context(|| format!("no se pudo abrir {}", path.display()))?;
    store.migrate().await.context("aplicando migraciones")?;
    Ok(store)
}

#[allow(clippy::print_literal)] // cabeceras de tabla alineadas
async fn list_plans(store: &SqliteStore) -> Result<()> {
    let plans = store.list_plans().await?;
    println!(
        "{:<12} {:<10} {:>10} {:>10} {:>12} {:>10}",
        "PLAN", "NOMBRE", "PROYECTOS", "MONITORES", "INTERVALO", "RETENCIÓN"
    );
    for plan in plans {
        println!(
            "{:<12} {:<10} {:>10} {:>10} {:>10}s {:>9}d",
            plan.code,
            plan.name,
            unlimited(plan.max_projects),
            unlimited(plan.max_monitors),
            plan.min_interval_s,
            unlimited(plan.retention_days),
        );
    }
    Ok(())
}

async fn project_add(store: &SqliteStore, name: &str, slug: Option<String>) -> Result<()> {
    let account = store.bootstrap().await?;
    let plan = store.plan(&account.plan_code).await?;
    let count = store.count_projects(account.id).await?;
    if !Account::allows_project_count(&plan, count) {
        bail!(
            "límite del plan «{}» alcanzado: {} proyecto(s). Sube de plan o usa self-hosted.",
            plan.code,
            plan.max_projects
        );
    }
    let slug = slug.unwrap_or_else(|| slugify(name));
    let project = store
        .create_project(&NewProject {
            account_id: account.id,
            name: name.to_owned(),
            slug,
            color: None,
        })
        .await?;
    println!(
        "proyecto creado: #{} {} (slug: {})",
        project.id, project.name, project.slug
    );
    Ok(())
}

async fn project_list(store: &SqliteStore) -> Result<()> {
    let account = store.bootstrap().await?;
    let projects = store.list_projects(account.id).await?;
    if projects.is_empty() {
        println!("no hay proyectos todavía; crea uno con `projects add --name \"...\"`");
        return Ok(());
    }
    println!("{:<6} {:<28} {:<20}", "ID", "NOMBRE", "SLUG");
    for project in projects {
        println!(
            "{:<6} {:<28} {:<20}",
            project.id, project.name, project.slug
        );
    }
    Ok(())
}

/// Exporta proyectos y monitores a JSON (`monitex.projects` v1).
///
/// El JSON incluye los headers de los monitores, que pueden contener tokens
/// (`Authorization: Bearer ...`). Es material sensible: con `--output` se
/// escribe con permisos `0600` y nunca se debe compartir.
async fn project_export(store: &SqliteStore, output: Option<&Path>) -> Result<()> {
    let account = store.bootstrap().await?;
    let export = monitex_api::transfer::export_projects(store, account.id)
        .await
        .map_err(|error| anyhow::anyhow!("exportando proyectos: {error}"))?;
    let json = serde_json::to_string_pretty(&export).context("serializando la exportación")?;
    match output {
        Some(path) => {
            write_private_file(path, json.as_bytes())?;
            println!(
                "exportación escrita en {}: {} proyecto(s), {} monitor(es), permisos 0600",
                path.display(),
                export.projects.len(),
                export.monitor_count()
            );
            println!(
                "atención: incluye headers de monitores (posibles tokens); no compartas el archivo."
            );
        }
        None => {
            println!("{json}");
            eprintln!(
                "aviso: el JSON incluye headers de monitores que pueden contener tokens; no lo compartas."
            );
        }
    }
    Ok(())
}

/// Importa proyectos y monitores desde un JSON (`monitex.projects` v1).
///
/// Valida antes de crear nada (formato, versión, límites y cuotas del plan).
/// Con `--dry-run` solo valida y muestra el resumen. Los conflictos (proyecto
/// ya existente o duplicado en el archivo) y los monitores inválidos se omiten
/// y se listan como avisos.
async fn project_import(store: &SqliteStore, file: &Path, dry_run: bool) -> Result<()> {
    let metadata =
        std::fs::metadata(file).with_context(|| format!("no se pudo leer {}", file.display()))?;
    if !metadata.is_file() {
        bail!("{} no es un archivo", file.display());
    }
    if metadata.len() > monitex_api::transfer::MAX_IMPORT_BODY_BYTES as u64 {
        bail!(
            "{} supera el máximo de 5 MB por importación",
            file.display()
        );
    }
    let raw = std::fs::read_to_string(file)
        .with_context(|| format!("no se pudo leer {}", file.display()))?;
    let export: ProjectsExport = serde_json::from_str(&raw).with_context(|| {
        format!(
            "{} no es un JSON de proyectos de Monitex válido",
            file.display()
        )
    })?;
    let account = store.bootstrap().await?;

    if dry_run {
        let report = monitex_api::transfer::validate_import(store, &account, &export)
            .await
            .map_err(|error| anyhow::anyhow!("validación de la importación: {error}"))?;
        println!("dry-run: validación correcta, no se creó nada");
        println!(
            "se crearían: {} proyecto(s), {} monitor(es)",
            report.projects_created, report.monitors_created
        );
        println!(
            "se omitirían: {} proyecto(s), {} monitor(es)",
            report.projects_skipped, report.monitors_skipped
        );
        print_import_warnings(&report);
        return Ok(());
    }

    let report = monitex_api::transfer::import_projects(store, &account, &export)
        .await
        .map_err(|error| anyhow::anyhow!("importando proyectos: {error}"))?;
    println!("importación completada");
    println!(
        "  proyectos: {} creados, {} omitidos",
        report.projects_created, report.projects_skipped
    );
    println!(
        "  monitores: {} creados, {} omitidos",
        report.monitors_created, report.monitors_skipped
    );
    print_import_warnings(&report);
    Ok(())
}

fn print_import_warnings(report: &ImportReport) {
    for warning in &report.warnings {
        println!("  aviso: {warning}");
    }
}

/// Escribe un archivo sensible con permisos `0600` (Unix).
#[cfg(unix)]
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("no se pudo crear {}", path.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("no se pudo escribir {}", path.display()))?;
    // `mode` solo se aplica al crear: si el archivo ya existía, lo ajustamos.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("no se pudieron fijar permisos 0600 en {}", path.display()))?;
    Ok(())
}

/// Escribe el archivo de exportación (en plataformas sin permisos POSIX).
#[cfg(not(unix))]
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes)
        .with_context(|| format!("no se pudo escribir {}", path.display()))?;
    Ok(())
}

async fn monitor_add(store: &SqliteStore, args: MonitorAddArgs) -> Result<()> {
    let account = store.bootstrap().await?;
    let plan = store.plan(&account.plan_code).await?;
    let project = resolve_project(store, account.id, &args.project).await?;
    let kind = parse_kind(&args.kind)?;
    let method = parse_method(&args.method)?;
    let headers = parse_headers(&args.headers)?;

    let new_monitor = NewMonitor {
        account_id: account.id,
        project_id: project.id,
        name: args.name,
        kind,
        target: args.url,
        method,
        headers,
        expected_status: args.expect,
        keyword: args.keyword,
        interval_s: args.interval,
        timeout_ms: args.timeout,
        retries_down: args.retries_down,
        retries_up: args.retries_up,
        enabled: true,
    };
    new_monitor
        .validate(&plan)
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    let count = store.count_monitors(account.id).await?;
    if !Account::allows_monitor_count(&plan, count) {
        bail!(
            "límite del plan «{}» alcanzado: {} monitor(es). Sube de plan o usa self-hosted.",
            plan.code,
            plan.max_monitors
        );
    }

    let monitor = store.create_monitor(&new_monitor).await?;
    println!(
        "monitor creado: #{} {} ({} {} cada {}s)",
        monitor.id, monitor.name, monitor.kind, monitor.target, monitor.interval_s
    );
    Ok(())
}

#[allow(clippy::print_literal)] // cabeceras de tabla alineadas
async fn monitor_list(store: &SqliteStore) -> Result<()> {
    let account = store.bootstrap().await?;
    let monitors = store
        .list_monitors(&monitex_core::MonitorFilter {
            account: Some(account.id),
            ..Default::default()
        })
        .await?;
    if monitors.is_empty() {
        println!("no hay monitores todavía; crea uno con `monitors add --project <slug> ...`");
        return Ok(());
    }
    println!(
        "{:<5} {:<22} {:<9} {:<38} {:>8}  {}",
        "ID", "NOMBRE", "TIPO", "TARGET", "INTERVALO", "ÚLTIMO"
    );
    for monitor in monitors {
        let latest = store.latest_check(monitor.id).await?;
        let status = match latest {
            None => "sin datos".to_owned(),
            Some(check) if check.ok => format!(
                "OK {} · {}",
                check
                    .status_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "-".into()),
                format_duration_ms(i64::from(check.latency_ms))
            ),
            Some(check) => format!(
                "FALLO {} · {}",
                check
                    .error_kind
                    .map(|kind| kind.as_str())
                    .unwrap_or("desconocido"),
                format_duration_ms(i64::from(check.latency_ms))
            ),
        };
        let suffix = if monitor.enabled { "" } else { " (pausado)" };
        println!(
            "{:<5} {:<22} {:<9} {:<38} {:>7}s  {status}{suffix}",
            monitor.id, monitor.name, monitor.kind, monitor.target, monitor.interval_s
        );
    }
    Ok(())
}

async fn set_enabled(store: &SqliteStore, id: i64, enabled: bool) -> Result<()> {
    let monitor_id = MonitorId::new(id);
    let monitor = store.monitor(monitor_id).await?;
    store.set_monitor_enabled(monitor_id, enabled).await?;
    println!(
        "monitor #{} {} {}",
        monitor.id,
        monitor.name,
        if enabled { "activado" } else { "pausado" }
    );
    Ok(())
}

async fn check_once(
    store: &SqliteStore,
    only: Option<i64>,
    db: &Path,
    secret_key: Option<&Path>,
) -> Result<()> {
    let engine = Engine::new(store.clone(), Probes::new(), monitex_core::SystemClock);
    let monitors = match only {
        Some(id) => {
            let monitor = store
                .monitor(MonitorId::new(id))
                .await
                .with_context(|| format!("monitor #{id} no encontrado"))?;
            if monitor.kind == MonitorKind::Heartbeat {
                bail!(
                    "los heartbeat se validan por API (F3); aún no se pueden chequear desde la CLI"
                );
            }
            vec![monitor]
        }
        None => engine.list_checkable().await?,
    };
    if monitors.is_empty() {
        println!("no hay monitores activos; crea uno con `monitors add`");
        return Ok(());
    }

    let mut ok = 0_u32;
    let mut failed = 0_u32;
    for monitor in &monitors {
        let report = engine.check_monitor(monitor).await?;
        print_report(&report);
        if report.ok {
            ok += 1;
        } else {
            failed += 1;
        }
    }
    println!(
        "\n{} monitores · {ok} OK · {failed} con fallo",
        monitors.len()
    );

    if let Ok(cipher) = load_cipher(db, secret_key) {
        let worker = OutboxWorker::new(store.clone(), cipher);
        match worker.dispatch_due().await {
            Ok(sent) if sent > 0 => println!("notificaciones enviadas: {sent}"),
            Ok(_) => {}
            Err(error) => eprintln!("aviso: no se pudo procesar el outbox: {error}"),
        }
    }
    Ok(())
}

fn print_report(report: &CheckReport) {
    let status = if report.ok { "OK" } else { "FALLO" };
    let latency = format_duration_ms(i64::from(report.latency_ms));
    let detail = if report.ok {
        format!(
            "{} · {}",
            report
                .status_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "-".into()),
            latency
        )
    } else {
        format!(
            "{} · {}",
            report
                .error
                .map(|error| error.human())
                .unwrap_or("desconocido"),
            latency
        )
    };
    println!("{status:<6} {:<24} {detail}", report.name);
    match &report.transition {
        Transition::Open { cause } => println!(
            "       ↳ incidente abierto ({})",
            cause.map(|kind| kind.as_str()).unwrap_or("error")
        ),
        Transition::Resolve { failed_for_ms } => println!(
            "       ↳ incidente resuelto tras {}",
            format_duration_ms(*failed_for_ms)
        ),
        Transition::NoChange => {}
    }
}

/// Cada cuánto se recogen las métricas de proceso (CPU, RSS, fds...).
const PROCESS_METRICS_INTERVAL: Duration = Duration::from_secs(10);

/// Retención por defecto de `check_results` (días).
const DEFAULT_RETENTION_DAYS: u32 = 30;
/// Retención mínima aceptada: menos de un día borraría datos aún útiles.
const MIN_RETENTION_DAYS: u32 = 1;
/// Intervalo por defecto entre pasadas de mantenimiento (1 hora).
const DEFAULT_MAINTENANCE_INTERVAL_SECS: u64 = 3600;
/// Intervalo mínimo entre pasadas de mantenimiento (60 s).
const MIN_MAINTENANCE_INTERVAL_SECS: u64 = 60;
/// Días por defecto del reporte diario.
const DEFAULT_REPORT_DAYS: u32 = 30;
/// Mínimo de días del reporte diario.
const MIN_REPORT_DAYS: u32 = 1;
/// Máximo de días del reporte diario (coincide con el endpoint HTTP).
const MAX_REPORT_DAYS: u32 = 365;

/// Configuración del mantenimiento periódico (rollups y retención).
#[derive(Debug, Clone, Copy)]
struct MaintenanceConfig {
    /// Días de `check_results` que se conservan.
    retention_days: u32,
    /// Tiempo entre pasadas.
    interval: Duration,
}

impl MaintenanceConfig {
    /// Lee `MONITEX_RETENTION_DAYS` y `MONITEX_MAINTENANCE_INTERVAL_SECS`.
    ///
    /// El parseo es estricto a propósito: un valor inválido debe impedir el
    /// arranque con un mensaje claro, no caer silenciosamente al valor por
    /// defecto (una retención mal escrita podría purgar de más o no purgar).
    fn from_env() -> Result<Self, String> {
        let retention_days = parse_env_u64(
            "MONITEX_RETENTION_DAYS",
            u64::from(DEFAULT_RETENTION_DAYS),
            u64::from(MIN_RETENTION_DAYS),
            "días",
        )?;
        let retention_days = u32::try_from(retention_days)
            .map_err(|_| "MONITEX_RETENTION_DAYS fuera de rango".to_owned())?;
        let interval_secs = parse_env_u64(
            "MONITEX_MAINTENANCE_INTERVAL_SECS",
            DEFAULT_MAINTENANCE_INTERVAL_SECS,
            MIN_MAINTENANCE_INTERVAL_SECS,
            "segundos",
        )?;
        Ok(Self {
            retention_days,
            interval: Duration::from_secs(interval_secs),
        })
    }
}

/// Lee una variable de entorno numérica con mínimo y mensaje de error claro.
fn parse_env_u64(name: &str, default: u64, minimum: u64, unit: &str) -> Result<u64, String> {
    match std::env::var(name) {
        Ok(raw) => {
            let value = raw.trim().parse::<u64>().map_err(|_| {
                format!(
                    "{name} inválido: «{raw}» (usa un entero en {unit} ≥ {minimum}, p. ej. {default})"
                )
            })?;
            if value < minimum {
                return Err(format!("{name} inválido: {value} (mínimo {minimum})"));
            }
            Ok(value)
        }
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(format!("{name} no se pudo leer: {error}")),
    }
}

async fn run_forever(
    store: &SqliteStore,
    db: &Path,
    secret_key: Option<&Path>,
    bind: &str,
) -> Result<()> {
    // Configuración de mantenimiento: se valida antes de abrir listeners. Si
    // una variable es inválida el servidor no arranca (fallamos claro).
    let maintenance = MaintenanceConfig::from_env()
        .map_err(|error| anyhow::anyhow!("configuración de mantenimiento: {error}"))?;
    let engine = Engine::new(store.clone(), Probes::new(), monitex_core::SystemClock);
    let cipher = load_cipher(db, secret_key)?;
    let worker = OutboxWorker::new(store.clone(), cipher.clone());

    // Métricas: configurar y validar antes de abrir ningún listener. Si el
    // bind no es loopback y falta token, `from_env` falla y el servidor no
    // arranca (mejor eso que exponer /metrics sin autenticación).
    let metrics_config = MetricsConfig::from_env()
        .map_err(|error| anyhow::anyhow!("configuración de métricas Prometheus: {error}"))?;
    let metrics = monitex_api::metrics::init(metrics_config.clone())
        .map_err(|error| anyhow::anyhow!("no se pudieron inicializar las métricas: {error}"))?;

    // Listener de métricas separado del público: el middleware de la API no
    // cuenta los scrapes de Prometheus.
    let mut metrics_address = None;
    if let Some(metrics) = &metrics {
        let listener = tokio::net::TcpListener::bind(metrics_config.bind)
            .await
            .with_context(|| {
                format!(
                    "no se pudo escuchar las métricas en {}",
                    metrics_config.bind
                )
            })?;
        let address = listener
            .local_addr()
            .context("dirección local de las métricas")?;
        metrics_address = Some(address);

        let metrics_server = metrics.clone();
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, metrics_server.router()).await {
                tracing::error!(%error, "el listener de métricas se detuvo");
            }
        });

        // Refresca el snapshot que se vuelca a gauges en cada scrape.
        let snapshot_store = store.clone();
        let snapshot_metrics = metrics.clone();
        let cache = Duration::from_millis(metrics_config.cache_ms);
        tokio::spawn(async move {
            loop {
                match snapshot_store.metrics_snapshot().await {
                    Ok(snapshot) => snapshot_metrics.set_snapshot(snapshot),
                    Err(error) => {
                        tracing::warn!(%error, "no se pudo leer el snapshot de métricas");
                    }
                }
                tokio::time::sleep(cache).await;
            }
        });

        // Proceso: CPU, memoria, fds y threads (dependencia `metrics-process`).
        let process_collector = metrics_process::Collector::default();
        process_collector.describe();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(PROCESS_METRICS_INTERVAL);
            loop {
                ticker.tick().await;
                process_collector.collect();
            }
        });
    }

    // La API pública sí mide sus propias peticiones (incluido /api/v1/health).
    let api = monitex_api::router(AppState::new(store.clone(), cipher))
        .layer(monitex_api::metrics::http_layer());
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("no se pudo escuchar en {bind}"))?;
    let address = listener.local_addr().context("dirección local de la API")?;
    let monitors = engine.list_checkable().await?;
    let account = store.bootstrap().await?;
    let channels = store.list_channels(account.id).await?.len();

    // Rollups + retención en segundo plano: una pasada inmediata y luego una
    // por intervalo. Los errores se registran pero nunca tumban el servidor.
    tokio::spawn(maintenance_loop(store.clone(), maintenance));

    if let Some(metrics_address) = metrics_address {
        tracing::info!(
            bind = %metrics_address,
            loopback = metrics_config.is_loopback(),
            token = metrics_config.token.is_some(),
            cache_ms = metrics_config.cache_ms,
            "métricas Prometheus activas"
        );
    } else {
        tracing::debug!(
            "métricas Prometheus desactivadas (MONITEX_METRICS_ENABLED no está en true)"
        );
    }
    tracing::info!(
        monitores = monitors.len(),
        canales = channels,
        api = %address,
        retention_days = maintenance.retention_days,
        maintenance_interval_s = maintenance.interval.as_secs(),
        "servidor iniciado; Ctrl-C para detener"
    );
    let server = axum::serve(listener, api).with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("apagando (Ctrl-C)");
    });
    tokio::select! {
        result = engine.run_forever() => {
            result.context("el motor se detuvo con error")?;
        }
        _ = worker.run_forever() => {}
        result = server => {
            result.context("la API se detuvo con error")?;
        }
    }
    Ok(())
}

/// Bucle de mantenimiento: rollups y retención al arrancar y cada intervalo.
async fn maintenance_loop(store: SqliteStore, config: MaintenanceConfig) {
    loop {
        let now = monitex_core::time::unix_ms();
        match run_maintenance(&store, config.retention_days, now, false).await {
            Ok(report) => tracing::info!(
                retention_days = config.retention_days,
                raw_deleted = report.raw_deleted,
                rollups_written = report.rollups_written,
                raw_remaining = report.raw_remaining,
                db_size_bytes = report.db_size_bytes,
                wal_size_bytes = report.wal_size_bytes,
                "mantenimiento: rollups y retención aplicados"
            ),
            Err(error) => tracing::warn!(
                %error,
                "mantenimiento: la pasada falló; se reintentará en el próximo intervalo"
            ),
        }
        tokio::time::sleep(config.interval).await;
    }
}

/// `db maintain`: ejecuta una pasada de mantenimiento desde la CLI.
async fn db_maintain(store: &SqliteStore, retention_days: u32, dry_run: bool) -> Result<()> {
    let now = monitex_core::time::unix_ms();
    let report = run_maintenance(store, retention_days, now, dry_run).await?;
    println!(
        "mantenimiento{} · retención {} día(s)",
        if dry_run {
            " (dry-run, sin cambios)"
        } else {
            ""
        },
        retention_days
    );
    println!(
        "check_results: {} fila(s) {} · quedan {}",
        report.raw_deleted,
        if dry_run { "a borrar" } else { "borradas" },
        report.raw_remaining
    );
    println!(
        "rollups: {} fila(s) {}",
        report.rollups_written,
        if dry_run {
            "a escribir"
        } else {
            "escritas/actualizadas"
        }
    );
    println!(
        "base de datos: {} · WAL: {}",
        human_bytes(report.db_size_bytes),
        human_bytes(report.wal_size_bytes)
    );
    Ok(())
}

/// `db report`: reporte diario de uptime y latencias de la cuenta local.
async fn db_report(store: &SqliteStore, days: u32, json: bool) -> Result<()> {
    let account = store.bootstrap().await?;
    let rows = store
        .daily_report(account.id, days, monitex_core::time::unix_ms())
        .await?;
    let rows: Vec<DailyReportRowDto> = rows
        .iter()
        .map(|row| {
            let total = row.checks_up + row.checks_down;
            DailyReportRowDto {
                monitor_id: row.monitor_id,
                monitor_name: row.monitor_name.clone(),
                project_name: row.project_name.clone(),
                day_start: row.day_start,
                checks_up: row.checks_up,
                checks_down: row.checks_down,
                uptime_percent: (total > 0).then(|| (row.checks_up as f64 / total as f64) * 100.0),
                latency_p50_ms: row.latency_p50_ms,
                latency_p95_ms: row.latency_p95_ms,
            }
        })
        .collect();
    let report = DailyReportResponse { days, rows };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if report.rows.is_empty() {
        println!("no hay datos para el reporte de los últimos {days} día(s)");
        println!(
            "los días cerrados salen de los rollups (ejecuta `db maintain`) y el día en curso de los chequeos crudos"
        );
        return Ok(());
    }

    println!(
        "reporte diario · {days} día(s) · cuenta #{} {}",
        account.id, account.name
    );
    println!(
        "{:<10} {:<20} {:<20} {:>8} {:>6} {:>6} {:>8} {:>8}",
        "FECHA UTC", "PROYECTO", "MONITOR", "UPTIME", "UP", "DOWN", "P50", "P95"
    );
    for row in &report.rows {
        let formatted = format_timestamp(row.day_start);
        let date = formatted.get(..10).unwrap_or(&formatted);
        let uptime = row
            .uptime_percent
            .map(|value| format!("{value:.2}%"))
            .unwrap_or_else(|| "-".to_owned());
        let p50 = row
            .latency_p50_ms
            .map(|value| format!("{value} ms"))
            .unwrap_or_else(|| "-".to_owned());
        let p95 = row
            .latency_p95_ms
            .map(|value| format!("{value} ms"))
            .unwrap_or_else(|| "-".to_owned());
        println!(
            "{:<10} {:<20} {:<20} {:>8} {:>6} {:>6} {:>8} {:>8}",
            date,
            row.project_name,
            row.monitor_name,
            uptime,
            row.checks_up,
            row.checks_down,
            p50,
            p95
        );
    }
    Ok(())
}

/// Tamaño legible (`850 B`, `12.3 KiB`, `4.5 MiB`).
fn human_bytes(bytes: i64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes.max(0) as f64;
    if value < KIB {
        format!("{} B", bytes.max(0))
    } else if value < KIB * KIB {
        format!("{:.1} KiB", value / KIB)
    } else if value < KIB * KIB * KIB {
        format!("{:.1} MiB", value / (KIB * KIB))
    } else {
        format!("{:.2} GiB", value / (KIB * KIB * KIB))
    }
}

async fn health(store: &SqliteStore, db_path: &Path) -> Result<()> {
    let account = store.bootstrap().await?;
    let plan = store.plan(&account.plan_code).await?;
    let projects = store.count_projects(account.id).await?;
    let monitors = store.count_monitors(account.id).await?;
    println!("{} v{}", BRANDING.product_name, VERSION);
    println!("base de datos: {}", db_path.display());
    println!(
        "cuenta: #{} {} · plan {} ({})",
        account.id, account.name, plan.code, plan.name
    );
    println!(
        "proyectos: {projects} · monitores: {monitors} · intervalo mínimo: {}s",
        plan.min_interval_s
    );
    println!(
        "planes disponibles: {}",
        store
            .list_plans()
            .await?
            .iter()
            .map(|plan| plan.code.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(())
}

async fn resolve_project(
    store: &SqliteStore,
    account: monitex_core::AccountId,
    reference: &str,
) -> Result<monitex_core::Project> {
    let projects = store.list_projects(account).await?;
    if let Ok(id) = reference.parse::<i64>()
        && let Some(project) = projects.iter().find(|project| project.id.as_i64() == id)
    {
        return Ok(project.clone());
    }
    projects
        .into_iter()
        .find(|project| project.slug == reference)
        .with_context(|| format!("proyecto no encontrado: {reference} (prueba `projects list`)"))
}

fn parse_kind(value: &str) -> Result<MonitorKind> {
    match value.to_ascii_lowercase().as_str() {
        "http" => Ok(MonitorKind::Http),
        "tcp" => Ok(MonitorKind::Tcp),
        "heartbeat" => Ok(MonitorKind::Heartbeat),
        other => bail!("tipo inválido: {other} (usa http, tcp o heartbeat)"),
    }
}

fn parse_method(value: &str) -> Result<HttpMethod> {
    match value.to_ascii_uppercase().as_str() {
        "GET" => Ok(HttpMethod::Get),
        "HEAD" => Ok(HttpMethod::Head),
        "POST" => Ok(HttpMethod::Post),
        other => bail!("método HTTP inválido: {other} (usa GET, HEAD o POST)"),
    }
}

fn parse_headers(values: &[String]) -> Result<Vec<(String, String)>> {
    let mut headers = Vec::with_capacity(values.len());
    for raw in values {
        let (name, value) = raw
            .split_once(':')
            .with_context(|| format!("header inválido «{raw}»: usa \"Nombre: valor\""))?;
        headers.push((name.trim().to_owned(), value.trim().to_owned()));
    }
    Ok(headers)
}

fn unlimited(limit: i64) -> String {
    if limit < 0 {
        "∞".to_owned()
    } else {
        limit.to_string()
    }
}

// --------------------------------------------------------------------------
// Canales de notificación
// --------------------------------------------------------------------------

fn load_cipher(db: &Path, secret_key: Option<&Path>) -> Result<Cipher> {
    let path = secret_key
        .map(Path::to_path_buf)
        .unwrap_or_else(|| Cipher::default_key_path(db));
    Cipher::from_env_or_file(&path).context("clave maestra de secretos")
}

async fn channels_command(
    store: &SqliteStore,
    db: &Path,
    secret_key: Option<&Path>,
    command: ChannelsCommand,
) -> Result<()> {
    match command {
        ChannelsCommand::AddTelegram {
            name,
            chat_id,
            token,
            silent,
        } => {
            let account = store.bootstrap().await?;
            let secret = ChannelSecret::Telegram { bot_token: token };
            secret
                .validate()
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let new_channel = NewChannel {
                account_id: account.id,
                name,
                config: ChannelConfig::Telegram { chat_id, silent },
            };
            new_channel
                .validate()
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let cipher = load_cipher(db, secret_key)?;
            let secret_enc =
                cipher.encrypt(&serde_json::to_vec(&secret).context("serializando el secreto")?)?;
            let channel = store
                .create_channel(&new_channel, Some(&secret_enc))
                .await?;
            println!(
                "canal creado: #{} {} (telegram, secreto cifrado)",
                channel.id, channel.name
            );
            println!(
                "asócialo a un monitor con: channels link {} <monitor-id>",
                channel.id
            );
        }
        ChannelsCommand::AddEmail {
            name,
            host,
            port,
            tls,
            from,
            to,
            username,
            password,
        } => {
            let account = store.bootstrap().await?;
            let tls = TlsMode::from_str_lossy(&tls)
                .with_context(|| format!("tls inválido: {tls} (usa starttls, implicit o none)"))?;
            let secret = ChannelSecret::Email { password };
            let new_channel = NewChannel {
                account_id: account.id,
                name,
                config: ChannelConfig::Email {
                    host,
                    port,
                    tls,
                    from,
                    to,
                    username,
                },
            };
            new_channel
                .validate()
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let cipher = load_cipher(db, secret_key)?;
            let secret_enc =
                cipher.encrypt(&serde_json::to_vec(&secret).context("serializando el secreto")?)?;
            let channel = store
                .create_channel(&new_channel, Some(&secret_enc))
                .await?;
            println!(
                "canal creado: #{} {} (email, secreto cifrado)",
                channel.id, channel.name
            );
            println!(
                "asócialo a un monitor con: channels link {} <monitor-id>",
                channel.id
            );
        }
        ChannelsCommand::List => channel_list(store).await?,
        ChannelsCommand::Test { id } => {
            channel_test(store, db, secret_key, id).await?;
        }
        ChannelsCommand::Link { channel, monitor } => {
            channel_link(store, channel, monitor).await?;
        }
        ChannelsCommand::SetSecret {
            id,
            bot_token,
            smtp_password,
        } => channel_set_secret(store, db, secret_key, id, bot_token, smtp_password).await?,
        ChannelsCommand::Enable { id } => channel_set_enabled(store, id, true).await?,
        ChannelsCommand::Disable { id } => channel_set_enabled(store, id, false).await?,
    }
    Ok(())
}

#[allow(clippy::print_literal)] // cabeceras de tabla alineadas
async fn channel_list(store: &SqliteStore) -> Result<()> {
    let account = store.bootstrap().await?;
    let channels = store.list_channels(account.id).await?;
    if channels.is_empty() {
        println!("no hay canales; crea uno con `channels add-telegram` o `channels add-email`");
        return Ok(());
    }
    println!(
        "{:<5} {:<24} {:<10} {:<8} {}",
        "ID", "NOMBRE", "TIPO", "SECRETO", "ESTADO"
    );
    for channel in channels {
        println!(
            "{:<5} {:<24} {:<10} {:<8} {}",
            channel.id,
            channel.name,
            channel.kind(),
            if channel.has_secret { "sí" } else { "no" },
            if channel.enabled { "activo" } else { "pausado" }
        );
    }
    Ok(())
}

async fn channel_test(
    store: &SqliteStore,
    db: &Path,
    secret_key: Option<&Path>,
    id: i64,
) -> Result<()> {
    let channel = store
        .channel(ChannelId::new(id))
        .await
        .with_context(|| format!("canal #{id} no encontrado"))?;
    let secret_enc = store
        .channel_secret(channel.id)
        .await?
        .context("el canal no tiene secreto guardado")?;
    let cipher = load_cipher(db, secret_key)?;
    let plaintext = cipher.decrypt(&secret_enc)?;
    let secret: ChannelSecret =
        serde_json::from_slice(&plaintext).context("secreto corrupto o clave distinta")?;
    let notifier = monitex_notify::notifier_for(&channel, &secret)?;
    notifier
        .send(&monitex_core::render_test())
        .await
        .context("no se pudo enviar la prueba")?;
    println!(
        "✅ prueba enviada por «{}» ({})",
        channel.name,
        channel.kind()
    );
    Ok(())
}

async fn channel_link(store: &SqliteStore, channel: i64, monitor: i64) -> Result<()> {
    let channel = store
        .channel(ChannelId::new(channel))
        .await
        .with_context(|| format!("canal #{channel} no encontrado"))?;
    let monitor = store
        .monitor(MonitorId::new(monitor))
        .await
        .with_context(|| format!("monitor #{monitor} no encontrado"))?;
    store.link_channel(monitor.id, channel.id).await?;
    println!(
        "canal «{}» asociado al monitor «{}»",
        channel.name, monitor.name
    );
    Ok(())
}

async fn channel_set_secret(
    store: &SqliteStore,
    db: &Path,
    secret_key: Option<&Path>,
    id: i64,
    bot_token: Option<String>,
    smtp_password: Option<String>,
) -> Result<()> {
    let channel = store
        .channel(ChannelId::new(id))
        .await
        .with_context(|| format!("canal #{id} no encontrado"))?;
    let secret = match channel.kind() {
        monitex_core::ChannelKind::Telegram => {
            let token = bot_token.context("para Telegram hace falta --bot-token")?;
            ChannelSecret::Telegram { bot_token: token }
        }
        monitex_core::ChannelKind::Email => {
            let password = smtp_password.context("para email hace falta --smtp-password")?;
            ChannelSecret::Email {
                password: Some(password),
            }
        }
        monitex_core::ChannelKind::Webhook => {
            bail!("los webhooks aún no tienen secreto configurable (F8)");
        }
    };
    secret
        .validate()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let cipher = load_cipher(db, secret_key)?;
    let secret_enc =
        cipher.encrypt(&serde_json::to_vec(&secret).context("serializando el secreto")?)?;
    store.set_channel_secret(channel.id, &secret_enc).await?;
    println!("secreto de «{}» actualizado (cifrado en BD)", channel.name);
    println!(
        "pruébalo con: monitex-server ... channels test {}",
        channel.id
    );
    Ok(())
}

async fn channel_set_enabled(store: &SqliteStore, id: i64, enabled: bool) -> Result<()> {
    let channel = store.channel(ChannelId::new(id)).await?;
    store.set_channel_enabled(channel.id, enabled).await?;
    println!(
        "canal #{} {} {}",
        channel.id,
        channel.name,
        if enabled { "activado" } else { "pausado" }
    );
    Ok(())
}

#[allow(clippy::print_literal)] // cabeceras de tabla alineadas
async fn outbox_command(
    store: &SqliteStore,
    db: &Path,
    secret_key: Option<&Path>,
    command: OutboxCommand,
) -> Result<()> {
    match command {
        OutboxCommand::Drain => {
            let cipher = load_cipher(db, secret_key)?;
            let worker = OutboxWorker::new(store.clone(), cipher);
            let sent = worker.dispatch_due().await?;
            println!("notificaciones enviadas: {sent}");
        }
        OutboxCommand::List { limit, status } => {
            let account = store.bootstrap().await?;
            let entries = store.outbox_entries(account.id, limit).await?;
            if entries.is_empty() {
                println!("el outbox está vacío");
                return Ok(());
            }
            let filter = status.map(|value| value.to_ascii_lowercase());
            println!(
                "{:<5} {:<24} {:<9} {:>4}  {:<21} {}",
                "ID", "CANAL", "ESTADO", "INT", "PRÓXIMO", "ERROR"
            );
            for entry in entries {
                if let Some(filter) = &filter
                    && entry.status.as_str() != filter
                {
                    continue;
                }
                println!(
                    "{:<5} {:<24} {:<9} {:>4}  {:<21} {}",
                    entry.id,
                    entry.channel_name,
                    entry.status,
                    entry.attempts,
                    format_timestamp(entry.next_attempt_at),
                    entry.last_error.unwrap_or_default()
                );
            }
        }
    }
    Ok(())
}

// --------------------------------------------------------------------------
// Usuarios y cuenta (F3)
// --------------------------------------------------------------------------

#[allow(clippy::print_literal)] // cabeceras de tabla alineadas
async fn users_command(store: &SqliteStore, command: UsersCommand) -> Result<()> {
    match command {
        UsersCommand::Add {
            email,
            password,
            role,
        } => {
            if password.chars().count() < 8 {
                bail!("la contraseña debe tener al menos 8 caracteres");
            }
            let account = store.bootstrap().await?;
            let hash = monitex_api::auth::hash_password(&password)?;
            let user = store.create_user(account.id, &email, &hash, &role).await?;
            println!(
                "usuario creado: #{} {} (rol {})",
                user.id, user.email, user.role
            );
            println!("la API ya acepta el login en POST /api/v1/auth/login");
        }
        UsersCommand::List => {
            let account = store.bootstrap().await?;
            let users = store.list_users(account.id).await?;
            if users.is_empty() {
                println!("no hay usuarios; crea uno con `users add --email ...`");
                return Ok(());
            }
            println!("{:<5} {:<32} {:<10} {}", "ID", "EMAIL", "ROL", "CREADO");
            for user in users {
                println!(
                    "{:<5} {:<32} {:<10} {}",
                    user.id,
                    user.email,
                    user.role,
                    format_timestamp(user.created_at)
                );
            }
        }
        UsersCommand::SetPassword { email, password } => {
            if password.chars().count() < 8 {
                bail!("la contraseña debe tener al menos 8 caracteres");
            }
            let hash = monitex_api::auth::hash_password(&password)?;
            store
                .set_user_password(&email, &hash)
                .await
                .with_context(|| format!("usuario no encontrado: {email}"))?;
            println!("contraseña actualizada para {email}");
        }
    }
    Ok(())
}

async fn accounts_command(store: &SqliteStore, command: AccountsCommand) -> Result<()> {
    let account = store.bootstrap().await?;
    match command {
        AccountsCommand::Show => {
            let plan = store.plan(&account.plan_code).await?;
            let usage = (
                store.count_projects(account.id).await?,
                store.count_monitors(account.id).await?,
                store.count_channels(account.id).await?,
            );
            println!(
                "cuenta: #{} {} ({})",
                account.id, account.name, account.slug
            );
            println!(
                "plan: {} ({}) · proyectos {}/{} · monitores {}/{} · canales {}/{}",
                plan.code,
                plan.name,
                usage.0,
                unlimited(plan.max_projects),
                usage.1,
                unlimited(plan.max_monitors),
                usage.2,
                unlimited(plan.max_channels)
            );
        }
        AccountsCommand::SetPlan { code } => {
            store
                .set_account_plan(account.id, &code)
                .await
                .with_context(|| format!("plan inválido: {code}"))?;
            println!("plan cambiado a «{code}»");
        }
    }
    Ok(())
}
