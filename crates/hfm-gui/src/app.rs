//! Standalone `eframe` remote control panel for `hfm-server`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{self, CentralPanel, ScrollArea, Ui};

use crate::ipc::{
    DEFAULT_PORT, LaunchConfig, ModelConfigRequest, ProcessInfo, ServerClient,
    ServerStatusResponse, read_discovery_info, read_running_instance, spawn_server_process,
};
use crate::theme::{
    ACCENT_DANGER, ACCENT_PRIMARY, STATUS_ERR_BG, STATUS_ERR_FG, STATUS_IDLE_BG, STATUS_IDLE_FG,
    STATUS_OK_BG, STATUS_OK_FG, card_frame,
};

const BACKEND_CHOICES: [(&str, &str); 2] = [("gpu", gpu_label()), ("cpu", "CPU")];

const AUDIO_MODEL_CHOICES: [(&str, &str); 3] = [
    ("dttnet", "DTTNet Vocals (Default)"),
    ("mdx", "UVR-MDX-NET Voc FT"),
    ("kim", "Kim Vocal 2"),
];

const fn gpu_label() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "DirectML"
    }
    #[cfg(target_os = "linux")]
    {
        "OpenVINO (GPU)"
    }
    #[cfg(target_vendor = "apple")]
    {
        "CoreML"
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_vendor = "apple")))]
    {
        "CPU"
    }
}

fn backend_display_label(key: &str) -> &'static str {
    BACKEND_CHOICES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, label)| *label)
        .unwrap_or("CPU")
}

fn audio_model_display_label(key: &str) -> &'static str {
    AUDIO_MODEL_CHOICES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, label)| *label)
        .unwrap_or("DTTNet Vocals (Default)")
}

enum UiServerState {
    Stopped,
    Starting,
    Running(ServerStatusResponse),
    Error(String),
}

enum PollEvent {
    Status(ServerStatusResponse),
    Logs(Vec<String>),
    Disconnected,
    ActionDone(Result<(), String>),
    SpawnFinished(Result<ProcessInfo, String>),
}

struct PollerHandle {
    running: Arc<AtomicBool>,
    show_logs: Arc<AtomicBool>,
    event_rx: Receiver<PollEvent>,
    thread: Option<thread::JoinHandle<()>>,
}

impl PollerHandle {
    fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PollerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct ServerApp {
    ui_state: UiServerState,
    port: u16,
    lan_mode: bool,
    vision_backend: String,
    audio_backend: String,
    audio_model: String,
    logs: Vec<String>,
    show_logs: bool,
    show_logs_flag: Arc<AtomicBool>,
    poller: Option<PollerHandle>,
    action_rx: Option<Receiver<PollEvent>>,
    busy: bool,
    token_copied_until: Option<Instant>,
    url_copied_until: Option<Instant>,
    confirm_close: bool,
    force_close: bool,
}

impl Default for ServerApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerApp {
    pub fn new() -> Self {
        let initial_port = read_discovery_info()
            .map(|d| d.port)
            .unwrap_or(DEFAULT_PORT);

        let mut app = Self {
            ui_state: UiServerState::Stopped,
            port: initial_port,
            lan_mode: false,
            vision_backend: "cpu".to_string(),
            audio_backend: "cpu".to_string(),
            audio_model: "dttnet".to_string(),
            logs: Vec::new(),
            show_logs: false,
            show_logs_flag: Arc::new(AtomicBool::new(false)),
            poller: None,
            action_rx: None,
            busy: false,
            token_copied_until: None,
            url_copied_until: None,
            confirm_close: false,
            force_close: false,
        };

        // Auto-attach on startup if data/server.pid is active
        if let Some(info) = read_running_instance() {
            app.port = info.port;
            app.lan_mode = info.lan_mode;
            app.attach_poller(info.port);
        }

        app
    }

    fn attach_poller(&mut self, port: u16) {
        if let Some(mut old) = self.poller.take() {
            old.stop();
        }

        let running = Arc::new(AtomicBool::new(true));
        let show_logs = Arc::clone(&self.show_logs_flag);
        show_logs.store(self.show_logs, Ordering::Release);
        let (event_tx, event_rx) = bounded(32);

        let thread_running = Arc::clone(&running);
        let thread = thread::Builder::new()
            .name("hfm-gui-poller".to_string())
            .spawn(move || {
                let mut client = ServerClient::connect(port);
                let mut consecutive_failures = 0u8;

                while thread_running.load(Ordering::Acquire) {
                    match client.fetch_status() {
                        Ok(status) => {
                            consecutive_failures = 0;
                            if event_tx.send(PollEvent::Status(status)).is_err() {
                                break;
                            }
                            if show_logs.load(Ordering::Acquire)
                                && let Ok(lines) = client.fetch_logs()
                                && event_tx.send(PollEvent::Logs(lines)).is_err()
                            {
                                break;
                            }
                        }
                        Err(_) => {
                            consecutive_failures = consecutive_failures.saturating_add(1);
                            if consecutive_failures >= 3 {
                                let _ = event_tx.send(PollEvent::Disconnected);
                                break;
                            }
                        }
                    }

                    for _ in 0..5 {
                        if !thread_running.load(Ordering::Acquire) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .expect("Failed to spawn poller thread");

        self.poller = Some(PollerHandle {
            running,
            show_logs,
            event_rx,
            thread: Some(thread),
        });
    }

    fn detach_poller(&mut self) {
        if let Some(mut p) = self.poller.take() {
            p.stop();
        }
    }

    fn start_server(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.ui_state = UiServerState::Starting;

        let cfg = LaunchConfig {
            port: self.port,
            lan_mode: self.lan_mode,
            vision_backend: self.vision_backend.clone(),
            audio_backend: self.audio_backend.clone(),
            audio_model: self.audio_model.clone(),
        };
        let (tx, rx) = bounded(1);
        self.action_rx = Some(rx);

        thread::spawn(move || {
            let res = spawn_server_process(&cfg).map_err(|e| e.to_string());
            let _ = tx.send(PollEvent::SpawnFinished(res));
        });
    }

    fn stop_server(&mut self, exit_after: bool, ctx: Option<&egui::Context>) {
        let port = self.port;
        let pid = match &self.ui_state {
            UiServerState::Running(s) => Some(s.pid),
            _ => read_running_instance().map(|p| p.pid),
        };

        self.detach_poller();

        if exit_after {
            let mut client = ServerClient::connect(port);
            let _ = client.shutdown(pid);
            self.force_close = true;
            if let Some(ctx) = ctx {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }

        if self.busy {
            return;
        }
        self.busy = true;
        let (tx, rx) = bounded(1);
        self.action_rx = Some(rx);

        thread::spawn(move || {
            let mut client = ServerClient::connect(port);
            let res = client.shutdown(pid).map_err(|e| e.to_string());
            let _ = tx.send(PollEvent::ActionDone(res));
        });
        self.ui_state = UiServerState::Stopped;
        self.logs.clear();
    }

    fn send_config_update(&mut self, req: ModelConfigRequest) {
        if !matches!(self.ui_state, UiServerState::Running(_)) {
            return;
        }
        let port = self.port;
        let (tx, rx) = bounded(1);
        self.action_rx = Some(rx);

        thread::spawn(move || {
            let mut client = ServerClient::connect(port);
            let res = client.update_config(&req).map_err(|e| e.to_string());
            match res {
                Ok(status) => {
                    let _ = tx.send(PollEvent::Status(status));
                }
                Err(e) => {
                    let _ = tx.send(PollEvent::ActionDone(Err(e)));
                }
            }
        });
    }

    fn send_unload(&mut self, model: &'static str) {
        let port = self.port;
        let (tx, rx) = bounded(1);
        self.action_rx = Some(rx);

        thread::spawn(move || {
            let mut client = ServerClient::connect(port);
            let res = client.unload_model(model).map_err(|e| e.to_string());
            let _ = tx.send(PollEvent::ActionDone(res));
        });
    }

    fn send_clear_logs(&mut self) {
        self.logs.clear();
        let port = self.port;
        thread::spawn(move || {
            let mut client = ServerClient::connect(port);
            let _ = client.clear_logs();
        });
    }

    fn apply_status(&mut self, status: ServerStatusResponse) {
        self.port = status.port;
        self.lan_mode = status.lan_mode;
        self.vision_backend = status.vision_backend.clone();
        self.audio_backend = status.audio_backend.clone();
        self.audio_model = status.audio_model.clone();
        self.ui_state = UiServerState::Running(status);
    }

    fn handle_event(&mut self, ev: PollEvent) {
        match ev {
            PollEvent::Status(status) => {
                self.busy = false;
                self.apply_status(status);
            }
            PollEvent::Logs(lines) => {
                self.logs = lines;
            }
            PollEvent::Disconnected => {
                self.busy = false;
                self.detach_poller();
                self.ui_state = UiServerState::Stopped;
            }
            PollEvent::ActionDone(res) => {
                self.busy = false;
                if let Err(err) = res {
                    self.ui_state = UiServerState::Error(err);
                }
            }
            PollEvent::SpawnFinished(res) => {
                self.busy = false;
                match res {
                    Ok(info) => {
                        self.port = info.port;
                        self.lan_mode = info.lan_mode;
                        self.attach_poller(info.port);
                    }
                    Err(err) => {
                        self.ui_state = UiServerState::Error(err);
                    }
                }
            }
        }
    }

    fn poll_events(&mut self) {
        let mut events = Vec::new();

        if let Some(poller) = &self.poller {
            while let Ok(ev) = poller.event_rx.try_recv() {
                events.push(ev);
            }
        }

        if let Some(rx) = &self.action_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }

        for ev in events {
            self.handle_event(ev);
        }
    }

    fn handle_close_request(&mut self, ui: &mut Ui) {
        let running_status = match &self.ui_state {
            UiServerState::Running(s) => Some((s.image_clients, s.media_clients)),
            _ => None,
        };

        if ui.input(|i| i.viewport().close_requested())
            && !self.force_close
            && running_status.is_some()
        {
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
                    ui.label("HFM Server is running in the background.");
                    if let Some((img_clients, media_clients)) = running_status
                        && img_clients + media_clients > 0
                    {
                        ui.label(format!(
                            "Active WebSockets: {img_clients} image · {media_clients} media"
                        ));
                    }
                    ui.add_space(4.0);
                    ui.weak(
                        "You can close this control panel window while keeping filtering active.",
                    );
                    ui.add_space(10.0);

                    let ctx = ui.ctx().clone();
                    ui.horizontal(|ui| {
                        let stop_btn = egui::Button::new(
                            egui::RichText::new("Stop & Close").color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT_DANGER);
                        if ui.add(stop_btn).clicked() {
                            self.confirm_close = false;
                            self.stop_server(true, Some(&ctx));
                        }

                        let bg_btn = egui::Button::new(
                            egui::RichText::new("Run in Background").color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT_PRIMARY);
                        if ui.add(bg_btn).clicked() {
                            self.confirm_close = false;
                            self.detach_poller();
                            self.force_close = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }

                        if ui.button("Cancel").clicked() {
                            self.confirm_close = false;
                        }
                    });
                });
        }
    }

    fn render_cards(&mut self, ui: &mut Ui) {
        let is_running = matches!(self.ui_state, UiServerState::Running(_));
        let is_starting = matches!(self.ui_state, UiServerState::Starting);

        ui.add_space(4.0);

        // 1. Header bar with status pill
        ui.horizontal(|ui| {
            ui.heading("HFM Unified Server");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (fg, bg, label) = match &self.ui_state {
                    UiServerState::Stopped => (STATUS_IDLE_FG, STATUS_IDLE_BG, "Stopped"),
                    UiServerState::Starting => (STATUS_IDLE_FG, STATUS_IDLE_BG, "Starting..."),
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
                ui.add_enabled_ui(!is_running && !is_starting, |ui| {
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
                        if ui.add_enabled(!self.busy, stop_btn).clicked() {
                            self.stop_server(false, None);
                        }
                    } else {
                        let label = if is_starting {
                            "Starting..."
                        } else {
                            "Start Server"
                        };
                        let start_btn = egui::Button::new(
                            egui::RichText::new(label).color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT_PRIMARY);
                        if ui.add_enabled(!self.busy && !is_starting, start_btn).clicked() {
                            self.start_server();
                        }
                    }
                });
            });

            match &self.ui_state {
                UiServerState::Running(status) => {
                    let display_url = if status.lan_mode {
                        match &status.lan_ip {
                            Some(ip) => format!("http://{ip}:{} (LAN)", status.port),
                            None => format!("http://0.0.0:{} (LAN)", status.port),
                        }
                    } else {
                        format!("http://127.0.0.1:{}", status.port)
                    };
                    let copy_url = display_url.trim_end_matches(" (LAN)").to_string();
                    let img_clients = status.image_clients;
                    let media_clients = status.media_clients;
                    let pid = status.pid;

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
                        "Active WebSockets: {img_clients} image · {media_clients} media · PID {pid}"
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
                UiServerState::Stopped | UiServerState::Starting => {}
            }

            if self.lan_mode {
                ui.add_space(6.0);
                self.render_token_row(ui);
            }
        });

        ui.add_space(8.0);

        // 3. Models & Backends Card
        let (vision_loaded, audio_active, text_loaded, available_models) = match &self.ui_state {
            UiServerState::Running(s) => (
                s.vision_loaded,
                s.audio_active,
                s.text_loaded,
                s.available_audio_models.clone(),
            ),
            _ => (
                false,
                false,
                false,
                vec!["dttnet".to_string(), "mdx".to_string(), "kim".to_string()],
            ),
        };

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong("Models & Execution Backends");
            ui.add_space(6.0);

            let mut vision_backend = self.vision_backend.clone();
            let mut audio_backend = self.audio_backend.clone();
            let mut audio_model = self.audio_model.clone();

            egui::Grid::new("models_grid")
                .num_columns(3)
                .min_col_width(110.0)
                .spacing([12.0, 10.0])
                .show(ui, |ui| {
                    // Row 1: Vision
                    ui.label("Vision (PPHumanSeg)");
                    egui::ComboBox::from_id_salt("vision_backend")
                        .width(155.0)
                        .selected_text(backend_display_label(&vision_backend))
                        .show_ui(ui, |ui| {
                            for (key, label) in BACKEND_CHOICES {
                                ui.selectable_value(&mut vision_backend, key.to_string(), label);
                            }
                        });
                    if vision_backend != self.vision_backend {
                        self.vision_backend = vision_backend.clone();
                        self.send_config_update(ModelConfigRequest {
                            vision_backend: Some(vision_backend),
                            audio_backend: None,
                            audio_model: None,
                        });
                    }

                    if vision_loaded {
                        ui.horizontal(|ui| {
                            ui.colored_label(STATUS_OK_FG, "Loaded");
                            if ui.button("Unload").clicked() {
                                self.send_unload("vision");
                            }
                        });
                    } else {
                        ui.weak("Auto-loads on demand");
                    }
                    ui.end_row();

                    // Row 2: Audio (locked while a /ws/media session is active)
                    ui.add_enabled_ui(!audio_active, |ui| {
                        egui::ComboBox::from_id_salt("audio_model")
                            .width(175.0)
                            .selected_text(audio_model_display_label(&audio_model))
                            .show_ui(ui, |ui| {
                                for key in &available_models {
                                    ui.selectable_value(
                                        &mut audio_model,
                                        key.clone(),
                                        audio_model_display_label(key),
                                    );
                                }
                            });
                    });
                    if audio_model != self.audio_model {
                        self.audio_model = audio_model.clone();
                        self.send_config_update(ModelConfigRequest {
                            vision_backend: None,
                            audio_backend: None,
                            audio_model: Some(audio_model),
                        });
                    }

                    ui.add_enabled_ui(!audio_active, |ui| {
                        egui::ComboBox::from_id_salt("audio_backend")
                            .width(155.0)
                            .selected_text(backend_display_label(&audio_backend))
                            .show_ui(ui, |ui| {
                                for (key, label) in BACKEND_CHOICES {
                                    ui.selectable_value(
                                        &mut audio_backend,
                                        key.to_string(),
                                        label,
                                    );
                                }
                            });
                    });
                    if audio_backend != self.audio_backend {
                        self.audio_backend = audio_backend.clone();
                        self.send_config_update(ModelConfigRequest {
                            vision_backend: None,
                            audio_backend: Some(audio_backend),
                            audio_model: None,
                        });
                    }

                    if audio_active {
                        ui.colored_label(STATUS_OK_FG, "Active session");
                    } else {
                        ui.weak("Per-session");
                    }
                    ui.end_row();

                    // Row 3: Text
                    ui.label("Text (Detox)");
                    ui.weak("CPU");
                    if text_loaded {
                        ui.horizontal(|ui| {
                            ui.colored_label(STATUS_OK_FG, "Loaded");
                            if ui.button("Unload").clicked() {
                                self.send_unload("text");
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
                        self.show_logs_flag.store(self.show_logs, Ordering::Release);
                    }
                    if self.show_logs {
                        if ui.button("Clear").clicked() {
                            self.send_clear_logs();
                        }
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(self.logs.join("\n"));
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
                        if self.logs.is_empty() {
                            ui.weak("No log entries yet.");
                        } else {
                            for line in &self.logs {
                                ui.monospace(line);
                            }
                        }
                    });
            }
        });
    }

    fn render_token_row(&mut self, ui: &mut Ui) {
        let token = read_discovery_info()
            .map(|d| d.token)
            .unwrap_or_else(|| "(generated on server start)".to_string());

        ui.horizontal(|ui| {
            ui.label("Auth Token:");
            ui.monospace(&token);
            if read_discovery_info().is_some() && ui.button("Copy").clicked() {
                ui.ctx().copy_text(token);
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
        self.poll_events();
        self.handle_close_request(ui);

        if matches!(
            self.ui_state,
            UiServerState::Running(_) | UiServerState::Starting
        ) || self.busy
            || self.confirm_close
        {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }

        CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                let max_w = 720.0_f32.min(ui.available_width());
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
