//! `eframe` GUI control panel for `hfm-server`.

use crate::auth::{load_or_generate_token, write_discovery_file};
use crate::cli::{detect_lan_ip, format_bind_error};
use crate::server::run_server;
use crate::state::{BackendChoice, ServerState};
use crate::theme::{
    ACCENT_DANGER, ACCENT_PRIMARY, STATUS_ERR_BG, STATUS_ERR_FG, STATUS_IDLE_BG, STATUS_IDLE_FG,
    STATUS_OK_BG, STATUS_OK_FG, card_frame,
};
use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{self, CentralPanel, ScrollArea, Ui};
use hfm_ml::VocalModel;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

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

pub struct ServerApp {
    ui_state: UiServerState,
    port: u16,
    lan_mode: bool,
    state: Arc<ServerState>,
    available_models: Vec<VocalModel>,
    connection: Option<ServerConnection>,
    show_logs: bool,
    token_copied_until: Option<Instant>,
    url_copied_until: Option<Instant>,
    confirm_close: bool,
    force_close: bool,
}

impl ServerApp {
    pub fn new(lan_mode: bool, port: u16) -> Self {
        let token = load_or_generate_token();
        let state = ServerState::new(token);
        let available_models = ServerState::available_vocal_models();
        Self {
            ui_state: UiServerState::Stopped,
            port,
            lan_mode,
            state,
            available_models,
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
                            "Active WebSockets: {img_clients} image · {media_clients} media"
                        ));
                    }
                    ui.label("Closing this window will stop all browser filtering.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.confirm_close = false;
                        }
                        let close_btn = egui::Button::new(
                            egui::RichText::new("Stop & Close").color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT_DANGER);
                        if ui.add(close_btn).clicked() {
                            self.confirm_close = false;
                            self.stop_server();
                            self.force_close = true;
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
        }
    }

    fn render_cards(&mut self, ui: &mut Ui) {
        let is_running = matches!(self.ui_state, UiServerState::Running(_));
        let (img_clients, media_clients) = self.state.active_client_counts();

        ui.add_space(4.0);

        // 1. Header bar with status pill
        ui.horizontal(|ui| {
            ui.heading("HFM Unified Server");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (fg, bg, label) = match &self.ui_state {
                    UiServerState::Stopped => (STATUS_IDLE_FG, STATUS_IDLE_BG, "Stopped"),
                    UiServerState::Running(_) => (STATUS_OK_FG, STATUS_OK_BG, "Running"),
                    UiServerState::Error(_) => (STATUS_ERR_FG, STATUS_ERR_BG, "Error"),
                };

                egui::Frame::NONE
                    .fill(bg)
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.colored_label(fg, format!("● {label}"));
                    });
            });
        });

        ui.add_space(8.0);

        // 2. Server & Network Card
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());

            ui.horizontal(|ui| {
                ui.add_enabled_ui(!is_running, |ui| {
                    ui.checkbox(&mut self.lan_mode, "Allow LAN access");
                    ui.add_space(6.0);
                    ui.label("Port:");
                    ui.add(
                        egui::DragValue::new(&mut self.port)
                            .range(1024..=65535)
                            .speed(1),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_running {
                        let stop_btn = egui::Button::new(
                            egui::RichText::new("Stop Server").color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT_DANGER);
                        if ui.add(stop_btn).clicked() {
                            self.stop_server();
                        }
                    } else {
                        let start_btn = egui::Button::new(
                            egui::RichText::new("Start Server").color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT_PRIMARY);
                        if ui.add(start_btn).clicked() {
                            self.start_server();
                        }
                    }
                });
            });

            match &self.ui_state {
                UiServerState::Running(url) => {
                    let display_url = url.clone();
                    let copy_url = display_url.trim_end_matches(" (LAN)").to_string();
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Endpoint:");
                        ui.monospace(&display_url);
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(copy_url);
                            self.url_copied_until = Some(Instant::now() + Duration::from_secs(2));
                        }
                        if let Some(until) = self.url_copied_until
                            && Instant::now() < until
                        {
                            ui.colored_label(STATUS_OK_FG, "Copied!");
                        }
                    });
                    ui.weak(format!(
                        "Active WebSockets: {img_clients} image · {media_clients} media"
                    ));
                }
                UiServerState::Error(e) => {
                    let err_msg = e.clone();
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.colored_label(STATUS_ERR_FG, &err_msg);
                        if ui.button("Dismiss").clicked() {
                            self.ui_state = UiServerState::Stopped;
                        }
                    });
                }
                UiServerState::Stopped => {}
            }

            if self.lan_mode {
                ui.add_space(6.0);
                self.render_token_row(ui);
            }
        });

        ui.add_space(8.0);

        // 3. Models & Backends Card
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong("Models & Execution Backends");
            ui.add_space(6.0);

            let status = self.state.status();
            let mut vision_backend = self.state.vision_backend();
            let mut audio_backend = self.state.audio_backend();
            let mut audio_model = self.state.audio_model();

            egui::Grid::new("models_grid")
                .num_columns(3)
                .min_col_width(145.0)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    // Row 1: Vision
                    ui.label("Vision (PPHumanSeg)");
                    egui::ComboBox::from_id_salt("vision_backend")
                        .selected_text(vision_backend.label())
                        .show_ui(ui, |ui| {
                            for choice in BackendChoice::ALL {
                                ui.selectable_value(&mut vision_backend, choice, choice.label());
                            }
                        });
                    if vision_backend != self.state.vision_backend() {
                        self.state.set_vision_backend(vision_backend);
                    }

                    if status.vision {
                        ui.horizontal(|ui| {
                            ui.colored_label(STATUS_OK_FG, "Loaded");
                            if ui.button("Unload").clicked() {
                                self.state.unload_vision();
                            }
                        });
                    } else {
                        ui.weak("Auto-loads on demand");
                    }
                    ui.end_row();

                    // Row 2: Audio (locked while a /ws/media session is active)
                    ui.add_enabled_ui(!status.audio, |ui| {
                        egui::ComboBox::from_id_salt("audio_model")
                            .selected_text(audio_model.display_name())
                            .show_ui(ui, |ui| {
                                for &m in &self.available_models {
                                    ui.selectable_value(&mut audio_model, m, m.display_name());
                                }
                            });
                    });
                    if audio_model != self.state.audio_model() {
                        self.state.set_audio_model(audio_model);
                    }

                    ui.add_enabled_ui(!status.audio, |ui| {
                        egui::ComboBox::from_id_salt("audio_backend")
                            .selected_text(audio_backend.audio_label())
                            .show_ui(ui, |ui| {
                                for choice in BackendChoice::ALL {
                                    ui.selectable_value(
                                        &mut audio_backend,
                                        choice,
                                        choice.audio_label(),
                                    );
                                }
                            });
                    });
                    if audio_backend != self.state.audio_backend() {
                        self.state.set_audio_backend(audio_backend);
                    }

                    if status.audio {
                        ui.colored_label(STATUS_OK_FG, "Active session");
                    } else {
                        ui.weak("Per-session (auto-unloads)");
                    }
                    ui.end_row();

                    // Row 3: Text
                    ui.label("Text (Detox)");
                    ui.weak("CPU");
                    if status.text {
                        ui.horizontal(|ui| {
                            ui.colored_label(STATUS_OK_FG, "Loaded");
                            if ui.button("Unload").clicked() {
                                self.state.unload_text();
                            }
                        });
                    } else {
                        ui.weak("Auto-loads on demand");
                    }
                    ui.end_row();
                });
        });

        ui.add_space(8.0);

        // 4. Logs Card
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.strong("Server Logs");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle_label = if self.show_logs { "Hide" } else { "Show" };
                    if ui.button(toggle_label).clicked() {
                        self.show_logs = !self.show_logs;
                    }
                    if self.show_logs {
                        if ui.button("Clear").clicked() {
                            self.state.logs.lock().clear();
                        }
                        if ui.button("Copy").clicked() {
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
                    }
                });
            });

            if self.show_logs {
                ui.add_space(6.0);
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
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(self.state.token.clone());
                self.token_copied_until = Some(Instant::now() + Duration::from_secs(2));
            }
            if let Some(until) = self.token_copied_until
                && Instant::now() < until
            {
                ui.colored_label(STATUS_OK_FG, "Copied!");
            }
        });
    }
}

impl eframe::App for ServerApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.poll_status();
        self.handle_close_request(ui);
        if matches!(self.ui_state, UiServerState::Running(_)) || self.confirm_close {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }

        CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                let max_w = 540.0_f32.min(ui.available_width());
                let side_pad = ((ui.available_width() - max_w) * 0.5).max(0.0);

                ui.horizontal(|ui| {
                    ui.add_space(side_pad);
                    ui.vertical(|ui| {
                        ui.set_width(max_w);
                        self.render_cards(ui);
                    });
                });
            });
        });
    }
}
