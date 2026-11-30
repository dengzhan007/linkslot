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
fn a_host_and_three_joiners_share_a_four_pad_room() {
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

    let mut joiners = Vec::new();
    // Keep the temporary roots alive: the cart hash is read when the joiner
    // announces its game, so dropping the TempDir here would turn it into an
    // all-zero ROM hash.
    let mut roots = Vec::new();
    for seat in 1..=3u8 {
        let root = fc_root("Mario");
        let mut pass = Pass::boot(root.path());
        pass.playing();
        pass.session.app_mut().begin_link(seat as u16);
        let (mut host_wire, join_wire) = wire_pair();
        host_wire.send(
            NETPACKET_RELIABLE,
            &slot::cable::seat_packet(seat, LinkCapacity::Four.count()),
        );
        host.session.app_mut().accept_room_wire(seat, host_wire);
        host.session.app_mut().room_peer_ready(seat);
        pass.session.app_mut().accept_room_wire(seat, join_wire);
        joiners.push(pass);
        roots.push(root);
    }
    host.session.app_mut().start_room();

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let host_ready = host
            .session
            .emu()
            .is_some_and(|emu| emu.link_armed() && emu.linked_frames() >= 10);
        let joins_ready = joiners.iter().all(|pass| {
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
            joiners
                .iter()
                .map(|pass| pass.session.emu().map(|emu| emu.linked_frames()))
                .collect::<Vec<_>>()
        );
        host.step();
        host.session.app_mut().start_room();
        for pass in &mut joiners {
            pass.step();
        }
    }

    for pass in &joiners {
        assert!(
            pass.session.app().room_peers().len() >= 2,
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
    for pass in &mut joiners {
        pass.session.app_mut().end_link();
    }
    if let Some(old) = old_core {
        std::env::set_var("SLOT_CORE", old);
    } else {
        std::env::remove_var("SLOT_CORE");
    }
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
    host_wire.send(NETPACKET_RELIABLE, &slot::cable::room_end_packet());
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
