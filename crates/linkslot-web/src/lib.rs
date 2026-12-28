//! linkSlot Web management daemon + HTTP API.

pub mod ipc;
pub mod web;

pub use slot_card_ops::{
    boot_evidence, boot_intro, bootlogo, build_info, cheevos, collection, common_achievements, diag,
    epub, gbastation, geometry, host_settings, image, led, limits, link_log, link_trust, linkcfg,
    mask_window, media_helper, media_probe, packs, paths, picture_aspect, playtime, rom_id, root, settings, shot,
    storage_test, suspend, switch_sfx, sync_engine, sync_job, system_update, tianma, upgrade, util, wifi_job,
};
pub use slot_card_ops::PROJECT_VERSION;
pub use slot_web_proto::BgmRequest;
