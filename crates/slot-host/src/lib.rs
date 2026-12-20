//! Host-mode (TV / docked) support integrated into linkSlot.
//!
//! This crate carries the H700 display-stack hand-off (sunxi disp2 / fb0 /
//! backlight / runtime state) and the native 1280x720 GBA home renderer that
//! used to ship as the standalone `linkdock` binary.  linkSlot runs it
//! in-process and presents its frames through the same EGL compositor as
//! games, so there is no separate executable or process hand-off between the
//! TV desktop and a running game.

pub mod audio;
pub mod cli;
pub mod hw;
pub mod image;
pub mod probe;
pub mod profile;
pub mod session;
pub mod state;
pub mod ui;

/// Protocol schema understood by state.json and legacy JSON probes.
pub const PROTOCOL_SCHEMA: u32 = 1;

/// Version of the embedded host-mode core.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Short git hash captured at build time (`unknown` when unavailable).
pub const GIT_HASH: &str = "embedded";