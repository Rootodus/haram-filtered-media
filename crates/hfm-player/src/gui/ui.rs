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
    let card_bg = Color32::from_rgb(28, 31, 38);
    let card_stroke = egui::Stroke::new(1.0, Color32::from_rgb(52, 57, 70));
    let accent = Color32::from_rgb(45, 125, 210);

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            egui::Frame::new()
                .fill(card_bg)
                .stroke(card_stroke)
                .corner_radius(12.0)
                .inner_margin(Margin::symmetric(24, 18))
                .show(ui, |ui| {
                    ui.set_width(470.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        // --- Header ---
                        ui.heading(egui::RichText::new("hfm-player").size(22.0).strong());
                        ui.label(
                            egui::RichText::new("On-device person blackout & music removal")
                                .size(13.0)
                                .weak(),
                        );

                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(8.0);

                        // --- Section 1: Mutually Exclusive Source Tabs ---
                        ui.label(
                            egui::RichText::new("1. CHOOSE MEDIA SOURCE")
                                .size(11.0)
                                .strong()
                                .weak(),
                        );
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    state.source_tab == super::SourceTab::LocalFile,
                                    "  Local File  ",
                                )
                                .clicked()
                            {
                                state.source_tab = super::SourceTab::LocalFile;
                                state.stream_url.clear();
                                state.resolved_media = None;
                            }
                            if ui
                                .selectable_label(
                                    state.source_tab == super::SourceTab::StreamUrl,
                                    "  Stream URL  ",
                                )
                                .clicked()
                            {
                                state.source_tab = super::SourceTab::StreamUrl;
                                state.video_path = None;
                            }
                            if ui
                                .selectable_label(
                                    state.source_tab == super::SourceTab::YouTubeSearch,
                                    "  YouTube Search  ",
                                )
                                .clicked()
                            {
                                state.source_tab = super::SourceTab::YouTubeSearch;
                                state.video_path = None;
                            }
                        });

                        ui.add_space(8.0);

                        match state.source_tab {
                            super::SourceTab::LocalFile => {
                                ui.horizontal(|ui| {
                                    if ui.button("Browse File...").clicked() {
                                        bridge.open_video_file();
                                    }
                                    let file_label = match &state.video_path {
                                        Some(p) => p
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned(),
                                        #[cfg(not(feature = "no-default-video"))]
                                        None => "Using built-in sample video".into(),
                                        #[cfg(feature = "no-default-video")]
                                        None => "No file selected".into(),
                                    };
                                    ui.label(egui::RichText::new(file_label).size(13.0).weak());
                                });
                            }
                            super::SourceTab::StreamUrl => {
                                let response = ui.add(
                                    egui::TextEdit::singleline(&mut state.stream_url)
                                        .hint_text("https://youtube.com...")
                                        .desired_width(ui.available_width()),
                                );
                                if response.changed() {
                                    state.resolved_media = None;
                                }
                            }
                            super::SourceTab::YouTubeSearch => {
                                ui.horizontal(|ui| {
                                    let edit = ui.add(
                                        egui::TextEdit::singleline(&mut state.search_query)
                                            .hint_text("Search YouTube videos...")
                                            .desired_width(385.0),
                                    );
                                    let enter = edit.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    let clicked = ui
                                        .add_enabled(
                                            !state.is_searching,
                                            egui::Button::new("Search"),
                                        )
                                        .clicked();
                                    if (enter || clicked)
                                        && !state.is_searching
                                        && !state.search_query.trim().is_empty()
                                    {
                                        state.is_searching = true;
                                        state.search_error = None;
                                        bridge
                                            .search_youtube(state.search_query.trim().to_string());
                                    }
                                });

                                if state.is_searching {
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(
                                            egui::RichText::new("Searching...").size(12.0).weak(),
                                        );
                                    });
                                } else if let Some(err) = &state.search_error {
                                    ui.add_space(4.0);
                                    ui.colored_label(Color32::from_rgb(235, 95, 95), err);
                                } else if !state.search_results.is_empty() {
                                    ui.add_space(6.0);
                                    egui::ScrollArea::vertical()
                                        .max_height(145.0)
                                        .show(ui, |ui| {
                                            for item in &state.search_results {
                                                let selected = state.stream_url == item.url;
                                                let row_bg = if selected {
                                                    Color32::from_rgb(38, 68, 108)
                                                } else {
                                                    Color32::from_rgb(22, 24, 30)
                                                };
                                                let resp = egui::Frame::new()
                                                    .fill(row_bg)
                                                    .corner_radius(6.0)
                                                    .inner_margin(Margin::symmetric(10, 6))
                                                    .show(ui, |ui| {
                                                        ui.set_width(ui.available_width());
                                                        ui.label(
                                                            egui::RichText::new(&item.title)
                                                                .size(13.0)
                                                                .strong(),
                                                        );
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{}  •  {}",
                                                                item.channel, item.duration_label
                                                            ))
                                                            .size(11.5)
                                                            .weak(),
                                                        );
                                                    })
                                                    .response
                                                    .interact(egui::Sense::click());
                                                if resp.clicked() {
                                                    state.stream_url = item.url.clone();
                                                    state.resolved_media = None;
                                                }
                                                ui.add_space(4.0);
                                            }
                                        });
                                }
                            }
                        }
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(8.0);

                        // --- Section 2: Content Filters ---
                        ui.label(
                            egui::RichText::new("2. CONFIGURE FILTERS")
                                .size(11.0)
                                .strong()
                                .weak(),
                        );
                        ui.add_space(6.0);

                        ui.checkbox(&mut state.video_filter_enabled, "Person Blackout (Video)");
                        if state.video_filter_enabled {
                            ui.horizontal(|ui| {
                                ui.add_space(22.0);
                                ui.label(egui::RichText::new("Runtime:").size(13.0).weak());
                                render_backend_combo(ui, "video_backend", &mut state.video_backend);
                            });
                        }

                        ui.add_space(4.0);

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
                                    .width(190.0)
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

                        ui.add_space(14.0);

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
                        .min_size(egui::vec2(ui.available_width(), 36.0));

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
                                Color32::from_rgb(145, 153, 170)
                            };
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new(last).size(12.0).color(color));
                            });
                        }
                    });
                });
        });
        ui.add_space(16.0);
    });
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
