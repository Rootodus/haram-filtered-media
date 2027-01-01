//! Headless daemon entrypoint for `hfm-server`.

use hfm_server::auth::load_or_generate_token;
use hfm_server::cli::{CliArgs, detect_lan_ip, format_bind_error};
use hfm_server::lifecycle::{
    read_running_instance, remove_own_pid_file, write_discovery_file, write_pid_file,
};
use hfm_server::server::run_server;
use hfm_server::state::ServerState;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct PidFileGuard;

impl PidFileGuard {
    fn acquire(port: u16, lan_mode: bool) -> Self {
        if let Some(existing) = read_running_instance() {
            eprintln!(
                "[SERVER] Another hfm-server instance is already running (PID {}, port {}).",
                existing.pid, existing.port
            );
            std::process::exit(1);
        }
        if let Err(e) = write_pid_file(port, lan_mode) {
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

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("hfm_server=info,hfm_media=info")
            }),
        )
        .init();

    let cli = CliArgs::parse();
    let _pid_guard = PidFileGuard::acquire(cli.port, cli.lan_mode);

    let token = load_or_generate_token();
    let state = ServerState::new(token.clone(), cli.port, cli.lan_mode);
    state.set_vision_backend(cli.vision_backend);
    state.set_audio_backend(cli.audio_backend);
    state.set_audio_model(cli.audio_model);

    let bind_ip = if cli.lan_mode { "0.0.0.0" } else { "127.0.0.1" };
    let addr = format!("{bind_ip}:{}", cli.port);

    if let Ok(path) = write_discovery_file(cli.port, &token) {
        println!("[SERVER] Discovery info written to {}", path.display());
    }
    println!("[SERVER] Auth token: {token}");
    if cli.lan_mode
        && let Some(ip) = detect_lan_ip()
    {
        println!("[SERVER] LAN URL: http://{ip}:{}", cli.port);
    }

    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .unwrap_or_else(|e| {
                eprintln!("[SERVER] {}", format_bind_error(&addr, cli.port, &e));
                std::process::exit(1);
            });

        let signal_notify = state.shutdown_notify.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            println!("\n[SERVER] Shutting down...");
            signal_notify.notify_waiters();
        });

        if let Err(e) = run_server(state, listener).await {
            eprintln!("[SERVER] Fatal error: {e}");
            std::process::exit(1);
        }
    });
}
