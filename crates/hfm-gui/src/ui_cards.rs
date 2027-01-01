//! Stateless/view `egui` rendering helpers for `hfm-gui`.

use std::time::{Duration, Instant};

use eframe::egui::{self, ScrollArea, Ui};

use crate::ipc::{ModelConfigRequest, ServerStatusResponse};
use crate::theme::{
    ACCENT_DANGER, ACCENT_PRIMARY, STATUS_ERR_BG, STATUS_ERR_FG, STATUS_IDLE_BG, STATUS_IDLE_FG,
    STATUS_OK_BG, STATUS_OK_FG, card_frame,
};

pub(crate) const BACKEND_CHOICES: [(&str, &str); 2] = [("gpu", gpu_label()), ("cpu", "CPU")];

pub(crate) const AUDIO_MODEL_CHOICES: [(&str, &str); 3] = [
    ("dttnet", "DTTNet Vocals (Default)"),
    ("mdx", "UVR-MDX-NET Voc FT"),
    ("kim", "Kim Vocal 2"),
];

pub(crate) const fn gpu_label() -> &'static str {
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

pub(crate) fn backend_display_label(key: &str) -> &'static str {
    BACKEND_CHOICES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, label)| *label)
        .unwrap_or("CPU")
}

pub(crate) fn audio_model_display_label(key: &str) -> &'static str {
    AUDIO_MODEL_CHOICES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, label)| *label)
        .unwrap_or("DTTNet Vocals (Default)")
}

pub(crate) enum CloseModalAction {
    None,
    StopAndClose,
    RunInBackground,
    Cancel,
}

pub(crate) fn render_close_modal(
    ctx: &egui::Context,
    active_clients: Option<(usize, usize)>,
) -> CloseModalAction {
    let mut action = CloseModalAction::None;

    egui::Window::new("Server Still Running")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label("HFM Server is running in the background.");
            if let Some((img_clients, media_clients)) = active_clients
                && img_clients + media_clients > 0
            {
                ui.label(format!(
                    "Active WebSockets: {img_clients} image · {media_clients} media"
                ));
            }
            ui.add_space(4.0);
            ui.weak("You can close this control panel window while keeping filtering active.");
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                let stop_btn = egui::Button::new(
                    egui::RichText::new("Stop & Close").color(egui::Color32::WHITE),
                )
                .fill(ACCENT_DANGER);
                if ui.add(stop_btn).clicked() {
                    action = CloseModalAction::StopAndClose;
                }

                let bg_btn = egui::Button::new(
                    egui::RichText::new("Run in Background").color(egui::Color32::WHITE),
                )
                .fill(ACCENT_PRIMARY);
                if ui.add(bg_btn).clicked() {
                    action = CloseModalAction::RunInBackground;
                }

                if ui.button("Cancel").clicked() {
                    action = CloseModalAction::Cancel;
                }
            });
        });

    action
}

pub(crate) enum HeaderBadge {
    Stopped,
    Starting,
    Running,
    Error,
}

pub(crate) fn render_header(ui: &mut Ui, badge: HeaderBadge) {
    ui.horizontal(|ui| {
        ui.heading("HFM Unified Server");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (fg, bg, label) = match badge {
                HeaderBadge::Stopped => (STATUS_IDLE_FG, STATUS_IDLE_BG, "Stopped"),
                HeaderBadge::Starting => (STATUS_IDLE_FG, STATUS_IDLE_BG, "Starting..."),
                HeaderBadge::Running => (STATUS_OK_FG, STATUS_OK_BG, "Running"),
                HeaderBadge::Error => (STATUS_ERR_FG, STATUS_ERR_BG, "Error"),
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
}

pub(crate) enum NetworkAction {
    None,
    Start,
    Stop,
    DismissError,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_network_card(
    ui: &mut Ui,
    port: &mut u16,
    lan_mode: &mut bool,
    is_running: bool,
    is_starting: bool,
    busy: bool,
    status: Option<&ServerStatusResponse>,
    error_msg: Option<&str>,
    cached_token: Option<&str>,
    url_copied_until: &mut Option<Instant>,
    token_copied_until: &mut Option<Instant>,
) -> NetworkAction {
    let mut action = NetworkAction::None;

    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());

        ui.horizontal(|ui| {
            ui.add_enabled_ui(!is_running && !is_starting, |ui| {
                ui.checkbox(lan_mode, "Allow LAN access");
                ui.add_space(6.0);
                ui.label("Port:");
                ui.add(egui::DragValue::new(port).range(1024..=65535).speed(1));
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if is_running {
                    let stop_btn = egui::Button::new(
                        egui::RichText::new("Stop Server").color(egui::Color32::WHITE),
                    )
                    .fill(ACCENT_DANGER);
                    if ui.add_enabled(!busy, stop_btn).clicked() {
                        action = NetworkAction::Stop;
                    }
                } else {
                    let label = if is_starting {
                        "Starting..."
                    } else {
                        "Start Server"
                    };
                    let start_btn =
                        egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                            .fill(ACCENT_PRIMARY);
                    if ui.add_enabled(!busy && !is_starting, start_btn).clicked() {
                        action = NetworkAction::Start;
                    }
                }
            });
        });

        if let Some(st) = status {
            let display_url = if st.lan_mode {
                match &st.lan_ip {
                    Some(ip) => format!("http://{ip}:{} (LAN)", st.port),
                    None => format!("http://0.0.0:{} (LAN)", st.port),
                }
            } else {
                format!("http://127.0.0.1:{}", st.port)
            };
            let copy_url = display_url.trim_end_matches(" (LAN)").to_string();

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Endpoint:");
                ui.monospace(&display_url);
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(copy_url);
                    *url_copied_until = Some(Instant::now() + Duration::from_secs(2));
                }
                if let Some(until) = *url_copied_until
                    && Instant::now() < until
                {
                    ui.colored_label(STATUS_OK_FG, "Copied!");
                }
            });
            ui.weak(format!(
                "Active WebSockets: {} image · {} media · PID {}",
                st.image_clients, st.media_clients, st.pid
            ));
        } else if let Some(err) = error_msg {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.colored_label(STATUS_ERR_FG, err);
                if ui.button("Dismiss").clicked() {
                    action = NetworkAction::DismissError;
                }
            });
        }

        if *lan_mode {
            ui.add_space(6.0);
            let display_token = cached_token.unwrap_or("(generated on server start)");
            ui.horizontal(|ui| {
                ui.label("Auth Token:");
                ui.monospace(display_token);
                if let Some(tok) = cached_token
                    && ui.button("Copy").clicked()
                {
                    ui.ctx().copy_text(tok.to_string());
                    *token_copied_until = Some(Instant::now() + Duration::from_secs(2));
                }
                if let Some(until) = *token_copied_until
                    && Instant::now() < until
                {
                    ui.colored_label(STATUS_OK_FG, "Copied!");
                }
            });
        }
    });

    action
}

pub(crate) enum ModelsAction {
    None,
    UpdateConfig(ModelConfigRequest),
    Unload(&'static str),
}

pub(crate) fn render_models_card(
    ui: &mut Ui,
    status: Option<&ServerStatusResponse>,
    vision_backend: &mut String,
    audio_backend: &mut String,
    audio_model: &mut String,
) -> ModelsAction {
    let mut action = ModelsAction::None;

    let (vision_loaded, audio_active, text_loaded, available_models) = match status {
        Some(s) => (
            s.vision_loaded,
            s.audio_active,
            s.text_loaded,
            s.available_audio_models.as_slice(),
        ),
        None => (false, false, false, &[][..]),
    };

    let fallback_models = ["dttnet".to_string(), "mdx".to_string(), "kim".to_string()];
    let models_list = if available_models.is_empty() {
        &fallback_models[..]
    } else {
        available_models
    };

    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.strong("Models & Execution Backends");
        ui.add_space(6.0);

        let mut next_vb = vision_backend.clone();
        let mut next_ab = audio_backend.clone();
        let mut next_am = audio_model.clone();

        egui::Grid::new("models_grid")
            .num_columns(3)
            .min_col_width(110.0)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                // Row 1: Vision
                ui.label("Vision (PPHumanSeg)");
                egui::ComboBox::from_id_salt("vision_backend")
                    .width(155.0)
                    .selected_text(backend_display_label(&next_vb))
                    .show_ui(ui, |ui| {
                        for (key, label) in BACKEND_CHOICES {
                            ui.selectable_value(&mut next_vb, key.to_string(), label);
                        }
                    });
                if next_vb != *vision_backend {
                    *vision_backend = next_vb.clone();
                    action = ModelsAction::UpdateConfig(ModelConfigRequest {
                        vision_backend: Some(next_vb),
                        audio_backend: None,
                        audio_model: None,
                    });
                }

                if vision_loaded {
                    ui.horizontal(|ui| {
                        ui.colored_label(STATUS_OK_FG, "Loaded");
                        if ui.button("Unload").clicked() {
                            action = ModelsAction::Unload("vision");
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
                        .selected_text(audio_model_display_label(&next_am))
                        .show_ui(ui, |ui| {
                            for key in models_list {
                                ui.selectable_value(
                                    &mut next_am,
                                    key.clone(),
                                    audio_model_display_label(key),
                                );
                            }
                        });
                });
                if next_am != *audio_model {
                    *audio_model = next_am.clone();
                    action = ModelsAction::UpdateConfig(ModelConfigRequest {
                        vision_backend: None,
                        audio_backend: None,
                        audio_model: Some(next_am),
                    });
                }

                ui.add_enabled_ui(!audio_active, |ui| {
                    egui::ComboBox::from_id_salt("audio_backend")
                        .width(155.0)
                        .selected_text(backend_display_label(&next_ab))
                        .show_ui(ui, |ui| {
                            for (key, label) in BACKEND_CHOICES {
                                ui.selectable_value(&mut next_ab, key.to_string(), label);
                            }
                        });
                });
                if next_ab != *audio_backend {
                    *audio_backend = next_ab.clone();
                    action = ModelsAction::UpdateConfig(ModelConfigRequest {
                        vision_backend: None,
                        audio_backend: Some(next_ab),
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
                            action = ModelsAction::Unload("text");
                        }
                    });
                } else {
                    ui.weak("Auto-loads on demand");
                }
                ui.end_row();
            });
    });

    action
}

pub(crate) enum LogsAction {
    None,
    Toggled(bool),
    Clear,
}

pub(crate) fn render_logs_card(ui: &mut Ui, show_logs: &mut bool, logs: &[String]) -> LogsAction {
    let mut action = LogsAction::None;

    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.strong("Server Logs");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let toggle_label = if *show_logs { "Hide" } else { "Show" };
                if ui.button(toggle_label).clicked() {
                    *show_logs = !*show_logs;
                    action = LogsAction::Toggled(*show_logs);
                }
                if *show_logs {
                    if ui.button("Clear").clicked() {
                        action = LogsAction::Clear;
                    }
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(logs.join("\n"));
                    }
                }
            });
        });

        if *show_logs {
            ui.add_space(6.0);
            let log_height = ui.available_height().max(110.0);
            ScrollArea::vertical()
                .max_height(log_height)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if logs.is_empty() {
                        ui.weak("No log entries yet.");
                    } else {
                        for line in logs {
                            ui.monospace(line);
                        }
                    }
                });
        }
    });

    action
}
