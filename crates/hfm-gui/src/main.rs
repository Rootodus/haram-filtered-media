#![cfg_attr(all(windows, feature = "gui-subsystem"), windows_subsystem = "windows")]

//! Standalone `eframe` remote control panel for `hfm-server`.

mod app;
mod ipc;
mod poller;
mod process;
mod theme;
mod ui_cards;

use app::ServerApp;
use eframe::egui;
use theme::apply_theme;

fn main() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 600.0])
            .with_min_inner_size([700.0, 480.0])
            .with_title("HFM Unified Server"),
        ..Default::default()
    };

    eframe::run_native(
        "hfm-gui",
        options,
        Box::new(|cc| {
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(ServerApp::new()))
        }),
    )
}
