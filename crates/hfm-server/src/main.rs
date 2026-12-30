//! Control Panel and Headless Daemon for `hfm-server`.

#![cfg_attr(all(windows, feature = "gui-subsystem"), windows_subsystem = "windows")]

use std::net::{IpAddr, UdpSocket};
use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{self, CentralPanel, ScrollArea, Ui};
use tokio::sync::oneshot;

use hfm_server::auth::{load_or_generate_token, write_discovery_file};
use hfm_server::server::run_server;
use hfm_server::state::ServerState;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const DEFAULT_PORT: u16 = 8377;

struct CliArgs {
    lan_mode: bool,
    daemon_mode: bool,
    port: u16,
}

fn parse_cli_args() -> CliArgs {
    let mut lan_mode = false;
    let mut daemon_mode = false;
    let mut port = DEFAULT_PORT;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--lan" => lan_mode = true,
            "--daemon" => daemon_mode = true,
            "--port" => {
                let val = args.next().unwrap_or_else(|| {
                    eprintln!("Error: --port requires a port number (e.g. --port 8377)");
                    std::process::exit(2);
                });
                port = val.parse::<u16>().unwrap_or_else(|_| {
                    eprintln!("Error: invalid port '{val}'");
                    std::process::exit(2);
                });
            }
            s if s.starts_with("--port=") => {
                let val = &s["--port=".len()..];
                port = val.parse::<u16>().unwrap_or_else(|_| {
                    eprintln!("Error: invalid port '{val}'");
                    std::process::exit(2);
                });
            }
            "--help" | "-h" => {
                println!(
                    "Usage: hfm-server [OPTIONS]\n\n\
                     Options:\n  \
                       --port <PORT>   Listen port (default: {DEFAULT_PORT})\n  \
                       --lan           Bind to 0.0.0.0 for LAN/mobile access\n  \
                       --daemon        Run headless without the GUI control panel\n  \
                       -h, --help      Print this help message"
                );
                std::process::exit(0);
            }
            other => {
                eprintln!("Unknown argument: {other} (try --help)");
                std::process::exit(2);
            }
        }
    }

    CliArgs {
        lan_mode,
        daemon_mode,
        port,
    }
}

fn format_bind_error(addr: &str, port: u16, err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::AddrInUse {
        format!("Port {port} is already in use ({addr}). Stop the other server or pass --port.")
    } else {
        format!("Failed to bind {addr}: {err}")
    }
}

enum ServerStatus {
    Running(String),
    Stopped,
    Error(String),
}

enum UiServerState {
    Stopped,
    Running(String),
    Error(String),
}

struct ServerConnection {
    stop_tx: Option<oneshot::Sender<()>>,
    status_rx: Receiver<ServerStatus>,
    handle: thread::JoinHandle<()>,
}

struct ServerApp {
    ui_state: UiServerState,
    port: u16,
    lan_mode: bool,
    state: Arc<ServerState>,
    connection: Option<ServerConnection>,
    show_logs: bool,
    token_copied_until: Option<std::time::Instant>,
    url_copied_until: Option<std::time::Instant>,
    confirm_close: bool,
    force_close: bool,
}

impl ServerApp {
    fn new(lan_mode: bool, port: u16) -> Self {
        let token = load_or_generate_token();
        let state = ServerState::new(token);
        Self {
            ui_state: UiServerState::Stopped,
            port,
            lan_mode,
            state,
            connection: None,
            show_logs: false,
            token_copied_until: None,
            url_copied_until: None,
            confirm_close: false,
            force_close: false,
        }
    }

    fn start_server(&mut self) {
        let (status_tx, status_rx) = bounded(8);
        let (stop_tx, stop_rx) = oneshot::channel::<()>();

        let port = self.port;
        let lan_mode = self.lan_mode;
        let state = self.state.clone();

        let handle = thread::Builder::new()
            .name("hfm-server-runtime".to_string())
            .spawn(move || {
                let rt = match tokio::runtime::Runtime::new() {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = status_tx.send(ServerStatus::Error(format!("Tokio error: {e}")));
                        return;
                    }
                };

                rt.block_on(async {
                    let bind_ip = if lan_mode { "0.0.0.0" } else { "127.0.0.1" };
                    let addr = format!("{bind_ip}:{port}");

                    let listener = match tokio::net::TcpListener::bind(&addr).await {
                        Ok(l) => l,
                        Err(e) => {
                            let _ = status_tx
                                .send(ServerStatus::Error(format_bind_error(&addr, port, &e)));
                            return;
                        }
                    };

                    if let Err(e) = write_discovery_file(port, &state.token) {
                        state.push_log(format!("Warning: failed to write discovery file: {e}"));
                    }

                    let display_url = if lan_mode {
                        match detect_lan_ip() {
                            Some(ip) => format!("http://{ip}:{port} (LAN)"),
                            None => format!("http://0.0.0:{port} (LAN)"),
                        }
                    } else {
                        format!("http://127.0.0.1:{port}")
                    };

                    let _ = status_tx.send(ServerStatus::Running(display_url));

                    tokio::select! {
                        res = run_server(state.clone(), listener) => {
                            if let Err(e) = res {
                                let _ = status_tx.send(ServerStatus::Error(e));
                            }
                        }
                        _ = stop_rx => {
                            state.push_log("Server stopped by user");
                        }
                    }
                });

                let _ = status_tx.send(ServerStatus::Stopped);
            })
            .expect("Failed to spawn server runtime thread");

        self.connection = Some(ServerConnection {
            stop_tx: Some(stop_tx),
            status_rx,
            handle,
        });
    }

    fn stop_server(&mut self) {
        if let Some(mut conn) = self.connection.take() {
            if let Some(tx) = conn.stop_tx.take() {
                let _ = tx.send(());
            }
            let _ = conn.handle.join();
        }
        self.state.unload_vision();
        self.state.unload_text();
        *self.state.audio_enabled.write() = false;
        self.ui_state = UiServerState::Stopped;
    }

    fn poll_status(&mut self) {
        if let Some(conn) = &self.connection {
            while let Ok(status) = conn.status_rx.try_recv() {
                match status {
                    ServerStatus::Running(url) => self.ui_state = UiServerState::Running(url),
                    ServerStatus::Stopped => self.ui_state = UiServerState::Stopped,
                    ServerStatus::Error(e) => self.ui_state = UiServerState::Error(e),
                }
            }

            if conn.handle.is_finished() {
                if let Some(conn) = self.connection.take() {
                    let _ = conn.handle.join();
                }
                if !matches!(self.ui_state, UiServerState::Error(_)) {
                    self.ui_state = UiServerState::Stopped;
                }
            }
        }
    }

    fn render_ui(&mut self, ui: &mut Ui) {
        CentralPanel::default().show(ui, |ui| {
            let max_w = 500.0_f32.min(ui.available_width());
            let side_pad = ((ui.available_width() - max_w) * 0.5).max(0.0);

            ui.horizontal(|ui| {
                ui.add_space(side_pad);
                ui.vertical(|ui| {
                    ui.set_width(max_w);
                    self.render_cards(ui);
                });
            });
        });
    }

    fn render_cards(&mut self, ui: &mut Ui) {
        let is_running = matches!(self.ui_state, UiServerState::Running(_));
        let (img_clients, media_clients) = self.state.active_client_counts();

        // 1. Header bar
        ui.horizontal(|ui| {
            ui.heading("HFM Unified Server");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (dot_color, label) = match &self.ui_state {
                    UiServerState::Stopped => (egui::Color32::GRAY, "Stopped"),
                    UiServerState::Running(_) => (egui::Color32::from_rgb(76, 175, 80), "Running"),
                    UiServerState::Error(_) => (egui::Color32::from_rgb(244, 67, 54), "Error"),
                };
                ui.colored_label(dot_color, format!("● {label}"));
            });
        });
        ui.add_space(6.0);

        // 2. Server & Network Card
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());

            ui.horizontal(|ui| {
                ui.add_enabled_ui(!is_running, |ui| {
                    ui.checkbox(&mut self.lan_mode, "Allow LAN access (0.0.0.0)");
                    ui.add_space(8.0);
                    ui.label("Port:");
                    ui.add(
                        egui::DragValue::new(&mut self.port)
                            .range(1024..=65535)
                            .speed(1),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_running {
                        if ui.button("Stop Server").clicked() {
                            self.stop_server();
                        }
                    } else if ui.button("Start Server").clicked() {
                        self.start_server();
                    }
                });
            });

            match &self.ui_state {
                UiServerState::Running(url) => {
                    let display_url = url.clone();
                    let copy_url = display_url.trim_end_matches(" (LAN)").to_string();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Endpoint:");
                        ui.monospace(&display_url);
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(copy_url);
                            self.url_copied_until =
                                Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
                        }
                        if let Some(until) = self.url_copied_until
                            && std::time::Instant::now() < until
                        {
                            ui.colored_label(egui::Color32::GREEN, "Copied!");
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.weak(format!(
                            "Active WebSockets: {img_clients} image · {media_clients} media"
                        ));
                    });
                }
                UiServerState::Error(e) => {
                    let err_msg = e.clone();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.colored_label(egui::Color32::from_rgb(244, 67, 54), &err_msg);
                        if ui.small_button("Dismiss").clicked() {
                            self.ui_state = UiServerState::Stopped;
                        }
                    });
                }
                UiServerState::Stopped => {}
            }

            ui.add_space(4.0);
            if self.lan_mode {
                ui.add_space(4.0);
                self.render_token_row(ui);
            }
        });

        ui.add_space(6.0);

        // 3. Models & Backends Card
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong("Models & Execution Backends");
            ui.add_space(4.0);

            let status = self.state.status();
            let vision_backend = ServerState::vision_backend_label();
            let audio_backend = ServerState::audio_backend_label();

            egui::Grid::new("models_grid")
                .num_columns(3)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    // Vision row
                    ui.label("Vision (PPHumanSeg)");
                    ui.weak(&vision_backend);
                    if status.vision {
                        ui.horizontal(|ui| {
                            ui.colored_label(egui::Color32::GREEN, "Loaded");
                            if ui.small_button("Unload").clicked() {
                                self.state.unload_vision();
                            }
                        });
                    } else {
                        ui.weak("Unloaded (auto-loads)");
                    }
                    ui.end_row();

                    // Audio row
                    ui.label("Audio (Vocal Sep)");
                    ui.weak(&audio_backend);
                    let mut audio = status.audio;
                    if ui.checkbox(&mut audio, "Enabled").changed() {
                        *self.state.audio_enabled.write() = audio;
                    }
                    ui.end_row();

                    // Text row
                    ui.label("Text (Detox)");
                    ui.weak("CPU");
                    if status.text {
                        ui.horizontal(|ui| {
                            ui.colored_label(egui::Color32::GREEN, "Loaded");
                            if ui.small_button("Unload").clicked() {
                                self.state.unload_text();
                            }
                        });
                    } else {
                        ui.weak("Unloaded (auto-loads)");
                    }
                    ui.end_row();
                });
        });

        ui.add_space(6.0);

        // 4. Logs Drawer
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let label = if self.show_logs {
                    "Hide Logs"
                } else {
                    "Show Logs"
                };
                if ui.button(label).clicked() {
                    self.show_logs = !self.show_logs;
                }
                if self.show_logs {
                    if ui.small_button("Copy").clicked() {
                        let all = self
                            .state
                            .logs
                            .lock()
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(all);
                    }
                    if ui.small_button("Clear").clicked() {
                        self.state.logs.lock().clear();
                    }
                }
            });

            if self.show_logs {
                ui.add_space(4.0);
                let log_height = ui.available_height().max(110.0);
                ScrollArea::vertical()
                    .max_height(log_height)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let logs = self.state.logs.lock();
                        if logs.is_empty() {
                            ui.weak("No log entries yet.");
                        } else {
                            for line in logs.iter() {
                                ui.monospace(line);
                            }
                        }
                    });
            }
        });
    }

    fn render_token_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Auth Token:");
            ui.monospace(&self.state.token);
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(self.state.token.clone());
                self.token_copied_until =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
            }
            if let Some(until) = self.token_copied_until
                && std::time::Instant::now() < until
            {
                ui.colored_label(egui::Color32::GREEN, "Copied!");
            }
        });
    }

    fn handle_close_request(&mut self, ui: &mut Ui) {
        let is_running = matches!(self.ui_state, UiServerState::Running(_));
        let (img_clients, media_clients) = self.state.active_client_counts();

        if ui.input(|i| i.viewport().close_requested()) && !self.force_close && is_running {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
            ui.ctx().request_repaint();
        }

        if self.confirm_close {
            egui::Window::new("Server Still Running")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ui.ctx(), |ui| {
                    ui.label("The server is currently running.");
                    if img_clients + media_clients > 0 {
                        ui.label(format!(
                            "Active WebSockets: {img_clients} image, {media_clients} media."
                        ));
                    }
                    ui.label("Closing this window will stop all browser filtering.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.confirm_close = false;
                        }
                        if ui.button("Stop & Close").clicked() {
                            self.confirm_close = false;
                            self.stop_server();
                            self.force_close = true;
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
        }
    }
}

impl eframe::App for ServerApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.poll_status();
        self.handle_close_request(ui);
        if matches!(self.ui_state, UiServerState::Running(_)) || self.confirm_close {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }
        self.render_ui(ui);
    }
}

/// Detect the host's primary LAN IPv4 address without sending network traffic.
fn detect_lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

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

    let cli = parse_cli_args();

    if cli.daemon_mode {
        run_daemon(cli.lan_mode, cli.port);
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([460.0, 420.0])
            .with_title("HFM Unified Server"),
        ..Default::default()
    };

    eframe::run_native(
        "hfm-server",
        options,
        Box::new(move |_cc| Ok(Box::new(ServerApp::new(cli.lan_mode, cli.port)))),
    )
}
