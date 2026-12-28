pub mod achievements;
pub mod app;
#[cfg(all(unix, not(feature = "host")))]
pub mod app_supervisor;
pub mod intro_video;
pub mod theme_pack;
pub mod arcade;
pub mod service;
pub mod audio;
pub mod bezel;
pub mod boot_mods;
pub mod boot_intro;
pub mod boot_boost;
pub mod boot_time;
pub mod bt_job;
pub mod cable;
pub mod cart_faces;
pub mod cart_transfer;
pub mod core;
pub mod core_picker;
#[cfg(unix)]
pub mod crash;
#[cfg(not(unix))]
pub mod crash {
    /// Crash handler is a Unix signal trampoline; other hosts have none.
    pub fn install() {}
}
pub mod drc;
pub mod emu;
pub mod face_builder;
pub mod font_load;
pub mod frames;
pub mod frontend;
pub mod game_search;
pub mod host_fps;
pub mod import_packs;
pub mod input;
pub mod label_cache;
pub mod latency;
pub mod link_art_builder;
pub mod link_kind;
pub mod link_host;
pub mod link_net;
pub mod link_radio;
pub mod network_time;
pub mod menu_diag;
pub mod ons;
pub mod link_screen;
pub mod link_start;
pub mod link_wifi;
pub mod link_state;
pub mod library_followup;
pub mod linkdock;
#[cfg(test)] mod packs_qa;
#[cfg(test)] mod arcade_qa;
#[cfg(test)] mod arcade_stage_qa;
#[cfg(test)] mod arcade_launch_qa;
#[cfg(test)] mod arcade_save_qa;
#[cfg(test)] mod service_qa;
pub mod persist;
pub mod prefetch;
pub mod quickboot;
pub mod resample;
pub mod rewind;
pub mod room;
mod rom_index;
pub mod screen;
pub mod session;
pub mod rom_warm;
pub mod state_writer;
pub mod thumb;
pub mod video_mode;
pub mod wallpaper;
#[cfg(feature = "web-inprocess")]
pub use linkslot_web::web;
#[cfg(not(feature = "web-inprocess"))]
#[path = "web_supervisor.rs"]
pub mod web;

pub use slot_card_ops::{
    boot_evidence, bootlogo, build_info, cheevos, collection, common_achievements, diag,
    epub, gbastation, host_settings, led, link_log, link_trust, linkcfg, media_helper, media_probe,
    packs, paths, picture_aspect, playtime, rom_id, root, settings, shot, storage_test, suspend,
    sync_engine, sync_job, system_update, tianma, upgrade, util, wifi_job,
};
pub mod wifi;
pub mod wifi_power;
