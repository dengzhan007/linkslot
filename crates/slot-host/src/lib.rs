//! Host-mode (TV / docked) hardware preconditions and native UI for linkSlot.
//!
//! On PaperPlane, display switching and presentation run directly on DRM/KMS
//! through `slot-gfx`; this crate provides the session lock/state bookkeeping,
//! HDMI/external-power preconditions and the native TV home UI renderer.

pub mod audio;
pub mod cli;
pub mod hw;
pub mod image;
pub mod profile;
pub mod session;
pub mod state;
pub mod ui;

/// Protocol schema understood by state.json.
pub const PROTOCOL_SCHEMA: u32 = 1;

/// Version of the embedded host-mode core.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Short git hash captured at build time (`unknown` when unavailable).
pub const GIT_HASH: &str = "embedded";
