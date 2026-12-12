//! LinkSaveExt — the save-adjacent features LinkSave does not provide.
//!
//! It never speaks a storage protocol itself: everything save-related goes
//! through `linksave remote batch` / `linksave resolve`. The only network code
//! that will remain in this binary (once mods are ported) is the scoped HTTP
//! client for Lua mods, which never touches the save cloud.

pub mod achievements;
pub mod batch_dav;
pub mod cli;
pub mod client;
pub mod config;
pub mod error;
pub mod fsutil;
pub mod hash;
pub mod mods;
pub mod mods_cli;
pub mod output;
pub mod playtime;
pub mod report;
pub mod transport;
pub mod unit;
pub mod util;

pub use error::{LinkError, Result};

/// One resolved save unit: local paths plus cloud locations, as reported by
/// `linksave resolve --json`.
#[derive(Clone, Debug)]
pub struct Target {
    pub platform: String,
    pub emulator: String,
    pub game: String,
    pub rom_sha256: String,
    /// Local unit directory (`States/<platform>/<core>/<game>`).
    pub state_dir: std::path::PathBuf,
    /// Cloud game directory (`<platform>/<rom sha256>`).
    pub game_dir: String,
    /// Device id used for per-device playtime counters.
    pub device_id: String,
}
