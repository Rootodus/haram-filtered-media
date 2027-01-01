//! Wire protocol definitions split by client boundary:
//! - `extension`: Browser extension (`hfm-extension`) WebSockets & model toggles
//! - `control`: Desktop control panel (`hfm-gui`) management endpoints

pub mod control;
pub mod extension;

pub use control::*;
pub use extension::*;
