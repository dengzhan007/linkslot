mod common;

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slot::app::{
    App, GameMenu, LinkLegend, LinkRow, Phase, LINKED_HOLD_MS, LINK_LOST_MS, UNPLUG_HOLD_MS,
};
use slot::emu::{CoreState, EmuHandle, Speed};
use slot::link_kind::LinkKind;
use slot::link_net::{Cancel, TcpLink};
use slot::link_radio::{LinkRole, RadioJob, RadioJobs};
use slot::link_start::{LinkFail, LinkStarter, LinkStep};
use slot::persist::{self, Snapshot};
use slot::session::Session;
use slot_input::{Action, Btn, Millis, RawEvent};
use slot_retro::{ButtonMask, LinkChannel, NETPACKET_RELIABLE};
use slot_store::{write_slot_state, Core, Platform, SlotState};
use slot_ui::{arrows_hint_face, hint_face, Draw, TexId, Toast, HINT_EDGE, OUT_H, OUT_W};
use tempfile::TempDir;

const BAIL: Duration = Duration::from_secs(5);

fn playing_on(core: Core) -> (App, TempDir) {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    common::write_retail_header(&d, "Emerald", "POKEMON RUBY", "AXVE");
    let mut app = common::boot(d.path());
    app.apply(Action::Insert);
    app.set_core(core);
    app.on_core_ready();
    for _ in 0..120 {
        app.update(1.0 / 60.0);
    }
    assert!(matches!(app.phase(), Phase::Playing { .. }), "never seated");
    (app, d)
}

fn fake_starter(
    socket: impl FnMut(u16, &Cancel) -> io::Result<TcpLink> + Send + 'static,
) -> LinkStarter {
    LinkStarter::spawn_with(
        Box::new(|_, _| Ok(())),
        Box::new(|| {}),
        LinkRole::Host,
        0,
        Box::new(socket),
    )
}

/// A raw far end that speaks the first LINK_MODE frame like a current host.
fn dummy_host(port: u16) -> TcpLink {
    let mut host = TcpLink::host("127.0.0.1", port).expect("host");
    host.send(
        NETPACKET_RELIABLE,
        &slot::cable::link_mode_packet(slot::cable::LinkMode::Pair, 2),
    );
    host
}

fn io_err(kind: io::ErrorKind) -> io::Error {
    io::Error::new(kind, "from a test")
}

fn settle(app: &mut App) {
    let deadline = Instant::now() + BAIL;
    while matches!(app.game_menu(), Some(GameMenu::Working { .. })) {
        app.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
        assert!(Instant::now() < deadline, "the overlay never left Working");
    }
}

fn fake_roles(app: &mut App) -> Vec<(TexId, u32, u32)> {
    let faces: Vec<(TexId, u32, u32)> = (0..LinkRow::ALL.len())
        .map(|i| (TexId::from_raw(700 + i), 120 + 40 * i as u32, 40))
        .collect();
    app.set_link_menu_faces(faces.clone());
    faces
}

#[test]
fn select_and_menu_open_the_link_screen_on_host() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    assert_eq!(app.game_menu(), Some(GameMenu::Pick(LinkRow::Host)));
    assert!(matches!(app.phase(), Phase::Playing { .. }));
}

#[test]
fn the_link_screen_opens_under_mgba_on_its_own_cable() {
    let (mut app, _d) = playing_on(Core::Mgba);
    app.apply(Action::GameMenu);
    assert_eq!(
        app.game_menu(),
        Some(GameMenu::Pick(LinkRow::Host)),
        "mGBA did not offer the link it carries"
    );
    assert_eq!(
        app.toast(),
        None,
        "it opened the screen and banished it too"
    );
}

#[test]
fn the_link_screen_on_gpsp_says_nothing_in_the_banner() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    assert!(app.game_menu_open());
    assert_eq!(app.toast(), None);
}

#[test]
fn left_and_right_swap_host_and_join_and_the_screen_remembers() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.game_menu(), Some(GameMenu::Pick(LinkRow::Join)));
    app.apply(Action::GbaDown(Btn::Left));
    assert_eq!(app.game_menu(), Some(GameMenu::Pick(LinkRow::Host)));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::B));
    assert!(!app.game_menu_open());
    app.apply(Action::GameMenu);
    assert_eq!(
        app.game_menu(),
        Some(GameMenu::Pick(LinkRow::Join)),
        "the last role was forgotten"
    );
}

#[test]
fn b_on_pick_hands_the_game_back() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::B));
    assert!(!app.game_menu_open());
    assert!(matches!(app.phase(), Phase::Playing { .. }));
}

#[test]
fn the_game_menu_does_not_open_on_the_shelf() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut app = common::boot(d.path());
    app.apply(Action::GameMenu);
    assert!(!app.game_menu_open(), "the shelf raised the in-game menu");
    assert!(matches!(app.phase(), Phase::Shelf));
    app.apply(Action::QuickMenu);
    assert!(
        matches!(app.phase(), Phase::QuickMenu { .. }),
        "the shelf lost its quick menu"
    );
}

#[test]
fn the_host_is_client_zero_and_the_joiner_client_one() {
    assert_eq!(LinkRow::Host.client_id(), 0);
    assert_eq!(LinkRow::Join.client_id(), 1);
    assert_eq!(LinkRow::Host.role(), LinkRole::Host);
    assert_eq!(LinkRow::Join.role(), LinkRole::Join);
    assert_eq!(LinkRow::from_client_id(0), LinkRow::Host);
    assert_eq!(LinkRow::from_client_id(1), LinkRow::Join);
    assert_eq!(LinkRow::Host.other(), LinkRow::Join);
}

#[test]
fn a_on_pick_starts_the_link_in_the_picked_role() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::A));
    assert!(
        matches!(
            app.game_menu(),
            Some(GameMenu::Working {
                role: LinkRow::Join,
                step: LinkStep::Radio,
                ..
            })
        ),
        "A did not start a joiner: {:?}",
        app.game_menu()
    );
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
}

#[test]
fn creating_a_host_opens_the_room_before_a_joiner_arrives() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.start_link(
        fake_starter(|_, _| Err(io_err(io::ErrorKind::TimedOut))),
        0,
    );

    assert!(
        app.link_active(),
        "the host only became live after the first TCP handshake"
    );
    assert!(matches!(
        app.game_menu(),
        Some(GameMenu::Working {
            role: LinkRow::Host,
            ..
        })
    ));
    app.end_link();
}

#[test]
fn each_failure_says_which_one_it_was() {
    for (kind, want) in [
        (io::ErrorKind::TimedOut, LinkFail::NobodyCame),
        (io::ErrorKind::ConnectionRefused, LinkFail::PeerVanished),
    ] {
        let (mut app, _d) = playing_on(Core::Gpsp);
        app.apply(Action::GameMenu);
        app.start_link(fake_starter(move |_, _| Err(io_err(kind))), 1);
        settle(&mut app);
        assert!(matches!(app.game_menu(), Some(GameMenu::Failed { fail, .. }) if fail == want));
    }
    let lines: Vec<&str> = [
        LinkFail::Radio,
        LinkFail::NobodyCame,
        LinkFail::PeerVanished,
    ]
    .iter()
    .map(|f| f.line())
    .collect();
    assert_eq!(
        lines.len(),
        lines.iter().collect::<std::collections::HashSet<_>>().len(),
        "two failures share a sentence, which is a generic 'link failed' in disguise"
    );
}

#[test]
fn b_on_a_failure_puts_the_player_back_in_the_game() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    app.start_link(fake_starter(|_, _| Err(io_err(io::ErrorKind::TimedOut))), 1);
    settle(&mut app);
    assert!(matches!(
        app.game_menu(),
        Some(GameMenu::Failed {
            fail: LinkFail::NobodyCame,
            ..
        })
    ));
    app.apply(Action::GbaDown(Btn::B));
    assert!(!app.game_menu_open());
    assert!(
        matches!(app.phase(), Phase::Playing { .. }),
        "a failed link ate the session"
    );
    assert!(!app.link_active(), "a failed link started a session anyway");
}

#[test]
fn a_cancelled_link_says_nothing_and_returns_to_the_game() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    app.start_link(
        fake_starter(|_, cancel: &Cancel| {
            let deadline = Instant::now() + BAIL;
            while !cancel.is_cancelled() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(io_err(io::ErrorKind::Interrupted))
        }),
        0,
    );
    app.update(1.0 / 60.0);
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
    assert!(!app.game_menu_open(), "the cancel left a screen behind");
    assert!(matches!(app.phase(), Phase::Playing { .. }));
}

#[test]
fn a_link_that_comes_up_holds_linked_for_a_second_then_hands_the_game_back() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    let port = common::free_port();
    let far = std::thread::spawn(move || dummy_host(port));
    std::thread::sleep(Duration::from_millis(150));
    app.start_link(
        fake_starter(move |_, _| TcpLink::join("127.0.0.1", port)),
        0,
    );
    settle(&mut app);
    let _far = far.join().expect("host thread");

    assert!(matches!(
        app.game_menu(),
        Some(GameMenu::Linked {
            role: LinkRow::Host,
            ..
        })
    ));
    assert!(
        app.link_active(),
        "the session waited for the screen instead of starting"
    );
    let (client_id, _transport) = app.take_link_transport().expect("no transport handed on");
    assert_eq!(client_id, 0);

    for press in [Btn::A, Btn::B] {
        app.apply(Action::GbaDown(press));
    }
    app.apply(Action::GameMenu);
    assert!(
        matches!(app.game_menu(), Some(GameMenu::Linked { .. })),
        "the hold took a press"
    );

    let frames = (LINKED_HOLD_MS as f32 / (1000.0 / 60.0)) as usize;
    for _ in 0..frames - 2 {
        app.update(1.0 / 60.0);
    }
    assert!(app.game_menu_open(), "LINKED left before its second");
    for _ in 0..4 {
        app.update(1.0 / 60.0);
    }
    assert!(!app.game_menu_open(), "LINKED never handed the game back");
    assert!(app.link_active());
}

#[test]
fn a_peer_lost_during_the_hold_closes_the_screen_and_breaks_the_badge() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    let port = common::free_port();
    let far = std::thread::spawn(move || dummy_host(port));
    std::thread::sleep(Duration::from_millis(150));
    app.start_link(
        fake_starter(move |_, _| TcpLink::join("127.0.0.1", port)),
        1,
    );
    settle(&mut app);
    let _far = far.join().expect("host thread");
    assert!(matches!(app.game_menu(), Some(GameMenu::Linked { .. })));
    app.peer_lost();
    assert!(
        !app.game_menu_open(),
        "LINKED stayed up over a link that just died"
    );
    assert_eq!(app.link_badge(), slot_ui::LinkBadge::JoinedLost);
}

#[test]
fn b_during_the_radio_step_does_not_hand_the_game_back_early() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    let (release, held) = channel::<()>();
    app.start_link(
        LinkStarter::spawn_with(
            Box::new(move |_, _| {
                held.recv().expect("released");
                Ok(())
            }),
            Box::new(|| {}),
            LinkRole::Host,
            0,
            Box::new(|_, cancel: &Cancel| {
                Err(io_err(if cancel.is_cancelled() {
                    io::ErrorKind::Interrupted
                } else {
                    io::ErrorKind::TimedOut
                }))
            }),
        ),
        0,
    );
    for _ in 0..10 {
        app.update(1.0 / 60.0);
    }
    app.apply(Action::GbaDown(Btn::B));
    for _ in 0..10 {
        app.update(1.0 / 60.0);
    }
    assert!(
        matches!(app.game_menu(), Some(GameMenu::Working { .. })),
        "B handed the game back while the radio was still coming up behind it"
    );
    release.send(()).expect("release the radio");
    settle(&mut app);
    assert!(!app.game_menu_open(), "the cancel never landed at all");
}

#[test]
fn a_shut_lid_cancels_the_link_it_interrupted() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    let cancelled = Arc::new(AtomicBool::new(false));
    let seen = cancelled.clone();
    app.start_link(
        fake_starter(move |_, cancel: &Cancel| {
            let deadline = Instant::now() + BAIL;
            while !cancel.is_cancelled() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            seen.store(cancel.is_cancelled(), Ordering::SeqCst);
            Err(io_err(io::ErrorKind::Interrupted))
        }),
        0,
    );
    app.update(1.0 / 60.0);
    app.apply(Action::LidClose);
    // The app ends the link; the session finalises it (says goodbye on the
    // wires, then cancels the starter and takes the radio down).  This test
    // drives the app alone, so it answers with `link_closed`.
    app.link_closed();
    assert!(
        !app.game_menu_open(),
        "the overlay outlived the game it was drawn over"
    );
    let deadline = Instant::now() + BAIL;
    while !cancelled.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        cancelled.load(Ordering::SeqCst),
        "a starter dropped mid-wait leaves a host's access point up for thirty seconds"
    );
}

#[test]
fn the_shortcut_opens_the_link_page_over_a_live_session() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    let log = watched(&mut app);
    app.begin_link(0);
    app.apply(Action::GameMenu);
    assert!(
        app.utility_text().is_some(),
        "the shortcut did not open the in-game link page"
    );
    assert!(app.link_active(), "opening the screen ended the session");
    assert_eq!(app.toast(), None, "nothing has happened to announce yet");
    assert!(
        log.jobs().is_empty(),
        "the radio was touched by a screen that only opened"
    );
}

#[test]
fn b_leaves_the_session_running() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.begin_link(0);
    app.apply(Action::GameMenu);
    let log = watched(&mut app);
    app.apply(Action::GbaDown(Btn::B));
    assert!(!app.game_menu_open(), "B did not leave the screen");
    assert!(app.link_active(), "B ended the session it was opened over");
    assert!(
        !log.jobs().contains(&RadioJob::Cool),
        "leaving a live session cooled the radio it runs on"
    );
}

#[test]
fn a_ends_the_session_and_says_so() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.begin_link(0);
    app.apply(Action::GameMenu);
    // 联机 while linked opens the room page; Y asks before dropping the peer.
    app.room_panel_view().expect("the link page did not open");
    app.apply(Action::GbaDown(Btn::Y));
    let log = watched(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    assert!(!app.link_active(), "A left the session running");
    assert_eq!(app.toast(), Some(Toast::LinkEnded));
    assert!(
        matches!(app.game_menu(), Some(GameMenu::Unplug { .. })),
        "A did not put the plug back out: {:?}",
        app.game_menu()
    );
    for _ in 0..((UNPLUG_HOLD_MS / 16 + 4) as usize) {
        app.update(1.0 / 60.0);
    }
    assert!(!app.game_menu_open(), "the screen stayed up over the game");
    // The radio waits for the session to say goodbye on its wires first; the
    // session answers with `link_closed` (this test drives the app alone).
    assert!(
        log.jobs().is_empty(),
        "the radio went down before the session could say goodbye: {:?}",
        log.jobs()
    );
    app.link_closed();
    assert_eq!(log.jobs(), vec![RadioJob::Down, RadioJob::Cool]);
}

#[test]
fn a_peer_ending_the_link_unplugs_the_joiner() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.begin_link(1);
    assert!(!app.game_menu_open(), "nothing should be on screen yet");

    app.peer_ended();

    assert!(
        !app.link_active(),
        "the ending waited on the animation instead of the other way round"
    );
    assert!(
        matches!(app.game_menu(), Some(GameMenu::Unplug { .. })),
        "the far end's ending did not unplug on this device: {:?}",
        app.game_menu()
    );
    let (title, detail, _) = app.notice_view().expect("no notice was raised");
    assert_eq!(title, "联机已断开");
    assert!(detail.contains("结束"), "{detail}");

    for _ in 0..((UNPLUG_HOLD_MS / 16 + 4) as usize) {
        app.update(1.0 / 60.0);
    }
    assert!(
        !app.game_menu_open(),
        "the unplug screen never left by itself"
    );
}

#[test]
fn the_link_screen_draws_its_role_over_the_game() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    let roles = fake_roles(&mut app);
    app.apply(Action::GameMenu);
    let mut out = Vec::new();
    app.draw(&mut out);
    let scrim = out
        .iter()
        .position(|d| {
            matches!(*d, Draw::Rect { w, h, colour, .. }
        if w == OUT_W as f32 && h == OUT_H as f32 && {
            let bg = slot_ui::switch_style::bg();
            colour == [
                bg[0] as f32 / 255.0,
                bg[1] as f32 / 255.0,
                bg[2] as f32 / 255.0,
                1.0,
            ]
        })
        })
        .expect("the screen drew no Switch ground over the game");
    let host = out
        .iter()
        .position(|d| matches!(*d, Draw::Tex { tex, .. } if tex == roles[0].0))
        .expect("HOST never reached the frame");
    assert!(host > scrim);
}

fn session_playing_on_gpsp() -> (Session, TempDir, Millis) {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    common::write_retail_header(&d, "Emerald", "POKEMON RUBY", "AXVE");
    slot_store::write_selected_core(d.path(), "Emerald", Core::Gpsp).expect("write core");
    write_slot_state(
        d.path(),
        &SlotState {
            cart: Some("Emerald".into()),
            clock_set: true,
            utc_offset_min: 0,
            ..Default::default()
        },
    )
    .expect("write slot.state");
    let mut s = common::boot_session(d.path().to_path_buf());
    let mut now: Millis = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(s.app().phase(), Phase::Playing { .. }) {
        assert!(Instant::now() < deadline, "the cart never seated");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    (s, d, now)
}

fn step(s: &mut Session, now: &mut Millis, events: &[RawEvent]) {
    *now += 16;
    s.feed(events.iter().copied(), *now);
    s.update(1.0 / 60.0);
}

fn runs_at(s: &mut Session, now: &mut Millis, want: Speed) -> bool {
    let deadline = Instant::now() + BAIL;
    while s.observed_speed() != Some(want) {
        if Instant::now() >= deadline {
            return false;
        }
        step(s, now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

#[test]
fn the_open_menu_pauses_the_game_underneath_it() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    assert!(
        runs_at(&mut s, &mut now, Speed::Normal),
        "the game never started running, so pausing it proves nothing"
    );
    step(
        &mut s,
        &mut now,
        &[RawEvent::Down(Btn::Select), RawEvent::Down(Btn::Menu)],
    );
    assert!(
        s.app().game_menu_open(),
        "SELECT+MENU never reached the app through the gesture layer"
    );
    assert!(
        runs_at(&mut s, &mut now, Speed::Paused),
        "the game ran on behind the menu"
    );
}

#[test]
fn a_started_link_reaches_the_emulator_thread_with_its_transport() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    let port = common::free_port();
    let far = std::thread::spawn(move || dummy_host(port));
    std::thread::sleep(Duration::from_millis(150));
    s.app_mut().start_link(
        fake_starter(move |_, _| TcpLink::join("127.0.0.1", port)),
        1,
    );
    let deadline = Instant::now() + BAIL;
    while s.app().game_menu_open() {
        assert!(Instant::now() < deadline, "the link never came up");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    let _far = far.join().expect("host thread");
    assert!(s.app().link_active(), "no session started at all");
    assert_eq!(s.app().link_client_id(), Some(1), "the joiner is client 1");
    let deadline = Instant::now() + BAIL;
    while !s.emu().is_some_and(|e| e.net().is_active()) {
        assert!(
            Instant::now() < deadline,
            "the transport never reached the emulator thread"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_button_the_menu_is_using_never_reaches_the_game() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    step(
        &mut s,
        &mut now,
        &[RawEvent::Down(Btn::Select), RawEvent::Down(Btn::Menu)],
    );
    assert!(s.app().game_menu_open(), "the chord never reached the app");
    step(&mut s, &mut now, &[RawEvent::Down(Btn::A)]);
    assert_eq!(
        s.emu().expect("a core is running").input(),
        ButtonMask(0),
        "the press that picked a row was handed to the game as well"
    );
}

#[test]
fn a_dropped_peer_breaks_the_badge_and_ends_the_session_end_to_end() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    let port = common::free_port();
    let far = std::thread::spawn(move || dummy_host(port));
    std::thread::sleep(Duration::from_millis(150));
    s.app_mut().start_link(
        fake_starter(move |_, _| TcpLink::join("127.0.0.1", port)),
        1,
    );
    let deadline = Instant::now() + BAIL;
    while s.app().game_menu_open() {
        assert!(Instant::now() < deadline, "the link never came up");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    let far = far.join().expect("host thread");

    let deadline = Instant::now() + BAIL;
    while !(s.app().link_active() && s.emu().is_some_and(|e| e.net().is_active())) {
        assert!(
            Instant::now() < deadline,
            "the link never went live on both sides"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(2));
    }

    drop(far);

    let deadline = Instant::now() + BAIL;
    while s.app().link_badge() != slot_ui::LinkBadge::JoinedLost {
        assert!(Instant::now() < deadline, "the badge never broke");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(2));
    }

    let margin_steps = (LINK_LOST_MS / 16) as usize + 30;
    for _ in 0..margin_steps {
        step(&mut s, &mut now, &[]);
    }
    assert!(!s.app().link_active(), "the session never ended");

    let deadline = Instant::now() + BAIL;
    while s.emu().is_some_and(|e| e.net().is_active()) {
        assert!(
            Instant::now() < deadline,
            "bridge_link never carried the ending to the emulator thread"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_peer_that_ends_the_link_ends_this_session_without_waiting_out_the_timeout() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    let port = common::free_port();
    let far = std::thread::spawn(move || dummy_host(port));
    std::thread::sleep(Duration::from_millis(150));
    s.app_mut().start_link(
        fake_starter(move |_, _| TcpLink::join("127.0.0.1", port)),
        1,
    );
    let deadline = Instant::now() + BAIL;
    while s.app().game_menu_open() {
        assert!(Instant::now() < deadline, "the link never came up");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut far = far.join().expect("host thread");

    let deadline = Instant::now() + BAIL;
    while !(s.app().link_active() && s.emu().is_some_and(|e| e.net().is_active())) {
        assert!(
            Instant::now() < deadline,
            "the link never went live on both sides"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(2));
    }

    far.send_end();
    assert!(
        !far.is_closed(),
        "the far socket was already closed, so nothing below is about the message"
    );

    let began = now;
    let deadline = Instant::now() + BAIL;
    while s.app().link_active() {
        assert!(
            Instant::now() < deadline,
            "the far end's ending never reached this session"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(2));
    }

    assert!(
        now - began < LINK_LOST_MS,
        "the session took {}ms to end, which is the lost-peer timeout rather than the message",
        now - began
    );
    let (title, detail, _) = s
        .app()
        .notice_view()
        .expect("the link ending said nothing");
    assert_eq!(title, "联机已断开");
    assert!(
        detail.contains("结束"),
        "the notice did not say the far end ended it: {detail}"
    );
    assert_eq!(
        s.app().link_badge(),
        slot_ui::LinkBadge::Off,
        "a deliberate ending broke the badge as if the peer had vanished"
    );

    let deadline = Instant::now() + BAIL;
    while s.emu().is_some_and(|e| e.net().is_active()) {
        assert!(
            Instant::now() < deadline,
            "bridge_link never carried the ending to the emulator thread"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn fake_link_sprites() -> slot::link_screen::LinkSprites {
    let s = |n: usize| slot::link_screen::Sprite {
        tex: TexId::from_raw(n),
        w: 10,
        h: 10,
    };
    slot::link_screen::LinkSprites {
        port: s(1),
        plug_host: s(2),
        plug_join: s(3),
        adapter: s(4),
        router: s(16),
        hotspot_host: s(17),
        hotspot_join: s(18),
        wifi_host: s(19),
        wifi_join: s(20),
        wifi_line_host: s(21),
        wifi_line_join: s(22),
        hotspot_arcs_cyan: [s(23), s(24), s(25)],
        hotspot_arcs_amber: [s(26), s(27), s(28)],
        hotspot_arcs_amber_solid: [s(34), s(35), s(36)],
        ring_cyan: s(29),
        ring_amber: s(30),
        dot_cyan: s(31),
        dot_amber: s(32),
        check: s(33),
        arcs_right: [s(7), s(8), s(9)],
        arcs_left: [s(10), s(11), s(12)],
        clicks: s(13),
        arrow_left: s(14),
        arrow_right: s(15),
    }
}

fn seated_on_gpsp(d: &TempDir) -> App {
    seated_on(d, Core::Gpsp)
}

fn seated_on(d: &TempDir, core: Core) -> App {
    seated_on_platform(d, core, Platform::Gba)
}

fn seated_on_platform(d: &TempDir, core: Core, platform: Platform) -> App {
    let mut app = common::boot(d.path());
    app.apply(Action::Insert);
    app.set_core(core);
    app.set_platform(platform);
    app.on_core_ready();
    for _ in 0..120 {
        app.update(1.0 / 60.0);
    }
    app.set_link_sprites(fake_link_sprites());
    app
}

fn open_link_screen(d: &TempDir) -> Vec<Draw> {
    let mut app = seated_on_gpsp(d);
    app.apply(Action::GameMenu);
    let mut out = Vec::new();
    app.draw(&mut out);
    out
}

#[test]
fn a_pokemon_cart_shows_the_adapter() {
    let d = common::tmp_root_with_carts(&["Zzz"]);
    common::write_retail_header(&d, "Pokemon Emerald", "POKEMON EMER", "BPEE");
    let out = open_link_screen(&d);
    assert!(
        out.iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == TexId::from_raw(4))),
        "no adapter"
    );
    assert!(
        !out.iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == TexId::from_raw(2))),
        "a plug on a wireless cart"
    );
}

#[test]
fn a_pokemon_hack_shows_the_cable() {
    let d = common::tmp_root_with_carts(&["Zzz"]);
    common::write_retail_header(&d, "Pokemon Emerald", "POKEMON EMER", "BPEE");
    let rom = d.path().join("Games/GBA").join("Pokemon Emerald.gba");
    let mut bytes = std::fs::read(&rom).expect("read rom");
    bytes[3] = 0;
    std::fs::write(&rom, bytes).expect("rewrite rom");
    let out = open_link_screen(&d);
    assert!(
        out.iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == TexId::from_raw(2))),
        "no plug"
    );
    assert!(
        !out.iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == TexId::from_raw(4))),
        "the adapter on a Pokémon hack"
    );
}

fn select(app: &mut App) {
    app.apply(Action::GbaDown(Btn::Select));
    app.apply(Action::GbaUp(Btn::Select));
}

fn drawn_hardware(app: &App) -> LinkKind {
    let mut out = Vec::new();
    app.draw(&mut out);
    let drew = |n: usize| {
        out.iter().any(|d| {
            matches!(*d, Draw::Tex { tex, .. } | Draw::Turned { tex, .. }
                if tex == TexId::from_raw(n))
        })
    };
    match (drew(2) || drew(3), drew(4)) {
        (true, false) => LinkKind::Cable,
        (false, true) => LinkKind::Wireless,
        other => panic!("the screen drew (plug, adapter) = {other:?}"),
    }
}

fn reaches_waiting(app: &mut App) -> bool {
    let deadline = Instant::now() + BAIL;
    while !matches!(
        app.game_menu(),
        Some(GameMenu::Working {
            step: LinkStep::Waiting,
            ..
        })
    ) {
        if Instant::now() >= deadline {
            return false;
        }
        app.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

fn idle(app: &mut App, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        app.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn switched_and_picked() -> (App, TempDir) {
    let (mut app, d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::Right));
    select(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    (app, d)
}

#[test]
fn select_on_pick_switches_the_hardware_and_the_cart_keeps_it() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.set_link_sprites(fake_link_sprites());
    app.apply(Action::GameMenu);
    assert_eq!(
        drawn_hardware(&app),
        LinkKind::Cable,
        "the test cart's own header links by cable"
    );
    select(&mut app);
    assert_eq!(
        drawn_hardware(&app),
        LinkKind::Wireless,
        "SELECT switched nothing"
    );
    assert_eq!(
        app.game_menu(),
        Some(GameMenu::Pick(LinkRow::Host)),
        "SELECT did more than switch the hardware"
    );
    app.apply(Action::GbaDown(Btn::B));
    app.apply(Action::GameMenu);
    assert_eq!(
        drawn_hardware(&app),
        LinkKind::Wireless,
        "the switch was forgotten when the screen closed"
    );
    select(&mut app);
    assert_eq!(
        drawn_hardware(&app),
        LinkKind::Cable,
        "SELECT only goes one way"
    );
}

#[test]
fn a_in_the_mode_the_game_already_runs_starts_the_link_straight_away() {
    let _link = common::link_port_lock();
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::Right));
    select(&mut app);
    select(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        app.take_link_reload(),
        None,
        "a mode the game already runs asked for a reload"
    );
    assert!(reaches_waiting(&mut app), "A started no link");
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
}

#[test]
fn a_in_a_switched_mode_asks_for_the_game_to_reload_first() {
    let _link = common::link_port_lock();
    let (mut app, _d) = switched_and_picked();
    assert_eq!(
        app.take_link_reload(),
        Some(("Emerald".to_string(), "rfu")),
        "no reload asked for, or the wrong one"
    );
    assert_eq!(
        app.take_link_reload(),
        None,
        "the request was handed on twice"
    );
    assert!(
        matches!(
            app.game_menu(),
            Some(GameMenu::Working {
                role: LinkRow::Join,
                step: LinkStep::Radio,
                ..
            })
        ),
        "the screen did not go to its first step: {:?}",
        app.game_menu()
    );
    idle(&mut app, 150);
    assert!(
        matches!(
            app.game_menu(),
            Some(GameMenu::Working {
                step: LinkStep::Radio,
                ..
            })
        ),
        "a link started before the game reloaded: {:?}",
        app.game_menu()
    );
}

#[test]
fn the_reload_finishing_starts_the_link() {
    let _link = common::link_port_lock();
    let (mut app, _d) = switched_and_picked();
    let Some(GameMenu::Working { since, .. }) = app.game_menu() else {
        panic!("A did not start working: {:?}", app.game_menu());
    };
    app.take_link_reload().expect("no reload asked for");
    idle(&mut app, 50);
    app.link_reload_done();
    assert!(
        matches!(
            app.game_menu(),
            Some(GameMenu::Working { role: LinkRow::Join, since: s, .. }) if s == since
        ),
        "the screen started over: {:?}",
        app.game_menu()
    );
    assert!(
        reaches_waiting(&mut app),
        "the reload finished and no link started"
    );
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
}

#[test]
fn b_during_the_reload_hands_the_game_back_once_it_finishes() {
    let _link = common::link_port_lock();
    let (mut app, _d) = switched_and_picked();
    app.take_link_reload().expect("no reload asked for");
    app.apply(Action::GbaDown(Btn::B));
    idle(&mut app, 50);
    assert!(
        matches!(app.game_menu(), Some(GameMenu::Working { .. })),
        "B handed the game back while it was still loading"
    );
    app.link_reload_done();
    assert!(!app.game_menu_open(), "the cancel left a screen behind");
    assert!(matches!(app.phase(), Phase::Playing { .. }));
    idle(&mut app, 150);
    assert!(!app.game_menu_open(), "a link started anyway");
    assert!(!app.link_active());
}

#[test]
fn a_reload_that_fails_goes_back_to_the_mode_the_game_came_from() {
    let _link = common::link_port_lock();
    let (mut app, _d) = switched_and_picked();
    app.set_link_sprites(fake_link_sprites());
    assert_eq!(app.take_link_reload(), Some(("Emerald".to_string(), "rfu")));
    app.link_reload_failed();
    assert_eq!(
        app.take_link_reload(),
        Some(("Emerald".to_string(), "auto")),
        "the reload that failed did not go back to the mode the game came from"
    );
    assert!(
        matches!(app.game_menu(), Some(GameMenu::Working { .. })),
        "the screen closed with the game still loading behind it"
    );
    app.link_reload_done();
    assert!(
        !app.game_menu_open(),
        "the screen stayed up over a switch that never happened"
    );
    assert!(matches!(app.phase(), Phase::Playing { .. }));
    assert!(
        app.refusal_active(app.now()),
        "the game came back without saying the switch was refused"
    );
    idle(&mut app, 150);
    assert!(!app.game_menu_open(), "a link started anyway");
    assert!(!app.link_active());
    app.apply(Action::GameMenu);
    assert_eq!(
        drawn_hardware(&app),
        LinkKind::Cable,
        "the cart kept the switch that failed"
    );
}

#[test]
fn a_game_that_loads_in_neither_mode_comes_back_out_refused() {
    let _link = common::link_port_lock();
    let (mut app, _d) = switched_and_picked();
    app.take_link_reload().expect("no reload asked for");
    app.link_reload_failed();
    app.take_link_reload().expect("no way back asked for");
    app.link_reload_failed();
    assert_eq!(app.take_link_reload(), None, "a third load was asked for");
    assert!(!app.game_menu_open(), "the screen outlived the game");
    assert!(
        matches!(app.phase(), Phase::Ejecting { .. }),
        "the cart stayed seated with no game: {:?}",
        app.phase()
    );
    assert!(
        app.alert_visible(),
        "the cart came out without saying it was refused"
    );
    for _ in 0..120 {
        app.update(1.0 / 60.0);
    }
    assert!(matches!(app.phase(), Phase::Shelf), "{:?}", app.phase());
}

#[test]
fn a_lid_shut_over_a_game_that_loads_in_neither_mode_opens_onto_the_shelf() {
    let _link = common::link_port_lock();
    let (mut app, _d) = switched_and_picked();
    app.take_link_reload().expect("no reload asked for");
    app.apply(Action::LidClose);
    assert!(matches!(app.phase(), Phase::Doze { .. }));
    app.link_reload_failed();
    assert_eq!(
        app.take_link_reload(),
        Some(("Emerald".to_string(), "auto")),
        "the shut lid dropped the way back"
    );
    app.link_reload_failed();
    app.apply(Action::LidOpen);
    assert!(
        matches!(app.phase(), Phase::Shelf),
        "the lid opened onto a cart with no game: {:?}",
        app.phase()
    );
}

#[test]
fn select_is_refused_where_gpsp_would_link_the_same_either_way() {
    let _link = common::link_port_lock();
    let d = common::tmp_root_with_carts(&["Zzz"]);
    common::write_retail_header(&d, "Mario Golf", "MARIO GOLF", "BMGE");
    let mut app = seated_on_gpsp(&d);
    app.apply(Action::GameMenu);
    assert_eq!(drawn_hardware(&app), LinkKind::Wireless);
    app.apply(Action::GbaDown(Btn::Right));
    select(&mut app);
    assert!(app.refusal_active(app.now()), "SELECT was not refused");
    assert_eq!(
        drawn_hardware(&app),
        LinkKind::Wireless,
        "a plug drawn over a game gpSP links by adapter"
    );
    assert_eq!(app.game_menu(), Some(GameMenu::Pick(LinkRow::Join)));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        app.take_link_reload(),
        None,
        "a reload for a mode gpSP would not change"
    );
    assert!(reaches_waiting(&mut app), "A started no link");
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
}

#[test]
fn a_reloads_only_for_a_serial_the_core_was_not_loaded_with() {
    let _link = common::link_port_lock();
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.set_link_loaded("rfu");
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::Right));
    select(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        app.take_link_reload(),
        None,
        "the adapter, picked over a core loaded on rfu, asked for a reload"
    );
    assert!(reaches_waiting(&mut app), "A started no link");
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
    app.apply(Action::GameMenu);
    select(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        app.take_link_reload(),
        Some(("Emerald".to_string(), "auto")),
        "the cable, picked over a core loaded on rfu, linked without a reload"
    );
}

struct RefusedResume;

impl Snapshot for RefusedResume {
    fn state(&self) -> Option<Vec<u8>> {
        Some(vec![0; 8])
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        None
    }

    fn thumb(&self) -> Option<Vec<u8>> {
        None
    }

    fn load(&self, _state: Vec<u8>) {}

    fn resume_trusted(&self) -> bool {
        false
    }
}

#[test]
fn a_switch_is_refused_over_a_resume_the_core_would_not_take() {
    let _link = common::link_port_lock();
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.set_snapshot(Box::new(RefusedResume));
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::Right));
    select(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        app.take_link_reload(),
        None,
        "a reload over a state that cannot be saved"
    );
    assert!(app.refusal_active(app.now()), "A was not refused");
    assert_eq!(
        app.game_menu(),
        Some(GameMenu::Pick(LinkRow::Join)),
        "the refusal left Pick"
    );
    select(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    assert!(
        reaches_waiting(&mut app),
        "the mode the game already runs did not link"
    );
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
}

#[test]
fn pick_names_cancel_mode_swap_and_link_across_the_strip() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    let width = |k: LinkLegend| match k {
        LinkLegend::Cancel => hint_face("B", "Cancel").w,
        LinkLegend::Mode => hint_face("SELECT", "Mode").w,
        LinkLegend::Swap => arrows_hint_face("Swap").w,
        LinkLegend::Link => hint_face("A", "Link").w,
        LinkLegend::Ok => hint_face("A", "OK").w,
        LinkLegend::Back => hint_face("B", "Back").w,
        LinkLegend::Capacity => hint_face("X", "4").w,
        LinkLegend::EndLink => hint_face("A", "End Link").w,
    };
    let faces: Vec<(TexId, u32)> = LinkLegend::ALL
        .iter()
        .map(|k| (TexId::from_raw(900 + k.index()), width(*k)))
        .collect();
    app.set_link_legend_faces(faces.clone());
    app.apply(Action::GameMenu);
    let mut out = Vec::new();
    app.draw(&mut out);
    let mut keys: Vec<(f32, f32, LinkLegend)> = out
        .iter()
        .filter_map(|d| match *d {
            Draw::Tex { x, w, tex, .. } => LinkLegend::ALL
                .iter()
                .find(|k| faces[k.index()].0 == tex)
                .map(|k| (x, w, *k)),
            _ => None,
        })
        .collect();
    keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(
        keys.iter().map(|k| k.2).collect::<Vec<_>>(),
        [
            LinkLegend::Cancel,
            LinkLegend::Mode,
            LinkLegend::Swap,
            LinkLegend::Link
        ],
    );
    let left = keys[0].0;
    let (x, w, _) = keys[keys.len() - 1];
    let right = x + w - HINT_EDGE as f32;
    println!(
        "pick legend: faces {:?} wide, drawn from x {left} to {right} of {OUT_W}",
        keys.iter().map(|k| k.1).collect::<Vec<_>>()
    );
    assert!(
        left >= 0.0 && right <= OUT_W as f32,
        "the legend runs off the strip: {left}..{right}"
    );
}

fn counter(s: &Session) -> u64 {
    let state = s
        .emu()
        .expect("a core is running")
        .request_state()
        .recv_timeout(BAIL)
        .expect("the core gave up no state");
    u64::from_le_bytes(state.try_into().expect("mock state is 8 bytes"))
}

#[test]
fn a_link_in_a_switched_mode_reloads_the_game_and_then_starts_the_link() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    assert!(
        runs_at(&mut s, &mut now, Speed::Normal),
        "the game never started running, so a fresh core would look the same"
    );
    step(
        &mut s,
        &mut now,
        &[RawEvent::Down(Btn::Select), RawEvent::Down(Btn::Menu)],
    );
    step(
        &mut s,
        &mut now,
        &[RawEvent::Up(Btn::Menu), RawEvent::Up(Btn::Select)],
    );
    assert!(s.app().game_menu_open(), "the chord never reached the app");
    assert!(
        runs_at(&mut s, &mut now, Speed::Paused),
        "the game ran on behind the menu"
    );
    step(&mut s, &mut now, &[RawEvent::Down(Btn::Right)]);
    step(&mut s, &mut now, &[RawEvent::Up(Btn::Right)]);
    step(&mut s, &mut now, &[RawEvent::Down(Btn::Select)]);
    step(&mut s, &mut now, &[RawEvent::Up(Btn::Select)]);

    let played = counter(&s);
    assert!(
        played > 0 && s.frames_published() > 0,
        "nothing ran before the reload"
    );

    step(&mut s, &mut now, &[RawEvent::Down(Btn::A)]);
    assert_eq!(
        s.frames_published(),
        0,
        "the emulator that was running is still the one in the slot"
    );
    let deadline = Instant::now() + BAIL;
    while s.emu().map(EmuHandle::state) != Some(CoreState::Ready) {
        assert!(Instant::now() < deadline, "the reloaded game never loaded");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        counter(&s),
        played,
        "the reloaded game did not come back where it left off"
    );

    let deadline = Instant::now() + BAIL;
    while !matches!(
        s.app().game_menu(),
        Some(GameMenu::Working {
            step: LinkStep::Waiting,
            ..
        })
    ) {
        assert!(
            Instant::now() < deadline,
            "the game reloaded and no link started: {:?}",
            s.app().game_menu()
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }

    step(&mut s, &mut now, &[RawEvent::Down(Btn::B)]);
    let deadline = Instant::now() + BAIL;
    while s.app().game_menu_open() {
        assert!(Instant::now() < deadline, "the cancel never landed");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn session_on_a_real_core() -> Option<(Session, TempDir, Millis)> {
    let core = common::vendored_core()?;
    let d = common::tmp_root_with_real_carts(&["Emerald"]);
    common::write_real_cart_as(&d, "Emerald", "POKEMON RUBY", "AXVE");
    slot_store::write_selected_core(d.path(), "Emerald", Core::Gpsp).expect("write core");
    std::fs::copy(
        &core,
        d.path()
            .join("System")
            .join(slot::core::dylib_name(Core::Gpsp)),
    )
    .expect("plant a core under gpSP's name");
    write_slot_state(
        d.path(),
        &SlotState {
            cart: Some("Emerald".into()),
            clock_set: true,
            utc_offset_min: 0,
            ..Default::default()
        },
    )
    .expect("write slot.state");
    let mut s = common::boot_session(d.path().to_path_buf());
    let mut now: Millis = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(s.app().phase(), Phase::Playing { .. }) {
        assert!(Instant::now() < deadline, "the cart never seated");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    Some((s, d, now))
}

#[test]
fn a_game_that_will_not_load_again_comes_back_out_of_the_slot() {
    let _g = common::core_lock();
    let Some((mut s, d, mut now)) = session_on_a_real_core() else {
        eprintln!("no host-openable dylib on this machine, skipping");
        return;
    };
    step(
        &mut s,
        &mut now,
        &[RawEvent::Down(Btn::Select), RawEvent::Down(Btn::Menu)],
    );
    step(
        &mut s,
        &mut now,
        &[RawEvent::Up(Btn::Menu), RawEvent::Up(Btn::Select)],
    );
    assert!(s.app().game_menu_open(), "the chord never reached the app");
    step(&mut s, &mut now, &[RawEvent::Down(Btn::Right)]);
    step(&mut s, &mut now, &[RawEvent::Up(Btn::Right)]);
    step(&mut s, &mut now, &[RawEvent::Down(Btn::Select)]);
    step(&mut s, &mut now, &[RawEvent::Up(Btn::Select)]);
    std::fs::remove_file(d.path().join("Games/GBA").join("Emerald.gba"))
        .expect("take the rom away");

    step(&mut s, &mut now, &[RawEvent::Down(Btn::A)]);
    let deadline = Instant::now() + BAIL;
    while !matches!(s.app().phase(), Phase::Ejecting { .. }) {
        assert!(
            Instant::now() < deadline,
            "the cart never came back out: {:?}",
            s.app().phase()
        );
        assert!(
            s.has_core() || s.app().game_menu_open(),
            "a seated cart was left playing with no core behind it"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        s.app().alert_visible(),
        "the cart came out without the alert"
    );
    assert!(
        persist::read_resume(d.path(), Platform::Gba, Core::Gpsp, "Emerald").is_some(),
        "the state flushed before the reload is gone"
    );
    let deadline = Instant::now() + BAIL;
    while !matches!(s.app().phase(), Phase::Shelf) {
        assert!(
            Instant::now() < deadline,
            "the refused cart never reached the shelf"
        );
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_cart_gpsp_cannot_carry_is_refused_the_link_screen_and_told_why() {
    let d = common::tmp_root_with_carts(&["Apotris", "Zzz"]);
    common::write_retail_header(&d, "Apotris", "APOTRIS", "2ATE");
    let mut app = seated_on_gpsp(&d);
    app.apply(Action::GameMenu);
    assert!(
        !app.game_menu_open(),
        "a cart gpSP has no protocol for was offered a link screen"
    );
    assert_eq!(
        app.toast(),
        Some(slot_ui::Toast::NoLink),
        "the press did nothing and said nothing"
    );
    assert!(
        matches!(app.phase(), Phase::Playing { .. }),
        "the refusal took the game away: {:?}",
        app.phase()
    );
    assert!(
        !app.link_active(),
        "a session started for a cart gpSP will not link"
    );
}

#[test]
fn a_cart_gpsp_carries_still_opens_the_link_screen() {
    for (stem, title, code) in [
        ("Mario Golf", "MARIO GOLF", "BMGE"),
        ("Emerald", "POKEMON EMER", "BPEE"),
        ("Advance Wars", "ADVANCEWARS", "AWRE"),
    ] {
        let d = common::tmp_root_with_carts(&["Zzz"]);
        common::write_retail_header(&d, stem, title, code);
        let mut app = seated_on_gpsp(&d);
        app.apply(Action::GameMenu);
        assert!(app.game_menu_open(), "{code} was refused its link screen");
        assert_eq!(
            app.toast(),
            None,
            "{code} opened the screen and said so too"
        );
    }
}

#[test]
fn a_cart_gpsp_cannot_link_is_refused_on_gpsp_and_carried_by_mgbas_cable() {
    let refused = |core, open: bool| {
        let d = common::tmp_root_with_carts(&["Apotris", "Zzz"]);
        common::write_retail_header(&d, "Apotris", "APOTRIS", "2ATE");
        let mut app = seated_on(&d, core);
        app.apply(Action::GameMenu);
        assert_eq!(
            app.game_menu_open(),
            open,
            "{core:?} answered Apotris with the wrong screen"
        );
        app.toast()
    };
    assert_eq!(refused(Core::Gpsp, false), Some(Toast::NoLink));
    assert_eq!(refused(Core::Mgba, true), None);
    assert_eq!(
        refused(Core::Arqgba, false),
        Some(Toast::NoLink),
        "arqGBA must use gpSP's carried whitelist"
    );
}

#[test]
fn arqgba_refuses_mario_kart_until_it_is_in_the_carried_list() {
    let d = common::tmp_root_with_carts(&["Mario Kart", "Zzz"]);
    common::write_retail_header(&d, "Mario Kart", "MARIO KART", "AMKE");
    let mut app = seated_on(&d, Core::Arqgba);
    app.apply(Action::GameMenu);
    assert!(
        !app.game_menu_open(),
        "arqGBA offered a link for Mario Kart"
    );
    assert_eq!(app.toast(), Some(Toast::NoLink));
    assert!(!app.game_can_link());
}

#[test]
fn a_wireless_adapter_cart_on_mgba_offers_a_confirmed_gpsp_switch() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    common::write_retail_header(&d, "Emerald", "POKEMON EMER", "BPEE");
    let mut app = seated_on(&d, Core::Mgba);
    app.apply(Action::GameMenu);
    assert!(
        !app.game_menu_open(),
        "the first SELECT+M must not silently restart the game"
    );
    assert_eq!(
        app.toast(),
        Some(Toast::NeedsGpspConfirm),
        "the user was not told how to confirm the gpSP switch"
    );
    app.apply(Action::GameMenu);
    assert_eq!(
        app.toast(),
        Some(Toast::SwitchingGpsp),
        "the confirmed switch did not start"
    );
    assert_eq!(
        slot_store::core_for(d.path(), "Emerald"),
        Core::Gpsp,
        "the cart's selected core was not saved as gpSP"
    );
    assert!(
        app.take_restart_pending(),
        "the app did not ask the session to restart the cart on gpSP"
    );
    // The session drops the old mGBA core and reopens the cart with gpSP;
    // once it reports ready, the link menu reopens instead of leaving a dead end.
    app.set_core(Core::Gpsp);
    app.on_core_restarted();
    assert_eq!(
        app.game_menu(),
        Some(GameMenu::Pick(LinkRow::Host)),
        "the link menu did not reopen after switching to gpSP"
    );
    assert!(
        app.game_can_link(),
        "gpSP still did not announce the wireless cart as linkable"
    );
}

#[test]
fn a_wireless_adapter_cart_on_mgba_without_gpsp_says_to_install_it() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    common::write_retail_header(&d, "Emerald", "POKEMON EMER", "BPEE");
    let gpsp = d
        .path()
        .join(slot::root::SYSTEM_CORES)
        .join("gpsp")
        .join(format!(
            "gpsp_libretro.{}",
            std::env::consts::DLL_EXTENSION
        ));
    std::fs::remove_file(&gpsp).expect("remove fake gpSP core");
    assert!(!Core::Gpsp.is_available(d.path()));
    let mut app = seated_on(&d, Core::Mgba);
    app.apply(Action::GameMenu);
    assert!(!app.game_menu_open());
    assert_eq!(
        app.toast(),
        Some(Toast::GpspMissing),
        "a missing gpSP pack was not explained"
    );
    app.apply(Action::GameMenu);
    assert!(
        !app.take_restart_pending(),
        "without gpSP installed the cart must not be restarted"
    );
}

#[test]
fn arqgba_reloads_into_its_netpacket_link_before_pairing() {
    let _link = common::link_port_lock();
    let (mut app, _d) = playing_on(Core::Arqgba);
    app.apply(Action::GameMenu);
    assert_eq!(app.game_menu(), Some(GameMenu::Pick(LinkRow::Host)));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        app.take_link_reload(),
        Some(("Emerald".to_string(), "cable")),
        "arqGBA started the link without reloading with its Link Mode/port options"
    );
    assert_eq!(
        app.arqgba_link(),
        Some(LinkKind::Cable),
        "the reload did not carry the arqGBA link port"
    );
    assert!(
        matches!(app.game_menu(), Some(GameMenu::Working { .. })),
        "the reload did not leave the link screen working: {:?}",
        app.game_menu()
    );
}

#[test]
fn arqgba_offers_its_netpacket_link() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    common::write_retail_header(&d, "Emerald", "POKEMON EMER", "BPEE");
    let mut app = seated_on(&d, Core::Arqgba);
    app.apply(Action::GameMenu);
    assert!(
        app.game_menu_open(),
        "arqGBA refused a link its netpacket interface can carry"
    );
    assert_eq!(
        app.toast(),
        None,
        "arqGBA opened the link screen but also raised a refusal"
    );
    assert!(
        matches!(app.phase(), Phase::Playing { .. }),
        "opening the link screen took the game away: {:?}",
        app.phase()
    );
    assert!(
        app.game_can_link(),
        "the arqGBA game is not announced as linkable"
    );
}

#[test]
fn arqgba_does_not_reload_when_the_port_is_already_loaded() {
    let _link = common::link_port_lock();
    let (mut app, _d) = playing_on(Core::Arqgba);
    app.set_link_loaded("cable");
    app.apply(Action::GameMenu);
    assert_eq!(app.game_menu(), Some(GameMenu::Pick(LinkRow::Host)));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        app.take_link_reload(),
        None,
        "arqGBA reloaded a core already open on the same netpacket port"
    );
    assert!(reaches_waiting(&mut app), "the link did not start");
    app.apply(Action::GbaDown(Btn::B));
    settle(&mut app);
}

/// mGBA's link mode carries the cable only. Offering the SELECT switch here
/// used to strand the cart on "wireless": both ends connected over TCP and the
/// session never announced the game, so nothing ever linked.
#[test]
fn an_mgba_cable_cart_is_never_switched_to_the_wireless_adapter() {
    let d = common::tmp_root_with_carts(&["Mario Kart", "Zzz"]);
    common::write_retail_header(&d, "Mario Kart", "MARIO KART", "AMKE");
    let mut app = seated_on(&d, Core::Mgba);
    assert_eq!(
        app.link_mode("Mario Kart"),
        (LinkKind::Cable, "auto"),
        "a cable cart did not start on the cable"
    );
    app.apply(Action::GameMenu);
    assert!(
        app.game_menu_open(),
        "mGBA refused a cable cart its link screen"
    );
    app.apply(Action::GbaDown(Btn::Select));
    assert!(app.game_menu_open(), "SELECT left the link screen");
    assert_eq!(
        app.link_mode("Mario Kart"),
        (LinkKind::Cable, "auto"),
        "SELECT moved an mGBA cable cart to the wireless adapter"
    );
}

#[test]
fn a_game_boy_cart_links_on_mgba_and_is_refused_on_gpsp() {
    for (core, open) in [(Core::Mgba, true), (Core::Gpsp, false)] {
        let d = common::tmp_root_with_gb_carts(&["Pokemon Red", "Zzz"]);
        let mut app = seated_on_platform(&d, core, Platform::Gb);
        app.apply(Action::GameMenu);
        assert_eq!(
            app.game_menu_open(),
            open,
            "{core:?} answered a Game Boy cart with the wrong screen"
        );
        assert_ne!(
            app.toast(),
            Some(Toast::NeedsGpsp),
            "{core:?} told a Game Boy cart to switch to gpSP, which cannot run it at all"
        );
        if open {
            continue;
        }
        assert_eq!(
            app.toast(),
            Some(Toast::NoLink),
            "{core:?} answered a Game Boy cart with the wrong banner"
        );
        assert!(
            matches!(app.phase(), Phase::Playing { .. }),
            "{core:?}: the refusal took the game away: {:?}",
            app.phase()
        );
        assert!(
            !app.link_active(),
            "{core:?} started a link session for a Game Boy cart"
        );
    }
}

#[test]
fn the_pick_legend_names_mode_only_where_the_hardware_can_be_switched() {
    let faces: Vec<(TexId, u32)> = LinkLegend::ALL
        .iter()
        .map(|k| (TexId::from_raw(900 + k.index()), 40))
        .collect();
    let mode = faces[LinkLegend::Mode.index()].0;
    let drawn = |app: &App| {
        let mut out = Vec::new();
        app.draw(&mut out);
        out
    };

    let (mut app, _d) = playing_on(Core::Gpsp);
    app.set_link_legend_faces(faces.clone());
    app.apply(Action::GameMenu);
    assert!(
        drawn(&app)
            .iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == mode)),
        "a cart whose hardware can be switched did not offer SELECT"
    );

    let d = common::tmp_root_with_carts(&["Zzz"]);
    common::write_retail_header(&d, "Mario Golf", "MARIO GOLF", "BMGE");
    let mut app = seated_on_gpsp(&d);
    app.set_link_legend_faces(faces.clone());
    app.apply(Action::GameMenu);
    let out = drawn(&app);
    assert!(
        !out.iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == mode)),
        "the screen offered SELECT over a game gpSP links the same either way"
    );
    for k in [LinkLegend::Cancel, LinkLegend::Swap, LinkLegend::Link] {
        let want = faces[k.index()].0;
        assert!(
            out.iter()
                .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == want)),
            "{k:?} left the legend along with Mode"
        );
    }
}

#[derive(Clone, Default)]
struct RadioLog(Arc<std::sync::Mutex<Vec<RadioJob>>>);

impl RadioLog {
    fn jobs(&self) -> Vec<RadioJob> {
        self.0.lock().expect("radio log").clone()
    }
}

impl RadioJobs for RadioLog {
    fn ask(&mut self, job: RadioJob) {
        self.0.lock().expect("radio log").push(job);
    }

    fn warmed(&self) -> bool {
        false
    }
}

fn watched(app: &mut App) -> RadioLog {
    let log = RadioLog::default();
    app.set_radio_jobs(Box::new(log.clone()));
    log
}

#[test]
fn opening_the_link_screen_warms_the_radio() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    let log = watched(&mut app);
    app.apply(Action::GameMenu);
    assert_eq!(log.jobs(), vec![RadioJob::Warm]);
}

#[test]
fn leaving_the_link_screen_without_a_session_cools_it() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    let log = watched(&mut app);
    app.apply(Action::GameMenu);
    app.apply(Action::GbaDown(Btn::B));
    assert_eq!(log.jobs(), vec![RadioJob::Warm, RadioJob::Cool]);
}

#[test]
fn a_screen_that_closes_over_a_live_session_leaves_the_radio_alone() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    let log = watched(&mut app);
    app.begin_link(0);
    app.apply(Action::GbaDown(Btn::B));
    assert!(
        !log.jobs().contains(&RadioJob::Cool),
        "cooled the radio a live session was running over"
    );
}

#[test]
fn the_shortcut_still_opens_the_screen_when_nothing_is_linked() {
    let (mut app, _d) = playing_on(Core::Gpsp);
    app.apply(Action::GameMenu);
    assert!(app.game_menu_open());
    assert_eq!(app.toast(), None);
}

#[test]
fn a_session_is_not_declared_silent_just_because_the_device_booted_first() {
    // Regression: the keepalive clock used to start at boot, so a device that
    // had been on the shelf for a minute greeted every new peer with
    // "the peer went quiet" and the disconnect popup on the first frame.
    let d = common::tmp_root_with_carts(&["Fusion"]);
    let mut s = common::boot_session(d.path().to_path_buf());
    std::thread::sleep(Duration::from_millis(5_200));

    let port = common::free_port();
    let (stop, hold) = std::sync::mpsc::channel::<()>();
    let far = std::thread::spawn(move || {
        let link = TcpLink::host("127.0.0.1", port).expect("host");
        let _ = hold.recv();
        drop(link);
    });
    std::thread::sleep(Duration::from_millis(150));
    s.app_mut()
        .start_link(fake_starter(move |_, _| TcpLink::join("127.0.0.1", port)), 0);

    let mut now: Millis = 0;
    let deadline = Instant::now() + BAIL;
    while !s.app().link_active() {
        assert!(Instant::now() < deadline, "the link never came up");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }

    // No game is running, so the keepalive is the only thing that talks. The
    // raw peer never answers, but the socket is seconds old, not minutes.
    for _ in 0..120 {
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        s.app().link_active(),
        "a fresh socket was declared silent"
    );
    assert!(
        !s.app().link_popup_open(),
        "the disconnect popup opened on a fresh socket"
    );
    let _ = stop.send(());
    let _ = far.join();
}
#[test]
fn a_tap_on_restart_in_the_game_opens_the_same_cart_again() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    s.app_mut().apply(Action::QuickMenu);
    s.app_mut().apply(Action::MenuUp);
    for _ in 0..4 {
        s.app_mut().apply(Action::GbaDown(Btn::Down));
    }
    assert_eq!(
        s.app().utility_text().map(|(_, _, at)| at),
        Some(4),
        "the restart row was not selected"
    );

    // A plain tap on the row: the core is replaced under the same page.
    s.feed([RawEvent::Down(Btn::A)], now);
    for _ in 0..8 {
        step(&mut s, &mut now, &[]);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    s.feed([RawEvent::Up(Btn::A)], now);
    assert!(
        matches!(s.app().phase(), Phase::Playing { .. }),
        "the restart left the game page: {:?}",
        s.app().phase()
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.app().starting_clean() {
        assert!(Instant::now() < deadline, "the fresh core never became ready");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(s.emu().is_some(), "the restarted cart has no core");
    assert_eq!(
        s.app().seated_cart().map(|cart| cart.stem.as_str()),
        Some("Emerald")
    );
}
#[test]
fn restarting_in_place_reopens_the_same_cart_without_the_shelf() {
    let (mut s, _d, mut now) = session_playing_on_gpsp();
    s.app_mut().apply(Action::QuickMenu);
    s.app_mut().apply(Action::MenuUp);
    for _ in 0..4 {
        s.app_mut().apply(Action::GbaDown(Btn::Down));
    }
    // Hold A: no release is fed, so the hold completes.
    s.app_mut().apply(Action::GbaDown(Btn::A));

    let deadline = Instant::now() + BAIL;
    while s.app().starting_clean() {
        assert!(Instant::now() < deadline, "the hold never restarted the game");
        step(&mut s, &mut now, &[]);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        matches!(s.app().phase(), Phase::Playing { .. }),
        "the restart left the current page"
    );
    assert_eq!(
        s.app().seated_cart().map(|cart| cart.stem.as_str()),
        Some("Emerald"),
        "the restart seated a different cart"
    );
    assert!(s.emu().is_some(), "the restarted cart has no core");
}
