//! GUI overlay module.
//! Contains the UI state, bridge for commands, and the egui layout.

mod bridge;
mod state;
mod ui;

pub(crate) use bridge::{Bridge, GuiCommand};
pub(crate) use state::{AppMode, AppState, Backend, SourceTab};
pub(crate) use ui::ui;
