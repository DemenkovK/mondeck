//! The mondeck tray application.
//!
//! The executable is a thin shell around this library, which exists so that
//! the tests can render the interface.

#![cfg(windows)]

pub mod app;
pub mod i18n;
pub mod logger;
pub mod model;
pub mod placement;
pub mod startup;
pub mod worker;

/// Types generated from `ui/app.slint`.
pub mod ui {
    slint::include_modules!();
}
