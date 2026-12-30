mod common;

use common::{
    app_booting_at, app_booting_with_clock, app_playing_in, tmp_root_with_carts, Clock,
    CLOCK_IS_SET,
};
use slot::app::{App, KeyboardPurpose, Phase, WebExitChoice, WebPopup, WifiUi};
use slot::cart_transfer::TransferMode;
use slot_input::{Action, Btn};
use slot_store::{
    read_slot_state, write_carousel, write_slot_state, Binding, CarouselAction, CarouselKeys,
    Device, Platform, Recent, ResumeKind, Shader, SlotState,
};
use slot_ui::{
    Draw, Icon, QuickMenuFaces, QuickRow, QuickValue, TexId, Toast, QUICK_PITCH, QUICK_TOP,
};
use tempfile::TempDir;

fn on_carousel_with(state: SlotState) -> (TempDir, App, Clock) {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    write_slot_state(
        d.path(),
        &SlotState {
            clock_set: true,
            ..state
        },
    )
    .expect("write slot.state");
    let (a, clock) = app_booting_at(d.path(), CLOCK_IS_SET);
    assert!(
        matches!(a.phase(), Phase::Shelf),
        "not on the carousel: {:?}",
        a.phase()
    );
    (d, a, clock)
}

fn on_carousel() -> (TempDir, App, Clock) {
    on_carousel_with(SlotState::default())
}

fn press(a: &mut App, btn: Btn) {
    a.apply(Action::GbaDown(btn));
    a.apply(Action::GbaUp(btn));
}

/// A on a mapping row opens the capture panel; pressing `key` stages it, M ends
/// the capture and A confirms.  Leaves the menu on that mapping page.
fn bind_key(a: &mut App, key: Btn) {
    press(a, Btn::A);
    press(a, key);
    a.apply(Action::QuickMenu);
    press(a, Btn::A);
}

fn open_at(a: &mut App, row: QuickRow) {
    if QuickRow::CONTROL_PLATFORMS.contains(&row) || QuickRow::CONTROLS.contains(&row) {
        open_builtin_mapping(a, row);
        return;
    }
    let mut path = Vec::new();
    let mut current = row;
    while let Some(parent) = current.parent() {
        path.push(parent);
        current = parent;
    }
    path.reverse();

    // Leave whichever menu page the previous test step left open.
    while a.quick_menu().is_some() {
        a.apply(Action::GbaDown(Btn::B));
    }
    a.apply(Action::QuickMenu);
    for step in path {
        for _ in 0..step.position() {
            press(a, Btn::Down);
        }
        press(a, Btn::A);
    }
    for _ in 0..row.position() {
        press(a, Btn::Down);
    }
    assert_eq!(a.quick_menu(), Some(row), "the bar never reached {row:?}");
}

/// 设置 → 按键与手柄 → 内置手柄按键映射 (directly opens the platform list).
fn open_builtin_mapping(a: &mut App, row: QuickRow) {
    while a.quick_menu().is_some() {
        a.apply(Action::GbaDown(Btn::B));
    }
    a.apply(Action::QuickMenu);
    for _ in 0..QuickRow::ButtonSettings.position() {
        press(a, Btn::Down);
    }
    press(a, Btn::A); // enter 按键与手柄
    press(a, Btn::A); // 内置手柄按键映射 -> platform list
    if QuickRow::CONTROL_PLATFORMS.contains(&row) {
        for _ in 0..row.position() {
            press(a, Btn::Down);
        }
        assert_eq!(a.quick_menu(), Some(row), "the bar never reached {row:?}");
        return;
    }
    press(a, Btn::A); // default platform -> mapping rows
    for _ in 0..row.position() {
        press(a, Btn::Down);
    }
    assert_eq!(a.quick_menu(), Some(row), "the bar never reached {row:?}");
}

#[test]
fn the_screen_page_no_longer_shows_a_theme_row() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Screen);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayPanel));
    // 画面 now holds 屏幕与亮度 / 画面效果 / 遮罩 (+ 竖屏方向 only with an
    // arcade pack).  The old 主题 row must not come back.
    for _ in 0..6 {
        assert_ne!(a.quick_menu(), Some(QuickRow::Theme));
        press(&mut a, Btn::Down);
    }
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayPanel));
}

#[test]
fn cart_transfer_opens_the_matching_choices() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::CartTransfer);
    press(&mut a, Btn::A);

    let (title, rows, _) = a.utility_text().expect("no transfer menu");
    assert_eq!(title, "卡带传输模式");
    assert_eq!(
        rows,
        vec!["创建匹配", "加入匹配", "返回"]
    );
    press(&mut a, Btn::B);
    assert!(a.utility_text().is_none(), "B left the transfer menu open");
}

#[test]
fn the_transfer_room_names_the_side_while_matching() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::CartTransfer);
    press(&mut a, Btn::A);
    press(&mut a, Btn::A); // 创建匹配
    let (title, _, _) = a.utility_text().expect("no host matching panel");
    assert_eq!(title, "卡带传输模式 · 主机");
    press(&mut a, Btn::B);

    open_at(&mut a, QuickRow::CartTransfer);
    press(&mut a, Btn::A);
    press(&mut a, Btn::Down); // 加入匹配
    press(&mut a, Btn::A);
    let (title, _, _) = a.utility_text().expect("no joiner matching panel");
    assert_eq!(title, "卡带传输模式 · 副机");
    press(&mut a, Btn::B);
}

#[test]
fn y_opens_the_transfer_content_panel() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::CartTransfer);
    press(&mut a, Btn::A);

    press(&mut a, Btn::Y);
    let (title, _, selected) = a.utility_text().expect("no content panel");
    assert_eq!(title, "传输内容");
    assert_eq!(selected, 0, "the cursor did not start on 仅卡带");
    assert_eq!(a.transfer_content_menu(), Some(0));

    press(&mut a, Btn::Down);
    assert_eq!(a.transfer_content_menu(), Some(1));
    press(&mut a, Btn::A);

    assert!(a.transfer_content_menu().is_none(), "A left the panel open");
    assert_eq!(a.transfer_content(), TransferMode::SaveOnly);
    let (title, _, _) = a.utility_text().expect("not back on the transfer menu");
    assert_eq!(title, "卡带传输模式");
}

#[test]
fn the_content_choice_is_written_to_slot_state() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::CartTransfer);
    press(&mut a, Btn::A);
    press(&mut a, Btn::Y);
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Down);
    press(&mut a, Btn::A);

    assert_eq!(a.transfer_content(), TransferMode::All);
    assert_eq!(read_slot_state(d.path()).transfer_content, 2);
}

#[test]
fn y_is_ignored_while_matching() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::CartTransfer);
    press(&mut a, Btn::A);
    press(&mut a, Btn::A); // 创建匹配: the room is matching, not on the shelf

    press(&mut a, Btn::Y);
    assert!(
        a.transfer_content_menu().is_none(),
        "Y opened the content panel while matching"
    );
}

#[test]
fn the_content_panel_closes_without_changing_the_choice() {
    let (_d, mut a, _) = on_carousel();
    let before = a.transfer_content();
    open_at(&mut a, QuickRow::CartTransfer);
    press(&mut a, Btn::A);
    press(&mut a, Btn::Y);
    press(&mut a, Btn::Down);
    press(&mut a, Btn::B);

    assert!(a.transfer_content_menu().is_none(), "B left the panel open");
    assert_eq!(a.transfer_content(), before);
}

#[test]
fn the_hotspot_band_page_writes_the_compatible_choice() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Network);
    press(&mut a, Btn::A);
    for _ in 0..6 {
        press(&mut a, Btn::Down);
    }
    assert_eq!(a.quick_menu(), Some(QuickRow::LinkTransfer));
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::CartTransfer));
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::HotspotBand));
    press(&mut a, Btn::A);
    let (title, _, _) = a.utility_text().expect("band panel did not open");
    assert_eq!(title, "热点频段");
    press(&mut a, Btn::Down);
    press(&mut a, Btn::A);
    assert!(a.utility_text().is_none(), "band panel stayed open");
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/link_band.txt")).unwrap();
    assert_eq!(text.trim(), "2.4g");
}

#[test]
fn menu_opens_the_quick_menu_with_its_top_row_selected_every_time() {
    let (_d, mut a, _) = on_carousel();
    a.apply(Action::QuickMenu);
    assert_eq!(a.quick_menu(), Some(QuickRow::MAIN[0]));
    press(&mut a, Btn::Down);
    a.apply(Action::QuickMenu);
    a.apply(Action::QuickMenu);
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::MAIN[0]),
        "the menu opened where it was last left"
    );
}

#[test]
fn menu_or_b_closes_it_back_onto_the_carousel_where_you_were() {
    for close in [Action::QuickMenu, Action::GbaDown(Btn::B)] {
        let (_d, mut a, _) = on_carousel();
        press(&mut a, Btn::Right);
        assert_eq!(
            a.selected_stem(),
            Some("Fusion"),
            "the carousel never moved"
        );
        a.apply(Action::QuickMenu);
        a.apply(close);
        assert!(
            matches!(a.phase(), Phase::Shelf),
            "{close:?} left {:?}",
            a.phase()
        );
        assert_eq!(a.selected_stem(), Some("Fusion"), "{close:?} lost the cart");
    }
}

#[test]
fn the_quick_menu_is_only_on_the_carousel() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    let mut a = app_playing_in(d.path(), "Emerald");
    a.apply(Action::QuickMenu);
    assert!(
        matches!(a.phase(), Phase::Playing { .. }),
        "MENU raised the quick menu over a game: {:?}",
        a.phase()
    );
    assert_eq!(a.quick_menu(), None);
}

#[test]
fn up_and_down_move_the_bar_and_wrap_at_the_ends() {
    let (_d, mut a, _) = on_carousel();
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::Up);
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::SystemSettings),
        "up from the top did not wrap to the bottom"
    );
    for want in [
        QuickRow::Screen,
        QuickRow::Shelf,
        QuickRow::Game,
        QuickRow::ButtonSettings,
        QuickRow::Network,
        QuickRow::SystemSettings,
        QuickRow::Screen,
    ] {
        press(&mut a, Btn::Down);
        assert_eq!(a.quick_menu(), Some(want));
    }
}

#[test]
fn fast_forward_steps_through_its_speeds_wraps_at_both_ends_and_saves_each_one() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::FastForward);
    for (btn, want) in [
        (Btn::Left, 4),
        (Btn::Left, 3),
        (Btn::Left, 2),
        (Btn::Left, 0),
        (Btn::Left, 6),
        (Btn::Right, 0),
        (Btn::Right, 2),
        (Btn::Right, 3),
        (Btn::Right, 4),
        (Btn::Right, 6),
        (Btn::Right, 0),
        (Btn::Right, 2),
    ] {
        press(&mut a, btn);
        assert_eq!(a.ff_speed(), want, "{btn:?} wanted {want}");
        assert_eq!(read_slot_state(d.path()).ff_speed, want, "not on the card");
        assert_eq!(
            a.quick_value(QuickRow::FastForward),
            QuickValue::speed(want)
        );
    }
}

#[test]
fn rumble_and_fast_forward_sound_flip_on_either_arrow_and_save() {
    let (d, mut a, _) = on_carousel();
    let card = |d: &TempDir| {
        let s = read_slot_state(d.path());
        (s.ff_sound, s.rumble)
    };
    open_at(&mut a, QuickRow::FastForwardSound);
    press(&mut a, Btn::Left);
    assert_eq!(card(&d), (true, true));
    assert_eq!(
        a.quick_value(QuickRow::FastForwardSound),
        Some(QuickValue::On)
    );
    press(&mut a, Btn::Right);
    assert_eq!(card(&d), (false, true));
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Right);
    assert_eq!(card(&d), (false, false));
    assert!(!a.rumble_enabled());
    assert_eq!(a.quick_value(QuickRow::Rumble), Some(QuickValue::Off));
    press(&mut a, Btn::Left);
    assert_eq!(card(&d), (false, true));
}

#[test]
fn colour_correction_flips_on_either_arrow_and_saves() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ColourCorrection);
    assert!(
        !a.colour_correction(),
        "the row did not open on the default, which is off"
    );
    assert_eq!(
        a.quick_value(QuickRow::ColourCorrection),
        Some(QuickValue::Off)
    );
    for (btn, want) in [
        (Btn::Right, true),
        (Btn::Left, false),
        (Btn::Left, true),
        (Btn::Right, false),
    ] {
        press(&mut a, btn);
        assert_eq!(a.colour_correction(), want, "{btn:?}");
        assert_eq!(
            read_slot_state(d.path()).colour_correction,
            want,
            "{btn:?} never reached the card"
        );
        assert_eq!(
            a.quick_value(QuickRow::ColourCorrection),
            Some(QuickValue::flag(want))
        );
    }
}

#[test]
fn each_platform_load_switch_is_independent() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::LoadGb);
    // A fresh card has no per-platform switch: every machine follows the
    // default, so the row prints 默认.
    assert_eq!(a.quick_value(QuickRow::LoadGb), Some(QuickValue::Follow));
    assert!(read_slot_state(d.path()).resume(Platform::Gb, ResumeKind::Load));

    // 默认 -> 开
    press(&mut a, Btn::Right);
    let state = read_slot_state(d.path());
    assert_eq!(
        state.resume_override(Platform::Gb, ResumeKind::Load),
        Some(true)
    );
    assert_eq!(
        state.resume_override(Platform::Gba, ResumeKind::Load),
        None,
        "GBA got coupled"
    );
    assert_eq!(
        state.resume_override(Platform::Gbc, ResumeKind::Load),
        None,
        "GBC got coupled"
    );
    assert_eq!(
        state.resume_override(Platform::Gb, ResumeKind::Save),
        None,
        "the save switch got coupled to the load switch"
    );
    assert_eq!(a.quick_value(QuickRow::LoadGb), Some(QuickValue::On));

    // 开 -> 关 -> 默认 (the third step rejoins the default).
    press(&mut a, Btn::Right);
    assert_eq!(a.quick_value(QuickRow::LoadGb), Some(QuickValue::Off));
    press(&mut a, Btn::Right);
    assert_eq!(a.quick_value(QuickRow::LoadGb), Some(QuickValue::Follow));
    // Either arrow advances the same three-stop cycle.
    press(&mut a, Btn::Left);
    assert_eq!(a.quick_value(QuickRow::LoadGb), Some(QuickValue::On));
}

#[test]
fn the_two_defaults_drive_the_platforms_that_follow_them() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::DefaultLoad);
    assert_eq!(a.quick_value(QuickRow::DefaultLoad), Some(QuickValue::On));
    press(&mut a, Btn::Right);
    assert_eq!(a.quick_value(QuickRow::DefaultLoad), Some(QuickValue::Off));
    let state = read_slot_state(d.path());
    assert!(!state.resume_load_default, "the default was not saved");
    assert!(
        !state.resume(Platform::Gbc, ResumeKind::Load),
        "a following platform did not move with the default"
    );
    assert!(
        !state.resume(Platform::Fc, ResumeKind::Load),
        "the machine with no rows of its own must follow the default"
    );

    // An explicit switch wins over the default.
    open_at(&mut a, QuickRow::LoadGbc);
    press(&mut a, Btn::Right);
    assert_eq!(a.quick_value(QuickRow::LoadGbc), Some(QuickValue::On));
    let state = read_slot_state(d.path());
    assert!(state.resume(Platform::Gbc, ResumeKind::Load));
    assert!(!state.resume(Platform::Gb, ResumeKind::Load));

    // The save default is its own row.
    open_at(&mut a, QuickRow::DefaultSave);
    press(&mut a, Btn::Right);
    assert_eq!(a.quick_value(QuickRow::DefaultSave), Some(QuickValue::Off));
    assert!(!read_slot_state(d.path()).resume(Platform::Gb, ResumeKind::Save));
}

#[test]
fn the_save_page_returns_to_the_game_page() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::SaveGbc);
    // A fresh card has no switch of its own: it follows the default.
    assert_eq!(a.quick_value(QuickRow::SaveGbc), Some(QuickValue::Follow));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::SavePlatformGbc));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::SavePlatforms));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::SaveSettings));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Game));
}

#[test]
fn brightness_and_blue_light_rows_change_and_save() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Brightness);
    let before = read_slot_state(d.path()).brightness;
    press(&mut a, Btn::Right);
    assert_eq!(read_slot_state(d.path()).brightness, before + 1);
    assert_eq!(
        a.quick_value(QuickRow::Brightness),
        Some(QuickValue::level(before + 1))
    );
    press(&mut a, Btn::Left);
    assert_eq!(read_slot_state(d.path()).brightness, before);

    open_at(&mut a, QuickRow::BlueLight);
    let before = read_slot_state(d.path()).blue_light;
    press(&mut a, Btn::Right);
    assert_eq!(read_slot_state(d.path()).blue_light, before + 1);
    assert_eq!(
        a.quick_value(QuickRow::BlueLight),
        Some(QuickValue::level(before + 1))
    );
}

#[test]
fn shelf_key_rows_change_and_write_the_carousel_config() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ShelfPrev);
    assert_eq!(
        a.quick_value(QuickRow::ShelfPrev),
        Some(QuickValue::Control(slot_store::Device::L1))
    );
    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::ShelfPrev),
        Some(QuickValue::Control(slot_store::Device::R1))
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/carousel.txt")).unwrap();
    assert!(text.contains("previous_shelf="), "{text}");
}

/// The 主界面按键 page lists the L2 jump to the Favorites rack next to L1 / R1 /
/// R2, and moving it writes the same `carousel.txt`.
#[test]
fn the_shelf_key_page_also_lists_the_l2_favourites_jump() {
    let (d, mut a, _) = on_carousel();
    assert_eq!(
        a.quick_value(QuickRow::ShelfJump),
        Some(QuickValue::Control(slot_store::Device::L2)),
        "the L2 favourites jump is missing from 主界面按键"
    );
    assert_eq!(QuickRow::ShelfJump.page(), &QuickRow::SHELF_KEYS[..]);

    open_at(&mut a, QuickRow::ShelfJump);
    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::ShelfJump),
        Some(QuickValue::Control(slot_store::Device::R2))
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/carousel.txt")).unwrap();
    assert!(text.contains("favorites=r2\n"), "{text}");
}

#[test]
fn remapping_shelf_keys_turns_off_the_old_default_actions() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    write_slot_state(
        d.path(),
        &SlotState {
            clock_set: true,
            ..SlotState::default()
        },
    )
    .expect("write slot.state");
    let mut keys = CarouselKeys::default();
    keys.set(CarouselAction::PreviousShelf, Binding::plain(Device::A));
    keys.set(CarouselAction::NextShelf, Binding::plain(Device::B));
    keys.set(CarouselAction::Favorite, Binding::plain(Device::X));
    keys.set(CarouselAction::Favorites, Binding::plain(Device::Y));
    write_carousel(d.path(), &keys).expect("write carousel.txt");
    let (mut a, _) = app_booting_at(d.path(), CLOCK_IS_SET);
    let stem = a.selected_stem().expect("selected cart").to_string();

    // Old default Favorite (physical R2 -> FfStart) must not toggle after the
    // Favorite row was moved to X.
    a.apply(Action::FfStart);
    assert!(
        !read_slot_state(d.path())
            .favorites
            .iter()
            .any(|f| f.stem == stem),
        "old R2 still toggled Favorite after Favorite moved to X"
    );
    a.apply(Action::GbaDown(Btn::X));
    assert!(
        read_slot_state(d.path())
            .favorites
            .iter()
            .any(|f| f.stem == stem),
        "new Favorite key X did not toggle"
    );
}

/// A per-platform row must only move that platform's map: the fallback map and
/// the other machines keep their own bindings.
#[test]
fn a_platform_mapping_only_moves_that_platform() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ControlPlatformGba);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::ControlUp));

    let fallback_before = {
        // The default page shows the fallback map.
        open_at(&mut a, QuickRow::ControlPlatformDefault);
        press(&mut a, Btn::A);
        a.quick_value(QuickRow::ControlUp)
    };
    open_at(&mut a, QuickRow::ControlPlatformGba);
    press(&mut a, Btn::A);
    bind_key(&mut a, Btn::Down);
    let gba_after = a.quick_value(QuickRow::ControlUp);
    assert_ne!(
        gba_after, fallback_before,
        "the GBA row did not move"
    );

    // The fallback page still shows the old value...
    open_at(&mut a, QuickRow::ControlPlatformDefault);
    press(&mut a, Btn::A);
    assert_eq!(
        a.quick_value(QuickRow::ControlUp),
        fallback_before,
        "editing GBA changed the fallback map"
    );
    // ...and the file keeps the GBA section.
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/controls.txt")).unwrap();
    assert!(text.contains("[GBA]"), "the per-platform section is missing:\n{text}");
}

/// Setting a shortcut stages the key and only writes it after M + A.  This is
/// what keeps a stray START from becoming the save-state shortcut: press A on
/// 保存状态, tap START, and nothing is saved or written yet.
#[test]
fn a_shortcut_capture_waits_for_the_confirm_panel() {
    let (d, mut a, _) = on_carousel();
    let before = a.quick_value(QuickRow::ShortcutSaveState);
    assert_ne!(
        before,
        Some(QuickValue::PlainShortcut(slot_store::Device::Start)),
        "the default save-state chord is already START"
    );

    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::A); // open the capture panel
    press(&mut a, Btn::Start); // stage START

    // Nothing written yet, and the row still shows the old chord.
    let path = d.path().join("linkSlot/Config/shortcuts.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        !text.contains("save_state=start"),
        "the capture wrote the shortcut before confirming:\n{text}"
    );

    // M then A confirms it.
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::A);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::PlainShortcut(slot_store::Device::Start))
    );
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(text.contains("save_state=start"), "{text}");

    // And B in the confirm panel leaves the old chord alone.
    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::A);
    press(&mut a, Btn::X);
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::B);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::PlainShortcut(slot_store::Device::Start)),
        "B in the confirm panel wrote the staged key"
    );
}

/// 「快捷键一览」读的是当前映射，不是出厂表：把保存状态改成 START 之后，
/// 这一页必须跟着换，旧组合不能再出现。
#[test]
fn the_help_page_follows_a_remapped_shortcut() {
    let (_d, mut a, _) = on_carousel();

    open_at(&mut a, QuickRow::Shortcuts);
    press(&mut a, Btn::A);
    let (title, rows, _) = a.utility_text().expect("the help page did not open");
    assert_eq!(title, "快捷键一览");
    assert!(
        rows.iter().any(|row| row.contains("即时存档：SEL+R1")),
        "the default save-state chord is missing: {rows:?}"
    );
    // 主界面那两行也是实时值（默认 L1/R1 切架）。
    assert!(
        rows.iter().any(|row| row.contains("L1 / R1 切换卡带架")),
        "the default shelf keys are missing: {rows:?}"
    );
    a.apply(Action::GbaDown(Btn::B));

    open_at(&mut a, QuickRow::ShortcutSaveState);
    bind_key(&mut a, Btn::Start);

    open_at(&mut a, QuickRow::Shortcuts);
    press(&mut a, Btn::A);
    let (_, rows, _) = a.utility_text().expect("the help page did not open");
    assert!(
        rows.iter().any(|row| row.contains("即时存档：START")),
        "the help page still shows the factory chord: {rows:?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("SEL+R1")),
        "the old chord is still on the page: {rows:?}"
    );
}

/// 恢复默认按键: the machine page drops its own map and follows the fallback
/// again, and the machine list says so before and after.
#[test]
fn the_reset_row_drops_a_machines_own_key_map() {
    let (d, mut a, _) = on_carousel();
    // The list starts on "默认" for a machine without a map of its own.
    assert_eq!(
        a.quick_value(QuickRow::ControlPlatformGba),
        Some(QuickValue::Follow),
        "a fresh GBA is not marked as following the default map"
    );

    // Give GBA its own map.
    open_at(&mut a, QuickRow::ControlPlatformGba);
    press(&mut a, Btn::A);
    bind_key(&mut a, Btn::Down);
    let tuned = a.quick_value(QuickRow::ControlUp);
    open_at(&mut a, QuickRow::ControlPlatformGba);
    assert_eq!(
        a.quick_value(QuickRow::ControlPlatformGba),
        Some(QuickValue::Tuned),
        "the GBA row does not say it was adjusted"
    );

    // Reset it from that machine's mapping page: enter it, then walk down to
    // the reset row (open_at would re-enter through the default page).
    open_at(&mut a, QuickRow::ControlPlatformGba);
    press(&mut a, Btn::A);
    for _ in 0..QuickRow::ControlReset.position() {
        press(&mut a, Btn::Down);
    }
    assert_eq!(a.quick_menu(), Some(QuickRow::ControlReset));
    press(&mut a, Btn::A);

    assert_eq!(
        a.quick_value(QuickRow::ControlPlatformGba),
        Some(QuickValue::Follow),
        "the reset did not put GBA back on the default map"
    );
    open_at(&mut a, QuickRow::ControlPlatformGba);
    press(&mut a, Btn::A);
    assert_ne!(
        a.quick_value(QuickRow::ControlUp),
        tuned,
        "the GBA mapping kept the adjusted row"
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/controls.txt")).unwrap();
    assert!(
        !text.contains("[GBA]"),
        "the reset left the GBA section behind:\n{text}"
    );
}

#[test]
fn shortcut_rows_cycle_the_select_chord_and_write_the_shortcut_config() {
    let (d, mut a, _) = on_carousel();
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::R1)),
        "the menu did not open on the default Select chord"
    );
    assert_eq!(
        a.quick_value(QuickRow::ShortcutFastForward),
        Some(QuickValue::PlainShortcut(slot_store::Device::R2)),
        "a plain-button shortcut was not shown as a plain key"
    );

    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::L2))
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt"))
        .expect("the row did not write linkSlot/Config/shortcuts.txt");
    assert!(text.contains("save_state=select+l2\n"), "{text}");
    assert!(
        text.contains("fast_forward=r2\n"),
        "the untouched shortcuts were not written: {text}"
    );
    assert_eq!(text.lines().count(), slot_store::Shortcut::ALL.len());
    assert!(
        a.take_shortcut_reload(),
        "the running session was not told to reload the shortcut file"
    );

    // A reboot reads the remapped chord back from the card.
    let (mut b, _) = app_booting_at(d.path(), CLOCK_IS_SET);
    assert_eq!(
        b.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::L2))
    );
    open_at(&mut b, QuickRow::ShortcutSaveState);
    press(&mut b, Btn::Left);
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("save_state=select+r1\n"), "{text}");
}

#[test]
fn game_button_rows_remap_the_in_game_controls() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ControlPlatformDefault);
    press(&mut a, Btn::A);
    // 机种 → the fallback mapping page.
    assert_eq!(a.quick_menu(), Some(QuickRow::ControlUp));
    assert_eq!(
        a.quick_value(QuickRow::ControlUp),
        Some(QuickValue::Control(slot_store::Device::Up))
    );
    // A opens the capture panel; the pressed key becomes the binding once M ends
    // the capture and A confirms it.
    bind_key(&mut a, Btn::Down);
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::ControlUp),
        "the confirm did not return to the mapping page"
    );
    assert_eq!(
        a.quick_value(QuickRow::ControlUp),
        Some(QuickValue::Control(slot_store::Device::Down))
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/controls.txt")).unwrap();
    assert!(text.contains("up=down\n"), "{text}");
    assert_eq!(a.toast(), Some(Toast::Duplicate));
    assert!(a.take_controls_reload());
}

/// The capture panel names the row, stages the key the player presses and the
/// confirm panel spells the pair out before anything is written.
#[test]
fn the_capture_and_confirm_panels_say_what_will_be_set() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ControlPlatformDefault);
    press(&mut a, Btn::A);
    press(&mut a, Btn::A);
    let (title, rows, _) = a.utility_text().expect("no capture panel");
    assert!(title.contains('上'), "the panel does not name the row: {title}");
    assert!(rows.iter().any(|row| row.contains("还没有")), "{rows:?}");

    press(&mut a, Btn::Y);
    let (_, rows, _) = a.utility_text().expect("capture panel closed");
    assert!(
        rows.iter().any(|row| row.contains('Y')),
        "the panel does not show the picked key: {rows:?}"
    );

    a.apply(Action::QuickMenu);
    let (title, rows, _) = a.utility_text().expect("no confirm panel");
    assert!(title.contains('Y'), "the confirm does not name the key: {title}");
    assert!(
        rows.iter().any(|row| row.contains("确认")),
        "the confirm panel has no confirm row: {rows:?}"
    );
}

/// The confirm panel is a real two-row choice: Up/Down move the highlight and A
/// runs whichever row is lit, so picking 取消 needs no B.
#[test]
fn the_confirm_panel_navigates_and_runs_the_selected_row() {
    // The panel's third tuple field is the highlighted row.
    fn panel_row(a: &App) -> Option<usize> {
        a.utility_text().map(|(_, _, index)| index)
    }

    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ControlPlatformDefault);
    press(&mut a, Btn::A);
    let before = a.quick_value(QuickRow::ControlUp);

    // Capture Down, end with M: the confirm panel opens on 确认设置.
    press(&mut a, Btn::A);
    press(&mut a, Btn::Down);
    a.apply(Action::QuickMenu);
    assert_eq!(panel_row(&a), Some(0), "the confirm panel opened off the first row");

    // Down highlights 取消 and A then throws the capture away.
    press(&mut a, Btn::Down);
    assert_eq!(panel_row(&a), Some(1), "Down did not move the highlight");
    press(&mut a, Btn::A);
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::ControlUp),
        "A did not close the panel"
    );
    assert_eq!(
        a.quick_value(QuickRow::ControlUp),
        before,
        "取消 still wrote the key"
    );

    // Up walks back to 确认设置 and A writes it.
    press(&mut a, Btn::A);
    press(&mut a, Btn::Down);
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Up);
    assert_eq!(panel_row(&a), Some(0), "Up did not move the highlight back");
    press(&mut a, Btn::A);
    assert_ne!(
        a.quick_value(QuickRow::ControlUp),
        before,
        "确认设置 did not write the key"
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/controls.txt")).unwrap();
    assert!(text.contains("up=down\n"), "{text}");
}

/// Holding one key and tapping another captures a chord for that game button.
#[test]
fn holding_one_key_and_tapping_another_captures_a_chord() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ControlPlatformDefault);
    press(&mut a, Btn::A); // enter the mapping page
    assert_eq!(a.quick_menu(), Some(QuickRow::ControlUp));

    // A opens the capture panel; X is still held when B is tapped.
    press(&mut a, Btn::A);
    a.apply(Action::GbaDown(Btn::X));
    press(&mut a, Btn::B);
    a.apply(Action::GbaUp(Btn::X));

    // The panel names the pair.
    let (_, rows, _) = a.utility_text().expect("no capture panel");
    assert!(
        rows.iter().any(|row| row.contains("X+B")),
        "the capture panel does not show the chord: {rows:?}"
    );

    // M then A writes it.
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::A);
    assert_eq!(
        a.control_chord_text(QuickRow::ControlUp),
        Some("X+B".to_string()),
        "the row does not carry the chord"
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/controls.txt")).unwrap();
    assert!(text.contains("up=x+b\n"), "{text}");
}

/// B in the confirm panel throws the captured key away and still goes back to
/// the page.
#[test]
fn cancelling_the_confirm_panel_keeps_the_old_binding() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ControlPlatformDefault);
    press(&mut a, Btn::A);
    let before = a.quick_value(QuickRow::ControlUp);
    press(&mut a, Btn::A); // open the capture panel
    press(&mut a, Btn::Down); // stage Down
    a.apply(Action::QuickMenu); // M -> confirm
    press(&mut a, Btn::B); // B -> back without writing
    assert_eq!(a.quick_menu(), Some(QuickRow::ControlUp));
    assert_eq!(a.quick_value(QuickRow::ControlUp), before, "B wrote the binding");
    // Nothing was written to the card either.
    let path = d.path().join("linkSlot/Config/controls.txt");
    if let Ok(text) = std::fs::read_to_string(&path) {
        assert!(!text.contains("up=down"), "{text}");
    }
}

/// 竖屏方向 only shows on 画面 once an arcade pack is installed.
fn install_arcade_pack(root: &std::path::Path) {
    let write = |rel: &str, bytes: &[u8]| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    write("System/linkSlot/cores/fbneo/fbneo_libretro.so", b"\x7fELF fake fbneo");
    write(
        "linkSlot/Config/packs/installed.json",
        br#"[{"id":"arcade-neogeo","kind":"platform","name":"Arcade","version":"1.0.0",
             "installed_at":1700000000,"platforms":["arcade"],"cores":["fbneo"],"files":[]}]"#,
    );
}

/// 竖屏方向: Left/Right (and A) toggle the TATE turn and it is saved.
#[test]
fn the_portrait_turn_row_toggles_and_persists() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    install_arcade_pack(d.path());
    write_slot_state(
        d.path(),
        &SlotState {
            clock_set: true,
            shelf: Some("gba".into()),
            ..SlotState::default()
        },
    )
    .unwrap();
    let (mut a, _) = app_booting_at(d.path(), CLOCK_IS_SET);
    assert!(
        matches!(a.phase(), Phase::Shelf),
        "pinned GBA shelf did not open: {:?}",
        a.phase()
    );
    open_at(&mut a, QuickRow::TateFlip);
    assert_eq!(a.quick_value(QuickRow::TateFlip), Some(QuickValue::TateCw));
    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::TateFlip),
        Some(QuickValue::TateFlipped),
        "Right did not flip the portrait turn"
    );
    assert!(a.tate_flip());
    let state = std::fs::read_to_string(d.path().join("linkSlot/Config/slot.state")).unwrap();
    assert!(state.contains("tate_flip=1"), "{state}");
    press(&mut a, Btn::A);
    assert_eq!(a.quick_value(QuickRow::TateFlip), Some(QuickValue::TateCw));
    assert!(!a.tate_flip());
}

/// Without an arcade pack the row is hidden and skipped by both arrows.
#[test]
fn the_portrait_turn_row_hides_without_an_arcade_pack() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Screen);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayPanel));
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayEffects));
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::Masks));
    press(&mut a, Btn::Down);
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::DisplayPanel),
        "竖屏方向 must be skipped without an arcade pack"
    );
    press(&mut a, Btn::Up);
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::Masks),
        "Up must skip 竖屏方向 too"
    );
}

#[test]
fn boot_restores_the_last_shelf_and_cart() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    write_slot_state(
        d.path(),
        &SlotState {
            clock_set: true,
            shelf: Some("gba".into()),
            shelf_cart: Some(Recent {
                platform: slot_store::Platform::Gba,
                stem: "Fusion".into(),
            }),
            ..SlotState::default()
        },
    )
    .unwrap();
    let (a, _) = app_booting_at(d.path(), CLOCK_IS_SET);
    assert_eq!(a.selected_stem(), Some("Fusion"));
}

#[test]
fn recents_visibility_and_favorite_toggle_are_persisted() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Recents);
    assert!(!read_slot_state(d.path()).show_recents);
    press(&mut a, Btn::Right);
    assert!(read_slot_state(d.path()).show_recents);
    assert_eq!(
        a.quick_value(QuickRow::Recents),
        Some(QuickValue::On)
    );

    press(&mut a, Btn::B);
    press(&mut a, Btn::B);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert!(!read_slot_state(d.path()).favorites.iter().any(|f| f.stem == a.selected_stem().unwrap()));
    a.apply(Action::FfStart);
    let starred = read_slot_state(d.path());
    assert!(starred.favorites.iter().any(|f| f.stem == a.selected_stem().unwrap()));
    a.apply(Action::FfStart);
    assert!(!read_slot_state(d.path()).favorites.iter().any(|f| f.stem == a.selected_stem().unwrap()));
}

#[test]
fn the_game_page_flips_turbo_and_rewind_and_saves_each() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Rewind);
    let card = |d: &TempDir| {
        let s = read_slot_state(d.path());
        (s.any_turbo(), s.rewind)
    };
    assert_eq!(card(&d), (false, true));
    assert!(!a.turbo_for(Platform::Gba), "turbo is on by default");
    press(&mut a, Btn::Right);
    assert_eq!(card(&d), (false, false));
    assert!(!a.may_rewind(), "rewind still offered with it off");

    // Turbo lives one page deeper now: 按键 → 连发 → 机种.
    open_at(&mut a, QuickRow::Turbo);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::TurboGba));
    press(&mut a, Btn::Right);
    assert_eq!(card(&d), (true, false));
    assert!(a.turbo_for(Platform::Gba));
    assert_eq!(a.quick_value(QuickRow::TurboGba), Some(QuickValue::On));

    // 每台机器一行，打开 GBA 不会顺手打开 GB / GBC / FC。
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Right);
    assert_eq!(a.quick_value(QuickRow::TurboGb), Some(QuickValue::On));
    assert!(a.turbo_for(Platform::Gb));
    assert!(!a.turbo_for(Platform::Gbc));
    assert!(!a.turbo_for(Platform::Fc));
    let saved = read_slot_state(d.path());
    assert!(
        saved.turbo_platform.keys().any(|id| id.as_str() == "GBA")
            && saved.turbo_platform.keys().any(|id| id.as_str() == "GB"),
        "{saved:?}"
    );

    press(&mut a, Btn::Left);
    assert!(!a.turbo_for(Platform::Gb));
    press(&mut a, Btn::Up);
    press(&mut a, Btn::Left);
    assert_eq!(card(&d), (false, false));
    assert_eq!(a.quick_menu(), Some(QuickRow::TurboGba));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Turbo));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::ButtonSettings));
}

#[test]
fn screen_opens_a_page_of_its_own_and_b_comes_back_to_it() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Screen);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayPanel));
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::Brightness));
    for want in [QuickRow::BlueLight, QuickRow::Brightness] {
        press(&mut a, Btn::Down);
        assert_eq!(
            a.quick_menu(),
            Some(want),
            "the panel page did not wrap on itself"
        );
    }
    // The chain goes back one level at a time: panel -> 画面 -> the shelf.
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayPanel));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Screen));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), None);

    // And the effects page keeps the four shader rows together.
    open_at(&mut a, QuickRow::Screen);
    press(&mut a, Btn::A);
    press(&mut a, Btn::Down);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::GbaShader));
    for want in [
        QuickRow::GbShader,
        QuickRow::GbPalettes,
        QuickRow::ColourCorrection,
        QuickRow::GbaShader,
    ] {
        press(&mut a, Btn::Down);
        assert_eq!(a.quick_menu(), Some(want));
    }
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayEffects));
    press(&mut a, Btn::B);

    // 遮罩 is its own page under 画面: 画面 -> 遮罩 -> FC 遮罩.
    assert_eq!(a.quick_menu(), Some(QuickRow::Screen));
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::DisplayPanel));
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::Masks));
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::FcMask));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Masks));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Screen));
}

#[test]
fn each_platform_keeps_its_own_shader_wraps_and_starts_on_grid_and_simpletex() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::GbaShader);
    assert_eq!(a.quick_value(QuickRow::GbaShader), Some(QuickValue::Grid));
    assert_eq!(
        a.quick_value(QuickRow::GbShader),
        Some(QuickValue::Simpletex)
    );
    for (btn, want, shown) in [
        (Btn::Right, Shader::Dot, QuickValue::Dot),
        (Btn::Right, Shader::Halftone, QuickValue::Halftone),
        (Btn::Right, Shader::FourPass, QuickValue::FourPass),
        (Btn::Right, Shader::Reflective, QuickValue::Reflective),
        (Btn::Left, Shader::FourPass, QuickValue::FourPass),
        (Btn::Left, Shader::Halftone, QuickValue::Halftone),
        (Btn::Left, Shader::Dot, QuickValue::Dot),
        (Btn::Left, Shader::Grid, QuickValue::Grid),
        (Btn::Left, Shader::Lcd3x, QuickValue::Lcd3x),
        (Btn::Left, Shader::Off, QuickValue::Off),
    ] {
        press(&mut a, btn);
        assert_eq!(a.quick_value(QuickRow::GbaShader), Some(shown), "{btn:?}");
        assert_eq!(
            read_slot_state(d.path()).shader_gba,
            want,
            "{btn:?} never reached the card"
        );
    }
    assert_eq!(read_slot_state(d.path()).shader_gb, Shader::Simpletex);
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Left);
    assert_eq!(read_slot_state(d.path()).shader_gb, Shader::Grid);
    assert_eq!(read_slot_state(d.path()).shader_gba, Shader::Off);
}

#[test]
fn colour_correction_leaves_the_settings_around_it_alone() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ColourCorrection);
    press(&mut a, Btn::Right);
    let s = read_slot_state(d.path());
    assert!(s.colour_correction, "the row never took");
    assert_eq!(
        (s.ff_speed, s.ff_sound, s.rumble),
        (
            SlotState::default().ff_speed,
            SlotState::default().ff_sound,
            SlotState::default().rumble
        ),
        "the row reached a setting that is not its own"
    );
}

#[test]
fn the_arrows_change_nothing_on_a_row_that_opens() {
    let (d, mut a, _) = on_carousel();
    let before = std::fs::read(d.path().join("linkSlot/Config/slot.state")).expect("read slot.state");
    for row in [QuickRow::DateTime, QuickRow::About] {
        open_at(&mut a, row);
        press(&mut a, Btn::Left);
        press(&mut a, Btn::Right);
        assert_eq!(a.quick_menu(), Some(row), "an arrow left {row:?}");
        a.apply(Action::QuickMenu);
    }
    assert_eq!(
        std::fs::read(d.path().join("linkSlot/Config/slot.state")).expect("read slot.state"),
        before,
        "an arrow on a row that opens wrote the card"
    );
}

#[test]
fn a_on_about_opens_the_label_and_b_comes_back_to_the_menu() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::About);
    press(&mut a, Btn::A);
    assert!(matches!(a.phase(), Phase::About), "{:?}", a.phase());
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::About));
}

#[test]
fn a_on_date_and_time_opens_the_clock_at_the_time_it_already_has() {
    let (_d, mut a, _) = on_carousel_with(SlotState {
        utc_offset_min: -300,
        ..SlotState::default()
    });
    open_at(&mut a, QuickRow::DateTime);
    press(&mut a, Btn::A);
    let picker = a.picker().expect("A on Date & Time did not open the clock");
    assert_eq!(picker.offset_min(), -300, "the offset started over");
    assert_eq!(
        picker.secs(),
        CLOCK_IS_SET - CLOCK_IS_SET % 60,
        "the picker does not show the minute the clock is in"
    );
}

#[test]
fn confirming_the_clock_from_the_menu_sets_it_and_comes_back_to_the_menu() {
    let (d, mut a, clock) = on_carousel_with(SlotState {
        utc_offset_min: -300,
        ..SlotState::default()
    });
    open_at(&mut a, QuickRow::DateTime);
    press(&mut a, Btn::A);
    press(&mut a, Btn::Up);
    for _ in 0..5 {
        press(&mut a, Btn::Right);
    }
    press(&mut a, Btn::Down);
    let changed = a.picker().expect("not on the clock").secs() - (CLOCK_IS_SET - CLOCK_IS_SET % 60);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::DateTime), "{:?}", a.phase());
    assert_eq!(
        clock.get(),
        CLOCK_IS_SET + changed,
        "the platform clock was not set"
    );
    let s = read_slot_state(d.path());
    assert_eq!(s.utc_offset_min, -330, "the offset was not saved");
    assert!(s.clock_set);
}

#[test]
fn b_on_the_clock_from_the_menu_comes_back_without_changing_anything() {
    let (d, mut a, clock) = on_carousel_with(SlotState {
        utc_offset_min: -300,
        ..SlotState::default()
    });
    open_at(&mut a, QuickRow::DateTime);
    press(&mut a, Btn::A);
    press(&mut a, Btn::Up);
    for _ in 0..5 {
        press(&mut a, Btn::Right);
    }
    press(&mut a, Btn::Down);
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::DateTime), "{:?}", a.phase());
    assert_eq!(clock.get(), CLOCK_IS_SET, "B set the clock");
    assert_eq!(
        read_slot_state(d.path()).utc_offset_min,
        -300,
        "B saved the offset"
    );
}

#[test]
fn a_fresh_card_opens_the_quick_menu_without_a_clock_screen() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut a, _) = app_booting_with_clock(d.path());
    a.apply(Action::QuickMenu);
    assert!(
        matches!(a.phase(), Phase::QuickMenu { .. }),
        "a fresh card did not open the quick menu: {:?}",
        a.phase()
    );
}

#[test]
fn brightness_and_volume_still_answer_over_the_quick_menu() {
    let (d, mut a, _) = on_carousel();
    let icons: Vec<TexId> = (0..Icon::ALL.len())
        .map(|i| TexId::from_raw(700 + i))
        .collect();
    a.set_icon_faces(icons.clone());
    open_at(&mut a, QuickRow::FastForward);
    let before = read_slot_state(d.path());
    a.apply(Action::BrightnessUp);
    a.apply(Action::VolumeDown);
    a.flush_state();
    let after = read_slot_state(d.path());
    assert_eq!(
        (after.brightness, after.volume),
        (before.brightness + 1, before.volume - 5)
    );
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::FastForward),
        "a level moved the menu"
    );
    let out = frame(&a);
    assert!(
        out.iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if icons.contains(&tex))),
        "the level's bar is not drawn over the menu"
    );
}

fn fake_faces(a: &mut App) {
    let id = TexId::from_raw;
    a.set_quick_menu_faces(QuickMenuFaces {
        background: (id(590), 720, 480),
        cards: [(id(600), 672, 48), (id(601), 672, 48)],
        labels: (0..QuickRow::ALL.len())
            .map(|i| [(id(100 + i), 200, 40), (id(150 + i), 200, 40)])
            .collect(),
        values: (0..QuickValue::ALL.len())
            .map(|i| [(id(200 + i), 60, 40), (id(210 + i), 60, 40)])
            .collect(),
        carets: [
            [(id(300), 10, 40), (id(302), 10, 40)],
            [(id(301), 10, 40), (id(303), 10, 40)],
        ],
        icons: (0..QuickRow::ALL.len())
            .map(|i| [(id(700 + i), 24, 24), (id(750 + i), 24, 24)])
            .collect(),
        titles: [
            (id(800), 120, 40),
            (id(810), 160, 40),
            (id(811), 160, 40),
            (id(812), 160, 40),
            (id(813), 160, 40),
            (id(814), 160, 40),
            (id(801), 160, 40),
            (id(802), 160, 40),
            (id(803), 160, 40),
            (id(804), 160, 40),
            (id(805), 160, 40),
            (id(806), 160, 40),
            (id(807), 160, 40),
            (id(808), 160, 40),
            (id(809), 160, 40),
            (id(815), 160, 40),
            (id(816), 160, 40),
            (id(817), 160, 40),
            (id(818), 160, 40),
            (id(819), 160, 40),
            (id(840), 160, 40),
            (id(841), 160, 40),
            (id(842), 160, 40),
            (id(843), 160, 40),
            (id(844), 160, 40),
            (id(845), 160, 40),
            (id(846), 160, 40),
            (id(847), 160, 40),
            (id(848), 160, 40),
            (id(849), 160, 40),
            (id(850), 160, 40),
        ],
        page_metas: std::array::from_fn(|i| (id(820 + i), 90, 20)),
        numbers: (0..7).map(|i| (id(830 + i), 18, 20)).collect(),
        legend: [(id(400), 70), (id(401), 110), (id(402), 110), (id(403), 80), (id(404), 95), (id(405), 95)],
    });
    a.set_quick_clock_faces((id(500), 150, 40), (id(501), 150, 40));
}

fn value(v: QuickValue, lit: bool) -> usize {
    if lit {
        210 + v.index()
    } else {
        200 + v.index()
    }
}

fn frame(a: &App) -> Vec<Draw> {
    let mut out = Vec::new();
    a.draw(&mut out);
    // The bar/alarm live in the frontend's top notification layer; mirror it
    // when a test looks at the whole frame.
    a.draw_top_hud(&mut out);
    out
}

fn placed(out: &[Draw], id: usize) -> Option<[f32; 4]> {
    out.iter().find_map(|d| match *d {
        Draw::Tex {
            x, y, w, h, tex, ..
        } if tex == TexId::from_raw(id) => Some([x, y, w, h]),
        _ => None,
    })
}

fn drawn(out: &[Draw], id: usize) -> bool {
    placed(out, id).is_some()
}

#[test]
fn every_row_has_one_right_chevron() {
    let (_d, mut a, _) = on_carousel();
    fake_faces(&mut a);
    open_at(&mut a, QuickRow::FastForward);
    let out = frame(&a);
    assert!(
        !drawn(&out, 302) && drawn(&out, 303),
        "Fast Forward should have one right chevron"
    );
    assert!(
        drawn(&out, value(QuickValue::Speed6, true)),
        "6× is not lit"
    );
    assert!(
        drawn(&out, value(QuickValue::Off, false)),
        "sound's OFF is not grey"
    );
    assert!(
        drawn(&out, value(QuickValue::On, false)),
        "rumble's ON is not grey"
    );
    press(&mut a, Btn::B);
    let out = frame(&a);
    // DateTime is no longer on the main page; it now lives in 系统设置.
    assert!(!drawn(&out, 500), "DateTime leaked onto the main page");

    for _ in QuickRow::Game.position()..QuickRow::SystemSettings.position() {
        press(&mut a, Btn::Down);
    }
    press(&mut a, Btn::A);
    let out = frame(&a);
    assert!(
        !drawn(&out, 302),
        "a left adjustment arrow on a row that opens"
    );
    assert!(drawn(&out, 303), "the row that opens has no chevron");
    assert!(drawn(&out, 501), "the date and time in hand is not lit");
}

#[test]
fn mod_settings_lists_and_toggles_installed_mods() {
    let (d, mut a, _) = on_carousel();
    for (id, name, enabled) in [
        ("alpha", "Alpha Mod", true),
        ("beta", "Beta Mod", false),
    ] {
        let dir = d.path().join("linkSlot/mods").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mod.json"),
            format!(
                r#"{{"schema":2,"name":"{name}","version":"1.0.0","enabled":{enabled}}}"#
            ),
        )
        .unwrap();
    }

    open_at(&mut a, QuickRow::Mods);
    assert!(a.mods_ui.is_none(), "A was not pressed yet");
    press(&mut a, Btn::A);
    let ui = a.mods_ui.as_ref().expect("mod list");
    assert_eq!(ui.rows.len(), 2);
    assert_eq!(ui.rows[0].id, "alpha");
    assert!(ui.rows[0].enabled);
    assert!(!ui.rows[1].enabled);

    press(&mut a, Btn::A);
    assert!(!slot_mods::read_mod(d.path(), "alpha").unwrap().entry.enabled);
    assert!(!a.mods_ui.as_ref().unwrap().rows[0].enabled);

    press(&mut a, Btn::Down);
    press(&mut a, Btn::A);
    assert!(slot_mods::read_mod(d.path(), "beta").unwrap().entry.enabled);
    assert!(a.mods_ui.as_ref().unwrap().rows[1].enabled);

    press(&mut a, Btn::B);
    assert!(a.mods_ui.is_none());
    assert_eq!(a.quick_menu(), Some(QuickRow::Mods));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Maintenance));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::SystemSettings));
    press(&mut a, Btn::B);
    assert!(matches!(a.phase(), Phase::Shelf));
}

/// Write a mod manifest, optionally with an explicit priority.
fn write_mod(d: &TempDir, id: &str, name: &str, order: Option<i32>) {
    let dir = d.path().join("linkSlot/mods").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let order = order.map_or(String::new(), |order| format!(r#","order":{order}"#));
    std::fs::write(
        dir.join("mod.json"),
        format!(r#"{{"schema":2,"name":"{name}","version":"1.0.0","enabled":true{order}}}"#),
    )
    .unwrap();
}

/// The list is the priority queue: the shelf long-press runs the top-most mod
/// that asks for it, so moving a row with ←/→ must persist a new order and
/// bring the mods back in that order.
#[test]
fn mod_settings_reorders_the_priority_queue() {
    let (d, mut a, _) = on_carousel();
    write_mod(&d, "alpha", "Alpha Mod", None);
    write_mod(&d, "beta", "Beta Mod", Some(20));

    open_at(&mut a, QuickRow::Mods);
    press(&mut a, Btn::A);
    let ui = a.mods_ui.as_ref().expect("mod list");
    assert_eq!(
        ui.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["beta", "alpha"],
        "the list did not start in priority order"
    );

    // Select the lower mod and send it up with ←.
    press(&mut a, Btn::Down);
    press(&mut a, Btn::Left);
    let ui = a.mods_ui.as_ref().unwrap();
    assert_eq!(ui.selected, 0, "the moved mod was not kept selected");
    assert_eq!(
        ui.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["alpha", "beta"]
    );
    assert_eq!(slot_mods::read_mod(d.path(), "alpha").unwrap().entry.order, 0);
    assert_eq!(
        slot_mods::read_mod(d.path(), "beta").unwrap().entry.order,
        slot_mods::ORDER_STEP
    );

    // The top of the queue has nowhere to go up to.
    press(&mut a, Btn::Left);
    assert_eq!(a.mods_ui.as_ref().unwrap().selected, 0);
    assert_eq!(
        a.mods_ui
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta"]
    );

    // And → pushes it back down, renumbering the queue again.
    press(&mut a, Btn::Right);
    assert_eq!(
        a.mods_ui
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["beta", "alpha"]
    );
    assert_eq!(
        slot_mods::read_mod(d.path(), "beta").unwrap().entry.order,
        0
    );
}

#[test]
fn mod_settings_shows_an_empty_list() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Mods);
    press(&mut a, Btn::A);
    let ui = a.mods_ui.as_ref().expect("mod list");
    assert!(ui.rows.is_empty());
    assert!(ui.error.is_none());
}

#[test]
fn the_selected_card_sits_behind_the_selected_row() {
    let (_d, mut a, _) = on_carousel();
    fake_faces(&mut a);
    a.apply(Action::QuickMenu);
    for row in QuickRow::MAIN {
        let cards: Vec<_> = frame(&a)
            .into_iter()
            .filter_map(|d| match d {
                Draw::Tex {
                    x, y, w, h, tex, ..
                } if tex == TexId::from_raw(601) => Some([x, y, w, h]),
                _ => None,
            })
            .collect();
        let offset = row.position().saturating_sub(5);
        let top = QUICK_TOP + QUICK_PITCH * (row.position() - offset) as f32;
        assert_eq!(
            cards,
            vec![[24.0, top, 672.0, 48.0]],
            "{row:?}"
        );
        press(&mut a, Btn::Down);
    }
}

#[test]
fn labels_start_and_values_end_inside_the_selected_card() {
    let (_d, mut a, _) = on_carousel();
    fake_faces(&mut a);
    open_at(&mut a, QuickRow::FastForward);
    let out = frame(&a);
    let card_right = 696.0;
    for row in QuickRow::GAME.iter().take(8).copied() {
        let id = if row == QuickRow::FastForward {
            150 + row.index()
        } else {
            100 + row.index()
        };
        let [x, ..] = placed(&out, id).expect("a label was not drawn");
        assert_eq!(x, 84.0, "{row:?}'s label");
    }
    let [x, _, w, _] = placed(&out, value(QuickValue::On, false)).expect("rumble's value");
    assert_eq!(x + w, card_right - 18.0 - 10.0 - 8.0, "an unselected value");
    let [x, _, w, _] = placed(&out, 303).expect("the right arrow");
    assert_eq!(x + w, card_right - 18.0, "the row chevron");
}

#[test]
fn only_the_clock_from_the_menu_offers_b_back() {
    let (_d, mut a, _) = on_carousel();
    fake_faces(&mut a);
    a.set_clock_faces(TexId::from_raw(600), TexId::from_raw(601));
    open_at(&mut a, QuickRow::DateTime);
    press(&mut a, Btn::A);
    let out = frame(&a);
    assert!(drawn(&out, 601), "the clock lost its own key");
    assert!(
        drawn(&out, 400),
        "the clock from the menu does not offer B BACK"
    );
}

#[test]
fn gb_palettes_cycles_auto_and_the_forty_eight_palettes() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::GbPalettes);
    assert_eq!(a.quick_value(QuickRow::GbPalettes), Some(QuickValue::Off));
    press(&mut a, Btn::Right);
    assert!(read_slot_state(d.path()).gb_palettes);
    assert_eq!(
        a.quick_value(QuickRow::GbPalettes),
        Some(QuickValue::Palette(slot_store::GbPalette::at(0)))
    );
    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::GbPalettes),
        Some(QuickValue::Palette(slot_store::GbPalette::at(1)))
    );
    press(&mut a, Btn::Left);
    assert_eq!(
        a.quick_value(QuickRow::GbPalettes),
        Some(QuickValue::Palette(slot_store::GbPalette::at(0)))
    );
    press(&mut a, Btn::Left);
    assert!(!read_slot_state(d.path()).gb_palettes);
    assert_eq!(a.quick_value(QuickRow::GbPalettes), Some(QuickValue::Off));
}

#[test]
fn the_network_bluetooth_row_opens_the_bluetooth_page() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Network);
    press(&mut a, Btn::A);
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::Bluetooth));
    press(&mut a, Btn::A);
    assert!(
        a.bt_ui.is_some(),
        "A on the Bluetooth row did not open the Bluetooth page"
    );
    press(&mut a, Btn::B);
    assert!(a.bt_ui.is_none(), "B did not leave the Bluetooth page");
}

#[test]
fn the_network_page_opens_a_second_page_of_wifi_and_web() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Network);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::Wifi));
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::Bluetooth));
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::Web));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Network));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), None, "B did not leave the menu");
}

#[test]
fn the_network_page_lists_every_row_and_wraps() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Network);
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::Wifi));
    for expected in [
        QuickRow::Bluetooth,
        QuickRow::Web,
        QuickRow::WebAutoStart,
        QuickRow::SyncStorage,
        QuickRow::SyncContent,
        QuickRow::LinkTransfer,
    ] {
        press(&mut a, Btn::Down);
        assert_eq!(a.quick_menu(), Some(expected));
    }
    press(&mut a, Btn::Down);
    assert_eq!(
        a.quick_menu(),
        Some(QuickRow::Wifi),
        "the seven network rows should wrap"
    );
    // 联机与传输 sits one level below 网络 and holds 卡带传输模式 + 热点频段.
    press(&mut a, Btn::Up);
    assert_eq!(a.quick_menu(), Some(QuickRow::LinkTransfer));
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::CartTransfer));
    press(&mut a, Btn::Down);
    assert_eq!(a.quick_menu(), Some(QuickRow::HotspotBand));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::LinkTransfer));
    press(&mut a, Btn::B);
    assert_eq!(a.quick_menu(), Some(QuickRow::Network));
    press(&mut a, Btn::B);
    a.apply(Action::QuickMenu);
    let mut labels = Vec::new();
    for _ in 0..QuickRow::MAIN.len() {
        labels.push(a.quick_menu().expect("row").label(a.language()));
        press(&mut a, Btn::Down);
    }
    assert_eq!(a.quick_menu(), Some(QuickRow::MAIN[0]));
    assert_eq!(labels.len(), QuickRow::MAIN.len());
}

#[test]
fn sync_content_cycles_three_modes_and_saves_immediately() {
    let (d, mut a, _) = on_carousel();
    assert_eq!(
        slot::linkcfg::read(d.path()).sync.mode,
        slot::linkcfg::SyncMode::All,
        "the default sync mode should be 全部"
    );
    open_at(&mut a, QuickRow::SyncContent);
    assert_eq!(
        a.quick_value(QuickRow::SyncContent),
        Some(QuickValue::SyncAll)
    );

    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::SyncContent),
        Some(QuickValue::SyncState)
    );
    assert_eq!(
        slot::linkcfg::read(d.path()).sync.mode,
        slot::linkcfg::SyncMode::State,
        "the mode must be saved immediately"
    );

    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::SyncContent),
        Some(QuickValue::SyncSav)
    );
    assert_eq!(
        slot::linkcfg::read(d.path()).sync.mode,
        slot::linkcfg::SyncMode::Sav
    );

    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::SyncContent),
        Some(QuickValue::SyncAll)
    );
    assert_eq!(
        slot::linkcfg::read(d.path()).sync.mode,
        slot::linkcfg::SyncMode::All
    );

    press(&mut a, Btn::Left);
    assert_eq!(
        a.quick_value(QuickRow::SyncContent),
        Some(QuickValue::SyncSav),
        "left should wrap backwards"
    );

    // A has no subpage on this row.
    press(&mut a, Btn::A);
    assert_eq!(a.quick_menu(), Some(QuickRow::SyncContent));
}

#[test]
fn saved_wifi_is_shown_first_and_can_be_selected() {
    let (d, mut a, _) = on_carousel();
    slot::linkcfg::write_wifi(d.path(), "home", "secret123").unwrap();
    open_at(&mut a, QuickRow::Wifi);
    press(&mut a, Btn::A);
    let ui = a.wifi_ui.as_ref().expect("WiFi page");
    assert!(
        ui.saved.iter().any(|network| network.ssid == "home"),
        "saved list missing home: {:?}",
        ui.saved
    );
    assert!(
        ui.rows.iter().any(|row| row.saved && row.ssid == "home"),
        "saved row missing: {:?}",
        ui.rows
    );
    let index = ui
        .rows
        .iter()
        .position(|row| row.saved && row.ssid == "home")
        .unwrap();
    assert_eq!(index, 0, "saved network should be listed first");
}

#[test]
fn closing_search_keeps_the_shelf_draw_items() {
    let (_d, mut a, _) = on_carousel();
    let mut before = Vec::new();
    a.draw(&mut before);
    a.apply(Action::GbaDown(Btn::X));
    a.apply(Action::GbaUp(Btn::X));
    type_search_text(&mut a, "a");
    a.apply(Action::GbaDown(Btn::X));
    let mut after = Vec::new();
    a.draw(&mut after);
    assert!(
        after.len() >= before.len() / 2,
        "search exit lost most shelf draws: before={} after={}",
        before.len(),
        after.len()
    );
}

fn type_search_text(a: &mut App, text: &str) {
    for ch in text.chars() {
        let kb = a.keyboard.as_ref().expect("search keyboard");
        let rows = slot_ui::keyboard::rows(kb.cursor.layout);
        let label = ch.to_string();
        let (row, col) = rows
            .iter()
            .enumerate()
            .find_map(|(row, keys)| keys.iter().position(|key| *key == label).map(|col| (row, col)))
            .unwrap_or_else(|| panic!("no key {ch:?}"));
        let layout = kb.cursor.layout;
        a.keyboard.as_mut().unwrap().cursor = slot_ui::keyboard::Cursor { layout, row, col };
        a.apply(Action::GbaDown(Btn::A));
    }
}

#[test]
fn sync_method_page_requires_a_test_before_switching() {
    let (d, mut a, _) = on_carousel();
    let edit = |id: &str, name: &str, url: &str, root: &str, password: &str| {
        slot::linkcfg::StorageEdit {
            id: id.to_string(),
            name: name.to_string(),
            kind: "webdav".to_string(),
            url: url.to_string(),
            remote_root: root.to_string(),
            username: format!("{id}-user"),
            password: Some(password.to_string()),
            ca_cert: String::new(),
            insecure: false,
        }
    };
    slot::linkcfg::save_storages(
        d.path(),
        "home",
        &[
            edit("home", "家里", "https://home.example/dav", "/home", "home-pass"),
            edit("work", "公司", "https://work.example/dav", "/work", "work-pass"),
        ],
        false,
    )
    .expect("save sync methods");
    open_at(&mut a, QuickRow::SyncStorage);
    press(&mut a, Btn::A);
    assert!(a.sync_ui.is_some(), "sync method page did not open");
    assert!(!a.sync_test_ready(), "current profile should not need a test");
    press(&mut a, Btn::Down);
    assert!(a.sync_test_ready(), "a different profile can be tested");
    assert!(!a.sync_can_switch(), "switch must stay locked before testing");
    a.sync_ui.as_mut().unwrap().tested = Some("work".to_string());
    assert!(a.sync_can_switch(), "successful test must unlock switching");
    a.apply(Action::GbaDown(Btn::X));
    assert_eq!(
        slot::linkcfg::read(d.path()).active_storage,
        "work",
        "switching did not persist the active profile"
    );
}

#[test]
fn first_use_sync_method_page_offers_to_start_the_web_service() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::SyncStorage);
    press(&mut a, Btn::A);
    assert!(a.sync_ui.is_some(), "sync method page did not open");
    assert!(a.sync_needs_setup(), "an empty default profile is not first use");
    assert_eq!(a.sync_ui.as_ref().unwrap().profiles.len(), 0);
    assert!(!a.sync_test_ready());
    assert!(!a.sync_can_switch());

    press(&mut a, Btn::A);
    assert!(a.sync_ui.is_none(), "the setup page did not close");
    assert!(
        a.web_popup.is_some(),
        "A on the first-use page did not start the Web service"
    );
}

#[test]
fn web_address_popup_confirms_exit_and_can_keep_server_in_background() {
    let (_d, mut a, _) = on_carousel();
    // Turn on auto-start to verify the confirmation and the reopened address
    // popup behave the same with the option enabled.
    open_at(&mut a, QuickRow::WebAutoStart);
    press(&mut a, Btn::Right);
    assert_eq!(
        a.quick_value(QuickRow::WebAutoStart),
        Some(QuickValue::On)
    );

    open_at(&mut a, QuickRow::Web);
    press(&mut a, Btn::A);
    assert!(a.web_popup.is_some());
    let mut started_url = None;
    for _ in 0..200 {
        a.update(0.016);
        if let Some(WebPopup::Started { url }) = &a.web_popup {
            started_url = Some(url.clone());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let url = started_url.expect("Web server did not reach the address popup");

    // B opens the confirmation instead of stopping the server immediately.
    let at = std::time::Instant::now();
    press(&mut a, Btn::B);
    assert!(
        at.elapsed() < std::time::Duration::from_secs(1),
        "opening the Web exit confirmation blocked the UI: {:?}",
        at.elapsed()
    );
    match &a.web_popup {
        Some(WebPopup::ConfirmExit {
            url: shown,
            selected,
        }) => {
            assert_eq!(shown, &url);
            assert_eq!(*selected, WebExitChoice::Close);
        }
        _ => panic!("B on the Web address popup did not open confirmation"),
    }

    // B cancels the confirmation and returns to the address popup.
    press(&mut a, Btn::B);
    match &a.web_popup {
        Some(WebPopup::Started { url: shown }) => assert_eq!(shown, &url),
        _ => panic!("B on the confirmation did not return to the Web popup"),
    }

    // Choose 「后台运行，只关闭弹窗」: the service stays up while the popup hides.
    press(&mut a, Btn::B);
    press(&mut a, Btn::Down);
    match &a.web_popup {
        Some(WebPopup::ConfirmExit { selected, .. }) => {
            assert_eq!(*selected, WebExitChoice::Background);
        }
        _ => panic!("Down did not select background on the confirmation"),
    }
    press(&mut a, Btn::A);
    assert!(a.web_popup.is_none(), "background choice must hide the popup");

    // Reopening Web while it runs in the background shows the address page
    // (IP/port) immediately instead of starting another server.
    open_at(&mut a, QuickRow::Web);
    press(&mut a, Btn::A);
    match &a.web_popup {
        Some(WebPopup::Started { url: shown }) => {
            assert_eq!(shown, &url, "background server must keep its address");
        }
        Some(WebPopup::Starting) => {
            panic!("opening Web while auto-start is on showed Starting instead of the address");
        }
        _ => panic!("opening Web did not show the running server's address"),
    }

    // Now choose 「直接关闭」: B → confirm (default Close) → A stops and hides.
    press(&mut a, Btn::B);
    assert!(matches!(
        a.web_popup,
        Some(WebPopup::ConfirmExit {
            selected: WebExitChoice::Close,
            ..
        })
    ));
    let at = std::time::Instant::now();
    press(&mut a, Btn::A);
    assert!(a.web_popup.is_none(), "Close did not dismiss the Web popup");
    assert!(
        at.elapsed() < std::time::Duration::from_secs(1),
        "closing the Web server blocked the UI: {:?}",
        at.elapsed()
    );
}

#[test]
fn x_on_a_saved_wifi_opens_the_password_editor() {
    let (_d, mut a, _) = on_carousel();
    a.wifi_ui = Some(WifiUi {
        status: "选择网络".into(),
        connected: None,
        error: Some("关联 Wi-Fi 超时；可按 X 重新输入密码".into()),
        rows: vec![slot_ui::network::WifiEntry {
            ssid: "home".into(),
            signal: -50,
            secured: true,
            saved: true,
        }],
        saved: vec![slot::linkcfg::SavedWifi {
            ssid: "home".into(),
            password_set: true,
        }],
        selected: 2,
        offset: 0,
        manual: true,
        connecting: None,
        job: None,
        status_job: None,
        radio_on: true,
        radio_known: true,
        radio_job: None,
        radio_pending: None,
        auto_off_minutes: 10,
        prompt: None,
    });
    press(&mut a, Btn::X);
    let prompt = a
        .wifi_ui
        .as_ref()
        .and_then(|ui| ui.prompt.as_ref())
        .expect("X did not open the manage prompt");
    assert_eq!(prompt.ssid, "home");
    assert_eq!(
        prompt.selected, 0,
        "the prompt should default to changing the password"
    );
    press(&mut a, Btn::A);
    let keyboard = a.keyboard.as_ref().expect("saved password editor did not open");
    assert!(matches!(
        keyboard.purpose,
        KeyboardPurpose::WifiPassword { ref ssid } if ssid == "home"
    ));
}

#[test]
fn refreshing_wifi_turns_the_radio_on_when_it_was_never_connected() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Wifi);
    a.wifi_ui = Some(WifiUi {
        status: "WiFi 已关闭".into(),
        connected: None,
        error: None,
        rows: Vec::new(),
        saved: Vec::new(),
        selected: 2,
        offset: 0,
        manual: true,
        connecting: None,
        job: None,
        status_job: None,
        radio_on: false,
        radio_known: true,
        radio_job: None,
        radio_pending: None,
        auto_off_minutes: 10,
        prompt: None,
    });
    press(&mut a, Btn::Y);
    let ui = a.wifi_ui.as_ref().expect("WiFi page closed");
    assert_eq!(ui.radio_pending, Some(true));
    assert!(ui.radio_job.is_some(), "refresh did not start the radio");
    assert!(ui.status.contains("开启"));
}

#[test]
fn wifi_manual_entry_opens_the_ssid_keyboard_and_cancels() {
    let (_d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::Wifi);
    a.wifi_ui = Some(WifiUi {
        status: "选择网络".into(),
        connected: None,
        error: None,
        rows: Vec::new(),
        saved: Vec::new(),
        selected: 2,
        offset: 0,
        manual: true,
        connecting: None,
        job: None,
        status_job: None,
        radio_on: true,
        radio_known: true,
        radio_job: None,
        radio_pending: None,
        auto_off_minutes: 10,
        prompt: None,
    });
    press(&mut a, Btn::A);
    let kb = a.keyboard.as_ref().expect("the manual row did not open a keyboard");
    assert!(matches!(kb.purpose, KeyboardPurpose::WifiSsid));
    press(&mut a, Btn::A);
    assert_eq!(a.keyboard.as_ref().unwrap().text, "q");
    press(&mut a, Btn::B);
    assert!(a.keyboard.as_ref().unwrap().text.is_empty());
    press(&mut a, Btn::X);
    assert!(a.keyboard.is_none(), "X did not cancel the keyboard");
    assert!(a.wifi_ui.is_some(), "cancelling the keyboard left the Wi-Fi page");
    press(&mut a, Btn::B);
    assert!(a.wifi_ui.is_none(), "B did not leave the Wi-Fi page");
}

#[test]
fn a_shortcut_can_be_switched_off_and_the_page_can_reset_them_all() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ShortcutSaveState);

    // Walking left past the Select chords lands on 无, and that is written down.
    let mut reached = false;
    for _ in 0..=slot_store::Device::ALL.len() {
        press(&mut a, Btn::Left);
        if a.quick_value(QuickRow::ShortcutSaveState) == Some(QuickValue::Unbound) {
            reached = true;
            break;
        }
    }
    assert!(reached, "the row never reached 无");
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("save_state=none\n"), "{text}");
    assert!(a.take_shortcut_reload());

    // A reboot keeps it off instead of falling back to the factory chord.
    let (b, _) = app_booting_at(d.path(), CLOCK_IS_SET);
    assert_eq!(
        b.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Unbound)
    );

    // 重置快捷键 puts every chord back to its default.
    open_at(&mut a, QuickRow::ShortcutReset);
    press(&mut a, Btn::A);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::R1))
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("save_state=select+r1\n"), "{text}");
    assert!(a.take_shortcut_reload());
}
#[test]
fn a_shortcut_row_takes_the_key_the_player_presses() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::A);
    let (title, rows, _) = a.utility_text().expect("the mapping popup did not open");
    assert_eq!(title, "设置「保存状态」");
    assert!(rows.iter().any(|row| row.contains("按下一个按键")), "{rows:?}");

    // A plain press is staged; M then A writes it.
    press(&mut a, Btn::R1);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::R1)),
        "the staged key was applied before the confirm panel"
    );
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::A);
    assert_eq!(a.utility_text(), None, "the popup stayed up");
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::PlainShortcut(slot_store::Device::R1))
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("save_state=r1\n"), "{text}");
    assert!(a.take_shortcut_reload());

    // SELECT held makes a chord, staged the same way.
    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::A);
    a.apply(Action::GbaDown(Btn::Select));
    press(&mut a, Btn::R1);
    a.apply(Action::GbaUp(Btn::Select));
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::A);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::R1))
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("save_state=select+r1\n"), "{text}");
}

#[test]
fn a_clashing_key_does_not_change_the_shortcut() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::A);
    // R2 is already 按住快进's key: the stage warns and the confirm refuses.
    press(&mut a, Btn::R2);
    assert_eq!(a.toast(), Some(Toast::Duplicate));
    a.apply(Action::QuickMenu);
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::R1)),
        "a clashing key was accepted"
    );
    assert!(
        a.utility_text().is_some(),
        "the confirm closed on a clash instead of staying on the question"
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap_or_default();
    assert!(!text.contains("save_state="), "a clash was written: {text}");
}

#[test]
fn m_without_a_key_asks_before_clearing_the_shortcut() {
    let (d, mut a, _) = on_carousel();
    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::A);
    a.apply(Action::QuickMenu);
    let (title, rows, _) = a.utility_text().expect("no 设为无 question");
    assert_eq!(title, "设为无？");
    assert!(rows.iter().any(|row| row.contains("继续")), "{rows:?}");

    // B keeps the old chord.
    press(&mut a, Btn::B);
    assert_eq!(a.utility_text(), None);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Shortcut(slot_store::Device::R1))
    );

    // A clears it, and that is written down.
    open_at(&mut a, QuickRow::ShortcutSaveState);
    press(&mut a, Btn::A);
    a.apply(Action::QuickMenu);
    press(&mut a, Btn::A);
    assert_eq!(
        a.quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::Unbound)
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("save_state=none\n"), "{text}");
}
#[test]
fn the_gb_gbc_and_sfc_mask_rows_cycle_their_own_files() {
    let (d, mut a, _) = on_carousel();
    std::fs::create_dir_all(d.path().join("Overlay/GB")).unwrap();
    std::fs::create_dir_all(d.path().join("Overlay/GBC")).unwrap();
    std::fs::create_dir_all(d.path().join("Overlay/SFC")).unwrap();
    std::fs::write(d.path().join("Overlay/GB/GB01.png"), b"x").unwrap();
    std::fs::write(d.path().join("Overlay/GBC/GBC01.png"), b"x").unwrap();
    std::fs::write(d.path().join("Overlay/SFC/SFC01.png"), b"x").unwrap();
    a.refresh_masks();

    open_at(&mut a, QuickRow::GbMask);
    assert_eq!(a.mask_label_for(Platform::Gb), "无");
    press(&mut a, Btn::Right);
    assert_eq!(a.mask_label_for(Platform::Gb), "GB01.png");
    assert_eq!(read_slot_state(d.path()).gb_mask.as_deref(), Some("GB01.png"));
    assert_eq!(a.mask_label_for(Platform::Gbc), "无");

    open_at(&mut a, QuickRow::GbcMask);
    press(&mut a, Btn::Right);
    assert_eq!(a.mask_label_for(Platform::Gbc), "GBC01.png");
    assert_eq!(
        read_slot_state(d.path()).gbc_mask.as_deref(),
        Some("GBC01.png")
    );
    assert_eq!(a.mask_label_for(Platform::Gb), "GB01.png");

    open_at(&mut a, QuickRow::SfcMask);
    assert_eq!(a.mask_label_for(Platform::Sfc), "无");
    press(&mut a, Btn::Right);
    assert_eq!(a.mask_label_for(Platform::Sfc), "SFC01.png");
    assert_eq!(
        read_slot_state(d.path()).sfc_mask.as_deref(),
        Some("SFC01.png")
    );
    assert_eq!(a.mask_label_for(Platform::Gbc), "GBC01.png");

    a.set_platform(Platform::Sfc);
    assert_eq!(a.mask_dir_name(), Some("SFC"));
    assert_eq!(a.current_mask(), Some("SFC01.png"));
    assert!(a.mask_wanted(), "the SFC mask is selected but not wanted");
}

#[test]
fn the_fc_mask_row_cycles_the_files_on_the_card() {
    let (d, mut a, _) = on_carousel();
    std::fs::create_dir_all(d.path().join("Overlay/FC")).unwrap();
    std::fs::write(d.path().join("Overlay/FC/FC01.png"), b"x").unwrap();
    std::fs::write(d.path().join("Overlay/FC/FC02.png"), b"x").unwrap();
    a.refresh_fc_masks();

    open_at(&mut a, QuickRow::FcMask);
    assert_eq!(a.fc_mask_label(), "无");
    assert_eq!(a.quick_value(QuickRow::FcMask), Some(QuickValue::Off));
    press(&mut a, Btn::Right);
    assert_eq!(a.fc_mask_label(), "FC01.png");
    assert_eq!(
        read_slot_state(d.path()).fc_mask.as_deref(),
        Some("FC01.png")
    );
    assert_eq!(a.quick_value(QuickRow::FcMask), Some(QuickValue::On));
    press(&mut a, Btn::Right);
    assert_eq!(a.fc_mask_label(), "FC02.png");
    assert_eq!(
        read_slot_state(d.path()).fc_mask.as_deref(),
        Some("FC02.png")
    );
    press(&mut a, Btn::Right);
    assert_eq!(a.fc_mask_label(), "无");
    assert_eq!(read_slot_state(d.path()).fc_mask, None);
    // Left walks the same ring backwards.
    press(&mut a, Btn::Left);
    assert_eq!(a.fc_mask_label(), "FC02.png");
    assert_eq!(
        read_slot_state(d.path()).fc_mask.as_deref(),
        Some("FC02.png")
    );
}
#[test]
fn cpu_perf_x_resets_current_platform_and_y_resets_all() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = App::boot(d.path());
    a.apply(Action::QuickMenu);
    // Navigate to SystemSettings -> CpuPerfAuto -> CpuPerfGba
    // Jump directly via phase or step through menu:
    for _ in 0..5 {
        a.apply(Action::GbaDown(Btn::Down));
    }
    a.apply(Action::GbaDown(Btn::A)); // open SystemSettings
    // DateTime, Language, HostMode, PowerManage, then CpuPerfAuto.
    for _ in 0..4 {
        a.apply(Action::GbaDown(Btn::Down));
    }
    a.apply(Action::GbaDown(Btn::A)); // open CpuPerfGba
    assert!(matches!(a.phase(), Phase::QuickMenu { row: QuickRow::CpuPerfGba }));
    let gba_default = a.quick_value(QuickRow::CpuPerfGba).unwrap();
    // Change GBA
    a.apply(Action::GbaDown(Btn::Right));
    let gba_changed = a.quick_value(QuickRow::CpuPerfGba).unwrap();
    assert_ne!(gba_changed, gba_default);
    // Move to GB and change GB
    a.apply(Action::GbaDown(Btn::Down));
    assert!(matches!(a.phase(), Phase::QuickMenu { row: QuickRow::CpuPerfGb }));
    let gb_default = a.quick_value(QuickRow::CpuPerfGb).unwrap();
    a.apply(Action::GbaDown(Btn::Right));
    assert_ne!(a.quick_value(QuickRow::CpuPerfGb).unwrap(), gb_default);

    // Press X on GB: only GB resets, GBA stays changed
    a.apply(Action::GbaDown(Btn::X));
    assert_eq!(a.quick_value(QuickRow::CpuPerfGb).unwrap(), gb_default);
    assert_eq!(a.quick_value(QuickRow::CpuPerfGba).unwrap(), gba_changed);

    // Change GB again, then press Y: both GB and GBA reset to defaults
    a.apply(Action::GbaDown(Btn::Right));
    assert_ne!(a.quick_value(QuickRow::CpuPerfGb).unwrap(), gb_default);
    a.apply(Action::GbaDown(Btn::Y));
    assert_eq!(a.quick_value(QuickRow::CpuPerfGb).unwrap(), gb_default);
    assert_eq!(a.quick_value(QuickRow::CpuPerfGba).unwrap(), gba_default);
}

#[test]
fn moving_between_cartridges_queues_the_shared_cart_sfx() {
    let d = tmp_root_with_carts(&["Alpha", "Beta", "Gamma"]);
    let mut a = common::boot(d.path());
    assert_eq!(a.selected_stem(), Some("Alpha"));
    assert!(a.take_cart_switch_sfx().is_none(), "boot is silent");

    a.apply(Action::GbaDown(Btn::Right));
    assert_eq!(a.selected_stem(), Some("Beta"));
    assert_eq!(
        a.take_cart_switch_sfx(),
        Some(None),
        "GBA A → GBA B queues the configured shared cart sound"
    );

    a.apply(Action::GbaDown(Btn::Left));
    assert_eq!(a.selected_stem(), Some("Alpha"));
    assert_eq!(a.take_cart_switch_sfx(), Some(None), "B → A plays it too");

    // Jumping by initial (Down = next letter) changes the selected cart as well.
    a.apply(Action::GbaDown(Btn::Down));
    assert_ne!(a.selected_stem(), Some("Alpha"));
    assert_eq!(a.take_cart_switch_sfx(), Some(None));

    // Switching to another rack is the platform-switch effect, not the cart tick.
    a.take_switch_sfx();
    a.apply(Action::GbaDown(Btn::R1));
    assert_eq!(a.take_cart_switch_sfx(), None, "changing rack must not tick");
}

#[test]
fn a_single_cart_shelf_does_not_tick_when_it_cannot_move() {
    let d = tmp_root_with_carts(&["Solo"]);
    let mut a = common::boot(d.path());
    assert_eq!(a.selected_stem(), Some("Solo"));
    assert_eq!(a.take_cart_switch_sfx(), None);
    a.apply(Action::GbaDown(Btn::Right));
    a.apply(Action::GbaDown(Btn::Left));
    assert_eq!(a.selected_stem(), Some("Solo"));
    assert_eq!(a.take_cart_switch_sfx(), None);
}

#[test]
fn holding_a_direction_ticks_once_per_cart_the_repeat_moves_to() {
    let d = tmp_root_with_carts(&["Alpha", "Beta", "Gamma", "Delta"]);
    let mut a = common::boot(d.path());
    a.apply_at(Action::GbaDown(Btn::Right), 1_000);
    assert_eq!(a.selected_stem(), Some("Beta"));
    assert_eq!(a.take_cart_switch_sfx(), Some(None), "the first step ticks");

    // No repeat before REPEAT_DELAY_MS (400 ms): no new sound, same cart.
    a.tick_ms(1_300);
    a.update(1.0 / 60.0);
    assert_eq!(a.selected_stem(), Some("Beta"));
    assert_eq!(a.take_cart_switch_sfx(), None);

    // Once the hold repeats and the shelf advances, one tick is queued.
    a.tick_ms(1_400);
    a.update(1.0 / 60.0);
    // Shelves are sorted by name: Alpha, Beta, Delta, Gamma.
    assert_eq!(a.selected_stem(), Some("Delta"));
    assert_eq!(a.take_cart_switch_sfx(), Some(None));

    // Releasing stops the repeat: no tick while the same cart stays selected.
    a.apply_at(Action::GbaUp(Btn::Right), 1_420);
    a.tick_ms(2_000);
    a.update(1.0 / 60.0);
    assert_eq!(a.selected_stem(), Some("Delta"));
    assert_eq!(a.take_cart_switch_sfx(), None);
}

#[test]
fn cart_switch_sfx_row_cycles_and_auditions_all_three_on_the_handheld() {
    let (d, mut a, _clock) = on_carousel();
    let before = slot::audio::switch_sfx::read_config(d.path());
    assert!(before.enabled);
    assert_eq!(before.active_profile_id, "platform");
    assert_eq!(before.cart_sfx, "cart_tick");
    assert_eq!(a.cart_sfx_display_label(), "轻咔");

    open_at(&mut a, QuickRow::ShelfCartSfx);
    assert_eq!(a.quick_menu(), Some(QuickRow::ShelfCartSfx));

    press(&mut a, Btn::Right);
    assert_eq!(a.cart_sfx_display_label(), "轻扫");
    assert_eq!(a.take_cart_switch_sfx(), Some(Some("builtin:cart_slide")));
    assert_eq!(
        slot::audio::switch_sfx::read_config(d.path()).cart_sfx,
        "cart_slide"
    );

    press(&mut a, Btn::Right);
    assert_eq!(a.cart_sfx_display_label(), "复古轻点");
    assert_eq!(a.take_cart_switch_sfx(), Some(Some("builtin:cart_blip")));

    press(&mut a, Btn::Right);
    assert_eq!(a.cart_sfx_display_label(), "关闭");
    assert_eq!(a.take_cart_switch_sfx(), None, "关闭 is silent");
    assert_eq!(slot::audio::switch_sfx::read_config(d.path()).cart_sfx, "off");

    press(&mut a, Btn::Right);
    assert_eq!(a.cart_sfx_display_label(), "轻咔");
    assert_eq!(a.take_cart_switch_sfx(), Some(Some("builtin:cart_tick")));

    press(&mut a, Btn::Left);
    assert_eq!(a.cart_sfx_display_label(), "关闭");
    assert_eq!(a.take_cart_switch_sfx(), None);

    // A cycles forward just like Right.
    press(&mut a, Btn::A);
    assert_eq!(a.cart_sfx_display_label(), "轻咔");
    assert_eq!(a.take_cart_switch_sfx(), Some(Some("builtin:cart_tick")));

    let after = slot::audio::switch_sfx::read_config(d.path());
    assert!(after.enabled, "the platform-switch master switch stays untouched");
    assert_eq!(after.active_profile_id, "platform");
    assert_eq!(after.volume, before.volume);
}
