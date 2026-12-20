//! Deterministic fuzz-style checks for the room state machines (P5 slice).
//!
//! Random (and randomly valid-looking) frames are fed into the joiner-side
//! wires of a real `RoomHost` and into the host-side wire of a real
//! `RoomClient`. Neither `pump()` nor `step()` may panic, and the seat/frame
//! invariants must survive any input. Fixed seeds keep failures reproducible.

use std::collections::VecDeque;

use linkplay::input::ButtonMask;
use linkplay::proto::v1::*;
use linkplay::room::{
    ClientStep, FrameCore, HostStep, RoomClient, RoomHost, MAX_JOINERS, MAX_SEATS,
};
use linkplay::sync::lockstep::Pairing;
use linkplay::transport::Channel;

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

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.below(max_len + 1);
        (0..len).map(|_| (self.next() & 0xff) as u8).collect()
    }

    /// A random frame, half of the time starting with a real packet kind so
    /// the room's decoders are actually reached.
    fn frame(&mut self) -> Vec<u8> {
        let mut bytes = self.bytes(40);
        if self.below(2) == 0 {
            let kind = match self.below(8) {
                0 => KIND_HELLO,
                1 => KIND_MASK,
                2 => KIND_READY,
                3 => KIND_PADS,
                4 => KIND_ROOM_LEAVE,
                5 => KIND_ROOM_END,
                6 => KIND_NAME,
                _ => KIND_STATE_END,
            };
            if bytes.is_empty() {
                bytes.push(kind);
            } else {
                bytes[0] = kind;
            }
        }
        bytes
    }
}

/// A wire whose inbound queue feeds frames to the room and whose `send` just
/// counts what the room wrote.
struct FuzzWire {
    inbound: VecDeque<Vec<u8>>,
    sent: u32,
}

impl FuzzWire {
    fn new(frames: Vec<Vec<u8>>) -> Self {
        FuzzWire {
            inbound: frames.into(),
            sent: 0,
        }
    }
}

impl Channel for FuzzWire {
    fn send(&mut self, _flags: i32, _buf: &[u8]) {
        self.sent = self.sent.saturating_add(1);
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.inbound.pop_front()
    }
}

struct NullCore {
    frames: u32,
}

impl NullCore {
    fn new() -> Self {
        NullCore { frames: 0 }
    }
}

impl FrameCore for NullCore {
    fn run_frame_pads(&mut self, _pads: [ButtonMask; 4]) {
        self.frames += 1;
    }

    fn restore_state(&mut self, _state: &[u8]) -> bool {
        false
    }

    fn restore_save_ram(&mut self, _save: &[u8]) -> bool {
        false
    }
}

fn hello() -> Hello {
    Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom: [7; 32],
        device: [0; HELLO_DEVICE],
    }
}

#[test]
fn room_host_survives_random_joiner_frames() {
    let mut rng = Rng::new(0x7001_0001);
    for _round in 0..120u32 {
        let mut joiners: Vec<(u8, Box<dyn Channel>)> = Vec::new();
        for seat in 1..=MAX_JOINERS as u8 {
            let frames: Vec<Vec<u8>> = (0..12).map(|_| rng.frame()).collect();
            joiners.push((seat, Box::new(FuzzWire::new(frames))));
        }
        let state = rng.bytes(200);
        let mut host = RoomHost::new(Pairing::SingleMachine(hello()), joiners, &state)
            .expect("three valid joiner seats");
        let mut core = NullCore::new();
        assert_eq!(host.seat_count(), 3);
        for _ in 0..40 {
            let lost = host.pump();
            if let Some(seat) = lost {
                assert!(
                    (1..MAX_SEATS).contains(&seat),
                    "reported lost seat {seat} out of range"
                );
            }
            assert!(host.seat_count() <= MAX_JOINERS);
            assert!(host.seats().all(|seat| (1..MAX_SEATS).contains(&seat)));
            let _ = host.take_names();
            let _ = host.peer_hello(1);
            let _ = host.take_names();
            let _ = host.armed();
            let _ = host.frame();
            match host.step(&mut core, ButtonMask(0x0101)) {
                HostStep::Waiting => {}
                HostStep::Ran { .. } => {}
                HostStep::SeatLost(seat) => {
                    assert!((1..MAX_SEATS).contains(&seat));
                }
            }
            host.broadcast(&rng.bytes(24));
        }
        assert!(host.seat_count() <= MAX_JOINERS);
        host.say_goodbye();
        // remove_seat of a valid/invalid seat must answer without panicking.
        let _ = host.remove_seat(0);
        let _ = host.remove_seat(255);
        if host.seat_count() > 0 {
            let some = host.seats().next().unwrap();
            let _ = host.remove_seat(some);
        }
        assert!(host.seat_count() <= MAX_JOINERS);
        assert!(
            host.frame() <= 40,
            "frame counter stays bounded by the calls"
        );
    }
}

#[test]
fn room_client_survives_random_host_frames() {
    let mut rng = Rng::new(0x7001_0002);
    for round in 0..160u32 {
        let seat = 1 + (round % 3) as u8;
        let frames: Vec<Vec<u8>> = (0..16).map(|_| rng.frame()).collect();
        let mut client = RoomClient::new(
            seat,
            MAX_SEATS,
            Pairing::SingleMachine(hello()),
            Box::new(FuzzWire::new(frames)),
        )
        .expect("valid seat");
        let mut core = NullCore::new();
        let _ = client.take_roster();
        assert_eq!(client.seat(), seat);
        assert_eq!(client.capacity(), MAX_SEATS);
        for _ in 0..40 {
            let step = client.step(&mut core, ButtonMask(0x0f0f));
            match step {
                ClientStep::Waiting => {}
                ClientStep::Ran { .. } => {}
                ClientStep::Ended => {}
                ClientStep::Failed => {}
            }
            let _ = client.take_roster();
            let _ = client.armed();
            let _ = client.claimed_seat();
            let _ = client.frame();
            client.pump();
        }
        assert_eq!(client.seat(), seat, "the client's seat never changes");
        assert!(core.frames <= 40);
        client.say_goodbye();
    }
}

#[test]
fn huge_state_payload_is_not_retained_by_a_client_that_never_primes() {
    // A joiner that is flooded with SOUNDING state frames for a foreign game
    // must not panic or run frames; it either waits or fails cleanly.
    let mut wire = FuzzWire::new(Vec::new());
    let big = vec![0x5au8; STATE_CHUNK * 2 + 10];
    for packet in state_packets(&big) {
        wire.inbound.push_back(packet);
    }
    let mut client = RoomClient::new(
        1,
        MAX_SEATS,
        Pairing::SingleMachine(hello()),
        Box::new(wire),
    )
    .expect("valid seat");
    let mut core = NullCore::new();
    for _ in 0..10 {
        let step = client.step(&mut core, ButtonMask::default());
        assert!(
            matches!(
                step,
                ClientStep::Waiting | ClientStep::Ended | ClientStep::Failed
            ),
            "a joiner without matching hello/state must not run frames"
        );
    }
    assert_eq!(core.frames, 0);
}
