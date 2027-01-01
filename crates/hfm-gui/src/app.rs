//! Standalone `eframe` remote control panel for `hfm-server`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{self, CentralPanel, ScrollArea, Ui};

use crate::ipc::{ModelConfigRequest, ServerClient, ServerStatusResponse};
use crate::poller::{
    PollEvent, PollerHandle, spawn_clear_logs_action, spawn_config_action, spawn_start_action,
    spawn_stop_action, spawn_unload_action,
};
use crate::process::{DEFAULT_PORT, LaunchConfig, read_discovery_info, read_running_instance};
use crate::ui_cards::{
    CloseModalAction, HeaderBadge, LogsAction, ModelsAction, NetworkAction, render_close_modal,
    render_header, render_logs_card, render_models_card, render_network_card,
};

enum UiServerState {
    Stopped,
    Starting,
    Running(ServerStatusResponse),
    Error(String),
}

pub(crate) struct ServerApp {
    ui_state: UiServerState,
    port: u16,
    lan_mode: bool,
    vision_backend: String,
    audio_backend: String,
    audio_model: String,
    cached_token: Option<String>,
    logs: Vec<String>,
    show_logs: bool,
    show_logs_flag: Arc<AtomicBool>,
    poller: Option<PollerHandle>,
    action_tx: Sender<PollEvent>,
    action_rx: Receiver<PollEvent>,
    busy: bool,
    config_in_flight: bool,
    url_copied_until: Option<Instant>,
    token_copied_until: Option<Instant>,
    confirm_close: bool,
    force_close: bool,
}

impl Default for ServerApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerApp {
    pub(crate) fn new() -> Self {
        let discovery = read_discovery_info();
        let initial_port = discovery.as_ref().map(|d| d.port).unwrap_or(DEFAULT_PORT);
        let cached_token = discovery.map(|d| d.token);
        let (action_tx, action_rx) = unbounded();

        let mut app = Self {
            ui_state: UiServerState::Stopped,
            port: initial_port,
            lan_mode: false,
            vision_backend: "cpu".to_string(),
            audio_backend: "cpu".to_string(),
            audio_model: "dttnet".to_string(),
            cached_token,
            logs: Vec::new(),
            show_logs: false,
            show_logs_flag: Arc::new(AtomicBool::new(false)),
            poller: None,
            action_tx,
            action_rx,
            busy: false,
            config_in_flight: false,
            url_copied_until: None,
            token_copied_until: None,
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
        self.cached_token = read_discovery_info().map(|d| d.token);
        self.show_logs_flag.store(self.show_logs, Ordering::Release);
        self.poller = Some(PollerHandle::spawn(port, Arc::clone(&self.show_logs_flag)));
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
        spawn_start_action(cfg, self.action_tx.clone());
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
        spawn_stop_action(port, pid, self.action_tx.clone());
        self.ui_state = UiServerState::Stopped;
        self.logs.clear();
    }

    fn send_config_update(&mut self, req: ModelConfigRequest) {
        if !matches!(self.ui_state, UiServerState::Running(_)) {
            return;
        }
        self.config_in_flight = true;
        spawn_config_action(self.port, req, self.action_tx.clone());
    }

    fn apply_status(&mut self, status: ServerStatusResponse, from_config_update: bool) {
        self.port = status.port;
        self.lan_mode = status.lan_mode;
        if from_config_update || !self.config_in_flight {
            self.vision_backend = status.vision_backend.clone();
            self.audio_backend = status.audio_backend.clone();
            self.audio_model = status.audio_model.clone();
        }
        if self.cached_token.is_none() {
            self.cached_token = read_discovery_info().map(|d| d.token);
        }
        self.ui_state = UiServerState::Running(status);
    }

    fn handle_event(&mut self, ev: PollEvent) {
        match ev {
            PollEvent::Status(status) => {
                self.busy = false;
                self.apply_status(status, false);
            }
            PollEvent::ConfigUpdated(res) => {
                self.config_in_flight = false;
                match res {
                    Ok(status) => self.apply_status(status, true),
                    Err(err) => self.ui_state = UiServerState::Error(err),
                }
            }
            PollEvent::Logs(lines) => {
                self.logs = lines;
            }
            PollEvent::Disconnected => {
                self.busy = false;
                self.config_in_flight = false;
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
            poller.drain_into(&mut events);
        }
        while let Ok(ev) = self.action_rx.try_recv() {
            events.push(ev);
        }
        for ev in events {
            self.handle_event(ev);
        }
    }

    fn handle_close_request(&mut self, ui: &mut Ui) {
        let active_clients = match &self.ui_state {
            UiServerState::Running(s) => Some((s.image_clients, s.media_clients)),
            _ => None,
        };

        if ui.input(|i| i.viewport().close_requested())
            && !self.force_close
            && active_clients.is_some()
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
            ui.ctx().request_repaint();
        }

        if self.confirm_close {
            let ctx = ui.ctx().clone();
            match render_close_modal(&ctx, active_clients) {
                CloseModalAction::None => {}
                CloseModalAction::StopAndClose => {
                    self.confirm_close = false;
                    self.stop_server(true, Some(&ctx));
                }
                CloseModalAction::RunInBackground => {
                    self.confirm_close = false;
                    self.detach_poller();
                    self.force_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                CloseModalAction::Cancel => {
                    self.confirm_close = false;
                }
            }
        }
    }

    fn render_body(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);

        let badge = match &self.ui_state {
            UiServerState::Stopped => HeaderBadge::Stopped,
            UiServerState::Starting => HeaderBadge::Starting,
            UiServerState::Running(_) => HeaderBadge::Running,
            UiServerState::Error(_) => HeaderBadge::Error,
        };
        render_header(ui, badge);
        ui.add_space(8.0);

        let is_running = matches!(self.ui_state, UiServerState::Running(_));
        let is_starting = matches!(self.ui_state, UiServerState::Starting);
        let status_snapshot = match &self.ui_state {
            UiServerState::Running(s) => Some(s.clone()),
            _ => None,
        };
        let error_snapshot = match &self.ui_state {
            UiServerState::Error(e) => Some(e.clone()),
            _ => None,
        };

        match render_network_card(
            ui,
            &mut self.port,
            &mut self.lan_mode,
            is_running,
            is_starting,
            self.busy,
            status_snapshot.as_ref(),
            error_snapshot.as_deref(),
            self.cached_token.as_deref(),
            &mut self.url_copied_until,
            &mut self.token_copied_until,
        ) {
            NetworkAction::None => {}
            NetworkAction::Start => self.start_server(),
            NetworkAction::Stop => self.stop_server(false, None),
            NetworkAction::DismissError => self.ui_state = UiServerState::Stopped,
        }

        ui.add_space(8.0);

        match render_models_card(
            ui,
            status_snapshot.as_ref(),
            &mut self.vision_backend,
            &mut self.audio_backend,
            &mut self.audio_model,
        ) {
            ModelsAction::None => {}
            ModelsAction::UpdateConfig(req) => self.send_config_update(req),
            ModelsAction::Unload(model) => {
                spawn_unload_action(self.port, model, self.action_tx.clone());
            }
        }

        ui.add_space(8.0);

        match render_logs_card(ui, &mut self.show_logs, &self.logs) {
            LogsAction::None => {}
            LogsAction::Toggled(open) => {
                self.show_logs_flag.store(open, Ordering::Release);
            }
            LogsAction::Clear => {
                self.logs.clear();
                spawn_clear_logs_action(self.port);
            }
        }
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
            || self.config_in_flight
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
                        self.render_body(ui);
                    });
                });
            });
        });
    }
}
