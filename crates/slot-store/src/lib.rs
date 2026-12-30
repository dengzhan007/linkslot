pub mod arcade_dat;
pub mod arcade_link;
pub mod arcade_titles;
mod atomic;
pub mod bindings;
pub mod box_fronts;
pub mod cart_color;
pub mod cart_meta;
pub mod cart_shell;
mod cart_model;
pub mod folders;
pub mod fronts;
mod config;
mod core;
pub mod core_options;
pub mod controllers;
pub mod dpad_guard;
pub mod sync_mod;
pub mod gb;
mod gb_palette;
mod gba;
pub mod ini;
pub mod language;
pub mod pinyin;
pub mod platform_packs;
pub mod performance;
mod ring;
mod scan;
mod slot_state;
mod stamp;
mod theme;
pub mod title_search;

pub use atomic::atomic_write;
pub use bindings::{
    read_carousel, read_controls, read_shortcuts, write_carousel, write_controls, write_shortcuts,
    Binding, CarouselAction, CarouselKeys, Controls, Device, GameButton, Modifier, Shortcut,
    ShortcutKeys,
};
pub use cart_shell::{Outline, ShellChoice, ShellFinish, CART_SHELL_FILE, LABELS_SHELL_FILE};
pub use cart_model::CartModel;
pub use config::{move_config, CONFIG_DIR};
pub use core_options::{
    fc_no_sprite_limit, set_fc_no_sprite_limit, FC_NO_SPRITE_LIMIT_KEY, FILE_REL as CORE_OPTIONS_FILE,
};
pub use controllers::{
    AssignError, ControllerId, ControllerProfile, ControllerRegistry, PlayerSlot, BUILTIN_ID,
    CONTROLLERS_DIR,
};
pub use core::{
    available_options, board_options, core_for, core_for_platform, read_selected_cores, tray_alt,
    write_selected_core, write_tray_alt, Core, SELECTED_CORE_FILE, TRAY_ALT_FILE,
};
pub use folders::{relative_folder, FolderCatalog, FolderGroup};
pub use gb_palette::GbPalette;
pub use gba::{header_clean, header_code, header_title, header_title_code};
pub use language::{
    language_mtime, language_path, read_language, read_language_code, write_language, LANGUAGE_FILE,
};
pub use arcade_dat::{Catalog, Entry, Orientation};
pub use platform_packs::{active_platforms, available_platforms, PackRecord, RECORD_REL};
pub use sync_mod::{
    read_sync_mod_overrides, set_sync_mod_game_override, sync_mod_game_key, SYNC_MOD_CLOUD,
    SYNC_MOD_FILE,
};
pub use dpad_guard::{
    dpad_guard_game_override, resolve_dpad_guard, set_dpad_guard_game_override, DPAD_GUARD_FILE,
};
pub use performance::{
    effective_performance, game_key, game_override, parse_perf_csv, perf_csv, resolve_performance,
    set_game_override, PERFORMANCE_FILE,
};
pub use slot_model::{CpuPerformanceMode, Machine, MachineId, Platform};
pub use ring::{state_dir, StateEntry, StateMeta, StateRing, RING_MAX};
pub use scan::{
    initial, is_hidden, listing, ons_game_state, ons_root_script, request_rescan,
    load_boot_snapshot, rescan_requested, scan, scan_cached, scan_fast_resume, scan_quiet, sort_key,
    Cart,
    OnsGameState, StoreError,
};
pub use slot_state::{
    BgmPlayMode, Blending, DpadGuardMode,
    read_slot_state, write_slot_state, ButtonLayout, Recent, ResumeKind, Shader, SlotState,
    BGM_VOLUME_MAX, BLUE_LIGHT_MAX, BRIGHTNESS_MAX, BRIGHTNESS_MIN, FF_SPEEDS,
    FF_SPEED_DEFAULT, RECENTS_MAX, UTC_OFFSET_MAX, UTC_OFFSET_MIN, VOLUME_MAX,
};
pub use stamp::{
    civil_from_days, days_from_civil, days_in_month, format_stamp, parse_stamp, stamp_now,
};
pub use theme::{Theme, ThemePreset, THEME_FILE};

pub mod cheats;
