//! Egui UI layout.

use super::{AppMode, AppState, Backend, Bridge};
use egui::{Color32, Margin};
use hfm_media::pipeline::SeekDelta;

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
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            egui::Frame::new()
                .fill(ui.visuals().panel_fill)
                .corner_radius(10.0)
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.heading("hfm-player Setup");
                    ui.add_space(20.0);

                    ui.horizontal(|ui| {
                        if ui.button("Open Video").clicked() {
                            bridge.open_video_file();
                        }
                        ui.label(match &state.video_path {
                            Some(p) => p.file_name().unwrap_or_default().to_string_lossy(),
                            None if !state.stream_url.trim().is_empty() => {
                                "Using Stream URL below".into()
                            }
                            #[cfg(not(feature = "no-default-video"))]
                            None => "No video selected (default will be used)".into(),
                            #[cfg(feature = "no-default-video")]
                            None => "No video selected. Choose a file or enter a URL.".into(),
                        });
                    });

                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.label("Stream URL:");
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut state.stream_url)
                                .hint_text("https://youtube.com...")
                                .desired_width(270.0),
                        );
                        if response.changed() {
                            state.resolved_media = None;
                            if !state.stream_url.trim().is_empty() {
                                state.video_path = None;
                            }
                        }
                        if ui.button("Search YouTube").clicked() {
                            state.search_open = true;
                            state.search_error = None;
                        }
                    });

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.checkbox(
                            &mut state.video_filter_enabled,
                            "Enable Video Filter (PPHumanSeg)",
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(
                            &mut state.audio_processing_enabled,
                            "Enable Audio Processing (Vocal Isolation)",
                        );
                    });

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label("Video Backend:");
                        egui::ComboBox::from_id_salt("video_backend")
                            .selected_text(format!("{:?}", state.video_backend))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut state.video_backend, Backend::Cpu, "CPU");
                                ui.selectable_value(
                                    &mut state.video_backend,
                                    Backend::DirectML,
                                    "DirectML",
                                );
                                ui.selectable_value(
                                    &mut state.video_backend,
                                    Backend::OpenVINO,
                                    "OpenVINO",
                                );
                                ui.selectable_value(
                                    &mut state.video_backend,
                                    Backend::CoreML,
                                    "CoreML",
                                );
                            });
                    });

                    ui.horizontal(|ui| {
                        ui.label("Audio Backend:");
                        egui::ComboBox::from_id_salt("audio_backend")
                            .selected_text(format!("{:?}", state.audio_backend))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut state.audio_backend, Backend::Cpu, "CPU");
                                ui.selectable_value(
                                    &mut state.audio_backend,
                                    Backend::DirectML,
                                    "DirectML",
                                );
                                ui.selectable_value(
                                    &mut state.audio_backend,
                                    Backend::OpenVINO,
                                    "OpenVINO",
                                );
                                ui.selectable_value(
                                    &mut state.audio_backend,
                                    Backend::CoreML,
                                    "CoreML",
                                );
                            });
                    });

                    ui.horizontal(|ui| {
                        ui.label("Vocal Model:");
                        egui::ComboBox::from_id_salt("vocal_model")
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

                    ui.add_space(20.0);

                    let btn_label = if state.is_resolving_url {
                        "Resolving URL..."
                    } else {
                        "Confirm & Play"
                    };
                    if ui
                        .add_enabled(!state.is_resolving_url, egui::Button::new(btn_label))
                        .clicked()
                    {
                        bridge.send(super::GuiCommand::ConfirmSetup);
                    }
                    ui.label("Enter a Stream URL, pick a file, or leave empty for default.");

                    ui.add_space(10.0);
                    if let Some(last) = state.log_lines.last() {
                        ui.add_space(6.0);
                        ui.colored_label(egui::Color32::from_rgb(230, 90, 90), last);
                    }
                });
        });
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
