//! Windows platform layer for mondeck.
//!
//! Everything that calls the Win32 API lives here, behind safe functions, so
//! the command line tool and the tray application contain no `unsafe` code
//! for it.

#![cfg(windows)]

pub mod autostart;
pub mod clock;
pub mod ddc;
pub mod display_mode;
pub mod elevation;
pub mod hotkeys;
pub mod i2c;
pub mod instance;
pub mod locale;
pub mod process;
pub mod screen;
pub mod settings;
pub mod shell;
pub mod system;
pub mod theme;
mod util;
pub mod window;
