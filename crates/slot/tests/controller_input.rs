//! Controller-source routing: per-source state, P1 OR merging and P2–P4 ports.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use slot::app::Phase;
use slot::session::Session;
use slot_input::{
    AnalogAxis, AnalogEvent, Btn, RawEvent, SourceEvent, SourceId, SourceInfo, SourcedAnalog,
    SourcedEvent,
};
use slot_retro::{ButtonMask, Stick};
use slot_store::{
    Binding, ControllerId, ControllerRegistry, Controls, Device, GameButton, PlayerSlot, SlotState,
};
use slot_ui::Icon;

const PAD_A: &str = "bt:B1:3B:A9:BE:7B:4A";
const PAD_B: &str = "bt:C2:44:10:5A:0D:91";

/// The vendor nodes carry no uniq/phys, so every built-in node maps onto the
/// single `builtin` source instead of a "controller" of its own.
#[test]
fn the_builtin_node_is_tagged_as_the_builtin_source() {
    let sys_dir = tempfile::tempdir().expect("sys");
    let sys = sys_dir.path().join("sys/class/input");
    let device = sys.join("event1/device");
    std::fs::create_dir_all(&device).expect("device dir");
    std::fs::write(device.join("name"), "ANBERNIC-keys\n").expect("name");
    let info = slot::input::evdev::node_identity(&sys, &sys.join("event1")).source_info();
    assert_eq!(info.id, SourceId::builtin());
    assert!(info.is_builtin());
}

fn source(key: &str) -> SourceId {
    SourceId::external(key)
}

fn connected(key: &str) -> SourceEvent {
    SourceEvent::Connected(SourceInfo::external(source(key), key, 0x045e, 0x0b13))
}

fn down(key: &str, btn: Btn) -> SourceEvent {
    SourceEvent::Event(SourcedEvent {
        source: source(key),
        event: RawEvent::Down(btn),
    })
}

fn up(key: &str, btn: Btn) -> SourceEvent {
    SourceEvent::Event(SourcedEvent {
        source: source(key),
        event: RawEvent::Up(btn),
    })
}

fn analog(key: &str, axis: AnalogAxis, value: i16) -> SourceEvent {
    SourceEvent::Analog(SourcedAnalog {
        source: source(key),
        event: AnalogEvent { axis, value },
    })
}

/// Boot a session with Emerald seated and wait for the mock core to publish.
fn session_playing(root: &Path) -> Session {
    slot_store::write_slot_state(
        root,
        &SlotState {
            cart: Some("Emerald".to_string()),
            clock_set: true,
            utc_offset_min: 0,
            ..Default::default()
        },
    )
    .expect("write slot.state");
    let mut session = common::boot_session(root.to_path_buf());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(session.app().phase(), Phase::Playing { .. }) {
        assert!(Instant::now() < deadline, "the cart never seated");
        session.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    session
}

fn port(session: &Session, port: usize) -> u16 {
    session
        .emu()
        .expect("a seated cart has a core")
        .input_port(port)
        .0
}

fn has(mask: u16, bit: u16) -> bool {
    mask & bit == bit
}

fn profile(key: &str) -> ControllerId {
    ControllerId::external(key)
}

/// The built-in pad alone is the only source: the old single-controller
/// behavior must be untouched (a plain Down still moves the shelf).
#[test]
fn a_builtin_only_session_still_navigates() {
    let d = common::tmp_root_with_carts(&["Aaa", "Bbb", "Ccc"]);
    common::clocked(d.path());
    let mut session = common::boot_session(d.path().to_path_buf());
    let first = session
        .app()
        .selected_stem()
        .expect("a cart is selected")
        .to_string();
    session.feed([RawEvent::Down(Btn::Right)], 16);
    let second = session
        .app()
        .selected_stem()
        .expect("a cart is selected")
        .to_string();
    assert_ne!(first, second, "the built-in Right did not move the shelf");
    assert!(session.player_held(PlayerSlot::P1, Btn::Right));
    session.feed([RawEvent::Up(Btn::Right)], 32);
    assert!(!session.player_held(PlayerSlot::P1, Btn::Right));
}

/// P1 OR: two sources' Down merges into one press; the Up only fires when the
/// last source lets go.  The shelf cursor is the observable (a Down moves it,
/// an Up does nothing), while `player_held` covers the release gate.
#[test]
fn p1_merges_the_builtin_and_an_external_as_one_player() {
    let d = common::tmp_root_with_carts(&["Aaa", "Bbb", "Ccc"]);
    common::clocked(d.path());
    let mut registry = ControllerRegistry::load(d.path());
    registry.ensure_external(profile(PAD_A), "Pad A", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P1)
        .expect("P1 is free");
    drop(registry);
    let mut session = common::boot_session(d.path().to_path_buf());
    session.feed_source_events([connected(PAD_A)], 0);
    assert_eq!(
        session
            .controller_registry()
            .get(&profile(PAD_A))
            .map(|profile| profile.player),
        Some(PlayerSlot::P1),
        "the first external pad should be the P1 partner"
    );
    let start = session.app().selected_stem().map(str::to_string);

    session.feed([RawEvent::Down(Btn::Right)], 16);
    let after_builtin = session.app().selected_stem().map(str::to_string);
    assert_ne!(start, after_builtin, "the built-in Down did not arrive");

    // The external press is swallowed by the OR but still tracked.
    session.feed_source_events([down(PAD_A, Btn::Right)], 32);
    assert_eq!(
        session.app().selected_stem().map(str::to_string),
        after_builtin,
        "the second P1 source pressed Down a second time"
    );
    assert!(session.player_held(PlayerSlot::P1, Btn::Right));

    // One Up must not release the merged button...
    session.feed([RawEvent::Up(Btn::Right)], 48);
    assert!(
        session.player_held(PlayerSlot::P1, Btn::Right),
        "the built-in Up released a button the external pad still holds"
    );
    // ...and a re-press by that source is still covered by the other holder.
    session.feed([RawEvent::Down(Btn::Right)], 64);
    assert_eq!(
        session.app().selected_stem().map(str::to_string),
        after_builtin,
        "the re-press slipped past the OR gate"
    );
    session.feed_source_events([up(PAD_A, Btn::Right)], 80);
    assert!(
        session.player_held(PlayerSlot::P1, Btn::Right),
        "the external Up released the built-in pad's press"
    );
    session.feed([RawEvent::Up(Btn::Right)], 96);
    assert!(
        !session.player_held(PlayerSlot::P1, Btn::Right),
        "the last Up never released the button"
    );

    // With the OR empty, the external P1 pad drives the system player itself.
    session.feed_source_events([down(PAD_A, Btn::Right)], 112);
    assert_ne!(
        session.app().selected_stem().map(str::to_string),
        after_builtin,
        "the external P1 pad cannot move the shelf on its own"
    );
    assert!(session.player_held(PlayerSlot::P1, Btn::Right));
    session.feed_source_events([up(PAD_A, Btn::Right)], 128);
}

/// Two pads keep their own mappings: changing A never re-maps B, and a release
/// on A cannot clear B's held button.
#[test]
fn two_controllers_keep_their_own_maps_and_buttons() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let root = d.path();
    let mut registry = ControllerRegistry::load(root);
    registry.ensure_external(profile(PAD_A), "Pad A", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P1)
        .expect("P1 is free");
    let mut swapped = Controls::default();
    swapped.set_game(GameButton::B, Binding::plain(Device::A));
    registry
        .save_controls(&profile(PAD_A), swapped)
        .expect("save A");
    registry.ensure_external(profile(PAD_B), "Pad B", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_B), PlayerSlot::P2)
        .expect("P2 is free");
    drop(registry);

    let mut session = session_playing(root);
    session.feed_source_events([connected(PAD_A), connected(PAD_B)], 16);

    // A's own map turns physical A into logical B on P1 port 0.
    session.feed_source_events([down(PAD_A, Btn::A)], 32);
    assert!(
        has(port(&session, 0), ButtonMask::B),
        "Pad A's own remap did not reach P1"
    );
    assert!(
        !has(port(&session, 0), ButtonMask::A),
        "Pad A kept the old map"
    );

    // B is untouched by A's profile and lands on P2 port 1.
    assert_eq!(port(&session, 1), 0, "Pad A's button reached Pad B's port");
    session.feed_source_events([down(PAD_B, Btn::A)], 48);
    assert!(has(port(&session, 1), ButtonMask::A));
    assert!(
        has(port(&session, 0), ButtonMask::B),
        "Pad B's press disturbed P1"
    );

    session.feed_source_events([up(PAD_A, Btn::A)], 64);
    assert_eq!(port(&session, 0), 0, "Pad A's release did not clear P1");
    assert!(
        has(port(&session, 1), ButtonMask::A),
        "Pad A's release cleared Pad B's held button"
    );
    session.feed_source_events([up(PAD_B, Btn::A)], 80);
    assert_eq!(port(&session, 1), 0);
}

/// P2–P4 are game-only players: their Start/Select reach their own core port
/// but can never open the system menu, while P1's MENU still does.
#[test]
fn p2_is_a_game_player_and_not_the_system_player() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let root = d.path();
    let mut registry = ControllerRegistry::load(root);
    registry.ensure_external(profile(PAD_A), "Pad A", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P1)
        .expect("P1 is free");
    registry.ensure_external(profile(PAD_B), "Pad B", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_B), PlayerSlot::P2)
        .expect("P2 is free");
    drop(registry);

    let mut session = session_playing(root);
    session.feed_source_events([connected(PAD_A), connected(PAD_B)], 16);

    session.feed_source_events([down(PAD_A, Btn::Start), down(PAD_B, Btn::Start)], 32);
    assert!(has(port(&session, 0), ButtonMask::START));
    assert!(has(port(&session, 1), ButtonMask::START));

    // P2's MENU must not open the in-game menu.
    session.feed_source_events([down(PAD_B, Btn::Menu)], 48);
    assert!(
        !session.app().utility_is_game_menu(),
        "P2's MENU opened the linkSlot menu"
    );
    assert!(
        matches!(session.app().phase(), Phase::Playing { .. }),
        "P2's MENU changed the system phase"
    );
    session.feed_source_events([up(PAD_B, Btn::Menu)], 56);

    // P2 SELECT is an ordinary core button, not a folder/repair chord.
    session.feed_source_events([down(PAD_B, Btn::Select)], 64);
    assert!(has(port(&session, 1), ButtonMask::SELECT));
    assert!(matches!(session.app().phase(), Phase::Playing { .. }));
    session.feed_source_events([up(PAD_B, Btn::Select)], 72);

    // P1's MENU is buffered while held and still opens the system menu when a
    // tap is released before the one-second eject hold.
    session.feed_source_events([down(PAD_A, Btn::Menu)], 80);
    assert!(
        !session.app().utility_is_game_menu(),
        "P1's MENU opened the in-game menu before release"
    );
    session.feed_source_events([up(PAD_A, Btn::Menu)], 88);
    assert!(
        session.app().utility_is_game_menu(),
        "P1's MENU stopped opening the in-game menu"
    );
}

#[test]
fn a_raw_event_without_connected_recovers_the_real_controller_name() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let root = d.path();
    let friendly = "DualSense Wireless Controller";
    let mut registry = ControllerRegistry::load(root);
    registry.ensure_external(profile(PAD_A), friendly, 0x054c, 0x0ce6);
    drop(registry);

    let mut session = session_playing(root);
    let info = SourceInfo::external(source(PAD_A), friendly, 0x054c, 0x0ce6);
    // This is what host mode delivers after its desktop raw-poll already
    // consumed the one-shot Connected event: a button edge with no preamble.
    // DeviceInput's live catalog supplies the metadata for the fallback.
    session.feed_source_events_resolved([down(PAD_A, Btn::A)], 80, |id| {
        (id == &info.id).then(|| info.clone())
    });

    assert!(session.source_known(&source(PAD_A)));
    let registry = ControllerRegistry::load(root);
    let saved = registry
        .external()
        .find(|controller| controller.id == profile(PAD_A))
        .expect("the controller was not registered");
    assert_eq!(saved.name, friendly, "the fallback internal id replaced the name");
}

#[test]
fn analog_sticks_reach_their_own_player_port() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut registry = ControllerRegistry::load(d.path());
    for (pad, slot) in [(PAD_A, PlayerSlot::P1), (PAD_B, PlayerSlot::P2)] {
        registry.ensure_external(profile(pad), pad, 0x045e, 0x0b13);
        registry.assign(&profile(pad), slot).expect("player slot free");
    }
    drop(registry);
    let mut session = session_playing(d.path());
    session.feed_source_events([connected(PAD_A), connected(PAD_B)], 16);

    session.feed_source_events(
        [
            analog(PAD_A, AnalogAxis::LeftX, 12_000),
            analog(PAD_A, AnalogAxis::LeftY, -3_000),
            analog(PAD_A, AnalogAxis::RightX, 4_000),
            analog(PAD_A, AnalogAxis::RightY, -5_000),
            analog(PAD_B, AnalogAxis::LeftX, -8_000),
            analog(PAD_B, AnalogAxis::LeftY, 9_000),
        ],
        32,
    );
    assert_eq!(
        session.emu().unwrap().stick_port(0),
        Stick {
            x: 12_000,
            y: -3_000,
            rx: 4_000,
            ry: -5_000
        }
    );
    assert_eq!(
        session.emu().unwrap().stick_port(1),
        Stick {
            x: -8_000,
            y: 9_000,
            rx: 0,
            ry: 0
        }
    );
    assert_eq!(
        session.emu().unwrap().stick_port(2),
        Stick::ZERO,
        "P2's stick leaked into P3"
    );

    session.feed_source_events([SourceEvent::Disconnected(source(PAD_B))], 48);
    assert_eq!(
        session.emu().unwrap().stick_port(1),
        Stick::ZERO,
        "P2's disconnect left its stick deflected"
    );
    assert_eq!(
        session.emu().unwrap().stick_port(0).x,
        12_000,
        "P2's disconnect disturbed P1"
    );
}

/// The P1 trigger keys keep their system meaning for the built-in and the
/// external P1 pad; the same keys on P2 do not rewind/FF P1.
#[test]
fn p1_triggers_keep_rewind_and_ff_but_p2_triggers_do_not() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut registry = ControllerRegistry::load(d.path());
    for (pad, slot) in [(PAD_A, PlayerSlot::P1), (PAD_B, PlayerSlot::P2)] {
        registry.ensure_external(profile(pad), pad, 0x045e, 0x0b13);
        registry.assign(&profile(pad), slot).expect("player slot free");
    }
    drop(registry);
    let mut session = session_playing(d.path());
    session.feed_source_events([connected(PAD_A), connected(PAD_B)], 16);

    session.feed_source_events([down(PAD_A, Btn::L2)], 32);
    assert!(session.rewinding(), "the external P1 L2 did not rewind");
    assert!(!has(port(&session, 0), ButtonMask::L));
    session.feed_source_events([up(PAD_A, Btn::L2)], 48);
    assert!(
        !session.rewinding(),
        "the external P1 L2 Up did not stop rewind"
    );

    session.feed_source_events([down(PAD_A, Btn::R2)], 64);
    assert!(
        session.fast_forwarding(),
        "the external P1 R2 did not fast-forward"
    );
    session.feed_source_events([up(PAD_A, Btn::R2)], 80);
    assert!(!session.fast_forwarding());

    // P2's L2 is out of the system path entirely.
    assert_eq!(
        session
            .controller_registry()
            .get(&profile(PAD_B))
            .map(|profile| profile.player),
        Some(PlayerSlot::P2)
    );
    session.feed_source_events([down(PAD_B, Btn::L2)], 96);
    assert!(!session.rewinding(), "P2's L2 rewound the P1 system player");
    assert!(
        has(port(&session, 1), ButtonMask::L2),
        "P2's L2 did not become a P2 game button"
    );
    session.feed_source_events([up(PAD_B, Btn::L2)], 112);
    assert!(!session.rewinding());
    assert!(!has(port(&session, 1), ButtonMask::L2));
}

/// A disconnect releases only the pad that went away.  Buttons another source
/// still holds, and the other players' ports, are left alone.
#[test]
fn disconnecting_releases_only_that_source() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let root = d.path();
    let mut registry = ControllerRegistry::load(root);
    registry.ensure_external(profile(PAD_A), "Pad A", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P1)
        .expect("P1 is free");
    registry.ensure_external(profile(PAD_B), "Pad B", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_B), PlayerSlot::P2)
        .expect("P2 is free");
    drop(registry);

    let mut session = session_playing(root);
    session.feed_source_events([connected(PAD_A), connected(PAD_B)], 16);

    session.feed([RawEvent::Down(Btn::A)], 32);
    session.feed_source_events([down(PAD_A, Btn::A), down(PAD_B, Btn::A)], 48);
    assert!(has(port(&session, 0), ButtonMask::A));
    assert!(has(port(&session, 1), ButtonMask::A));

    session.feed_source_events([SourceEvent::Disconnected(source(PAD_A))], 64);
    assert!(
        has(port(&session, 0), ButtonMask::A),
        "the built-in pad's A went with the external pad"
    );
    assert!(session.player_held(PlayerSlot::P1, Btn::A));
    assert!(
        has(port(&session, 1), ButtonMask::A),
        "disconnecting P1's pad cleared P2"
    );

    session.feed_source_events([SourceEvent::Disconnected(source(PAD_B))], 80);
    assert_eq!(port(&session, 1), 0, "P2's disconnect left its button down");
    assert!(
        has(port(&session, 0), ButtonMask::A),
        "P2's disconnect cleared P1"
    );

    session.feed([RawEvent::Up(Btn::A)], 96);
    assert_eq!(port(&session, 0), 0);
    assert!(!session.player_held(PlayerSlot::P1, Btn::A));
}

/// The same MAC on a different evdev node is the same controller: the session
/// keeps its saved player slot and its own control map across the reconnect.
#[test]
fn the_same_mac_on_a_new_event_node_keeps_its_profile() {
    let sys = tempfile::tempdir().expect("sys");
    let sys = sys.path().join("sys/class/input");
    for node in ["event3", "event9"] {
        let device = sys.join(node).join("device");
        std::fs::create_dir_all(device.join("id")).expect("device dir");
        std::fs::write(device.join("name"), "Xbox Wireless Controller\n").expect("name");
        std::fs::write(device.join("uniq"), "B1:3B:A9:BE:7B:4A\n").expect("uniq");
        std::fs::write(device.join("phys"), "cc:98:8b:11:22:33\n").expect("phys");
        std::fs::write(device.join("id/vendor"), "045e\n").expect("vendor");
        std::fs::write(device.join("id/product"), "0b13\n").expect("product");
    }
    let old = slot::input::evdev::node_identity(&sys, &sys.join("event3")).source_info();
    let new = slot::input::evdev::node_identity(&sys, &sys.join("event9")).source_info();
    assert_eq!(old.id, new.id, "the event number leaked into the identity");
    assert_eq!(old.id, source(PAD_A));

    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut registry = ControllerRegistry::load(d.path());
    registry.ensure_external(profile(PAD_A), "Xbox", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P2)
        .expect("P2 is free");
    let mut swapped = Controls::default();
    swapped.set_game(GameButton::B, Binding::plain(Device::A));
    registry
        .save_controls(&profile(PAD_A), swapped)
        .expect("save pad");
    drop(registry);

    let mut session = session_playing(d.path());
    session.feed_source_events([SourceEvent::Connected(old.clone())], 16);
    assert_eq!(
        session
            .controller_registry()
            .get(&profile(PAD_A))
            .map(|profile| profile.player),
        Some(PlayerSlot::P2)
    );
    let pressed = |info: &SourceInfo| {
        SourceEvent::Event(SourcedEvent {
            source: info.id.clone(),
            event: RawEvent::Down(Btn::A),
        })
    };
    session.feed_source_events([pressed(&old)], 32);
    assert!(
        has(port(&session, 1), ButtonMask::B),
        "the saved P2 map was not used on the first connection"
    );
    session.feed_source_events(
        [
            SourceEvent::Event(SourcedEvent {
                source: old.id.clone(),
                event: RawEvent::Up(Btn::A),
            }),
            SourceEvent::Disconnected(old.id.clone()),
        ],
        48,
    );
    assert_eq!(port(&session, 1), 0);

    session.feed_source_events([SourceEvent::Connected(new.clone())], 64);
    session.feed_source_events([pressed(&new)], 80);
    assert!(
        has(port(&session, 1), ButtonMask::B),
        "the reconnected pad lost its profile"
    );
    assert_eq!(
        session
            .controller_registry()
            .get(&profile(PAD_A))
            .map(|profile| profile.player),
        Some(PlayerSlot::P2)
    );
}

/// A profile edited after the session started is picked up by the reload
/// trigger without restarting the session.
#[test]
fn reloading_controllers_refreshes_a_running_profile() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut registry = ControllerRegistry::load(d.path());
    registry.ensure_external(profile(PAD_A), "Pad A", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P1)
        .expect("P1 is free");
    drop(registry);
    let mut session = session_playing(d.path());
    session.feed_source_events([connected(PAD_A)], 16);

    // The settings UI's registry is a different copy; simulate its write.
    let mut registry = ControllerRegistry::load(d.path());
    let mut swapped = Controls::default();
    swapped.set_game(GameButton::B, Binding::plain(Device::A));
    registry
        .save_controls(&profile(PAD_A), swapped)
        .expect("save pad");
    drop(registry);
    // The App's `take_controllers_reload` flag (set by the settings UI) calls
    // the same entry point; the manual trigger is the integration-test seam.
    session.reload_controllers();

    session.feed_source_events([down(PAD_A, Btn::A)], 32);
    assert!(
        has(port(&session, 0), ButtonMask::B),
        "the reload flag did not refresh the running profile"
    );
}

/// Reassigning a pad in the settings UI moves its core port on the next reload;
/// the slot change also releases whatever the old player slot was holding.
#[test]
fn a_slot_change_moves_the_players_port_on_reload() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let root = d.path();
    let mut registry = ControllerRegistry::load(root);
    registry.ensure_external(profile(PAD_A), "Pad A", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P1)
        .expect("P1 is free");
    registry.ensure_external(profile(PAD_B), "Pad B", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_B), PlayerSlot::P2)
        .expect("P2 is free");
    drop(registry);

    let mut session = session_playing(root);
    session.feed_source_events([connected(PAD_A), connected(PAD_B)], 16);
    session.feed_source_events([down(PAD_A, Btn::A)], 32);
    assert!(has(port(&session, 0), ButtonMask::A));
    session.feed_source_events([up(PAD_A, Btn::A)], 48);
    assert_eq!(port(&session, 0), 0);

    // The settings UI's copy assigns A to P3 and signals the session.
    let mut registry = ControllerRegistry::load(root);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P3)
        .expect("P3 is free");
    drop(registry);
    session.reload_controllers();

    session.feed_source_events([down(PAD_A, Btn::A)], 64);
    assert_eq!(port(&session, 0), 0, "Pad A still fed P1 after the move");
    assert_eq!(port(&session, 1), 0);
    assert!(
        has(port(&session, 2), ButtonMask::A),
        "Pad A did not reach its new P3 port"
    );
    session.feed_source_events([up(PAD_A, Btn::A)], 80);
    assert_eq!(port(&session, 2), 0);
}

/// A latched fast-forward is a system latch, not a game button: when the pad
/// that armed it disconnects, it must not keep the core running fast.
#[test]
fn disconnecting_a_pad_drops_its_fast_forward_latch() {
    let d = common::tmp_root_with_carts(&["Emerald"]);
    let mut registry = ControllerRegistry::load(d.path());
    registry.ensure_external(profile(PAD_A), "Pad A", 0x045e, 0x0b13);
    registry
        .assign(&profile(PAD_A), PlayerSlot::P1)
        .expect("P1 is free");
    drop(registry);
    let mut session = session_playing(d.path());
    session.feed_source_events([connected(PAD_A)], 16);

    session.feed_source_events([down(PAD_A, Btn::R2)], 32);
    session.feed_source_events([up(PAD_A, Btn::R2)], 48);
    session.feed_source_events([down(PAD_A, Btn::R2)], 64);
    session.feed_source_events([up(PAD_A, Btn::R2)], 80);
    session.feed_source_events([down(PAD_A, Btn::R2)], 96);
    assert!(session.fast_forwarding(), "the double tap did not latch");
    session.update(1.0 / 60.0);
    assert_eq!(session.app().ff_badge(), Some(Icon::FastForwardLatched));

    session.feed_source_events([SourceEvent::Disconnected(source(PAD_A))], 112);
    assert!(
        !session.fast_forwarding(),
        "the disconnected pad left the core fast-forwarding"
    );
    session.update(1.0 / 60.0);
    assert_eq!(
        session.app().ff_badge(),
        None,
        "the latched badge outlived its pad"
    );
}
