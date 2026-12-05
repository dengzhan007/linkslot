//! Two sessions, one four-pad room.  The sockets are in-memory queues.

mod common;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slot::app::{LinkCapacity, Phase};
use slot::session::Session;
use slot_input::{Btn, Millis, RawEvent};
use slot_retro::{LinkChannel, NETPACKET_RELIABLE};

const DT: f32 = 1.0 / 60.0;
const FRAME_MS: Millis = 16;

#[derive(Clone, Default)]
struct Queue(Arc<Mutex<VecDeque<Vec<u8>>>>);

impl Queue {
    fn push(&self, buf: &[u8]) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push_back(buf.to_vec());
    }

    fn pop(&self) -> Option<Vec<u8>> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_front()
    }

    fn any(&self, pred: impl Fn(&[u8]) -> bool) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .any(|frame| pred(frame))
    }

    fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }
}

struct End {
    inbound: Queue,
    outbound: Queue,
}

impl LinkChannel for End {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        self.outbound.push(buf);
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.inbound.pop()
    }
}

fn wire_pair() -> (Box<dyn LinkChannel>, Box<dyn LinkChannel>) {
    let to_host = Queue::default();
    let to_joiner = Queue::default();
    (
        Box::new(End {
            inbound: to_host.clone(),
            outbound: to_joiner.clone(),
        }),
        Box::new(End {
            inbound: to_joiner,
            outbound: to_host,
        }),
    )
}

fn fc_root(stem: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("tempdir");
    for sub in slot::root::DIRS {
        std::fs::create_dir_all(d.path().join(sub)).expect("content dir");
    }
    // Identical bytes on both cards: the room compares the ROM hash.
    std::fs::write(
        d.path().join(format!("Games/FC/{stem}.nes")),
        vec![0u8; 0x100],
    )
    .expect("write rom");
    d
}

struct Pass {
    session: Session,
    now: Millis,
}

impl Pass {
    fn boot(root: &Path) -> Self {
        Pass {
            session: common::boot_session(root.to_path_buf()),
            now: 0,
        }
    }

    fn step(&mut self) {
        self.now += FRAME_MS;
        self.session.feed([], self.now);
        self.session.update(DT);
    }

    fn tap(&mut self, b: Btn) {
        for event in [RawEvent::Down(b), RawEvent::Up(b)] {
            self.now += FRAME_MS;
            self.session.feed([event], self.now);
            self.session.update(DT);
        }
    }

    fn until(&mut self, what: &str, cond: impl Fn(&Session) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond(&self.session) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.step();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn playing(&mut self) {
        if matches!(self.session.app().phase(), Phase::Playing { .. }) {
            return;
        }
        self.tap(Btn::A);
        self.until("the Famicom cart to play", |session| {
            matches!(session.app().phase(), Phase::Playing { .. })
        });
    }
}

#[test]
fn a_room_host_rejects_a_joiner_without_link_join() {
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let root = fc_root("Mario");
    let mut host = Pass::boot(root.path());
    host.playing();
    host.session
        .app_mut()
        .set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);

    let (host_wire, _join_wire) = wire_pair();
    host.session.app_mut().accept_room_wire(1, host_wire);

    let deadline = Instant::now() + Duration::from_secs(6);
    while !host.session.app().room_peers().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the host kept a joiner that never sent LINK_JOIN"
        );
        host.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        host.session.app().link_active(),
        "rejecting one old seat should not kill the room host"
    );

    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn a_joiner_rejects_a_host_without_link_mode() {
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let root = fc_root("Mario");
    let mut join = Pass::boot(root.path());
    join.playing();
    join.session.app_mut().begin_link(1);

    let (_host_wire, join_wire) = wire_pair();
    join.session.app_mut().accept_room_wire(1, join_wire);

    let deadline = Instant::now() + Duration::from_secs(6);
    while join.session.app().link_active() {
        assert!(
            Instant::now() < deadline,
            "a joiner without LINK_MODE never gave up"
        );
        join.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        !join.session.app().link_active(),
        "the joiner accepted an old host without LINK_MODE"
    );

    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

fn room_with_joiners(joiners: u8) {
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    host.playing();
    host.session
        .app_mut()
        .set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);

    let mut joined = Vec::new();
    // Keep the temporary roots alive: the cart hash is read when the joiner
    // announces its game, so dropping the TempDir here would turn it into an
    // all-zero ROM hash.
    let mut roots = Vec::new();
    for seat in 1..=joiners {
        let root = fc_root("Mario");
        let mut pass = Pass::boot(root.path());
        pass.playing();
        pass.session.app_mut().begin_link(seat as u16);
        let (mut host_wire, join_wire) = wire_pair();
        host_wire.send(
            NETPACKET_RELIABLE,
            &slot::cable::link_mode_packet(
                slot::cable::LinkMode::Room,
                LinkCapacity::Four.count(),
            ),
        );
        host_wire.send(
            NETPACKET_RELIABLE,
            &slot::cable::seat_packet(seat, LinkCapacity::Four.count()),
        );
        host.session.app_mut().accept_room_wire(seat, host_wire);
        host.session.app_mut().room_peer_ready(seat);
        pass.session.app_mut().accept_room_wire(seat, join_wire);
        joined.push(pass);
        roots.push(root);
    }
    host.session.app_mut().start_room();

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let host_ready = host
            .session
            .emu()
            .is_some_and(|emu| emu.link_armed() && emu.linked_frames() >= 10);
        let joins_ready = joined.iter().all(|pass| {
            pass.session
                .emu()
                .is_some_and(|emu| emu.link_armed() && emu.linked_frames() >= 10)
        });
        if host_ready && joins_ready {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the four-pad room stalled at host {:?} / joiners {:?}",
            host.session.emu().map(|emu| emu.linked_frames()),
            joined
                .iter()
                .map(|pass| pass.session.emu().map(|emu| emu.linked_frames()))
                .collect::<Vec<_>>()
        );
        host.step();
        host.session.app_mut().start_room();
        for pass in &mut joined {
            pass.step();
        }
    }

    let min_roster = joiners.saturating_sub(1) as usize;
    for pass in &joined {
        assert!(
            pass.session.app().room_peers().len() >= min_roster,
            "a joiner did not receive the host's roster: {:?}",
            pass.session
                .app()
                .room_peers()
                .iter()
                .map(|peer| peer.seat)
                .collect::<Vec<_>>()
        );
    }
    host.session.app_mut().end_link();
    for pass in &mut joined {
        pass.session.app_mut().end_link();
    }
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn a_host_and_three_joiners_share_a_four_pad_room() {
    room_with_joiners(3);
}

#[test]
fn three_players_can_start_a_four_pad_room() {
    room_with_joiners(2);
}

#[test]
fn a_room_end_sends_a_late_joiner_back_to_the_game() {
    let mut join = Pass::boot(fc_root("Mario").path());
    join.playing();
    join.session
        .app_mut()
        .set_link_capacity(LinkCapacity::Four);
    join.session.app_mut().begin_link(1);
    let (mut host_wire, join_wire) = wire_pair();
    join.session.app_mut().accept_room_wire(1, join_wire);
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::link_mode_packet(
            slot::cable::LinkMode::Room,
            LinkCapacity::Four.count(),
        ),
    );
    host_wire.send(NETPACKET_RELIABLE, &slot::cable::room_end_packet());
    join.step();
    join.step();
    join.step();

    assert!(
        !join.session.app().link_active(),
        "the late joiner stayed in the room after ROOM_END"
    );
    assert!(
        !join.session.app().room_panel_open(),
        "the late joiner kept the room page open"
    );
}

#[test]
fn ending_the_host_room_tells_every_seat_before_the_radio_goes() {
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join = Pass::boot(join_root.path());
    host.playing();
    join.playing();
    host.session
        .app_mut()
        .set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);
    join.session.app_mut().begin_link(1);

    // The queues are kept so the test can see what the host actually wrote.
    let to_host = Queue::default();
    let to_joiner = Queue::default();
    let mut host_wire = Box::new(End {
        inbound: to_host.clone(),
        outbound: to_joiner.clone(),
    }) as Box<dyn LinkChannel>;
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::link_mode_packet(
            slot::cable::LinkMode::Room,
            LinkCapacity::Four.count(),
        ),
    );
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::seat_packet(1, LinkCapacity::Four.count()),
    );
    host.session.app_mut().accept_room_wire(1, host_wire);
    host.session.app_mut().room_peer_ready(1);
    join.session.app_mut().accept_room_wire(
        1,
        Box::new(End {
            inbound: to_joiner.clone(),
            outbound: to_host.clone(),
        }),
    );
    host.session.app_mut().start_room();

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let host_ready = host
            .session
            .emu()
            .is_some_and(|emu| emu.link_armed() && emu.linked_frames() >= 5);
        let join_ready = join
            .session
            .emu()
            .is_some_and(|emu| emu.link_armed() && emu.linked_frames() >= 5);
        if host_ready && join_ready {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the two-seat room never armed (host {:?} / joiner {:?})",
            host.session.emu().map(|emu| emu.linked_frames()),
            join.session.emu().map(|emu| emu.linked_frames())
        );
        host.step();
        host.session.app_mut().start_room();
        join.step();
    }

    // The host leaves the game/link.  The session says goodbye on the room
    // wire before it hands the radio back.
    host.session.app_mut().end_link();
    to_joiner.clear();
    host.step();
    assert!(
        to_joiner.any(|frame| slot::cable::is_room_end(frame)),
        "the host dropped the room without sending ROOM_END to its seat"
    );

    // And the joiner ends its room from that frame instead of sitting on
    // "connected" until the 30 s prime watchdog.
    let deadline = Instant::now() + Duration::from_secs(3);
    while join.session.app().link_active() {
        assert!(
            Instant::now() < deadline,
            "the joiner kept the room open after the host said ROOM_END"
        );
        join.step();
        std::thread::sleep(Duration::from_millis(2));
    }

    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn a_delayed_seat_still_joins_the_room() {
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join = Pass::boot(join_root.path());
    host.playing();
    join.playing();

    host.session
        .app_mut()
        .set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);
    join.session.app_mut().begin_link(1);

    let to_host = Queue::default();
    let to_joiner = Queue::default();
    host.session.app_mut().accept_room_wire(
        1,
        Box::new(End {
            inbound: to_host.clone(),
            outbound: to_joiner.clone(),
        }),
    );
    join.session.app_mut().accept_room_wire(
        1,
        Box::new(End {
            inbound: to_joiner.clone(),
            outbound: to_host.clone(),
        }),
    );
    host.session.app_mut().room_peer_ready(1);
    host.session.app_mut().start_room();

    // Let the host speak first; the joiner has the wire but no SEAT yet.
    for _ in 0..3 {
        host.step();
        join.step();
    }
    to_joiner.push(&slot::cable::link_mode_packet(
        slot::cable::LinkMode::Room,
        LinkCapacity::Four.count(),
    ));
    to_joiner.push(&slot::cable::seat_packet(1, LinkCapacity::Four.count()));

    let deadline = Instant::now() + Duration::from_secs(10);
    while join
        .session
        .emu()
        .map_or(true, |emu| !emu.link_armed() || emu.linked_frames() < 10)
    {
        assert!(
            Instant::now() < deadline,
            "a delayed SEAT never reached the room"
        );
        host.step();
        host.session.app_mut().start_room();
        join.step();
    }

    host.session.app_mut().end_link();
    join.session.app_mut().end_link();
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn two_sessions_share_a_four_pad_room() {
    let _g = common::core_lock();
    // Force the MockCore: the real fceumm binary is not what this test is
    // about, and tests run on hosts where that dylib may be absent.
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join = Pass::boot(join_root.path());
    host.playing();
    join.playing();

    host.session
        .app_mut()
        .set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);
    join.session.app_mut().begin_link(1);

    let (mut host_wire, join_wire) = wire_pair();
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::link_mode_packet(
            slot::cable::LinkMode::Room,
            LinkCapacity::Four.count(),
        ),
    );
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::seat_packet(1, LinkCapacity::Four.count()),
    );
    host.session.app_mut().accept_room_wire(1, host_wire);
    host.session.app_mut().room_peer_ready(1);
    join.session.app_mut().accept_room_wire(1, join_wire);
    host.session.app_mut().start_room();

    let deadline = Instant::now() + Duration::from_secs(10);
    while host
        .session
        .emu()
        .map_or(true, |emu| emu.linked_frames() < 10)
        || join
            .session
            .emu()
            .map_or(true, |emu| emu.linked_frames() < 10)
    {
        assert!(
            Instant::now() < deadline,
            "the room stalled at host {:?} / join {:?}",
            host.session.emu().map(|emu| emu.linked_frames()),
            join.session.emu().map(|emu| emu.linked_frames())
        );
        host.step();
        host.session.app_mut().start_room();
        join.step();
    }

    assert!(
        host.session.emu().is_some_and(|emu| emu.link_armed()),
        "the host room never armed"
    );
    assert!(
        join.session.emu().is_some_and(|emu| emu.link_armed()),
        "the joiner room never armed"
    );
    assert!(
        !host.session.app().room_panel_open(),
        "the host room page stayed over the running game"
    );
    assert!(
        !join.session.app().room_panel_open(),
        "the joiner room page stayed over the running game"
    );

    host.session.app_mut().end_link();
    join.session.app_mut().end_link();
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn a_late_joiner_enters_the_running_room_at_the_host_frame() {
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join1_root = fc_root("Mario");
    let join2_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join1 = Pass::boot(join1_root.path());
    let mut join2 = Pass::boot(join2_root.path());
    host.playing();
    join1.playing();
    join2.playing();

    host.session.app_mut().set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);
    join1.session.app_mut().set_link_capacity(LinkCapacity::Four);
    join1.session.app_mut().begin_link(1);
    arm_room(&mut host, &mut join1);
    assert!(host.session.app().room_started());

    let (mut host_wire, join_wire) = wire_pair();
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::link_mode_packet(
            slot::cable::LinkMode::Room,
            LinkCapacity::Four.count(),
        ),
    );
    join2.session.app_mut().set_link_capacity(LinkCapacity::Four);
    // A fresh joiner starts life as P2; the host's listener hands out the free
    // seat later, so the late SEAT is a real identity change (1 -> 2).
    join2.session.app_mut().begin_link(1);
    join2.session.app_mut().accept_room_wire(2, join_wire);
    host.session.app_mut().offer_late_room_wire(2, host_wire);
    assert_eq!(host.session.app().pending_late_join_seat(), Some(2));
    // The real bug: the host is still deciding, but the joiner used to give up
    // after 3 s.  Keep the prompt open longer than that and make sure the
    // joiner is still waiting, not rejected.
    let wait_until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < wait_until {
        host.step();
        join2.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(host.session.app().pending_late_join_seat(), Some(2));
    assert!(
        host.session.app().room_panel_open(),
        "the host's confirmation page closed by itself while the join was unanswered"
    );
    assert!(
        join2.session.app().link_active(),
        "the late joiner gave up while the host was still confirming"
    );
    host.session.app_mut().allow_pending_late_join();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        // Wait for real linked frames, not just "armed": the seat can arm on
        // the very step the loop checks, before either side has run a frame.
        let host_frames = host.session.emu().map_or(0, |emu| emu.linked_frames());
        let join_frames = join2.session.emu().map_or(0, |emu| emu.linked_frames());
        if host_frames > 0 && join_frames > 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the late seat never ran a linked frame: host={host_frames} join={join_frames}"
        );
        host.step();
        join1.step();
        join2.step();
        std::thread::sleep(Duration::from_millis(1));
    }

    assert!(
        join2
            .session
            .emu()
            .map(|emu| emu.linked_frames())
            .unwrap_or(0)
            > 0,
        "the late joiner never ran a linked frame"
    );
    assert!(
        host.session.app().room_peers().iter().any(|peer| peer.seat == 2),
        "the host did not register the late seat"
    );

    // A late join receives ROOM_START before its SEAT.  The seat handshake used
    // to clear `room_started` again, so the joiner was put back on the room
    // page while its core kept running the shared game behind it: the player
    // saw "waiting for the host to start" forever and their pad never reached
    // the game.  The started room has to survive the late SEAT.
    assert!(
        join2.session.app().room_started(),
        "the late SEAT cleared room_started and pinned the room page"
    );
    for _ in 0..10 {
        join2.step();
    }
    assert!(
        !join2.session.app().room_panel_open(),
        "the late joiner was sent back to the room page after the room started"
    );
    assert!(
        join2.session.app().room_started(),
        "the late joiner's room page came back over the running game"
    );

    // The room roster now travels through the room runtime: the late joiner
    // learns the seats already in the room, the seated joiner learns the late
    // seat, and the host gets the late joiner's device name.  All of it is
    // one-way (host -> joiner, joiner -> host); nobody waits for an answer.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let late_sees_old = join2
            .session
            .app()
            .room_peers()
            .iter()
            .any(|peer| peer.seat == 1);
        let old_sees_late = join1
            .session
            .app()
            .room_peers()
            .iter()
            .any(|peer| peer.seat == 2);
        let host_names_late = host
            .session
            .app()
            .room_peers()
            .iter()
            .any(|peer| peer.seat == 2 && peer.name.is_some());
        if late_sees_old && old_sees_late && host_names_late {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the room roster did not reach both sides: late_sees_old={late_sees_old} \
             old_sees_late={old_sees_late} host_names_late={host_names_late}"
        );
        host.step();
        join1.step();
        join2.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        join2.session.app().link_peer().is_some(),
        "the late joiner never learned the host's name"
    );

    // A seat that goes away is repainted on every machine with the next
    // roster change.  `take_room_seat_lost` is what the real path uses; its
    // app-side effect is the peer removal simulated here, and the broadcast
    // has to carry it to the other seats.
    host.session.app_mut().room_peer_lost(2);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let seated_forgot = !join1
            .session
            .app()
            .room_peers()
            .iter()
            .any(|peer| peer.seat == 2);
        if seated_forgot {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the seated joiner kept a departed seat in its roster"
        );
        host.step();
        join1.step();
        std::thread::sleep(Duration::from_millis(1));
    }

    host.session.app_mut().end_link();
    join1.session.app_mut().end_link();
    join2.session.app_mut().end_link();
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn a_solo_host_can_admit_a_late_joiner() {
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join = Pass::boot(join_root.path());
    host.playing();
    join.playing();

    host.session.app_mut().set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);
    // Simulate the room having emptied: the host keeps the listener and is
    // playing solo, without a RoomHost runtime.
    host.session.app_mut().room_back_to_solo();

    let (mut host_wire, join_wire) = wire_pair();
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::link_mode_packet(
            slot::cable::LinkMode::Room,
            LinkCapacity::Four.count(),
        ),
    );
    join.session.app_mut().set_link_capacity(LinkCapacity::Four);
    join.session.app_mut().begin_link(2);
    join.session.app_mut().accept_room_wire(2, join_wire);
    host.session.app_mut().offer_late_room_wire(2, host_wire);
    host.session.app_mut().allow_pending_late_join();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let host_armed = host.session.emu().is_some_and(|emu| emu.link_armed());
        let join_armed = join.session.emu().is_some_and(|emu| emu.link_armed());
        if host_armed && join_armed {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the solo host never admitted the joiner: host={:?} join={:?}",
            host.session.emu().map(|emu| emu.linked_frames()),
            join.session.emu().map(|emu| emu.linked_frames())
        );
        host.step();
        join.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(host.session.app().room_started());
    assert!(host.session.app().room_peers().iter().any(|p| p.seat == 2));
    assert!(join.session.app().room_started());

    host.session.app_mut().end_link();
    join.session.app_mut().end_link();
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

/// Hand the host a joiner wire, mark the seat ready and start the room, then
/// step both ends until the room is running on both sides.
///
/// "Running" is the armed flag, polled: the worker sets it from the room's
/// state each iteration, and a finished room keeps it false until the next
/// attach.  Frame counts are cumulative per worker, so a second room could
/// pass an absolute-count check before it ever started.
fn arm_room(host: &mut Pass, join: &mut Pass) {    let (mut host_wire, join_wire) = wire_pair();
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::link_mode_packet(
            slot::cable::LinkMode::Room,
            LinkCapacity::Four.count(),
        ),
    );
    host_wire.send(
        NETPACKET_RELIABLE,
        &slot::cable::seat_packet(1, LinkCapacity::Four.count()),
    );
    host.session.app_mut().accept_room_wire(1, host_wire);
    host.session.app_mut().room_peer_ready(1);
    join.session.app_mut().accept_room_wire(1, join_wire);
    host.session.app_mut().start_room();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let armed = host.session.emu().is_some_and(|emu| emu.link_armed())
            && join.session.emu().is_some_and(|emu| emu.link_armed());
        if armed {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the room stalled at host {:?} / join {:?}",
            host.session.emu().map(|emu| emu.linked_frames()),
            join.session.emu().map(|emu| emu.linked_frames())
        );
        host.step();
        host.session.app_mut().start_room();
        join.step();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Wait until the worker has really processed `end_link`: the armed flag
/// belongs to the worker and a fresh session may otherwise read the previous
/// room's value before the command lands.
fn wait_unlinked(pass: &mut Pass, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while pass.session.emu().is_some_and(|emu| emu.link_armed()) {
        assert!(
            Instant::now() < deadline,
            "{what}: the emulator never released the room"
        );
        pass.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_room_that_ended_from_the_menu_does_not_block_the_next_one() {
    // H1: `App::end_link()` (peer timeout, cancel, shutdown) never went through
    // the session's room teardown, so a stale `room_attached` made the next
    // room stall before it ever assembled.  Walk one room, end the link the
    // way the menu does, then assemble a second one.
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join = Pass::boot(join_root.path());
    host.playing();
    join.playing();

    for round in 1..=2 {
        host.session.app_mut().set_link_capacity(LinkCapacity::Four);
        host.session.app_mut().begin_link(0);
        join.session.app_mut().set_link_capacity(LinkCapacity::Four);
        join.session.app_mut().begin_link(1);
        arm_room(&mut host, &mut join);

        assert!(
            host.session.emu().is_some_and(|emu| emu.link_armed()),
            "round {round}: the host room never armed"
        );
        assert!(
            join.session.emu().is_some_and(|emu| emu.link_armed()),
            "round {round}: the joiner room never armed"
        );

        // Leave the way the game menu / a peer timeout does.
        host.session.app_mut().end_link();
        join.session.app_mut().end_link();
        for _ in 0..3 {
            host.step();
            join.step();
        }
        // The worker owns the room; wait for it to actually let go before the
        // next round, or the next room could read the previous one's flags.
        wait_unlinked(&mut host, "the host");
        wait_unlinked(&mut join, "the joiner");
    }

    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn a_room_locks_the_time_machines_even_when_the_link_opened_first() {
    // H4: a joiner that opened the session before its cart was seated used to
    // enter the room with `paired == false`, so rewind / load-state stayed
    // live and desynchronised the locked frame stream.
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join = Pass::boot(join_root.path());
    host.playing();

    // The joiner opens the session before its cart is seated; whatever the
    // app inferred then is forced off here so the room starts unpaired,
    // exactly like a session opened from the shelf.
    join.session.app_mut().set_link_capacity(LinkCapacity::Four);
    join.session.app_mut().begin_link(1);
    join.playing();
    join.session.app_mut().link_paired_now(false);

    host.session.app_mut().set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);
    arm_room(&mut host, &mut join);

    assert!(
        join.session.emu().is_some_and(|emu| emu.link_armed()),
        "the joiner room never armed"
    );
    assert!(
        join.session.app().link_paired(),
        "the room attach left rewind / load-state live for the joiner"
    );
    assert!(
        host.session.app().link_paired(),
        "the room attach left the time machines live for the host"
    );

    host.session.app_mut().end_link();
    join.session.app_mut().end_link();
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}

#[test]
fn a_hello_in_the_start_batch_reaches_the_room_runtime() {
    // H3: the assembly drain knows only room-level packets; the host's cable
    // hello/state that arrived in the same pass as START used to be dropped,
    // so the joiner never saw the host and both ends froze in `Waiting`.
    let _g = common::core_lock();
    let old_core = std::env::var_os("SLOT_CORE");
    std::env::set_var("SLOT_CORE", "slots-test-no-core");

    let host_root = fc_root("Mario");
    let join_root = fc_root("Mario");
    let mut host = Pass::boot(host_root.path());
    let mut join = Pass::boot(join_root.path());
    host.playing();
    join.playing();

    host.session.app_mut().set_link_capacity(LinkCapacity::Four);
    host.session.app_mut().begin_link(0);
    join.session.app_mut().set_link_capacity(LinkCapacity::Four);
    join.session.app_mut().begin_link(1);

    let to_host = Queue::default();
    let to_joiner = Queue::default();
    host.session.app_mut().accept_room_wire(
        1,
        Box::new(End {
            inbound: to_host.clone(),
            outbound: to_joiner.clone(),
        }),
    );
    join.session.app_mut().accept_room_wire(
        1,
        Box::new(End {
            inbound: to_joiner.clone(),
            outbound: to_host.clone(),
        }),
    );
    host.session.app_mut().room_peer_ready(1);
    host.session.app_mut().start_room();
    to_joiner.push(&slot::cable::link_mode_packet(
        slot::cable::LinkMode::Room,
        LinkCapacity::Four.count(),
    ));
    to_joiner.push(&slot::cable::seat_packet(1, LinkCapacity::Four.count()));
    // The joiner speaks first, so the host knows which cart the seat is on and
    // really attaches; otherwise the host only repeats the announcement and
    // has no room runtime yet.
    join.step();
    // One pass consumes LINK_MODE, the next consumes SEAT and joins the room.
    join.step();
    join.step();
    // Now host passes start the room and send START plus the host's hello,
    // seat and state down the joiner's wire — all before the joiner steps.
    host.step();
    host.step();
    let settle = Instant::now() + Duration::from_secs(5);
    while !to_joiner.any(|frame| slot::cable::decode_hello(frame).is_some()) {
        assert!(
            Instant::now() < settle,
            "the host never sent its cable hello"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    // The state chunks follow the hello from the same command; give them a
    // moment to land so the whole batch is present when the joiner drains.
    std::thread::sleep(Duration::from_millis(100));

    // Rebuild the joiner's batch so the start and the host's cable frames all
    // arrive in the same drain: exactly the window that used to lose them.
    let mut batch = Vec::new();
    let mut game_start = None;
    while let Some(frame) = to_joiner.pop() {
        if slot::cable::decode_game_start(&frame).is_some() {
            game_start = Some(frame);
        } else {
            batch.push(frame);
        }
    }
    let game_start = game_start.expect("the host never announced the game");
    assert!(
        batch
            .iter()
            .any(|frame| slot::cable::decode_hello(frame).is_some()),
        "the host's room runtime never sent its hello"
    );
    to_joiner.push(&game_start);
    to_joiner.push(&slot::cable::room_start_packet());
    for frame in &batch {
        to_joiner.push(frame);
    }

    // The joiner attaches while consuming the start and has to hand the host's
    // hello/state to the room runtime, or both ends sit in `Waiting` forever.
    join.step();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !join.session.emu().is_some_and(|emu| emu.link_armed()) {
        assert!(
            Instant::now() < deadline,
            "the start batch's cable frames never reached the room runtime"
        );
        host.step();
        join.step();
        std::thread::sleep(Duration::from_millis(2));
    }

    host.session.app_mut().end_link();
    join.session.app_mut().end_link();
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
}
