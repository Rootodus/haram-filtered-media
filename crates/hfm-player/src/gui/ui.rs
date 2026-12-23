//! Egui UI layout.

use super::{AppMode, AppState, Backend, Bridge};
use egui::{Color32, Margin};
use hfm_media::pipeline::SeekDelta;

fn backend_label(b: Backend) -> &'static str {
    match b {
        Backend::Cpu => "CPU",
        Backend::DirectML => "DirectML (GPU)",
        Backend::OpenVINO => "OpenVINO (GPU)",
        Backend::CoreML => "CoreML (Apple)",
    }
}

fn render_backend_combo(ui: &mut egui::Ui, id: &str, selected: &mut Backend) {
    egui::ComboBox::from_id_salt(id)
        .width(160.0)
        .selected_text(backend_label(*selected))
        .show_ui(ui, |ui| {
            for b in [
                Backend::Cpu,
                Backend::DirectML,
                Backend::OpenVINO,
                Backend::CoreML,
            ] {
                ui.selectable_value(selected, b, backend_label(b));
            }
        });
}

pub(crate) fn ui(ui: &mut egui::Ui, state: &mut AppState, bridge: &Bridge) {
    match state.mode {
        AppMode::Setup => {
            egui::CentralPanel::default().show(ui, |ui| {
                setup_ui(ui, state, bridge);
            });
        }
        AppMode::Playback => {
            // 1. Bottom panel – capture its response
            let res = egui::Panel::bottom("playback_controls")
                .resizable(false)
                .min_size(60.0)
                .frame(
                    egui::Frame::new()
                        .fill(Color32::BLACK)
                        .corner_radius(10.0)
                        .inner_margin(Margin::symmetric(10, 5)),
                )
                .show(ui, |ui| {
                    playback_ui(ui, state, bridge);
                });

            // Store the exact height in logical points
            state.bottom_panel_height = res.response.rect.height();

            // 2. Central panel (Video area)
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    // Render the loading card inside the central panel bounds
                    if state.is_loading {
                        ui.centered_and_justified(|ui| {
                            egui::Frame::window(ui.style())
                                .fill(egui::Color32::from_black_alpha(200))
                                .corner_radius(10.0)
                                .inner_margin(20.0)
                                .show(ui, |ui| {
                                    ui.heading("Loading video...");
                                    ui.add_space(10.0);
                                    ui.label("Preparing pipeline...");
                                });
                        });
                    }
                });
        }
    }
}

fn setup_ui(ui: &mut egui::Ui, state: &mut AppState, bridge: &Bridge) {
    let card_bg = Color32::from_rgb(24, 26, 32);
    let card_stroke = egui::Stroke::new(1.0, Color32::from_rgb(48, 52, 64));
    let accent = Color32::from_rgb(45, 125, 210);

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            egui::Frame::new()
                .fill(card_bg)
                .stroke(card_stroke)
                .corner_radius(12.0)
                .inner_margin(Margin::symmetric(24, 16))
                .show(ui, |ui| {
                    ui.set_width(450.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        // --- Header ---
                        ui.heading(egui::RichText::new("hfm-player").size(22.0).strong());
                        ui.label(
                            egui::RichText::new(
                                "Watch local videos or streams with on-device filtering",
                            )
                            .size(13.0)
                            .weak(),
                        );

                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);

                        // --- Section 1: Media Source ---
                        ui.label(
                            egui::RichText::new("MEDIA SOURCE")
                                .size(11.0)
                                .strong()
                                .weak(),
                        );
                        ui.add_space(4.0);

                        ui.horizontal(|ui| {
                            if ui.button("Choose File").clicked() {
                                bridge.open_video_file();
                            }
                            let file_label = match &state.video_path {
                                Some(p) => p
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                                None if !state.stream_url.trim().is_empty() => {
                                    "Using stream URL".into()
                                }
                                #[cfg(not(feature = "no-default-video"))]
                                None => "Default sample video".into(),
                                #[cfg(feature = "no-default-video")]
                                None => "No file selected".into(),
                            };
                            ui.label(egui::RichText::new(file_label).size(13.0).weak());
                        });

                        ui.add_space(4.0);

                        ui.horizontal(|ui| {
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut state.stream_url)
                                    .hint_text("Paste YouTube or stream URL...")
                                    .desired_width(345.0),
                            );
                            if response.changed() {
                                state.resolved_media = None;
                                if !state.stream_url.trim().is_empty() {
                                    state.video_path = None;
                                }
                            }
                            if ui.button("Search").clicked() {
                                state.search_open = true;
                                state.search_error = None;
                            }
                        });

                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);

                        // --- Section 2: Content Filters ---
                        ui.label(
                            egui::RichText::new("CONTENT FILTERS")
                                .size(11.0)
                                .strong()
                                .weak(),
                        );
                        ui.add_space(4.0);

                        ui.checkbox(&mut state.video_filter_enabled, "Person Blackout (Video)");
                        if state.video_filter_enabled {
                            ui.horizontal(|ui| {
                                ui.add_space(22.0);
                                ui.label(egui::RichText::new("Runtime:").size(13.0).weak());
                                render_backend_combo(ui, "video_backend", &mut state.video_backend);
                            });
                        }

                        ui.add_space(2.0);

                        ui.checkbox(
                            &mut state.audio_processing_enabled,
                            "Vocal Isolation / Music Removal (Audio)",
                        );
                        if state.audio_processing_enabled {
                            ui.horizontal(|ui| {
                                ui.add_space(22.0);
                                ui.label(egui::RichText::new("Runtime:").size(13.0).weak());
                                render_backend_combo(ui, "audio_backend", &mut state.audio_backend);
                            });
                            ui.horizontal(|ui| {
                                ui.add_space(22.0);
                                ui.label(egui::RichText::new("Model:    ").size(13.0).weak());
                                egui::ComboBox::from_id_salt("vocal_model")
                                    .width(180.0)
                                    .selected_text(state.vocal_model.display_name())
                                    .show_ui(ui, |ui| {
                                        for model in hfm_media::ml::VocalModel::ALL {
                                            ui.selectable_value(
                                                &mut state.vocal_model,
                                                model,
                                                model.display_name(),
                                            );
                                        }
                                    });
                            });
                        }

                        ui.add_space(12.0);

                        // --- Primary CTA ---
                        let btn_label = if state.is_resolving_url {
                            "Resolving Stream..."
                        } else {
                            "Start Playback"
                        };
                        let play_btn = egui::Button::new(
                            egui::RichText::new(btn_label)
                                .size(15.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(accent)
                        .corner_radius(8.0)
                        .min_size(egui::vec2(ui.available_width(), 34.0));

                        if ui.add_enabled(!state.is_resolving_url, play_btn).clicked() {
                            bridge.send(super::GuiCommand::ConfirmSetup);
                        }

                        // --- Status Line ---
                        if let Some(last) = state.log_lines.last() {
                            ui.add_space(8.0);
                            let is_err = last.to_lowercase().contains("fail")
                                || last.to_lowercase().contains("error")
                                || last.to_lowercase().contains("no video");
                            let color = if is_err {
                                Color32::from_rgb(235, 95, 95)
                            } else {
                                Color32::from_rgb(140, 148, 165)
                            };
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new(last).size(12.0).color(color));
                            });
                        }
                    });
                });
        });
        ui.add_space(12.0);
    });

    if state.search_open {
        let mut is_open = state.search_open;
        let mut clicked_url: Option<String> = None;

        egui::Window::new("Search YouTube")
            .open(&mut is_open)
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .default_height(380.0)
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut state.search_query)
                            .hint_text("Search query...")
                            .desired_width(380.0),
                    );
                    let submitted =
                        edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let search_clicked = ui
                        .add_enabled(!state.is_searching, egui::Button::new("Search"))
                        .clicked();

                    if (submitted || search_clicked)
                        && !state.is_searching
                        && !state.search_query.trim().is_empty()
                    {
                        state.is_searching = true;
                        state.search_error = None;
                        bridge.search_youtube(state.search_query.trim().to_string());
                    }
                });

                if state.is_searching {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Searching YouTube...");
                    });
                }

                if let Some(err) = &state.search_error {
                    ui.add_space(6.0);
                    ui.colored_label(egui::Color32::from_rgb(230, 90, 90), err);
                }

                ui.add_space(8.0);
                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for item in &state.search_results {
                            ui.group(|ui| {
                                ui.set_width(ui.available_width());
                                if ui
                                    .selectable_label(
                                        false,
                                        egui::RichText::new(&item.title).strong(),
                                    )
                                    .clicked()
                                {
                                    clicked_url = Some(item.url.clone());
                                }
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}  •  {}",
                                        item.channel, item.duration_label
                                    ))
                                    .size(12.0)
                                    .weak(),
                                );
                            });
                            ui.add_space(4.0);
                        }
                    });
            });

        state.search_open = is_open;

        if let Some(url) = clicked_url {
            state.search_open = false;
            state.video_path = None;
            state.resolved_media = None;
            state.stream_url = url;
            bridge.send(super::GuiCommand::ConfirmSetup);
        }
    }
}

fn playback_ui(ui: &mut egui::Ui, state: &mut AppState, bridge: &Bridge) {
    ui.horizontal_centered(|ui| {
        let label = if state.is_playing() { "⏸" } else { "▶" };
        if ui.button(label).clicked() {
            bridge.send(super::GuiCommand::TogglePlayPause);
        }

        if ui.button("⏪").clicked() {
            bridge.send(super::GuiCommand::Seek(SeekDelta::Backward(10_000_000_000)));
        }
        if ui.button("⏩").clicked() {
            bridge.send(super::GuiCommand::Seek(SeekDelta::Forward(10_000_000_000)));
        }

        let current_secs = state.current_time_ns / 1_000_000_000;
        let total_secs = state.total_duration_ns / 1_000_000_000;
        ui.label(format!(
            "{:02}:{:02} / {:02}:{:02}",
            current_secs / 60,
            current_secs % 60,
            total_secs / 60,
            total_secs % 60
        ));

        ui.label("🔊");
        if ui.button("−").clicked() {
            bridge.send(super::GuiCommand::VolumeDown(5));
        }
        ui.label(format!("{}%", state.volume.get()));
        if ui.button("+").clicked() {
            bridge.send(super::GuiCommand::VolumeUp(5));
        }

        if ui.button("⚙️ Setup").clicked() {
            bridge.send(super::GuiCommand::BackToSetup);
        }
    });
}
