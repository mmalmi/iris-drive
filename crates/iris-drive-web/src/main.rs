use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use clap::Parser;
use iris_drive_app_core::FfiApp;

mod daemon_supervisor;
mod files;
mod security;
mod server;
#[cfg(test)]
mod tests;

use crate::daemon_supervisor::{DaemonSupervisor, resolve_idrive_cli_path};
use crate::security::validate_web_exposure;
use crate::server::{ServerState, build_router};

const DEFAULT_STATIC_DIR: &str = "/usr/share/iris-drive/web";

#[derive(Debug, Parser)]
#[command(
    name = "idrive-web",
    version,
    about = "Web UI and API server for Iris Drive"
)]
struct Args {
    /// Listen address for the HTTP UI/API server.
    #[arg(long, env = "IDRIVE_WEB_LISTEN", default_value = "127.0.0.1:38190")]
    listen: SocketAddr,

    /// Declare that a non-loopback listener is isolated behind an authenticated platform proxy.
    #[arg(long, env = "IDRIVE_WEB_BEHIND_TRUSTED_PROXY")]
    behind_trusted_proxy: bool,

    /// Persistent Iris Drive config/data directory.
    #[arg(long, env = "IRIS_DRIVE_CONFIG_DIR")]
    data_dir: Option<PathBuf>,

    /// Path to the idrive CLI binary used to supervise the background sync daemon.
    #[arg(long, env = "IDRIVE_CLI_PATH")]
    idrive: Option<PathBuf>,

    /// Disable supervising the background idrive daemon (useful when an external daemon runs).
    #[arg(long, env = "IDRIVE_EXTERNAL_DAEMON")]
    external_daemon: bool,

    /// Directory containing built static web UI assets (index.html + assets/).
    #[arg(long, env = "IDRIVE_WEB_STATIC_DIR")]
    static_dir: Option<PathBuf>,

    /// Default label prefilled during first-run setup (e.g. "Umbrel").
    #[arg(long, env = "IDRIVE_DEFAULT_DEVICE_LABEL", default_value = "Umbrel")]
    default_device_label: String,
}

fn main() -> ExitCode {
    if idrive::invoked_as_idrive(std::env::args_os().next().as_deref()) {
        idrive::mark_bundled_runtime();
        return idrive::main_entry();
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: building tokio runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    match runtime.block_on(run_web()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run_web() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "iris_drive_web=info".into()),
        )
        .init();

    let args = Args::parse();
    validate_web_exposure(args.listen, args.behind_trusted_proxy)?;

    let data_dir = args.data_dir.unwrap_or_else(default_data_dir);
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("creating data dir {}", data_dir.display()))?;

    let static_dir = args.static_dir.or_else(discover_static_dir);
    if let Some(dir) = static_dir.as_ref() {
        let index = dir.join("index.html");
        if !index.is_file() {
            return Err(anyhow!(
                "static web UI directory is missing {}",
                index.display()
            ));
        }
        tracing::info!("serving static web UI from {}", dir.display());
    } else {
        tracing::info!("static web UI disabled");
    }

    let idrive_bin = if args.external_daemon {
        None
    } else {
        Some(resolve_idrive_cli_path(args.idrive))
    };
    let supervisor = DaemonSupervisor::new(data_dir.clone(), idrive_bin);
    let version = env!("CARGO_PKG_VERSION").to_string();
    let core = FfiApp::new(data_dir.display().to_string(), version.clone());

    let state = ServerState {
        core,
        data_dir,
        supervisor: supervisor.clone(),
        static_dir,
        default_device_label: args.default_device_label,
        version,
    };

    // Reconcile once at startup and keep supervising the child daemon in the background.
    let startup_supervisor = supervisor.clone();
    let _ = tokio::task::spawn_blocking(move || startup_supervisor.reconcile(false)).await;

    let bg_supervisor = supervisor.clone();
    let bg_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        interval.tick().await;
        loop {
            interval.tick().await;
            let sup = bg_supervisor.clone();
            let _ = tokio::task::spawn_blocking(move || sup.reconcile(false)).await;
        }
    });

    let app = build_router(state, args.behind_trusted_proxy);
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    tracing::info!("iris-drive web server listening on {}", args.listen);

    let shutdown_supervisor = supervisor.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            tracing::info!("shutting down iris-drive web server");
            shutdown_supervisor.shutdown();
        })
        .await?;

    bg_task.abort();
    supervisor.shutdown();
    Ok(())
}

fn default_data_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("iris-drive")
}

fn discover_static_dir() -> Option<PathBuf> {
    let packaged = PathBuf::from(DEFAULT_STATIC_DIR);
    if packaged.join("index.html").is_file() {
        return Some(packaged);
    }
    let dev = PathBuf::from("web/control-panel/dist");
    if dev.join("index.html").is_file() {
        return Some(dev);
    }
    None
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
