#![cfg_attr(all(windows, feature = "gui-subsystem"), windows_subsystem = "windows")]

//! Control Panel and Headless Daemon entrypoint for `hfm-server`.

use eframe::egui;
use hfm_server::auth::{
    ServerMode, load_or_generate_token, read_running_instance, remove_own_pid_file,
    write_discovery_file, write_pid_file,
};
use hfm_server::cli::{CliArgs, detect_lan_ip, format_bind_error};
use hfm_server::gui::ServerApp;
use hfm_server::server::run_server;
use hfm_server::state::ServerState;
use hfm_server::theme::apply_theme;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct PidFileGuard;

impl PidFileGuard {
    fn acquire(mode: ServerMode, port: u16) -> Self {
        if let Some(existing) = read_running_instance() {
            eprintln!(
                "[SERVER] Another hfm-server instance is already running (PID {}, mode: {}).",
                existing.pid,
                existing.mode.label()
            );
            std::process::exit(1);
        }
        if let Err(e) = write_pid_file(mode, port) {
            eprintln!("[SERVER] Warning: failed to write PID file: {e}");
        }
        Self
    }
}

impl Drop for PidFileGuard {
    fn drop(&mut self) {
        remove_own_pid_file();
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

fn run_daemon(lan_mode: bool, port: u16) {
    let _pid_guard = PidFileGuard::acquire(ServerMode::Daemon, port);

    let token = load_or_generate_token();
    let state = ServerState::new(token.clone());
    let bind_ip = if lan_mode { "0.0.0.0" } else { "127.0.0.1" };
    let addr = format!("{bind_ip}:{port}");

    if let Ok(path) = write_discovery_file(port, &token) {
        println!("[SERVER] Discovery info written to {}", path.display());
    }
    println!("[SERVER] Auth token: {token}");
    if lan_mode && let Some(ip) = detect_lan_ip() {
        println!("[SERVER] LAN URL: http://{ip}:{port}");
    }

    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .unwrap_or_else(|e| {
                eprintln!("[SERVER] {}", format_bind_error(&addr, port, &e));
                std::process::exit(1);
            });

        tokio::select! {
            res = run_server(state, listener) => {
                if let Err(e) = res {
                    eprintln!("[SERVER] Fatal error: {e}");
                    std::process::exit(1);
                }
            }
            _ = shutdown_signal() => {
                println!("\n[SERVER] Shutting down...");
            }
        }
    });
}

fn main() -> Result<(), eframe::Error> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("hfm_server=info,hfm_media=info")
            }),
        )
        .init();

    let cli = CliArgs::parse();

    if cli.daemon_mode {
        run_daemon(cli.lan_mode, cli.port);
        return Ok(());
    }

    let _pid_guard = PidFileGuard::acquire(ServerMode::Gui, cli.port);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 600.0])
            .with_min_inner_size([700.0, 480.0])
            .with_title("HFM Unified Server"),
        ..Default::default()
    };

    eframe::run_native(
        "hfm-server",
        options,
        Box::new(move |cc| {
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(ServerApp::new(cli.lan_mode, cli.port)))
        }),
    )
}
