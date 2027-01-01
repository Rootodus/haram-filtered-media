#![cfg_attr(all(windows, feature = "gui-subsystem"), windows_subsystem = "windows")]

//! GUI Launcher for `hfm-server`.
//!
//! Sits at the distribution root (`dist/hfm-server/hfm-server`) so users do not see
//! shared library files in `lib/`. Checks `data/server.pid` for an already-running
//! `hfm-server-core` process, lets the user stop it, or launches either the GUI
//! control panel or the headless background daemon.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use eframe::egui::{self, CentralPanel, RichText};
use hfm_server::auth::{ProcessInfo, app_root_dir, read_running_instance, terminate_pid};
use hfm_server::theme::{
    ACCENT_DANGER, ACCENT_PRIMARY, STATUS_IDLE_BG, STATUS_IDLE_FG, STATUS_OK_BG, STATUS_OK_FG,
    apply_theme, card_frame,
};

struct LauncherApp {
    running: Option<ProcessInfo>,
    last_poll: Instant,
    error_msg: Option<String>,
}

impl LauncherApp {
    fn new() -> Self {
        Self {
            running: read_running_instance(),
            last_poll: Instant::now(),
            error_msg: None,
        }
    }

    fn core_binary_path() -> PathBuf {
        let root = app_root_dir();
        let ext = if cfg!(windows) { ".exe" } else { "" };

        // 1. Packaged distribution: <dist_root>/lib/hfm-server-core(.exe)
        let packaged = root.join("lib").join(format!("hfm-server-core{ext}"));
        if packaged.is_file() {
            return packaged;
        }

        // 2. Development fallback: alongside launcher binary in target/<profile>/
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let dev = dir.join(format!("hfm-server{ext}"));
            if dev.is_file() {
                return dev;
            }
        }

        packaged
    }

    fn launch_core(&mut self, daemon: bool, ctx: &egui::Context) {
        if let Some(existing) = read_running_instance() {
            self.running = Some(existing);
            self.error_msg = Some("An HFM Server process is already running.".to_string());
            return;
        }

        let core_bin = Self::core_binary_path();
        if !core_bin.is_file() {
            self.error_msg = Some(format!(
                "Core server binary not found at {}",
                core_bin.display()
            ));
            return;
        }

        let mut cmd = Command::new(&core_bin);
        cmd.current_dir(app_root_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        if daemon {
            cmd.arg("--daemon");
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        }

        match cmd.spawn() {
            Ok(_) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => {
                self.error_msg = Some(format!("Failed to start server: {e}"));
            }
        }
    }

    fn stop_running(&mut self) {
        if let Some(info) = &self.running {
            if let Err(e) = terminate_pid(info.pid) {
                self.error_msg = Some(format!("Failed to stop process {}: {e}", info.pid));
            } else {
                self.running = read_running_instance();
                self.error_msg = None;
            }
        }
    }
}

impl eframe::App for LauncherApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.last_poll.elapsed() >= Duration::from_millis(750) {
            self.running = read_running_instance();
            self.last_poll = Instant::now();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(750));

        CentralPanel::default().show(ui, |ui| {
            let max_w = 540.0_f32.min(ui.available_width());
            let side_pad = ((ui.available_width() - max_w) * 0.5).max(0.0);

            ui.horizontal(|ui| {
                ui.add_space(side_pad);
                ui.vertical(|ui| {
                    ui.set_width(max_w);
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        ui.heading("HFM Server Launcher");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (fg, bg, label) = if self.running.is_some() {
                                (STATUS_OK_FG, STATUS_OK_BG, "Process Active")
                            } else {
                                (STATUS_IDLE_FG, STATUS_IDLE_BG, "Not Running")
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

                    ui.add_space(10.0);

                    card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());

                        if let Some(info) = self.running.clone() {
                            ui.colored_label(
                                STATUS_OK_FG,
                                RichText::new("An HFM Server process is already running.").strong(),
                            );
                            ui.add_space(6.0);
                            ui.label(format!("Mode: {}", info.mode.label()));
                            ui.label(format!("Process ID: {}", info.pid));
                            ui.label(format!("Configured Port: {}", info.port));
                            ui.add_space(6.0);
                            ui.weak(
                                "Only one server instance can run at a time. Stop the existing process below before starting a new mode.",
                            );
                            ui.add_space(14.0);

                            ui.horizontal(|ui| {
                                let stop_btn = egui::Button::new(
                                    RichText::new("Shut Down Server").color(egui::Color32::WHITE),
                                )
                                .fill(ACCENT_DANGER);
                                if ui.add(stop_btn).clicked() {
                                    self.stop_running();
                                }

                                if ui.button("Close Launcher").clicked() {
                                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            });
                        } else {
                            ui.strong("Choose how to start HFM Server:");
                            ui.add_space(6.0);
                            ui.weak(
                                "• Control Panel (GUI): Opens the visual window to toggle LAN access, inspect status, and view logs.",
                            );
                            ui.weak(
                                "• Background Daemon: Runs silently in the background with no window open.",
                            );
                            ui.add_space(14.0);

                            let ctx = ui.ctx().clone();
                            ui.horizontal(|ui| {
                                let gui_btn = egui::Button::new(
                                    RichText::new("Launch Control Panel (GUI)")
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(ACCENT_PRIMARY);
                                if ui.add(gui_btn).clicked() {
                                    self.launch_core(false, &ctx);
                                }

                                if ui.button("Launch Background Daemon").clicked() {
                                    self.launch_core(true, &ctx);
                                }
                            });
                        }

                        if let Some(err) = &self.error_msg {
                            ui.add_space(10.0);
                            ui.colored_label(egui::Color32::from_rgb(252, 130, 130), err);
                        }
                    });
                });
            });
        });
    }
}

fn main() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 340.0])
            .with_min_inner_size([520.0, 310.0])
            .with_title("HFM Server Launcher"),
        ..Default::default()
    };

    eframe::run_native(
        "hfm-server-launcher",
        options,
        Box::new(|cc| {
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(LauncherApp::new()))
        }),
    )
}
