#![cfg_attr(all(windows, feature = "gui-subsystem"), windows_subsystem = "windows")]

//! Control Panel and Headless Daemon entrypoint for `hfm-server`.

mod cli;
mod gui;
mod theme;

use eframe::egui;

use crate::cli::{CliArgs, detect_lan_ip, format_bind_error};
use crate::gui::ServerApp;
use crate::theme::apply_theme;
use hfm_server::auth::{load_or_generate_token, write_discovery_file};
use hfm_server::server::run_server;
use hfm_server::state::ServerState;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn run_daemon(lan_mode: bool, port: u16) {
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
        if let Err(e) = run_server(state, listener).await {
            eprintln!("[SERVER] Fatal error: {e}");
            std::process::exit(1);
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

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([580.0, 600.0])
            .with_min_inner_size([500.0, 480.0])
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
