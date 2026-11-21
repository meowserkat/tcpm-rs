//! Twitch Channel Points Miner — self-contained Rust port of
//! rdavydov/Twitch-Channel-Points-Miner-v2.

mod analytics;
mod app;
mod auth;
mod chat;
mod config;
mod constants;
mod logic;
mod models;
mod notify;
mod pubsub;
mod session;
mod web;

use anyhow::{Context, Result};
use app::App;
use clap::{Parser, Subcommand};
use config::Config;
use logic::millify;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

#[derive(Parser)]
#[command(name = "tcpm", version, about = "Twitch Channel Points Miner (Rust)")]
struct Cli {
    /// Path to the TOML config file.
    #[arg(short, long, default_value = "config.toml", global = true)]
    config: PathBuf,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start mining (default).
    Run,
    /// Write an example config file.
    Init {
        #[arg(long)]
        force: bool,
    },
    /// Only perform the login and save the session.
    Login,
}

/// Log timestamps in the computer's local time zone (e.g. US Central).
struct LocalTime;
impl tracing_subscriber::fmt::time::FormatTime for LocalTime {
    fn format_time(&self, w: &mut tracing_subscriber::fmt::format::Writer<'_>) -> std::fmt::Result {
        write!(w, "{}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"))
    }
}

/// Windows: clicking in the console window ("QuickEdit") pauses all output, which
/// freezes the program until a key is pressed. While mining, QuickEdit is turned off;
/// the original console mode is restored when the program exits (this guard is dropped),
/// so text selection works again in your PowerShell window afterwards.
struct ConsoleGuard {
    #[cfg(windows)]
    original: Option<u32>,
}

impl ConsoleGuard {
    #[cfg(windows)]
    fn disable_quick_edit() -> Self {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, CONSOLE_MODE, ENABLE_EXTENDED_FLAGS, ENABLE_QUICK_EDIT_MODE,
            STD_INPUT_HANDLE,
        };
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode: CONSOLE_MODE = 0;
            if GetConsoleMode(h, &mut mode) != 0 {
                SetConsoleMode(h, (mode & !ENABLE_QUICK_EDIT_MODE) | ENABLE_EXTENDED_FLAGS);
                return ConsoleGuard { original: Some(mode) };
            }
        }
        ConsoleGuard { original: None }
    }
    #[cfg(not(windows))]
    fn disable_quick_edit() -> Self {
        ConsoleGuard {}
    }
}

impl Drop for ConsoleGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(mode) = self.original {
            use windows_sys::Win32::System::Console::{GetStdHandle, SetConsoleMode, STD_INPUT_HANDLE};
            unsafe {
                SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), mode);
            }
        }
    }
}

/// Re-enable QuickEdit if a previous build left it off (also fixes the current window).
#[cfg(windows)]
fn ensure_quick_edit_on() {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, CONSOLE_MODE, ENABLE_EXTENDED_FLAGS, ENABLE_QUICK_EDIT_MODE,
        STD_INPUT_HANDLE,
    };
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode: CONSOLE_MODE = 0;
        if GetConsoleMode(h, &mut mode) != 0 {
            SetConsoleMode(h, mode | ENABLE_QUICK_EDIT_MODE | ENABLE_EXTENDED_FLAGS);
        }
    }
}
#[cfg(not(windows))]
fn ensure_quick_edit_on() {}

fn init_logging(cfg: &Config) -> Result<Option<PathBuf>> {
    let console = tracing_subscriber::fmt::layer().with_timer(LocalTime).with_target(false).with_filter(
        EnvFilter::try_new(format!("{},hyper=warn,reqwest=warn,tungstenite=warn", cfg.logger.console_level))?,
    );
    let mut file_path = None;
    let file_layer = if cfg.logger.save {
        let dir = cfg.data_dir.join("logs");
        std::fs::create_dir_all(&dir)?;
        let p = dir.join(format!("{}.log", cfg.username));
        let f = std::fs::OpenOptions::new().create(true).append(true).open(&p)?;
        file_path = Some(p);
        Some(
            tracing_subscriber::fmt::layer()
                .with_timer(LocalTime)
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(f))
                .with_filter(EnvFilter::try_new(format!(
                    "{},hyper=warn,reqwest=warn,tungstenite=warn",
                    cfg.logger.file_level
                ))?),
        )
    } else {
        None
    };
    tracing_subscriber::registry().with(console).with(file_layer).init();
    Ok(file_path)
}

fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(15))
        .gzip(true)
        .build()?)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    ensure_quick_edit_on();
    match cli.cmd.unwrap_or(Cmd::Run) {
        Cmd::Init { force } => {
            if cli.config.exists() && !force {
                anyhow::bail!("{} already exists (use --force to overwrite)", cli.config.display());
            }
            std::fs::write(&cli.config, config::EXAMPLE_CONFIG)?;
            println!("Wrote {}. Edit it, then run `tcpm`.", cli.config.display());
            Ok(())
        }
        Cmd::Login => {
            let cfg = Config::load(&cli.config)?;
            init_logging(&cfg)?;
            let s = auth::login(&http_client()?, &cfg.data_dir, &cfg.username.to_lowercase(), &app::random_alnum(32))
                .await?;
            tracing::info!("Logged in as {} (id {})", s.login, s.user_id);
            Ok(())
        }
        Cmd::Run => run(Config::load(&cli.config)?).await,
    }
}

async fn run(mut cfg: Config) -> Result<()> {
    let log_file = init_logging(&cfg)?;
    tracing::info!("Twitch Channel Points Miner v{} (Rust port)", env!("CARGO_PKG_VERSION"));
    tracing::info!("📁 Data folder: {}", cfg.data_dir.display());
    let session_id = app::random_hex(32);
    tracing::info!("💣 Start session: '{session_id}'");
    let started = Instant::now();

    let http = http_client()?;
    let device_id = app::random_alnum(32);
    let username = cfg.username.to_lowercase();
    let session = auth::login(&http, &cfg.data_dir, &username, &device_id).await.context("login failed")?;
    // Login done (the code can be copied above); now protect against console freezes.
    let _console = ConsoleGuard::disable_quick_edit();
    tracing::info!("Tip: text selection in this window is paused while mining; it comes back when you stop (Ctrl+C).");
    if session.user_id.is_empty() {
        anyhow::bail!("No user_id, exiting...");
    }

    let notifier = notify::Notifier::new(http.clone(), std::mem::take(&mut cfg.notifications));
    let analytics = if cfg.enable_analytics {
        Some(analytics::Analytics::new(cfg.data_dir.join("analytics").join(&username))?)
    } else {
        None
    };
    let priority = cfg.priorities()?;
    let app = App::new(cfg, http, session.token, session.user_id.clone(), device_id, notifier, analytics, priority);

    // Start the web GUI right away so it can show loading progress.
    {
        let c = &app.cfg.analytics;
        let extra =
            app.analytics.clone().map(|a| analytics::router(a, c.refresh, c.days_ago.min(365 * 15), username.clone()));
        tokio::spawn(web::serve(app.clone(), c.host.clone(), c.port, extra));
    }

    // Connect to Twitch (the GUI's ▶ ⏹ 🔄 buttons control this from now on).
    session::play(&app).await;

    // Run until Ctrl+C / SIGTERM; the web GUI and program stay up even while stopped.
    shutdown_signal().await;

    // ---- shutdown + report
    tracing::info!("CTRL+C Detected! Please wait just a moment!");
    session::stop(&app).await;
    print_report(&app, &session_id, started, log_file);
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn print_report(app: &Arc<App>, session_id: &str, started: Instant, log_file: Option<PathBuf>) {
    println!();
    tracing::info!("🛑 Ending session: '{session_id}'");
    if let Some(p) = log_file {
        tracing::info!("📄 Logs file: {}", p.display());
    }
    let secs = started.elapsed().as_secs();
    tracing::info!("⌛ Duration {}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60);

    if !app.less {
        for e in app.predictions.lock().values().filter(|e| e.bet_confirmed) {
            tracing::info!(
                "📊 {e}\n\t\t{}\n\t\tResult: {}",
                e.bet,
                e.result.as_ref().map(|r| r.text.as_str()).unwrap_or("-")
            );
        }
    }
    for s in app.streamers.lock().iter().filter(|s| !s.history.is_empty()) {
        let gained = s.channel_points - s.starting_points;
        let mut out = format!("{}, Total Points Gained: {}", s.label(app.less), millify(gained));
        for h in s.print_history() {
            out.push_str(&format!("\n{:25}{h}", ""));
        }
        tracing::info!("{out}");
    }
}
