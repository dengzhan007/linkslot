mod art;
pub use art::{contain, cover, cover_trimmed, decode, decode_bytes};
pub mod assets;
mod backdrop;
pub mod cabinet;
mod canvas;
pub use canvas::{canvas, out_h, out_w, set_canvas, with_canvas, Canvas, Class};
pub use layout::{chrome, chrome_for, row_w, tall_offset, wide_card_w, Chrome};
pub mod app_cart;
pub mod arcade_filter_modal;
mod barcode;
mod battery;
mod board;
pub mod bluetooth;
#[cfg(test)]
mod cabinet_qa;
mod cart;
mod clock;
pub mod collection_style;
pub mod conflict;
pub mod controllers_page;
mod draw;
mod footer;
pub mod gba_picker;
pub mod gb_picker;
pub mod gbc_picker;
pub mod core_swap;
pub mod fc_picker;
pub mod md_picker;
pub mod sfc_picker;
pub mod swap_art;
pub mod pcb_mark;
pub mod guide;
mod hud;
mod icon;
pub mod keyboard;
mod layout;
mod link_art;
pub mod link_dialog;
pub mod link_status;
mod menu_icon;
pub mod mod_choice;
pub mod mods_menu;
pub mod navigation;
mod net_slot;
pub mod network;
pub mod notice;
pub mod ons_install;
pub mod room_panel;
pub use net_slot::{
    module_label_face, net_card_face, net_card_label_face, net_module_face, net_slot_face,
    net_slot_face_with_sticker, NetSlotSticker,
};
mod plate;
mod picker_shell;
mod polaroids;
mod power_menu;
mod quick_menu;
mod rebuild;
mod shader_panel;
pub use shader_panel::shader_panel_face;
mod refusal;
pub mod search;
pub mod service_dialog;
pub mod service_panel;
mod shelf;
mod shelf_header;
mod shell;
mod silhouette;
mod slot_chrome;
mod status_bar;
mod sticker;
pub mod switch_style;
pub mod sync_menu;
pub mod sync_overlay;
mod sync_stage;
pub mod text;
pub use text::{
    full_face_loaded, install_boot_font, install_font, install_full_font, pack_face_loaded,
};
mod theme;
mod toast;
pub mod transfer_docket;

pub use backdrop::{
    bezel_face, cabinet_wallpaper_face, collection_overlay_face, collection_plate_face, draw_backdrop,
    draw_backdrop_parallax, favorite_star_face, favorite_stars_face, shelf_backdrop_face, wallpaper_vignette_face,
    slot_plate_from_art, slot_plate_from_art_inset, wallpaper_face, CollectionKind, FAVORITE_STAR_INK_RATIO,
    SLOT_PLATE_H, SLOT_PLATE_W,
};
pub use barcode::{code39, CODE39_NARROW, CODE39_WIDE};
pub use battery::{draw_gauge, gauge_width, BOLT_PX, GAUGE_H, GAUGE_W, WALL};
pub use board::{
    board_at, board_face, board_from, board_from_for, board_size, board_units, board_zoom,
    chip_along, chip_face, chip_face_for, chip_highlight_face, chip_place, chip_shadow_face,
    core_chip, core_chip_scale, core_slot, grown, lid_at, lid_from, lid_from_for, lift_of,
    multi_core_slot, network_chip_face, network_chip_face_scaled, network_chip_face_scaled_cover,
    network_chip_face_scaled_marked, network_chip_face_scaled_unlit, network_spot, on_board,
    on_board_for, padded, rom_marking, rom_marking_face, running_badge_face, selection_caret_face,
    selection_glow_face, shelf_cart, shelf_cart_at, single_core_spot, slide_of, slide_up_for,
    socket_face, Placed, BOARD_H, BOARD_W, BOARD_X, BOARD_Y, CAVITIES, CHIP_H, CHIP_TIP, CHIP_U,
    CHIP_V, CHIP_W, HOP_LIFT, LID_TURN, NETWORK_H, NETWORK_U, NETWORK_V, NETWORK_W, ROM_H, ROM_W,
    ROM_X, ROM_Y, SFC_SLOT_PITCH, SHADOW_H, SHADOW_W, SLIDE_SHARE, SLIDE_UP, SOCKET_H, SOCKET_U,
    SOCKET_V, SOCKET_W, TRAY_CHIP_U, TRAY_CHIP_V, TRAY_PLATE_H, TRAY_PLATE_U, TRAY_PLATE_V,
    TRAY_PLATE_W, TRAY_SOCKET_U, TRAY_SOCKET_V, TURN_PAD,
};
pub use cart::{
    arcade_default_cover, cart_art_box, cart_box, cart_face, cart_face_with,
    cart_face_with_title_mode, cart_shadow, cart_shadow_for,
    clean_label, fc_label_panel, fit_front, front_size, gb_cart_shadow, gb_label_panel,
    gb_shell_of, label_colour, label_panel, label_rect, label_size, label_tags, label_text,
    labelled_cart_face, labelled_cart_face_with_sticker, labelled_cart_shadow, seated_box,
    original_shell_face,
    sync_cart_face_with_sticker, CartFace, CartSticker, LabelTitleMode, CART_H, CART_W, FC_BASE_H,
    FC_BASE_W,
    FC_CART_H, FC_CART_W, FC_LABEL_H, FC_LABEL_W, FC_LABEL_X, FC_LABEL_Y, GB_CART_H, GB_CART_W,
    GB_LABEL_H, GB_LABEL_W, GB_LABEL_X, GB_LABEL_Y, LABEL_H, LABEL_W, LABEL_X, LABEL_Y, SYNC_SHELL,
};
pub use clock::{clock_label, date_time_text, hhmm, set_clock_hint_face, ClockPicker, Field};
pub use conflict::{
    conflict_face, ConflictDirection, ConflictPage, ConflictUnitView, ConflictView,
};
pub use draw::{Draw, TexId};
pub use footer::Printed;
pub use hud::{
    badge_at, ff_badge, FfState, Hud, HudKind, LinkBadge, Millis, HUD_BAR_H, HUD_ICON_PX, HUD_INK,
    HUD_MS, LINK_HOST_INK, LINK_JOIN_INK, PLATE_H,
};
pub use icon::{badge_face, icon_box, icon_face, warm_fonts, warm_symbols_font, Badge, Icon};
pub use link_art::{
    capacity_face, link_art, port_w, LinkArt, ADAPTER_BASE_X, ADAPTER_BASE_Y, ADAPTER_H, ADAPTER_W,
    ARCS, ARROW_H, ARROW_LEFT_X, ARROW_RIGHT_X, ARROW_W, ARROW_Y, CAPACITY_H, CAPACITY_W, CLICKS_H,
    CLICKS_W, CLICKS_X, CLICKS_Y, MODE_ART_H, MODE_ART_W, PLUG_H, PLUG_TIP_X, PLUG_W, PORT_H,
    PORT_Y, ROUTER_H, ROUTER_W,
};
pub use plate::{
    arrows_hint_face, arrows_hint_width, cap_width, centred_hints, draw_hint_bar, hint_face,
    hint_face_ink, hint_quad, hint_row, hint_width, large_word_face, slot_name_face, stamp,
    status_face, title_face, vertical_arrows_hint_face, vertical_arrows_hint_width, word_face,
    word_face_ink, word_width, Hint, HintCap, UndoFace, ARROW_GAP, CAP, CAP_GAP, HINT_EDGE,
    HINT_GAP, HINT_H, LEGEND_GAP, SLOT_NAME_H, TITLE_H, TITLE_W,
};
pub use polaroids::{photo_face, PhotoFace, Polaroids, DOT, PHOTO_H, PHOTO_W};
pub use power_menu::{
    menu_face, power_card_face, power_icon_face, power_label_face, power_panel_face,
    power_title_face, PowerChoice, MENU_PAD, POWER_CARD_H, POWER_CARD_W, POWER_PANEL_H,
    POWER_PANEL_W,
};
pub use quick_menu::{
    quick_background_face, quick_card_face, quick_caret_face, quick_caret_face_state,
    quick_icon_face, quick_icon_face_at, quick_label_face, quick_label_face_state,
    quick_legend_faces, quick_number_face, quick_page_meta_face, quick_title_face,
    quick_title_text_face,
    quick_value_face, row_top, MenuIcon, QuickMenu, QuickMenuFaces, QuickRow, QuickValue,
    QUICK_CARD_H,
    quick_card_h, quick_card_w, quick_pitch, QUICK_EDGE, QUICK_PITCH, QUICK_SPLIT, QUICK_TOP,
};
pub use rebuild::{rebuild_count_face, rebuild_title_face, RebuildScreen};
pub use refusal::Refusal;
pub use search::{candidate_bar, results_face, CANDIDATE_POS};
pub use shelf::{
    cart_line, display_box, drop_to_clear, foot_y, playtime_plate, rest_y, set_shelf_slack,
    shelf_cart_foot, Shelf,
};
pub use shelf_header::{
    design_plate_face, game_title as shelf_game_title_face,
    game_title_compact as shelf_game_title_compact,
    game_title_compact_glint as shelf_game_title_compact_glint,
    game_title_glint as shelf_game_title_glint, header as shelf_header_face, legacy_header,
    title_skeleton as shelf_title_skeleton, title_skeleton_frame as shelf_title_skeleton_frame,
    SHELF_SKELETON_BASE, SHELF_SKELETON_CYCLE_MS, SHELF_SKELETON_FRAME_MS, SHELF_SKELETON_FRAMES,
    SHELF_SKELETON_GOLD, SHELF_SKELETON_PAUSE_FRAME,
    RailItem, DESIGN_PLATE_H, DESIGN_PLATE_W, HEADER_H, HEADER_W, LEGACY_HEADER_H, LEGACY_HEADER_W,
    SHELF_TITLE_COMPACT_H, SHELF_TITLE_H, shelf_title_w,
};
pub use shell::{
    gb_table_shells, gba_shell_for, lookup_order_is_exact_then_family_then_default, shell_for,
    shell_presets, table_keys, Finish, Shell, DEFAULT_SHELL, DMG_SHELL, DUAL_MODE_SHELL,
    GB_CLEAR_SHELL,
};
pub use silhouette::{gb_silhouette, silhouette, GbShell};
pub use slot_chrome::{
    draw_empty_slot, draw_empty_slot_with, draw_slot_back_layer, draw_slot_front_layer,
    draw_slot_name, draw_slot_plate, ease, edge, housing, opening, recess, slot_y, SlotChrome,
    ALERT_PX, LIP_H, MOUTH_H, MOUTH_W,
};
pub use slot_gfx::{OUT_H, OUT_W};
/// Re-exported so callers of the quick-menu builders and the integration tests
/// can name the language without depending on `slot-i18n` themselves.
pub use slot_i18n::Language;
pub use status_bar::{bt_face, draw_shelf_legend, wifi_face, StatusBar, BT_PX, STATUS_H, STATUS_MARGIN, WIFI_PX};
pub use sticker::{
    about_face, about_h, about_lines, about_thanks_face, about_w, draw_about, thanks_lines,
    AboutFields, AboutPage, AUTHOR, CONTRIBUTOR, CRAZY_SIX, FREE_USE, PROJECT_URL, PROJECT_VERSION,
    QQ_LINZHONG, TESTER, THANKS,
};
pub use sync_menu::{draw_sync_menu, sync_menu_face, SyncMenuRow, SyncMenuView};
pub use sync_overlay::{arrow_face, cloud_face, line_face, line_face_coloured, Arrow};
pub use sync_stage::{
    sync_card_face, sync_check_face, sync_head_face, sync_ring_face, sync_scan_face,
    sync_seal_face, sync_target_face, CARD_H as SYNC_CARD_H, CARD_W as SYNC_CARD_W,
    RING_PX as SYNC_RING_PX, RING_R as SYNC_RING_R,
};
pub use theme::{current as theme, set_theme};
pub use toast::{
    alarm_rect, exit_status_face, exit_status_fill, exit_status_rect, notice_face,
    small_result_face, small_status_face, toast_box, toast_face, toast_rect, Toast, ToastTone,
    EXIT_STATUS_BAR, EXIT_STATUS_H, EXIT_STATUS_W, TOAST_TOP,
};
