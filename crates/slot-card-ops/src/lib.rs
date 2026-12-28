//! Headless card operations shared by the handheld frontend (`slot`) and the
//! on-demand Web daemon (`linkslot-web`).
//!
//! Nothing in this crate may depend on UI/EGL/emulator/App types.  The few
//! image helpers that used to live in `slot-ui` (PNG `contain`/`cover`) are
//! implemented locally so the daemon does not pull the UI crate or its SVG
//! stack.

pub mod arcade_bios;
pub mod audio_rhythm;
pub mod boot_evidence;
pub mod boot_intro;
pub mod bootlogo;
pub mod build_info;
pub mod cheevos;
pub mod collection;
pub mod common_achievements;
pub mod core_paths;
pub mod diag;
pub mod epub;
pub mod gbastation;
pub mod geometry;
pub mod host_settings;
pub mod image;
pub mod led;
pub mod limits;
pub mod link_log;
pub mod link_trust;
pub mod linkcfg;
pub mod mask_window;
pub mod media_helper;
pub mod media_probe;
pub mod packs;
pub mod paths;
pub mod picture_aspect;
pub mod playtime;
pub mod program_paths;
pub mod rom_id;
pub mod root;
pub mod settings;
pub mod shot;
pub mod storage_test;
pub mod suspend;
pub mod system_update;
pub mod switch_sfx;
pub mod sync_engine;
pub mod sync_job;
pub mod tianma;
pub mod upgrade;
pub mod util;
pub mod wifi_job;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

/// Package version shared with `slot-ui::PROJECT_VERSION` (both workspace
/// members use the same `version.workspace = true`).
pub const PROJECT_VERSION: &str = env!("CARGO_PKG_VERSION");
