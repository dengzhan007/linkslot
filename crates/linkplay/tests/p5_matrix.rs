//! P5 acceptance-matrix tests that can run on a Windows workstation.
//!
//! Real TCP loopback sockets are used for the pair play-through and for the
//! repeated host/join lifecycle, so the Windows socket threads, port release
//! and the LockstepEngine/Host boundary are exercised together. Handshake
//! version/content refusals are checked at the protocol boundary; room seat
//! loss is covered in `room_engine.rs`, and packet faults in
//! `lockstep_faults.rs`.

use std::time::{Duration, Instant};

use linkplay::engine::{Engine, FrameInput, Host, HostError, Step};
use linkplay::input::{decode_mask, ButtonMask};
use linkplay::lockstep::LockstepEngine;
use linkplay::proto::v1::*;
use linkplay::session::handshake::{
    decide_join, decide_mode, scan_link_join, scan_link_mode, JoinDecision, ModeDecision,
    HANDSHAKE_SCAN_BUDGET,
};
use linkplay::sync::lockstep::Pairing;
use linkplay::sync::state::{pair as pair_state, same_bios};
use linkplay::transport::channel::{Channel, NETPACKET_RELIABLE};
use linkplay::transport::loopback::LoopbackLink;
use linkplay::transport::tcp::{Cancel, TcpLink};

fn hello() -> Hello {
    Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom: [0x42; 32],
        device: [0; HELLO_DEVICE],
    }
}

fn pad_for(player: u8, frame: u64) -> ButtonMask {
    let v = (frame as u16)
        .wrapping_mul(0x9e37)
        .wrapping_add((player as u16 + 1).wrapping_mul(0x1234));
    ButtonMask(v & 0x0fff)
}

fn run_sim(state: u64, frame: u64, pads: &[ButtonMask; 4]) -> u64 {
    let mut h = state;
    let mut mix = |value: u64| {
        for byte in value.to_le_bytes() {
            h ^= byte as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    };
    mix(0xf001);
    mix(frame);
    for pad in pads {
        mix(pad.0 as u64);
    }
    h
}

struct SimHost {
    frame: u64,
    state: u64,
    hashes: Vec<u64>,
    strict_pads: bool,
}

impl SimHost {
    fn new(state: u64) -> Self {
        SimHost {
            frame: 0,
            state,
            hashes: Vec::new(),
            strict_pads: true,
        }
    }
    fn run(&mut self, input: &FrameInput) {
        assert_eq!(input.frame, self.frame, "frames arrive in order");
        if self.strict_pads && self.frame >= DELAY {
            assert_eq!(input.pads[0], pad_for(0, self.frame - DELAY));
            assert_eq!(input.pads[1], pad_for(1, self.frame - DELAY));
        }
        self.state = run_sim(self.state, input.frame, &input.pads);
        self.hashes.push(self.state);
        self.frame += 1;
    }
}

impl Host for SimHost {
    fn frame(&self) -> u64 {
        self.frame
    }
    fn poll_input(&mut self) -> [ButtonMask; 4] {
        [
            pad_for(0, self.frame),
            pad_for(1, self.frame),
            ButtonMask::default(),
            ButtonMask::default(),
        ]
    }
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        Ok(self.state.to_le_bytes().to_vec())
    }
    fn load_state(&mut self, state: &[u8]) -> Result<(), HostError> {
        self.state = u64::from_le_bytes(
            state
                .try_into()
                .map_err(|_| HostError::LoadState("len".into()))?,
        );
        Ok(())
    }
}

fn free_loopback_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("local addr").port()
}

fn recv_exact(link: &mut TcpLink, expected: &[u8], what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(frame) = link.try_recv() {
            assert_eq!(frame.as_slice(), expected, "{what}: unexpected frame");
            return;
        }
        if Instant::now() > deadline {
            panic!("{what}: timed out waiting for a TCP frame");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Matrix #1 on Windows: a host and a joiner over real TCP loopback sockets
/// play 600 frames through `LockstepEngine`; both state hashes match per frame.
#[test]
fn windows_tcp_pair_600_frames_match_hashes_frame_by_frame() {
    let port = free_loopback_port();
    let host_thread = std::thread::spawn(move || {
        TcpLink::host_until("127.0.0.1", port, Duration::from_secs(10), &Cancel::new())
    });
    let joiner_link =
        TcpLink::join_until("127.0.0.1", port, Duration::from_secs(10), &Cancel::new())
            .expect("joiner connects to loopback host");
    let host_link = host_thread
        .join()
        .expect("host thread did not panic")
        .expect("host accepts loopback joiner");

    let pairing = Pairing::SingleMachine(hello());
    let mut host_engine = LockstepEngine::pair(0, pairing);
    host_engine.attach(Box::new(host_link));
    let mut join_engine = LockstepEngine::pair(1, pairing);
    join_engine.attach(Box::new(joiner_link));
    let mut host = SimHost::new(0x1234_5678_9abc_def0);
    let mut joiner = SimHost::new(0);

    const TARGET: u64 = 600;
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut last_counts = (0u64, 0u64);
    let mut last_progress = Instant::now();
    while host.frame < TARGET || joiner.frame < TARGET {
        if Instant::now() > deadline {
            panic!(
                "TCP pair stalled: host frame {} joiner frame {} (armed host={} joiner={})",
                host.frame,
                joiner.frame,
                host_engine.armed(),
                join_engine.armed()
            );
        }
        if host.frame < TARGET {
            match host_engine.tick(&mut host) {
                Step::RunFrame(input) => host.run(&input),
                Step::Ended(reason) => panic!("host ended before 600 frames: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if joiner.frame < TARGET {
            match join_engine.tick(&mut joiner) {
                Step::RunFrame(input) => joiner.run(&input),
                Step::Ended(reason) => panic!("joiner ended before 600 frames: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        let counts = (host.frame, joiner.frame);
        if counts == last_counts {
            if last_progress.elapsed() > Duration::from_secs(10) {
                panic!(
                    "TCP pair made no progress for 10 s at host {} joiner {}",
                    host.frame, joiner.frame
                );
            }
            std::thread::sleep(Duration::from_millis(1));
        } else {
            last_counts = counts;
            last_progress = Instant::now();
        }
    }
    assert_eq!(host.hashes.len(), 600);
    assert_eq!(joiner.hashes.len(), 600);
    assert_eq!(
        host.hashes, joiner.hashes,
        "per-frame state hashes over real TCP loopback diverged"
    );
    assert_eq!(host.state, joiner.state);
    assert!(host_engine.armed() && join_engine.armed());
}

/// Matrix #7 on Windows: 100 consecutive host/join lifecycles over real TCP
/// loopback reuse the same port; every socket/thread pair closes cleanly and
/// the port can be bound again afterwards.
#[test]
fn a_hundred_tcp_host_join_cycles_reuse_the_port_without_leaks() {
    let port = free_loopback_port();
    for cycle in 0..100u32 {
        let host_thread = std::thread::spawn(move || {
            TcpLink::host_until("127.0.0.1", port, Duration::from_secs(5), &Cancel::new())
        });
        let mut joiner =
            TcpLink::join_until("127.0.0.1", port, Duration::from_secs(5), &Cancel::new())
                .unwrap_or_else(|error| panic!("cycle {cycle}: joiner could not connect: {error}"));
        let mut host = host_thread
            .join()
            .unwrap_or_else(|_| panic!("cycle {cycle}: host thread panicked"))
            .unwrap_or_else(|error| panic!("cycle {cycle}: host could not accept: {error}"));
        assert!(
            joiner.send_sync(NETPACKET_RELIABLE, b"ping"),
            "cycle {cycle}: joiner ping queued"
        );
        recv_exact(&mut host, b"ping", &format!("cycle {cycle} host"));
        assert!(
            host.send_sync(NETPACKET_RELIABLE, b"pong"),
            "cycle {cycle}: host pong queued"
        );
        recv_exact(&mut joiner, b"pong", &format!("cycle {cycle} joiner"));
        // Both endpoints (and their reader/writer threads) are dropped here;
        // the next cycle immediately re-binds the same loopback port.
    }
    let reclaimed = std::net::TcpListener::bind(("127.0.0.1", port))
        .expect("the loopback port must be free after 100 host/join cycles");
    drop(reclaimed);
}

fn gba_state(bios: u32) -> Vec<u8> {
    let mut state = vec![0u8; 0x400];
    state[4..8].copy_from_slice(&bios.to_le_bytes());
    state
}

/// Matrix #3 and #4 at the protocol boundary: a different wire version is a
/// VersionMismatch win over everything, a different cart is a GameMismatch on
/// cable/pair, and two GBA states with different BIOS ids never match.
#[test]
fn version_and_content_mismatches_are_refused_before_any_state_moves() {
    let own = GameStart {
        platform: 3,
        core: 2,
        rom: [0x42; 32],
        name: "Contra".into(),
    };
    let other = GameStart {
        platform: 3,
        core: 2,
        rom: [0x43; 32],
        name: "Mario".into(),
    };

    // Host's LINK_MODE with another protocol version.
    let mut wire = LoopbackLink::default();
    let mut mode = link_mode_packet(LinkMode::Pair, 2);
    mode[1] = LINK_PROTOCOL_VERSION.wrapping_add(1);
    wire.send(NETPACKET_RELIABLE, &mode);
    let mut first = Vec::new();
    let mut budget = HANDSHAKE_SCAN_BUDGET;
    let decoded = scan_link_mode(&mut wire, &mut first, &mut budget).expect("mode packet decoded");
    assert_eq!(decoded.0, LINK_PROTOCOL_VERSION.wrapping_add(1));
    assert_eq!(
        decide_mode(decoded, true, Some(&own), true),
        ModeDecision::VersionMismatch,
        "a newer host wire version must be refused before any game comparison"
    );

    // Joiner's LINK_JOIN with another protocol version (even with our game tail).
    let mut join = link_join_packet_with_game(false, &own);
    join[1] = LINK_PROTOCOL_VERSION.wrapping_add(1);
    wire.send(NETPACKET_RELIABLE, &join);
    let mut budget = HANDSHAKE_SCAN_BUDGET;
    let decoded = scan_link_join(&mut wire, &mut first, &mut budget).expect("join packet decoded");
    assert_eq!(
        decide_join(decoded, None, true, Some(&own)),
        JoinDecision::VersionMismatch,
        "a joiner speaking another wire version must be refused"
    );

    // Same wire version, different cart on the cable: GameMismatch before any
    // state can be handed over.
    wire.send(
        NETPACKET_RELIABLE,
        &link_join_packet_with_game(false, &other),
    );
    let mut budget = HANDSHAKE_SCAN_BUDGET;
    let decoded = scan_link_join(&mut wire, &mut first, &mut budget).expect("join decoded again");
    assert_eq!(
        decide_join(decoded, None, true, Some(&own)),
        JoinDecision::GameMismatch
    );
    // The host's pair offer carrying a different cart is also refused.
    assert_eq!(
        decide_mode(
            (
                LINK_PROTOCOL_VERSION,
                LinkMode::Pair,
                2,
                Some(other.clone())
            ),
            true,
            Some(&own),
            true
        ),
        ModeDecision::GameMismatch
    );
    // A mismatching cart is fine only for a room offer on a four-pad capable
    // host (the room uses its own cart check per seat).
    assert_eq!(
        decide_mode(
            (LINK_PROTOCOL_VERSION, LinkMode::Room, 4, Some(other)),
            false,
            Some(&own),
            true
        ),
        ModeDecision::Room { capacity: 4 }
    );

    // GBA BIOS content check: different BIOS ids never match, same ones do,
    // whether given as single or paired SLK1 states.
    let bios_a = gba_state(0xBAAE_187F);
    let bios_b = gba_state(0xA647_3709);
    assert!(!same_bios(&pair_state(&bios_a), &bios_b));
    assert!(!same_bios(&bios_a, &pair_state(&bios_b)));
    assert!(same_bios(&pair_state(&bios_a), &bios_a));
    assert!(!same_bios(&bios_a, &bios_b));
    assert!(same_bios(&bios_a, &gba_state(0xBAAE_187F)));
    // States too short to carry a BIOS header say nothing either way.
    assert!(same_bios(&0u64.to_le_bytes(), &1u64.to_le_bytes()));
}

/// A single-machine cable pair whose HELLO identities disagree never arms or
/// runs a frame (the game/content gate rejects it before any state transfer).
#[test]
fn a_hello_identity_mismatch_never_arms_or_runs_a_frame() {
    let mut wrong = Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom: [0x43; 32],
        device: [0; HELLO_DEVICE],
    };
    wrong.rom[0] = 0x99;
    let pairing = Pairing::SingleMachine(hello());
    // Host attaches a queue-backed wire; the peer answers HELLO with another
    // cart's identity.
    // Wire directions: host sends into `sink` (ignored); host reads `peer_to_host`.
    let sink: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Vec<u8>>>> =
        std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    let peer_to_host: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Vec<u8>>>> =
        std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    struct End {
        inbound: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Vec<u8>>>>,
        outbound: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Vec<u8>>>>,
    }
    impl Channel for End {
        fn send(&mut self, _flags: i32, buf: &[u8]) {
            self.outbound.lock().unwrap().push_back(buf.to_vec());
        }
        fn try_recv(&mut self) -> Option<Vec<u8>> {
            self.inbound.lock().unwrap().pop_front()
        }
    }
    let mut host_engine = LockstepEngine::pair(0, pairing);
    host_engine.attach(Box::new(End {
        inbound: peer_to_host.clone(),
        outbound: sink.clone(),
    }));
    let mut host = SimHost::new(0x0102_0304_0506_0708);
    // Feed the peer's mismatched HELLO (and repeat it like a real peer would).
    for _ in 0..120 {
        peer_to_host
            .lock()
            .unwrap()
            .push_back(hello_packet(wrong).to_vec());
        if let Step::RunFrame(_) = host_engine.tick(&mut host) {
            panic!("a mismatched single-machine HELLO must never run a frame");
        }
    }
    assert!(
        !host_engine.armed(),
        "mismatched HELLO must not arm the pair"
    );
    assert_eq!(host.frame, 0);
    assert_eq!(host.state, 0x0102_0304_0506_0708);
}

struct FaultLcg(u64);

impl FaultLcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    /// A uniform roll in `0..n` from the high bits (the low bits of an LCG
    /// have short periods and would align with periodic HELLO resends).
    fn roll(&mut self, n: u64) -> u64 {
        (self.next() >> 32) % n
    }
}

type FaultQueue = std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Vec<u8>>>>;

struct FaultNet {
    to_host: FaultQueue,
    to_joiner: FaultQueue,
}

impl FaultNet {
    fn new() -> Self {
        FaultNet {
            to_host: std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
            to_joiner: std::sync::Arc::new(
                std::sync::Mutex::new(std::collections::VecDeque::new()),
            ),
        }
    }
    fn engines(&self) -> (LockstepEngine, LockstepEngine) {
        struct End {
            inbound: FaultQueue,
            outbound: FaultQueue,
        }
        impl Channel for End {
            fn send(&mut self, _flags: i32, buf: &[u8]) {
                self.outbound.lock().unwrap().push_back(buf.to_vec());
            }
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                self.inbound.lock().unwrap().pop_front()
            }
        }
        let pairing = Pairing::SingleMachine(hello());
        let mut host = LockstepEngine::pair(0, pairing);
        host.attach(Box::new(End {
            inbound: self.to_host.clone(),
            outbound: self.to_joiner.clone(),
        }));
        let mut joiner = LockstepEngine::pair(1, pairing);
        joiner.attach(Box::new(End {
            inbound: self.to_joiner.clone(),
            outbound: self.to_host.clone(),
        }));
        (host, joiner)
    }
}

/// One tick of a hostile network on the lockstep game stream: drop 10% of the
/// queued input masks, duplicate part of the rest and reorder a pair now and
/// then. Deterministic for a seed. Session/control/state/RESYNC frames travel
/// over the reliable ordered channel and are left intact.
fn impair(queue: &FaultQueue, rng: &mut FaultLcg) {
    let mut queue = queue.lock().unwrap();
    let old: Vec<Vec<u8>> = queue.drain(..).collect();
    let mut out: Vec<Vec<u8>> = Vec::new();
    for packet in old {
        if decode_mask(&packet).is_none() {
            out.push(packet);
            continue;
        }
        if rng.roll(100) < 10 {
            continue; // 10% loss
        }
        if rng.roll(100) < 8 {
            out.push(packet.clone()); // duplicate
        }
        out.push(packet);
    }
    if out.len() >= 2 && rng.roll(100) < 15 {
        let at = rng.roll((out.len() - 1) as u64) as usize;
        out.swap(at, at + 1); // reorder two neighbours
    }
    queue.extend(out);
}

/// Matrix #5 on Windows: under 10% mask loss, duplication and reordering the
/// pair must never panic, must keep every frame both ends actually ran
/// identical (common history), and must make progress across re-syncs or end
/// consistently.
#[test]
fn ten_percent_loss_reorder_and_duplication_keep_common_history_consistent() {
    for seed in [0x51u64, 0x52, 0x53] {
        let net = FaultNet::new();
        let (mut host_engine, mut join_engine) = net.engines();
        let mut host = SimHost::new(0x9876_5432_10fe_dcba);
        host.strict_pads = false;
        let mut joiner = SimHost::new(0);
        joiner.strict_pads = false;
        let mut rng = FaultLcg(seed);
        let mut host_end: Option<linkplay::engine::EndReason> = None;
        let mut join_end: Option<linkplay::engine::EndReason> = None;
        let mut total_host_runs = 0u32;
        let mut total_join_runs = 0u32;

        for _ in 0..8_000u32 {
            impair(&net.to_joiner, &mut rng);
            impair(&net.to_host, &mut rng);
            if host_end.is_none() {
                match host_engine.tick(&mut host) {
                    Step::RunFrame(input) => {
                        if input.frame == 0 && host.frame != 0 {
                            host.frame = 0;
                            host.hashes.clear();
                        }
                        total_host_runs += 1;
                        host.run(&input);
                    }
                    Step::Ended(reason) => host_end = Some(reason),
                    Step::Waiting(_) | Step::Paused(_) => {}
                }
            }
            if join_end.is_none() {
                match join_engine.tick(&mut joiner) {
                    Step::RunFrame(input) => {
                        if input.frame == 0 && joiner.frame != 0 {
                            joiner.frame = 0;
                            joiner.hashes.clear();
                        }
                        total_join_runs += 1;
                        joiner.run(&input);
                    }
                    Step::Ended(reason) => join_end = Some(reason),
                    Step::Waiting(_) | Step::Paused(_) => {}
                }
            }
            if host_end.is_some() && join_end.is_some() {
                break;
            }
        }

        let common = host.hashes.len().min(joiner.hashes.len());
        assert!(
            common > 0,
            "seed {seed:#x}: no shared frame was executed (host total {total_host_runs}, joiner total {total_join_runs})"
        );
        assert_eq!(
            &host.hashes[..common],
            &joiner.hashes[..common],
            "seed {seed:#x}: common state history diverged (current generation host {} frames, joiner {} frames)",
            host.hashes.len(),
            joiner.hashes.len()
        );
        assert!(
            total_host_runs >= 50 && total_join_runs >= 50,
            "seed {seed:#x}: too little progress under loss (host {total_host_runs}, joiner {total_join_runs})"
        );
        if host_end.is_none() && join_end.is_none() {
            assert!(
                host_engine.status().resyncs > 0,
                "seed {seed:#x}: pair made progress but neither resynced nor ended"
            );
        }
        if let (Some(left), Some(right)) = (host_end, join_end) {
            assert_eq!(
                left, right,
                "seed {seed:#x}: both ends ended for different reasons"
            );
        }
        eprintln!(
            "loss seed {seed:#x}: total runs host {total_host_runs} joiner {total_join_runs}, resyncs {}, current generation {}/{} common {common}",
            host_engine.status().resyncs,
            host.hashes.len(),
            joiner.hashes.len()
        );
    }
}

/// A single lost HELLO from the joiner must not wedge the pair: the joiner
/// repeats its HELLO until the pair is armed, the host then hears it and both
/// ends still run matching frames.
#[test]
fn a_lost_first_hello_is_repeated_until_the_pair_arms() {
    let net = FaultNet::new();
    let (mut host_engine, mut join_engine) = net.engines();
    let mut host = SimHost::new(0x0102_0304_0506_0708);
    let mut joiner = SimHost::new(0);
    // First tick of each end: the host's HELLO reaches the joiner, but the
    // joiner's first HELLO is lost on the way to the host.
    let mut host_runs = 0u32;
    let mut joiner_runs = 0u32;
    if let Step::RunFrame(input) = host_engine.tick(&mut host) {
        host_runs += 1;
        host.run(&input);
    }
    if let Step::RunFrame(input) = join_engine.tick(&mut joiner) {
        joiner_runs += 1;
        joiner.run(&input);
    }
    {
        let mut to_host = net.to_host.lock().unwrap();
        let before = to_host.len();
        to_host.retain(|packet| packet.first() != Some(&KIND_HELLO));
        assert!(
            to_host.len() < before,
            "the joiner's first HELLO was queued"
        );
    }
    for _ in 0..4_000u32 {
        if let Step::RunFrame(input) = host_engine.tick(&mut host) {
            host_runs += 1;
            host.run(&input);
        }
        if let Step::RunFrame(input) = join_engine.tick(&mut joiner) {
            joiner_runs += 1;
            joiner.run(&input);
        }
        if host_runs >= 30 && joiner_runs >= 30 {
            break;
        }
    }
    assert!(
        host_runs >= 30 && joiner_runs >= 30,
        "a lost first HELLO wedged the pair: host {host_runs} frames, joiner {joiner_runs} frames"
    );
    assert!(host_engine.armed() && join_engine.armed());
    let common = host.hashes.len().min(joiner.hashes.len());
    assert_eq!(&host.hashes[..common], &joiner.hashes[..common]);
}
