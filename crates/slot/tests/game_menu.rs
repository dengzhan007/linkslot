//! The in-game menu that one press of M opens.
//!
//! A flat eight-row list behind `App::utility`. What is pinned here is the list
//! itself — order, how it pages on a Wide panel — and what its bottom two rows
//! actually do, since both of them end the running session.

mod common;

use std::path::Path;

use slot::app::{App, ExitStatusView, GameMenu, LinkRow, Phase};
use slot_input::{Action, Btn};
use slot_store::{Binding, Core, Device, Platform, Shortcut, ShortcutKeys, SlotState};

fn playing(root: &Path, stem: &str) -> App {
    common::app_playing_in(root, stem)
}

fn open_menu(app: &mut App) -> Vec<String> {
    app.apply(Action::QuickMenu);
    // In game, MENU is only an intent on the press. Releasing before the hold
    // confirms the tap and opens the menu.
    app.apply(Action::MenuUp);
    let (title, rows, _) = app
        .utility_text()
        .expect("the game menu did not open on M");
    assert_eq!(title, "游戏菜单");
    rows
}

fn down(app: &mut App, times: usize) {
    for _ in 0..times {
        app.apply(Action::GbaDown(Btn::Down));
    }
}

/// Move the cursor onto the row with this label (rows that show a value carry
/// it after a tab).  The in-game menu grows rows over time, so selecting by
/// label keeps these tests from breaking on an inserted row.
fn choose(app: &mut App, label: &str) {
    let (_, rows, selected) = app.utility_text().expect("the game menu is not open");
    let at = rows
        .iter()
        .position(|row| row == label || row.starts_with(&format!("{label}\t")))
        .unwrap_or_else(|| panic!("the {label} row was missing: {rows:?}"));
    down(app, at.saturating_sub(selected));
}

fn step_until(app: &mut App, what: &str, mut done: impl FnMut(&App) -> bool) {
    for _ in 0..600 {
        if done(app) {
            return;
        }
        app.update(1.0 / 60.0);
    }
    panic!("{what} never happened");
}

#[test]
fn the_menu_lists_all_in_game_rows() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");

    let rows = open_menu(&mut a);

    assert_eq!(
        rows,
        [
            "即时存档相册",
            "金手指",
            "查看攻略",
            "联机",
            "快捷键一览",
            "性能模式\t默认",
            "重新开始游戏",
            "退出游戏",
        ],
        "the game menu changed shape"
    );
    assert_eq!(rows.len(), 8, "the game menu lists every in-game row");
    assert!(
        !rows.iter().any(|row| row.starts_with("十字键防串键")),
        "the in-game D-pad guard row was removed"
    );
    // A Wide panel draws eight rows per page, so all eight rows now fit on
    // its first page; a square canvas (base + 4) also shows them all at once.
    assert_eq!(
        a.utility_rows_per_page(),
        8,
        "the Wide panel still pages at eight rows"
    );
}

#[test]
fn host_native_snapshot_mirrors_real_in_game_menu() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    assert!(a.host_quick_menu_snapshot().is_none());
    a.apply(Action::QuickMenu);
    assert!(a.host_quick_menu_snapshot().is_none(), "the menu opened while M was still held");
    a.apply(Action::MenuUp);
    let snap = a
        .host_quick_menu_snapshot()
        .expect("the open in-game menu must use the native host snapshot");
    assert_eq!(snap.title, "游戏菜单");
    let labels: Vec<&str> = snap.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "即时存档相册",
            "金手指",
            "查看攻略",
            "联机",
            "快捷键一览",
            "性能模式",
            "重新开始游戏",
            "退出游戏",
        ]
    );
    assert!(snap.rows[0].selected);
    assert_eq!(snap.rows[5].value.as_deref(), Some("默认"));
    assert_eq!((snap.page_len, snap.window_offset, snap.window_take), (8, 0, 8));
    assert_eq!(snap.legend_left.len(), 3);
    assert!(snap.legend_left.iter().any(|item| item.key == "←→"));

    // Moving to 性能模式 and changing it refreshes the value in the snapshot.
    down(&mut a, 5);
    assert!(a.host_quick_menu_snapshot().unwrap().rows[5].selected);
    let before = a.host_quick_menu_snapshot().unwrap().rows[5].value.clone();
    a.apply(Action::GbaDown(Btn::Right));
    let after = a.host_quick_menu_snapshot().unwrap().rows[5].value.clone();
    assert_ne!(before, after, "调整性能模式后原生快照的值应刷新");

    // Sub-pages/modal layers keep the legacy frontend fallback.
    down(&mut a, 5);
    a.apply(Action::GbaDown(Btn::A));
    assert!(
        a.host_quick_menu_snapshot().is_none(),
        "sub-pages must fall back to the original frontend renderer"
    );
    a.apply(Action::GbaDown(Btn::B));
    assert_eq!(
        a.host_quick_menu_snapshot().map(|s| s.title),
        Some("游戏菜单".to_string())
    );
    a.apply(Action::GbaDown(Btn::B));
    assert!(a.host_quick_menu_snapshot().is_none());
}

#[test]
fn a_txt_guide_opens_from_the_fixed_guide_row() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    std::fs::create_dir_all(d.path().join("Guides/GBA")).unwrap();
    std::fs::write(d.path().join("Guides/GBA/Emerald.txt"), "攻略").unwrap();
    let mut a = playing(d.path(), "Emerald");

    let rows = open_menu(&mut a);
    let at = rows
        .iter()
        .position(|row| row == "查看攻略")
        .expect("the guide row was missing");
    assert_eq!(at, 2, "the guide row replaced 快捷键一览");
    down(&mut a, at);
    a.apply(Action::GbaDown(Btn::A));
    assert!(a.guide_open(), "A on the guide row did not open the reader");
}

/// A guide long enough to need several pages, so a bookmark has somewhere to go.
fn write_long_guide(root: &Path) {
    std::fs::create_dir_all(root.join("Guides/GBA")).unwrap();
    let mut text = String::new();
    for line in 1..=40 {
        text.push_str(&format!("第 {line} 行：攻略内容。\n"));
    }
    std::fs::write(root.join("Guides/GBA/Emerald.txt"), text).unwrap();
}

fn open_guide(app: &mut App) {
    let on_menu = app
        .utility_text()
        .map(|(title, _, _)| title == "游戏菜单")
        .unwrap_or(false);
    if !on_menu {
        open_menu(app);
    }
    let rows = app.utility_text().map(|(_, rows, _)| rows).unwrap_or_default();
    let at = rows
        .iter()
        .position(|row| row == "查看攻略")
        .expect("the guide row was missing");
    let selected = app.utility_text().map(|(_, _, at)| at).unwrap_or(0);
    down(app, at.saturating_sub(selected));
    app.apply(Action::GbaDown(Btn::A));
    assert!(app.guide_open(), "the guide did not open");
}

#[test]
fn a_guide_reopens_on_the_line_it_was_closed_on() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    write_long_guide(d.path());

    open_guide(&mut a);
    let frame = a.guide_frame().expect("no guide");
    assert_eq!((frame.page, frame.scroll), (0, 0), "the first read did not start at the top");
    assert!(frame.pages >= 3, "the fixture is not long enough: {}", frame.pages);

    down(&mut a, 2);
    let frame = a.guide_frame().unwrap();
    assert_eq!((frame.page, frame.scroll), (0, 2), "Down did not scroll line by line");
    a.apply(Action::GbaDown(Btn::B));
    assert!(!a.guide_open(), "B did not close the reader");

    // Reopening from the menu resumes instead of rewinding.
    open_guide(&mut a);
    let resumed = a.guide_frame().unwrap();
    assert_eq!(
        (resumed.page, resumed.scroll),
        (0, 2),
        "the reader forgot the line it was closed on"
    );
}

#[test]
fn the_shoulder_buttons_are_the_only_page_turn() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    write_long_guide(d.path());

    open_guide(&mut a);
    let visible = a.guide_frame().expect("no guide").lines.len();
    assert!(visible > 1);

    // Down is a slow scroll: a whole screen of presses is needed to reach the
    // next page, and it never jumps there on its own.
    down(&mut a, visible);
    let frame = a.guide_frame().unwrap();
    assert_eq!((frame.page, frame.scroll), (1, visible));

    a.apply(Action::GbaDown(Btn::L1));
    assert_eq!(
        a.guide_frame().map(|frame| (frame.page, frame.scroll)),
        Some((0, 0)),
        "L did not turn back one screen"
    );
    a.apply(Action::GbaDown(Btn::R1));
    assert_eq!(
        a.guide_frame().map(|frame| (frame.page, frame.scroll)),
        Some((1, visible)),
        "R did not turn forward one screen"
    );

    // The D-pad stops at the end of the text instead of flipping a page.
    down(&mut a, 40);
    let end = a.guide_frame().unwrap();
    assert_eq!(end.scroll, end.max_scroll);
    down(&mut a, 3);
    assert_eq!(
        a.guide_frame().map(|frame| (frame.page, frame.scroll)),
        Some((end.page, end.max_scroll)),
        "Down turned a page at the end of the text"
    );
}

#[test]
fn start_takes_the_guide_back_to_the_first_line_and_sticks() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    write_long_guide(d.path());

    open_guide(&mut a);
    down(&mut a, 3);
    assert_eq!(a.guide_frame().map(|frame| frame.scroll), Some(3));
    a.apply(Action::GbaDown(Btn::Start));
    assert_eq!(a.guide_frame().map(|frame| frame.scroll), Some(0));
    a.apply(Action::GbaDown(Btn::B));

    open_guide(&mut a);
    assert_eq!(
        a.guide_frame().map(|frame| (frame.page, frame.scroll)),
        Some((0, 0)),
        "从头看 was not saved"
    );
}

#[test]
fn a_shorter_guide_clamps_the_remembered_line() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    write_long_guide(d.path());

    open_guide(&mut a);
    down(&mut a, 4);
    a.apply(Action::GbaDown(Btn::B));

    // The guide is replaced by a one-page file: the bookmark must not overrun.
    std::fs::write(d.path().join("Guides/GBA/Emerald.txt"), "短攻略").unwrap();
    open_guide(&mut a);
    let frame = a.guide_frame().unwrap();
    assert_eq!(frame.pages, 1);
    assert_eq!((frame.page, frame.scroll), (0, 0), "the bookmark overran a shorter guide");
}

#[test]
fn the_guide_row_is_always_shown_and_says_when_there_is_none() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");

    let rows = open_menu(&mut a);
    let at = rows
        .iter()
        .position(|row| row == "查看攻略")
        .expect("the guide row was hidden without a guide");
    assert_eq!(at, 2);
    down(&mut a, at);
    a.apply(Action::GbaDown(Btn::A));

    assert!(!a.guide_open(), "a missing guide opened a reader");
    let (title, rows, at) = a
        .utility_text()
        .expect("the missing guide did not raise a modal");
    assert_eq!(title, "暂无攻略");
    assert!(a.utility_is_notice(), "the missing guide is not a notice");
    assert_eq!(at, 0, "a notice should not carry a cursor");
    assert!(
        rows.iter().any(|row| row == "当前游戏还没有可读取的攻略。"),
        "the modal did not explain the missing guide: {rows:?}"
    );
    assert!(
        !rows.iter().any(|row| row == "知道了"),
        "a notice should not fake a dismissal row: {rows:?}"
    );

    // Any dismiss key returns, because there is nothing to choose.
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        a.utility_text().map(|(title, _, _)| title),
        Some("游戏菜单".to_string()),
        "A did not return from the missing-guide notice"
    );
}

#[test]
fn the_missing_guide_modal_also_returns_with_b() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    let rows = open_menu(&mut a);
    let at = rows.iter().position(|row| row == "查看攻略").unwrap();
    down(&mut a, at);
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        a.utility_text().map(|(title, _, _)| title),
        Some("暂无攻略".to_string())
    );

    a.apply(Action::GbaDown(Btn::B));
    assert_eq!(
        a.utility_text().map(|(title, _, _)| title),
        Some("游戏菜单".to_string()),
        "B did not return from the missing-guide modal"
    );
}

#[test]
fn game_shortcuts_show_only_in_game_actions() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");

    let rows = open_menu(&mut a);
    let at = rows
        .iter()
        .position(|row| row == "快捷键一览")
        .expect("the shortcut row was missing");
    down(&mut a, at);
    a.apply(Action::GbaDown(Btn::A));

    let (title, rows, _) = a.utility_text().expect("the game shortcut page did not open");
    assert_eq!(title, "游戏快捷键");
    assert!(
        rows.iter().any(|row| row == "即时存档：SEL+R1"),
        "the live default binding was not shown: {rows:?}"
    );
    assert!(
        rows.iter().any(|row| row == "快进（按住；双击锁定）：R2"),
        "the fast-forward binding was not shown: {rows:?}"
    );
    assert!(
        rows.iter().any(|row| row == "截图（整屏）：SEL+X"),
        "the screenshot shortcut was not shown: {rows:?}"
    );
    assert!(
        rows.iter().all(|row| !row.starts_with("主界面")),
        "shelf-only help leaked into the in-game page: {rows:?}"
    );
    assert!(
        rows.iter().all(|row| !row.contains("云同步")),
        "cloud help leaked into the in-game page: {rows:?}"
    );

    a.apply(Action::GbaDown(Btn::B));
    let (title, _, _) = a.utility_text().expect("B closed the whole panel");
    assert_eq!(title, "游戏菜单", "B did not return to the game menu");
}

#[test]
fn game_shortcuts_read_the_users_remapping() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut keys = ShortcutKeys::default();
    keys.set(
        Shortcut::SaveState,
        Binding::plain(Device::Y),
    );
    slot_store::write_shortcuts(d.path(), &keys).expect("write shortcut overrides");

    let mut a = playing(d.path(), "Emerald");
    let rows = open_menu(&mut a);
    let at = rows
        .iter()
        .position(|row| row == "快捷键一览")
        .expect("the shortcut row was missing");
    down(&mut a, at);
    a.apply(Action::GbaDown(Btn::A));

    let (_, rows, _) = a.utility_text().expect("the game shortcut page did not open");
    assert!(
        rows.iter().any(|row| row == "即时存档：Y"),
        "the custom binding was ignored: {rows:?}"
    );
    assert!(
        rows.iter().all(|row| row != "即时存档：SEL+R1"),
        "the factory binding was still shown after a remap: {rows:?}"
    );
}

#[test]
fn the_selection_wraps_from_the_last_row_back_to_the_first() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");
    let last = open_menu(&mut a).len() - 1;

    for _ in 0..last {
        a.apply(Action::GbaDown(Btn::Down));
    }
    assert_eq!(a.utility_text().map(|(_, _, at)| at), Some(last));

    a.apply(Action::GbaDown(Btn::Down));
    assert_eq!(
        a.utility_text().map(|(_, _, at)| at),
        Some(0),
        "the last row did not wrap round to the first"
    );
}

#[test]
fn exit_game_returns_to_the_shelf_and_keeps_the_cart_loadable() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");
    open_menu(&mut a);
    choose(&mut a, "退出游戏");

    a.apply(Action::GbaDown(Btn::A));

    assert!(
        matches!(a.phase(), Phase::Ejecting { .. }),
        "退出游戏 did not start an eject"
    );
    step_until(&mut a, "the eject", |app| {
        matches!(app.phase(), Phase::Shelf)
    });
    assert!(
        a.seated_cart().is_none(),
        "the cart stayed seated after 退出游戏"
    );
}

#[test]
fn a_tap_on_restart_reopens_the_cart_from_the_top_in_place() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");
    open_menu(&mut a);
    choose(&mut a, "重新开始游戏");

    a.apply(Action::GbaDown(Btn::A));
    a.apply(Action::GbaUp(Btn::A));

    // The same cart and the same page stay: no eject animation, no shelf.
    assert!(
        matches!(a.phase(), Phase::Playing { .. }),
        "a tap on 重新开始游戏 left the current page: {:?}",
        a.phase()
    );
    assert!(a.starting_clean(), "the restart did not ask for a clean core");
    assert_eq!(
        a.seated_cart().map(|cart| cart.stem.as_str()),
        Some("Emerald")
    );
}

#[test]
fn restart_comes_back_clean_instead_of_resuming() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");
    open_menu(&mut a);
    choose(&mut a, "重新开始游戏");

    a.apply(Action::GbaDown(Btn::A));

    // No trip through the shelf: the same page is still up, and the fresh
    // core is marked clean so the resume state the restart just wrote is not
    // read.
    assert!(
        a.starting_clean(),
        "the cart came back from its own resume state"
    );
    assert_eq!(
        a.seated_cart().map(|cart| cart.stem.as_str()),
        Some("Emerald"),
        "it re-inserted another cart"
    );
    assert!(
        matches!(a.phase(), Phase::Playing { .. }),
        "the restart left the current page"
    );
}

#[test]
fn a_single_cart_card_can_still_restart() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    open_menu(&mut a);
    choose(&mut a, "重新开始游戏");

    a.apply(Action::GbaDown(Btn::A));
    assert!(
        matches!(a.phase(), Phase::Playing { .. }) && a.starting_clean(),
        "a one-cart card refused to restart itself"
    );
}

#[test]
fn link_while_linked_opens_the_page_and_ending_it_asks_first() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");
    a.begin_link(0);
    open_menu(&mut a);
    down(&mut a, 3);

    a.apply(Action::GbaDown(Btn::A));

    assert!(
        a.link_active(),
        "联机 dropped a running link without asking"
    );
    let view = a
        .room_panel_view()
        .expect("联机 while linked did not open the link page");
    assert_eq!(view.title, "双人联机");
    assert_eq!(view.capacity, 2);
    assert!(
        !a.link_popup_open(),
        "the page raised the end question by itself"
    );

    // Y on the 2P room page is still a question, not an instant drop.
    a.apply(Action::GbaDown(Btn::Y));
    assert!(
        a.link_active() && a.link_popup_open(),
        "断开联机 dropped the peer without a confirmation"
    );
}

#[test]
fn link_from_the_menu_opens_the_link_screen() {
    let d = tempfile::tempdir().expect("tempdir");
    for sub in slot::root::DIRS {
        std::fs::create_dir_all(d.path().join(sub)).expect("content dir");
    }
    std::fs::write(
        d.path().join("Games/FC/Mario.nes"),
        vec![0u8; 0x100],
    )
    .expect("write rom");
    let mut a = common::app_playing_with_state(
        d.path(),
        "Mario",
        common::StubSnapshot::boxed(),
        SlotState {
            cart_platform: Some(Platform::Fc),
            ..Default::default()
        },
    );
    a.set_platform(Platform::Fc);
    a.set_core(Core::Nes);

    open_menu(&mut a);
    down(&mut a, 3);
    a.apply(Action::GbaDown(Btn::A));

    assert_eq!(a.utility_text(), None, "the panel stayed open over the link");
    assert_eq!(
        a.game_menu(),
        Some(GameMenu::Pick(LinkRow::Host)),
        "联机 did not reach the link screen"
    );
    assert!(
        matches!(a.phase(), Phase::Playing { .. }),
        "the link screen opened over a phase other than the game"
    );

    // Under the link screen MENU is not "leave the game": the prompt must stay
    // away so a hold there cannot promise an exit that screen swallows.
    a.apply(Action::QuickMenu);
    a.update(0.5);
    assert_eq!(
        a.hold_exit(),
        None,
        "the exit prompt ran under the link screen"
    );
}

// ---- the hold-to-leave prompt ------------------------------------------------

#[test]
fn a_tap_never_flashes_the_exit_prompt() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");

    a.apply(Action::QuickMenu);
    assert!(
        a.utility_text().is_none(),
        "the in-game menu opened before M came back up"
    );
    assert_eq!(a.exit_status_view(), None);
    assert!(
        a.hold_exit().is_none(),
        "the prompt appeared the instant MENU went down"
    );

    // A tap's worth of holding is still inside the grace window.
    a.update(0.15);
    assert!(
        a.hold_exit().is_none(),
        "the prompt appeared during a tap"
    );

    a.apply(Action::MenuUp);
    a.update(1.0);
    assert_eq!(a.hold_exit(), None, "the prompt outlived the release");
    assert_eq!(a.exit_status_view(), None);
    let (title, _, _) = a.utility_text().expect("releasing a tap did not open the game menu");
    assert_eq!(title, "游戏菜单");
}

#[test]
fn holding_menu_fills_the_prompt_and_the_release_cancels_it() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");

    a.apply(Action::QuickMenu);
    a.update(0.35);
    assert!(
        a.utility_text().is_none(),
        "holding M flashed the game menu before the exit at one second"
    );
    let view = a.exit_status_view().expect("no exit status after the grace window");
    assert!((view.alpha - 0.5).abs() < 0.03, "status did not fade in: {}", view.alpha);
    assert!(view.progress > 0.0 && view.progress < 0.2, "{}", view.progress);
    let early = a.hold_exit().expect("no prompt after the grace window");
    a.update(0.30);
    let view = a.exit_status_view().expect("the exit status vanished mid-hold");
    assert_eq!(view.alpha, 1.0);
    assert!(a.utility_text().is_none(), "the exit menu opened during the hold");
    let later = a.hold_exit().expect("the prompt vanished mid-hold");
    assert!(
        later > early,
        "the bar did not fill: {early} then {later}"
    );
    assert!(later < 1.0, "the bar filled before the hold did");

    a.apply(Action::MenuUp);
    assert_eq!(a.hold_exit(), None, "the release did not cancel");
    assert!(
        matches!(a.phase(), Phase::Playing { .. }),
        "cancelling left the game"
    );
    assert!(
        a.utility_text().is_some(),
        "the menu the press opened was lost on cancel"
    );
}

#[test]
fn the_eject_at_the_end_of_the_hold_takes_the_prompt_with_it() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");

    a.apply(Action::QuickMenu);
    a.update(0.95);
    assert!(a.hold_exit().is_some(), "the prompt was not up by the end");
    assert!(
        a.utility_text().is_none(),
        "the game menu was opened during the final part of the hold"
    );

    // The gesture layer sends this at one second; the app only has to get out
    // of its way. The full status remains through the eject transition.
    a.apply(Action::Eject);

    assert!(
        matches!(a.phase(), Phase::Ejecting { .. }),
        "the hold did not leave the game"
    );
    assert!(
        a.utility_text().is_none(),
        "the game menu appeared as the long hold exited"
    );
    assert_eq!(
        a.exit_status_view(),
        Some(ExitStatusView {
            progress: 1.0,
            alpha: 1.0
        }),
        "the completed status did not accompany the exit"
    );
    step_until(&mut a, "the shelf", |app| matches!(app.phase(), Phase::Shelf));
    assert_eq!(a.exit_status_view(), None, "the exit status outlived the game");
    assert_eq!(a.utility_text(), None, "an in-game menu survived onto the shelf");
}

#[test]
fn a_one_cart_card_still_offers_the_exit_prompt() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");

    a.apply(Action::QuickMenu);
    a.update(0.6);
    assert!(
        a.hold_exit().is_some(),
        "a single-cart library still has a shelf to return to"
    );
}

#[test]
fn the_shelf_menu_has_no_exit_prompt() {
    let d = common::tmp_root_with_carts(&["Emerald", "Ruby"]);
    let mut a = playing(d.path(), "Emerald");
    a.apply(Action::Eject);
    step_until(&mut a, "the shelf", |app| {
        matches!(app.phase(), Phase::Shelf)
    });

    a.apply(Action::QuickMenu);
    a.update(1.0);

    assert!(
        matches!(a.phase(), Phase::QuickMenu { .. }),
        "M did not open the settings menu on the shelf"
    );
    assert_eq!(
        a.hold_exit(),
        None,
        "the shelf offered to leave a game it is not playing"
    );
}


#[test]
fn in_game_perf_row_wraps_five_modes_and_marks_adjust_hint() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    open_menu(&mut a);
    assert!(!a.utility_adjust_row(), "row 0 should use A confirm");
    down(&mut a, 5);
    assert!(a.utility_adjust_row(), "性能模式 row should use Left/Right adjust");

    let row_text = |app: &App| app.utility_text().unwrap().1[5].clone();
    assert_eq!(row_text(&a), "性能模式\t默认");
    a.apply(Action::GbaDown(Btn::Right));
    assert_eq!(row_text(&a), "性能模式\t省电");
    a.apply(Action::GbaDown(Btn::Right));
    assert_eq!(row_text(&a), "性能模式\t均衡");
    a.apply(Action::GbaDown(Btn::Right));
    assert_eq!(row_text(&a), "性能模式\t性能");
    a.apply(Action::GbaDown(Btn::Right));
    assert_eq!(row_text(&a), "性能模式\t满血");
    a.apply(Action::GbaDown(Btn::Right));
    assert_eq!(row_text(&a), "性能模式\t默认", "满血 Right must wrap to 默认");
    a.apply(Action::GbaDown(Btn::Left));
    assert_eq!(row_text(&a), "性能模式\t满血", "默认 Left must wrap to 满血");
}

#[test]
fn brightness_down_never_goes_below_one() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut a = playing(d.path(), "Emerald");
    for _ in 0..30 {
        a.apply(Action::BrightnessDown);
    }
    assert_eq!(a.brightness(), 1, "brightness must stop at 1, not black screen 0");
}
