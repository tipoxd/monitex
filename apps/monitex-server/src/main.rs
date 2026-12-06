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
//! monitex-server --db ./monitex.db run
//! ```

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use monitex_core::monitor::{HttpMethod, MonitorKind, NewMonitor};
use monitex_core::project::NewProject;
use monitex_core::time::{format_duration_ms, format_timestamp};
use monitex_core::{Account, BRANDING, MonitorId, Store, Transition, VERSION, slugify};
use monitex_engine::{CheckReport, Engine, Probes};
use monitex_store::SqliteStore;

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
    /// Estado del servidor: BD, cuenta, plan y cuotas.
    Health,
}

#[derive(Debug, Subcommand)]
enum DbCommand {
    /// Crea la base de datos y aplica migraciones.
    Init,
    /// Lista los planes y sus límites.
    Plans,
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
    let cli = Cli::parse();
    init_tracing(&cli.log);
    let store = open_store(&cli.db).await?;

    match cli.command {
        Command::Db { cmd } => match cmd {
            DbCommand::Init => {
                println!(
                    "base de datos lista: {} ({})",
                    cli.db.display(),
                    format_timestamp(monitex_core::time::unix_ms())
                );
            }
            DbCommand::Plans => list_plans(&store).await?,
        },
        Command::Projects { cmd } => match cmd {
            ProjectsCommand::Add { name, slug } => project_add(&store, &name, slug).await?,
            ProjectsCommand::List => project_list(&store).await?,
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
        Command::Check { monitor } => check_once(&store, monitor).await?,
        Command::Run => run_forever(&store).await?,
        Command::Health => health(&store, &cli.db).await?,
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

async fn check_once(store: &SqliteStore, only: Option<i64>) -> Result<()> {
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

async fn run_forever(store: &SqliteStore) -> Result<()> {
    let engine = Engine::new(store.clone(), Probes::new(), monitex_core::SystemClock);
    let monitors = engine.list_checkable().await?;
    tracing::info!(
        monitores = monitors.len(),
        "motor iniciado; Ctrl-C para detener"
    );
    tokio::select! {
        result = engine.run_forever() => {
            result.context("el motor se detuvo con error")?;
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("apagando (Ctrl-C)");
        }
    }
    Ok(())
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
