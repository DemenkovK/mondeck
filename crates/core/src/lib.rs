//! Platform-independent logic for mondeck: MCCS capability parsing, EDID
//! decoding, configuration, the monitor state model and the DDC engine.
//!
//! Nothing in this crate talks to hardware. Hardware access goes through the
//! [`ddc::Ddc`] and [`engine::Backend`] traits, which the platform crate
//! implements and the tests replace with the devices in [`mock`].

pub mod action;
pub mod caps;
pub mod config;
pub mod ddc;
pub mod edid;
pub mod engine;
#[cfg(test)]
mod fixtures;
pub mod hotkey;
pub mod layout;
pub mod mock;
pub mod monitor;
pub mod queue;
pub mod resolution;
pub mod state;
pub mod vcp;
pub mod worker;
