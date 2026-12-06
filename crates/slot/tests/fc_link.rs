//! The Famicom's link entry point.
//!
//! Everything about *how* the two ends talk lives in `cable.rs` and `emu.rs`;
//! what is pinned here is that a Famicom cart reaches the link menu at all, on
//! the cart it already has, and without the Advance's hardware picker.

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use slot::app::{App, GameMenu, LinkCapacity, LinkRow};
use slot_ui::{Draw, TexId};
use slot::link_radio::{RadioJob, RadioJobs};
use slot_input::{Action, Btn};
use slot_retro::LinkChannel;
use slot_store::{Core, Platform, SlotState};

struct NullWire;

impl LinkChannel for NullWire {
    fn send(&mut self, _flags: i32, _buf: &[u8]) {}
    fn try_recv(&mut self) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Clone, Default)]
struct RadioLog(Arc<Mutex<Vec<RadioJob>>>);

impl RadioLog {
    fn jobs(&self) -> Vec<RadioJob> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl RadioJobs for RadioLog {
    fn ask(&mut self, job: RadioJob) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(job);
    }

    fn warmed(&self) -> bool {
        false
    }
}

fn fc_root(stem: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("tempdir");
    for sub in slot::root::DIRS {
        std::fs::create_dir_all(d.path().join(sub)).expect("content dir");
    }
    // A `.nes` with no iNES magic is still a cart as far as the shelf is
    // concerned; nothing here runs a core.
    std::fs::write(
        d.path().join(format!("Games/FC/{stem}.nes")),
        vec![0u8; 0x100],
    )
    .expect("write rom");
    d
}

fn playing_fc(root: &Path, stem: &str) -> (App, RadioLog) {
    let mut a = common::app_playing_with_state(
        root,
        stem,
        common::StubSnapshot::boxed(),
        SlotState {
            cart_platform: Some(Platform::Fc),
            ..Default::default()
        },
    );
    // A session does this when it opens the core for a seated cart; the bare
    // app harness has no session, so it is done by hand.
    a.set_platform(Platform::Fc);
    a.set_core(Core::Nes);
    let log = RadioLog::default();
    a.set_radio_jobs(Box::new(log.clone()));
    (a, log)
}

#[test]
fn a_famicom_cart_reaches_the_link_menu() {
    let d = fc_root("Mario");
    let (mut a, log) = playing_fc(d.path(), "Mario");
    assert_eq!(a.platform(), Platform::Fc);

    a.apply(Action::GameMenu);

    assert_eq!(
        a.game_menu(),
        Some(GameMenu::Pick(LinkRow::Host)),
        "an FC cart never reached the link menu"
    );
    assert!(
        log.jobs().contains(&RadioJob::Warm),
        "the link menu opened without warming the radio"
    );
}

#[test]
fn a_famicom_link_swaps_roles_and_cancels_cleanly() {
    let d = fc_root("Mario");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.apply(Action::GameMenu);

    // Left/right swaps host and join, as on every other machine.
    a.apply(Action::GbaDown(Btn::Right));
    assert_eq!(a.game_menu(), Some(GameMenu::Pick(LinkRow::Join)));

    // B leaves without naming a player or leaving a starter behind.
    a.apply(Action::GbaDown(Btn::B));
    assert_eq!(a.game_menu(), None);
    assert_eq!(a.link_player(), None, "cancelling named a player anyway");
}

fn fc_root_with(stems: &[&str]) -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("tempdir");
    for sub in slot::root::DIRS {
        std::fs::create_dir_all(d.path().join(sub)).expect("content dir");
    }
    for stem in stems {
        std::fs::write(
            d.path().join(format!("Games/FC/{stem}.nes")),
            vec![0u8; 0x100],
        )
        .expect("write rom");
    }
    d
}

/// A Famicom link is a session, not a property of one cart: leaving the game
/// keeps both ends connected so the next cart can be played with the same
/// peer, which is the whole point of the link page.
#[test]
fn a_famicom_link_ends_when_leaving_the_game() {
    let d = fc_root_with(&["Mario", "Contra"]);
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.begin_link(0);

    a.apply(Action::Eject);

    assert!(
        !a.link_active(),
        "leaving the game left the host room running"
    );
    assert!(
        !matches!(a.phase(), slot::app::Phase::Playing { .. }),
        "the cart did not leave the slot"
    );
}

/// While linked, MENU opens the same room page as a 4P room instead of the
/// old "联机管理" option list.
#[test]
fn the_link_page_reports_the_session() {
    let d = fc_root_with(&["Mario", "Contra"]);
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.begin_link(0);
    a.apply(Action::GbaDown(Btn::Y));

    a.apply(Action::GameMenu);

    let view = a.room_panel_view().expect("the link page did not open");
    assert_eq!(view.title, "双人联机");
    assert_eq!(view.capacity, 2);
    assert_eq!(view.cards.len(), 2);
    assert!(
        view.actions.iter().any(|action| action.label.contains("断开联机")),
        "a linked session offers no way out: {view:?}"
    );
}

/// The joiner is asked before its own game is replaced: the host's new cart
/// is one A press away, and a "no" leaves everything where it was.
#[test]
fn the_joiner_is_asked_before_switching_games() {
    let d = fc_root_with(&["Mario", "Contra"]);
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.begin_link(1);

    a.ask_follow("Contra", "Contra", slot_store::Core::Nes.index() as u8);
    let (title, rows, _) = a.utility_text().expect("the question did not open");
    assert!(title.contains("Contra"), "the question names no game: {title}");
    assert!(rows.iter().any(|row| row == "加入这张卡"), "{rows:?}");
    assert!(rows.iter().any(|row| row == "取消"), "{rows:?}");

    // A on the first row accepts.
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        a.take_follow_answer(),
        Some(slot::app::FollowAnswer::Accept)
    );

    // The switch is an eject followed by a clean insert of the peer's cart.
    for _ in 0..600 {
        a.update(1.0 / 60.0);
        if a.seated_cart().map(|cart| cart.stem.as_str()) == Some("Contra")
            && matches!(a.phase(), slot::app::Phase::Inserting { .. })
        {
            break;
        }
    }
    assert_eq!(
        a.seated_cart().map(|cart| cart.stem.as_str()),
        Some("Contra"),
        "the follow did not insert the host's cart"
    );
    assert!(a.starting_clean(), "the host's state would not be applied");
    assert!(
        a.link_active(),
        "following must keep the session the cart came through"
    );
}

#[test]
fn a_declined_question_is_a_no_and_nothing_moves() {
    let d = fc_root_with(&["Mario", "Contra"]);
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.begin_link(1);
    a.ask_follow("Contra", "Contra", slot_store::Core::Nes.index() as u8);

    // B on the question: the same as 取消.
    a.apply(Action::GbaDown(Btn::B));

    assert_eq!(
        a.take_follow_answer(),
        Some(slot::app::FollowAnswer::Refuse(
            slot::cable::FollowRefusal::Declined
        ))
    );
    assert_eq!(
        a.seated_cart().map(|cart| cart.stem.as_str()),
        Some("Mario"),
        "declining switched the cart anyway"
    );
    assert!(a.link_active());
}

/// Following a Famicom cart adopts the host's FC core, not just the default
/// fceumm: fceumm and Nestopia cannot exchange the same save state.
#[test]
fn following_a_famicom_cart_adopts_the_hosts_core() {
    let d = fc_root_with(&["Mario", "Contra"]);
    // Plant the optional core so the app sees the host's choice as installed.
    let core_dir = d.path().join(slot::root::SYSTEM_CORES).join("nestopia");
    std::fs::create_dir_all(&core_dir).expect("nestopia dir");
    std::fs::write(
        core_dir.join(format!(
            "nestopia_libretro.{}",
            std::env::consts::DLL_EXTENSION
        )),
        b"",
    )
    .expect("plant nestopia");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.begin_link(1);

    a.ask_follow("Contra", "Contra", Core::Nestopia.index() as u8);
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        a.take_follow_answer(),
        Some(slot::app::FollowAnswer::Accept)
    );
    for _ in 0..600 {
        a.update(1.0 / 60.0);
        if a.seated_cart().map(|cart| cart.stem.as_str()) == Some("Contra")
            && matches!(a.phase(), slot::app::Phase::Inserting { .. })
        {
            break;
        }
    }
    let chosen = slot_store::read_selected_cores(d.path());
    assert_eq!(
        chosen.get("Contra"),
        Some(&Core::Nestopia),
        "the joiner kept fceumm instead of adopting the host's Nestopia"
    );
}

/// what makes "连一次，玩好几张卡" possible. This walks the real path,
/// SELECT+M → 联机管理 → 开始联机.
/// A four-pad capacity is a Famicom/fceumm property.  The same flag on a
/// Game Boy or Nestopia must not promise a port path the core does not have.
#[test]
fn a_joiner_roster_fills_the_other_seats() {
    let d = fc_root("Mario");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.set_link_capacity(LinkCapacity::Four);
    a.begin_link(2);
    a.apply_room_roster(&[slot::cable::RoomRosterEntry {
        seat: 1,
        ready: true,
        name: "客厅机".into(),
        game: "Mario".into(),
    }]);
    a.room_peer_ready(1);
    a.show_room_panel();

    let view = a.room_panel_view().expect("joiner room page");
    let p2 = view.cards.iter().find(|card| card.seat == 2).unwrap();
    assert_eq!(p2.name, "客厅机");
    assert!(
        p2.status.contains("就绪") || p2.status.contains("Ready"),
        "the roster game was not shown as ready: {}",
        p2.status
    );
}

#[test]
fn a_host_eject_ends_the_four_pad_room() {
    let d = fc_root_with(&["Mario", "Contra"]);
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.set_link_capacity(LinkCapacity::Four);
    a.begin_link(0);
    a.accept_room_wire(1, Box::new(NullWire));

    // A room lives with its game.  A kept listener re-armed the old room page on
    // the next cart, so the host saw a stale 1/4 lobby instead of a clean link
    // menu; the next game must start with no link state at all.
    a.apply(Action::Eject);
    assert!(!a.link_active(), "the host kept the stale room across a game exit");
    assert!(!a.room_panel_open(), "the room page survived the game exit");
    assert_eq!(
        a.link_capacity(),
        LinkCapacity::Two,
        "the next game inherited the four-pad room"
    );
}

#[test]
fn a_different_host_cart_offers_the_follow_action() {
    let d = fc_root("Mario");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.set_link_capacity(LinkCapacity::Four);
    a.begin_link(1);
    a.set_peer_game(Some(slot::cable::GameStart {
        platform: Platform::Fc as u8,
        core: Core::Nes as u8,
        rom: Default::default(),
        name: "Contra".into(),
    }));
    a.show_room_panel();

    let view = a.room_panel_view().expect("joiner room page");
    let host = view.cards.iter().find(|card| card.seat == 1).unwrap();
    assert_eq!(host.state, slot_ui::room_panel::RoomSeatState::Mismatch);
    assert!(
        view.action.contains("跟随") || view.action.contains("Follow"),
        "the mismatch page did not offer following: {}",
        view.action
    );
}

#[test]
fn a_four_pad_room_opens_the_seat_page() {
    let d = fc_root("Mario");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.set_link_capacity(LinkCapacity::Four);
    a.begin_link(0);
    a.accept_room_wire(1, Box::new(NullWire));
    let rom = slot::rom_id::digest_file(&d.path().join("Games/FC/Mario.nes")).unwrap();
    a.room_peer_game(
        1,
        Some(slot::cable::GameStart {
            platform: Platform::Fc.index() as u8,
            core: Core::Nes.index() as u8,
            rom,
            name: "Mario".into(),
        }),
    );
    a.room_peer_ready(1);

    assert!(a.room_panel_open(), "the room page did not open");
    let view = a.room_panel_view().expect("a four-pad room needs a panel");
    assert_eq!(view.cards.len(), 4);
    assert_eq!(view.badge, "2 / 4");
    assert!(
        view.action.contains('2'),
        "the start action lost its player count: {}",
        view.action
    );
    assert!(
        view.cards[2].status.contains("空") || view.cards[2].status.contains("Empty"),
        "P3 was not an empty seat: {}",
        view.cards[2].status
    );

    a.apply(Action::GbaDown(Btn::Right));
    a.apply(Action::GbaDown(Btn::Y));
    assert_eq!(a.take_room_kick(), Some(1), "Y did not remove P2");
}

#[test]
fn the_host_picker_draws_the_visible_two_four_segment() {
    let d = fc_root("Mario");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    let two = TexId::from_raw(901);
    let four = TexId::from_raw(902);
    a.set_link_capacity_faces(vec![(two, 210, 42), (four, 210, 42)]);

    a.apply(Action::GameMenu);
    let mut out = Vec::new();
    a.draw(&mut out);
    assert!(
        out.iter().any(|draw| matches!(*draw, Draw::Tex { tex, .. } if tex == two)),
        "the host picker did not draw the 2P side of the segment"
    );

    a.apply(Action::GbaDown(Btn::X));
    let mut out = Vec::new();
    a.draw(&mut out);
    assert!(
        out.iter().any(|draw| matches!(*draw, Draw::Tex { tex, .. } if tex == four)),
        "X did not switch the visible segment to 4P"
    );
}

#[test]
fn a_four_pad_capacity_only_opens_the_famicom_on_fceumm() {
    let d = fc_root("Mario");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    assert!(!a.link_four_player(), "two pads became four without being asked");

    a.set_link_capacity(LinkCapacity::Four);
    assert!(
        a.link_four_player(),
        "the Famicom/fceumm pair stayed two-player"
    );

    a.set_core(Core::Nestopia);
    assert!(
        !a.link_four_player(),
        "Nestopia was promised a four-pad path before it was verified"
    );

    a.set_core(Core::Nes);
    a.set_platform(Platform::Gba);
    assert!(
        !a.link_four_player(),
        "a Game Boy cart was opened for a Famicom four-pad room"
    );
}

#[test]
fn a_room_remembers_its_seats_and_the_joiner_learns_its_own() {
    let d = fc_root("Mario");
    let (mut a, _log) = playing_fc(d.path(), "Mario");
    a.set_link_capacity(LinkCapacity::Four);
    a.begin_link(0);
    a.room_peer_joined(1, Some("P2"));
    a.room_peer_joined(3, Some("P4"));
    assert_eq!(
        a.room_peers().iter().map(|peer| peer.seat).collect::<Vec<_>>(),
        vec![1, 3],
        "the room lost a seat"
    );

    // A joiner gets the host's assignment, not its provisional client id.
    let (mut joiner, _log) = playing_fc(d.path(), "Mario");
    joiner.begin_link(1);
    joiner.set_room_seat(2, 4);
    assert_eq!(joiner.link_client_id(), Some(2));
    assert_eq!(joiner.link_capacity(), LinkCapacity::Four);
}

#[test]
fn the_fc_mask_only_applies_to_the_famicom_and_only_when_switched_on() {
    let d = fc_root_with(&["Mario"]);
    std::fs::create_dir_all(d.path().join("Overlay/FC")).unwrap();
    std::fs::write(d.path().join("Overlay/FC/FC01.png"), b"x").unwrap();
    let mut a = common::app_playing_with_state(
        d.path(),
        "Mario",
        common::StubSnapshot::boxed(),
        SlotState {
            cart_platform: Some(Platform::Fc),
            fc_mask: Some("FC01.png".to_string()),
            ..Default::default()
        },
    );
    a.set_platform(Platform::Fc);
    assert!(a.fc_mask_wanted(), "the switch is on but the mask is not wanted");
    a.set_platform(Platform::Gba);
    assert!(
        !a.fc_mask_wanted(),
        "a Game Boy cart must not get the Famicom mask"
    );
}