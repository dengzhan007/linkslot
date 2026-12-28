//! In-memory loopback tests for the lockstep cable (P5 slice).
//!
//! Two real `Cable` state machines talk through a jittery, duplicating
//! in-memory network. The "game" is a deterministic state hash updated from
//! the two pads of every frame; both ends must produce the exact same hash
//! sequence for all 600 frames of the run. This is the engine-level version
//! of the design's acceptance case #1 (double-machine pair, 600 frames).

use std::collections::VecDeque;

use linkplay::input::ButtonMask;
use linkplay::proto::v1::*;
use linkplay::sync::lockstep::{Cable, Pairing};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

/// A reliable, order-preserving but jittery link that occasionally duplicates
/// a frame (TCP never loses or reorders; duplicates exercise idempotent
/// `accept`).
struct Wire {
    queue: VecDeque<(u32, Vec<u8>)>,
    last_due: u32,
    rng: Rng,
    delivered: usize,
    duplicates: usize,
}

impl Wire {
    fn new(seed: u64) -> Self {
        Wire {
            queue: VecDeque::new(),
            last_due: 0,
            rng: Rng::new(seed),
            delivered: 0,
            duplicates: 0,
        }
    }

    fn send(&mut self, tick: u32, bytes: &[u8]) {
        let delay = self.rng.below(4) as u32; // 0..3 ticks of jitter
        let due = (tick + delay).max(self.last_due);
        self.last_due = due;
        self.queue.push_back((due, bytes.to_vec()));
        if self.rng.below(100) < 12 {
            // Duplicate usually trails, sometimes rides right behind.
            let dd = due + self.rng.below(3) as u32;
            self.last_due = dd;
            self.queue.push_back((dd, bytes.to_vec()));
            self.duplicates += 1;
        }
    }

    fn deliver(&mut self, tick: u32) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while let Some((due, _)) = self.queue.front() {
            if *due > tick {
                break;
            }
            let (_, bytes) = self.queue.pop_front().unwrap();
            out.push(bytes);
            self.delivered += 1;
        }
        out
    }
}

fn pad_for(player: u8, frame: u64) -> ButtonMask {
    let v = (frame as u16)
        .wrapping_mul(0x9e37)
        .wrapping_add((player as u16 + 1).wrapping_mul(0x1234));
    ButtonMask(v & 0x0fff)
}

/// Deterministic "console state" advanced by one frame.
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

fn hello(platform: u8, core: u8, name: &str) -> Hello {
    Hello {
        version: HELLO_VERSION,
        platform,
        core,
        rom: [0x42; 32],
        device: [0; HELLO_DEVICE],
    }
    .named(name)
}

#[test]
fn a_corrupt_state_chunk_is_rejected_and_a_full_resend_primes_the_joiner() {
    // Paired GBA: host is primed from the start, joiner needs state + READY.
    let mut host = Cable::new(0, Pairing::PairedGba);
    let mut joiner = Cable::new(1, Pairing::PairedGba);
    assert!(!host.armed(), "the host is not armed before READY");
    assert!(!joiner.primed(), "the joiner is not primed before state");

    // A state larger than two 60000-byte chunks: three packets.
    let state: Vec<u8> = (0..(STATE_CHUNK * 2 + 13_000))
        .map(|i| (i * 7 % 251) as u8)
        .collect();
    let packets = state_packets(&state);
    assert_eq!(packets.len(), 3);
    host.remember_state(packets.clone());
    assert_eq!(host.state_packets_to_resend(), &packets[..]);

    // Deliver every chunk intact except one corrupted byte in the last one.
    for packet in &packets[..2] {
        assert!(joiner.accept(packet));
    }
    let mut corrupted = packets[2].clone();
    let middle = corrupted.len() / 2;
    corrupted[middle] ^= 0x55;
    assert!(joiner.accept(&corrupted));
    assert!(
        joiner.take_state().is_none(),
        "a state whose checksum fails must never be handed to the core"
    );
    assert!(joiner.state_bytes_in() > 0);

    // The host repeats the same packets (what the session does when READY is
    // slow): the joiner must rebuild the whole state from chunk 0.
    for packet in host.state_packets_to_resend() {
        assert!(joiner.accept(packet));
    }
    assert_eq!(joiner.take_state().as_deref(), Some(state.as_slice()));
    assert!(joiner.take_state().is_none(), "a state is handed over once");

    joiner.prime();
    assert!(joiner.armed(), "joiner: primed, and the peer is the host");
    assert!(!host.armed(), "host still waits for READY");
    assert!(host.accept(&ready_packet()));
    assert!(host.armed() && joiner.armed());
    assert_eq!(host.frame(), 0);
    assert_eq!(joiner.frame(), 0);

    // One resync request per cable lifetime.
    assert!(host.request_resync());
    assert!(!host.request_resync());
}

/// Runs one 600-frame pair match over the jittery wire and returns the two
/// per-frame hash sequences plus the network statistics.
fn run_600(pairing_kind: &str, seed: u64) -> (Vec<u64>, Vec<u64>, usize, usize) {
    let (mut host, mut joiner, host_wire, joiner_wire);
    let host_hello = hello(3, 2, "Host");
    let joiner_hello = hello(3, 2, "Joiner");
    match pairing_kind {
        "single-machine" => {
            host_wire = Pairing::SingleMachine(host_hello);
            joiner_wire = Pairing::SingleMachine(joiner_hello);
        }
        _ => {
            host_wire = Pairing::PairedGba;
            joiner_wire = Pairing::PairedGba;
        }
    }
    host = Cable::new(0, host_wire);
    joiner = Cable::new(1, joiner_wire);

    if pairing_kind == "single-machine" {
        // The machine identity gate: frames must not run before both hellos
        // agree (the seeded idle frames would otherwise let them run blind).
        assert!(!host.may_run() && !joiner.may_run());
        assert!(host.accept(&hello_packet(joiner_hello)));
        assert!(host.may_run(), "the host now knows the peer's identity");
        assert!(
            !joiner.may_run(),
            "the joiner has not heard the host hello yet"
        );
        assert!(joiner.accept(&hello_packet(host_hello)));
        assert!(host.may_run() && joiner.may_run());
        assert_eq!(host.peer_hello(), Some(joiner_hello));
        assert_eq!(joiner.peer_hello(), Some(host_hello));

        // An incompatible hello keeps the gate closed.
        let mut stranger = Cable::new(
            1,
            Pairing::SingleMachine(Hello {
                rom: [0x43; 32],
                ..host_hello
            }),
        );
        assert!(stranger.accept(&hello_packet(host_hello)));
        assert!(
            !stranger.may_run(),
            "a different game must not pass the gate"
        );
    } else {
        assert!(host.may_run() && joiner.may_run());
    }

    // Host hands the state over once; the joiner primes and answers READY.
    let state = b"loopback-state-payload".to_vec();
    let packets = state_packets(&state);
    host.remember_state(packets.clone());
    for packet in &packets {
        assert!(joiner.accept(packet));
    }
    assert_eq!(joiner.take_state(), Some(state.clone()));
    joiner.prime();
    assert!(host.accept(&ready_packet()));
    assert!(host.armed() && joiner.armed());

    let mut to_joiner = Wire::new(seed ^ 0x1111);
    let mut to_host = Wire::new(seed ^ 0x2222);
    let mut sampled: [Option<u64>; 2] = [None, None];
    let mut hashes = [Vec::new(), Vec::new()];
    let mut states = [0xcbf2_9ce4_8422_2325u64; 2];
    let mut frames_run = [0u64; 2];

    for tick in 0..60_000u32 {
        // Each side samples exactly once per frame it is at.
        if frames_run[0] < 600 && sampled[0] != Some(host.frame()) {
            let packet = host.sample(pad_for(0, host.frame() + DELAY));
            to_joiner.send(tick, &packet);
            sampled[0] = Some(host.frame());
        }
        if frames_run[1] < 600 && sampled[1] != Some(joiner.frame()) {
            let packet = joiner.sample(pad_for(1, joiner.frame() + DELAY));
            to_host.send(tick, &packet);
            sampled[1] = Some(joiner.frame());
        }

        // Junk on the wire must be refused without disturbing the state.
        if tick % 13 == 0 {
            assert!(!host.accept(&[0xff, 0x00, 0x13, 0x37]));
            assert!(!joiner.accept(&[KIND_MASK, 0, 0, 0]));
        }

        for packet in to_host.deliver(tick) {
            let _ = host.accept(&packet);
        }
        for packet in to_joiner.deliver(tick) {
            let _ = joiner.accept(&packet);
        }
        // A repeated READY is harmless.
        let _ = host.accept(&[KIND_READY]);

        for (side, cable) in [(0usize, &mut host), (1usize, &mut joiner)] {
            if frames_run[side] >= 600 {
                continue;
            }
            let Some((p1, p2)) = cable.ready() else {
                continue;
            };
            let frame = cable.frame();
            let pads = [p1, p2, ButtonMask::default(), ButtonMask::default()];
            states[side] = run_sim(states[side], frame, &pads);
            hashes[side].push(states[side]);
            frames_run[side] += 1;
            cable.advance();
            cable.stall();
        }

        if frames_run == [600, 600] {
            break;
        }
    }

    assert_eq!(frames_run, [600, 600], "{pairing_kind}: the pair stalled");
    assert!(
        to_joiner.duplicates > 0 && to_host.duplicates > 0,
        "no duplicates were injected"
    );
    assert!(to_joiner.delivered > 600 && to_host.delivered > 600);
    (
        hashes[0].clone(),
        hashes[1].clone(),
        to_joiner.duplicates,
        to_host.duplicates,
    )
}

#[test]
fn paired_gba_600_frames_match_hashes_frame_by_frame() {
    let (host, joiner, dup_a, dup_b) = run_600("paired-gba", 0x6000_0001);
    assert_eq!(host.len(), 600);
    assert_eq!(host, joiner, "host and joiner state hashes diverged");
    // A chain of 600 distinct states (not a constant hash).
    assert!(host.windows(2).all(|pair| pair[0] != pair[1]));
    assert!(dup_a > 0 && dup_b > 0);
}

#[test]
fn single_machine_600_frames_match_hashes_frame_by_frame() {
    let (host, joiner, _, _) = run_600("single-machine", 0x6000_0002);
    assert_eq!(host.len(), 600);
    assert_eq!(host, joiner, "host and joiner state hashes diverged");
    assert!(host.windows(2).all(|pair| pair[0] != pair[1]));
}
