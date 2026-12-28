//! Tests for the `LockstepEngine` pair engine.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use linkplay::engine::{
    EndReason, Engine, Event, Host, HostError, LeaveReason, Phase, Step, WaitReason,
};
use linkplay::input::ButtonMask;
use linkplay::lockstep::LockstepEngine;
use linkplay::proto::v1::*;
use linkplay::sync::lockstep::Pairing;
use linkplay::transport::Channel;

#[derive(Clone, Default)]
struct End {
    q: Arc<Mutex<VecDeque<Vec<u8>>>>,
}

impl End {
    fn push(&self, b: Vec<u8>) {
        self.q.lock().unwrap().push_back(b);
    }
    fn pop(&self) -> Option<Vec<u8>> {
        self.q.lock().unwrap().pop_front()
    }
}

struct Pipe {
    inbound: End,
    outbound: End,
}

impl Channel for Pipe {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        self.outbound.push(buf.to_vec());
    }
    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.inbound.pop()
    }
}

fn duplex() -> (Pipe, Pipe) {
    let a = End::default();
    let b = End::default();
    (
        Pipe {
            inbound: b.clone(),
            outbound: a.clone(),
        },
        Pipe {
            inbound: a,
            outbound: b,
        },
    )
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

fn hello() -> Hello {
    Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom: [0x42; 32],
        device: [0; HELLO_DEVICE],
    }
}

struct SimHost {
    frame: u64,
    state: u64,
    ram: Option<Vec<u8>>,
    expect_ram: Option<Vec<u8>>,
    hashes: Vec<u64>,
    events: Vec<Event>,
}

impl SimHost {
    fn new(state: u64, ram: Option<&[u8]>, expect_ram: Option<&[u8]>) -> Self {
        SimHost {
            frame: 0,
            state,
            ram: ram.map(|r| r.to_vec()),
            expect_ram: expect_ram.map(|r| r.to_vec()),
            hashes: Vec::new(),
            events: Vec::new(),
        }
    }
    fn run(&mut self, input: &linkplay::engine::FrameInput) {
        assert_eq!(input.frame, self.frame, "frames arrive in order");
        if self.frame < DELAY {
            // The first DELAY frames run on the seeded idle masks.
            assert_eq!(input.pads, [ButtonMask::default(); 4]);
        } else {
            // Input sampled at tick f is applied at frame f + DELAY (the
            // lockstep delay), so frame g carries the pads of tick g - DELAY.
            let sampled_at = self.frame - DELAY;
            assert_eq!(input.pads[0], pad_for(0, sampled_at));
            assert_eq!(input.pads[1], pad_for(1, sampled_at));
            assert_eq!(input.pads[2], ButtonMask::default());
            assert_eq!(input.pads[3], ButtonMask::default());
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
        let bytes: [u8; 8] = state
            .try_into()
            .map_err(|_| HostError::LoadState("bad state length".into()))?;
        self.state = u64::from_le_bytes(bytes);
        Ok(())
    }
    fn save_ram(&mut self) -> Option<Vec<u8>> {
        self.ram.clone()
    }
    fn load_save_ram(&mut self, save: &[u8]) -> Result<(), HostError> {
        match &self.expect_ram {
            Some(expected) if expected.as_slice() == save => Ok(()),
            Some(_) => Err(HostError::LoadState("unexpected SRAM".into())),
            None => Ok(()),
        }
    }
    fn on_event(&mut self, event: &Event) {
        self.events.push(event.clone());
    }
}

struct FailingHost;
impl Host for FailingHost {
    fn frame(&self) -> u64 {
        0
    }
    fn poll_input(&mut self) -> [ButtonMask; 4] {
        [ButtonMask::default(); 4]
    }
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        Err(HostError::SaveState("no core".into()))
    }
    fn load_state(&mut self, _state: &[u8]) -> Result<(), HostError> {
        Ok(())
    }
}

#[test]
fn engine_waits_for_a_transport_and_reports_handshake_phase() {
    let mut engine = LockstepEngine::pair(0, Pairing::SingleMachine(hello()));
    let mut host = SimHost::new(1, None, None);
    assert_eq!(
        engine.tick(&mut host),
        Step::Waiting(WaitReason::Connecting)
    );
    // The host cable is primed from the start, so it is already in the lobby;
    // a joiner is still in the handshake until it has restored the state.
    assert_eq!(engine.status().phase, Phase::Lobby);
    assert_eq!(engine.status().frame, 0);
    assert_eq!(engine.status().seats.len(), 2);
    let mut joiner = LockstepEngine::pair(1, Pairing::SingleMachine(hello()));
    assert_eq!(joiner.status().phase, Phase::Handshake);
    assert_eq!(
        joiner.tick(&mut host),
        Step::Waiting(WaitReason::Connecting)
    );
}

#[test]
fn a_host_that_cannot_serialize_ends_with_error() {
    let (wire, _peer) = duplex();
    let mut engine = LockstepEngine::pair(0, Pairing::PairedGba);
    engine.attach(Box::new(wire));
    let mut host = FailingHost;
    assert_eq!(engine.tick(&mut host), Step::Ended(EndReason::Error));
    assert_eq!(engine.status().phase, Phase::Ended);
    assert_eq!(engine.tick(&mut host), Step::Ended(EndReason::Error));
}

#[test]
fn paired_600_frames_single_machine_hello_gate_sram_and_farewell() {
    let (wire_a, wire_b) = duplex();
    let mut host_engine = LockstepEngine::pair(0, Pairing::SingleMachine(hello()));
    let mut join_engine = LockstepEngine::pair(1, Pairing::SingleMachine(hello()));
    host_engine.attach(Box::new(wire_a));
    join_engine.attach(Box::new(wire_b));

    let mut host = SimHost::new(0xcbf2_9ce4_8422_2325, Some(b"SAV"), None);
    let mut joiner = SimHost::new(0, None, Some(b"SAV"));

    for tick in 0..200_000u32 {
        if host.frame < 600 {
            match host_engine.tick(&mut host) {
                Step::RunFrame(input) => host.run(&input),
                Step::Ended(reason) => panic!("host ended early at tick {tick}: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if joiner.frame < 600 {
            match join_engine.tick(&mut joiner) {
                Step::RunFrame(input) => joiner.run(&input),
                Step::Ended(reason) => panic!("joiner ended early at tick {tick}: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if host.frame == 600 && joiner.frame == 600 {
            break;
        }
    }

    assert_eq!((host.frame, joiner.frame), (600, 600), "pair stalled");
    assert_eq!(host.hashes.len(), 600);
    assert_eq!(host.hashes, joiner.hashes, "host and joiner diverged");
    assert_eq!(host.state, joiner.state);
    assert!(
        host.hashes.windows(2).all(|window| window[0] != window[1]),
        "state hash must change every frame"
    );
    // The joiner restored the host's state and accepted the SRAM that came
    // with it; the host never loads a save from anyone.
    assert!(joiner.expect_ram.is_some());
    assert_eq!(
        host.events
            .iter()
            .filter(|event| matches!(event, Event::Phase(Phase::Playing)))
            .count(),
        1
    );
    assert_eq!(host_engine.status().phase, Phase::Playing);
    assert_eq!(host_engine.status().frame, 600);
    assert_eq!(join_engine.status().phase, Phase::Playing);

    // Farewell: the joiner leaves, the host's next tick observes GAME_END.
    join_engine.leave(LeaveReason::User);
    assert_eq!(
        host_engine.tick(&mut host),
        Step::Ended(EndReason::PeerLeft)
    );
    assert_eq!(host_engine.status().phase, Phase::Ended);
    assert!(matches!(
        host.events.last(),
        Some(Event::Phase(Phase::Ended))
    ));
}

#[test]
fn session_frames_pass_through_while_lockstep_keeps_running() {
    let (wire_a, wire_b) = duplex();
    let mut host_engine = LockstepEngine::pair(0, Pairing::SingleMachine(hello()));
    let mut join_engine = LockstepEngine::pair(1, Pairing::SingleMachine(hello()));
    assert!(!host_engine.send_control(&sig_packet(0, 1)), "no wire yet");
    host_engine.attach(Box::new(wire_a));
    join_engine.attach(Box::new(wire_b));
    let mut host = SimHost::new(0x1234, None, None);
    let mut joiner = SimHost::new(0, None, None);

    let tick_pair = |host_engine: &mut LockstepEngine,
                     join_engine: &mut LockstepEngine,
                     host: &mut SimHost,
                     joiner: &mut SimHost,
                     target: u64| {
        for _ in 0..4000 {
            if host.frame < target {
                if let Step::RunFrame(input) = host_engine.tick(host) {
                    host.run(&input);
                }
            }
            if joiner.frame < target {
                if let Step::RunFrame(input) = join_engine.tick(joiner) {
                    joiner.run(&input);
                }
            }
            if host.frame >= target && joiner.frame >= target {
                return;
            }
        }
        panic!("pair stalled at {} / {}", host.frame, joiner.frame);
    };
    tick_pair(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        10,
    );
    assert!(host_engine.take_session_frames().is_empty());
    assert!(join_engine.take_session_frames().is_empty());

    let sig = sig_packet(7, 0x1122_3344_5566_7788);
    let mode = link_mode_packet(LinkMode::Pair, 2).to_vec();
    let time = time_sync_packet(1_700_000_000, 480).to_vec();
    let pending = room_pending_packet().to_vec();
    assert!(host_engine.send_control(&sig));
    assert!(host_engine.send_control(&time));
    assert!(join_engine.send_control(&mode));
    assert!(join_engine.send_control(&pending));
    assert!(join_engine.send_control(&ping_packet()));

    tick_pair(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        20,
    );
    assert_eq!(host.hashes, joiner.hashes);

    let host_seen = host_engine.take_session_frames();
    assert!(
        host_seen.contains(&mode),
        "host must see the joiner's LINK_MODE"
    );
    assert!(
        host_seen.contains(&pending),
        "room pending is session traffic"
    );
    assert!(
        !host_seen.contains(&ping_packet().to_vec()),
        "PING is answered internally"
    );

    let join_seen = join_engine.take_session_frames();
    assert!(join_seen.contains(&sig.to_vec()));
    assert!(join_seen.contains(&time));
    assert!(
        join_seen.contains(&pong_packet().to_vec()),
        "PONG is surfaced for RTT bookkeeping"
    );
    assert!(host_engine.take_session_frames().is_empty());
}

#[test]
fn silence_timeout_ends_a_quiet_pair_as_lost_while_traffic_keeps_it_alive() {
    use std::time::{Duration, Instant};
    let (wire_a, wire_b) = duplex();
    let mut host_engine = LockstepEngine::pair(0, Pairing::SingleMachine(hello()));
    let mut join_engine = LockstepEngine::pair(1, Pairing::SingleMachine(hello()));
    host_engine.attach(Box::new(wire_a));
    join_engine.attach(Box::new(wire_b));
    assert!(
        host_engine.last_heard() <= Instant::now(),
        "last_heard starts at attach time"
    );
    host_engine.set_silence_timeout(Some(Duration::from_millis(250)));
    join_engine.set_silence_timeout(Some(Duration::from_millis(250)));
    let mut host = SimHost::new(0xaaa, None, None);
    let mut joiner = SimHost::new(0, None, None);

    // Run both to 30 frames well inside the timeout: inbound frames refresh
    // the timer and neither side is declared lost.
    for _ in 0..4000 {
        if host.frame < 30 {
            match host_engine.tick(&mut host) {
                Step::RunFrame(input) => host.run(&input),
                Step::Ended(reason) => panic!("host ended while traffic flowed: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if joiner.frame < 30 {
            match join_engine.tick(&mut joiner) {
                Step::RunFrame(input) => joiner.run(&input),
                Step::Ended(reason) => panic!("joiner ended while traffic flowed: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if host.frame >= 30 && joiner.frame >= 30 {
            break;
        }
    }
    assert_eq!((host.frame, joiner.frame), (30, 30));
    assert_eq!(host.hashes, joiner.hashes);

    // The joiner now goes quiet. Only the host is ticked; after the silence
    // limit it ends as Lost (not PeerLeft: the wire is still open).
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut lost = None;
    while Instant::now() < deadline {
        match host_engine.tick(&mut host) {
            Step::Ended(reason) => {
                lost = Some(reason);
                break;
            }
            Step::Waiting(_) | Step::Paused(_) | Step::RunFrame(_) => {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    assert_eq!(
        lost,
        Some(EndReason::Lost),
        "a silent peer must time out as Lost"
    );
    assert_eq!(host_engine.status().phase, Phase::Ended);
    assert!(matches!(
        host.events.last(),
        Some(Event::Phase(Phase::Ended))
    ));
    assert_eq!(host_engine.tick(&mut host), Step::Ended(EndReason::Lost));
}

#[test]
fn paired_gba_runs_600_frames_with_raw_state_framing() {
    let (wire_a, wire_b) = duplex();
    let mut host_engine = LockstepEngine::pair(0, Pairing::PairedGba);
    let mut join_engine = LockstepEngine::pair(1, Pairing::PairedGba);
    host_engine.attach(Box::new(wire_a));
    join_engine.attach(Box::new(wire_b));
    // Host reports an SRAM, but PairedGba must send the raw state only (the
    // joiner's expect_ram makes any load_save_ram call fail the match).
    let mut host = SimHost::new(0x0bad_f00d_cafe_beef, Some(b"SAV"), None);
    let mut joiner = SimHost::new(0, None, Some(b"never"));

    for tick in 0..200_000u32 {
        if host.frame < 600 {
            match host_engine.tick(&mut host) {
                Step::RunFrame(input) => host.run(&input),
                Step::Ended(reason) => panic!("host ended early at tick {tick}: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if joiner.frame < 600 {
            match join_engine.tick(&mut joiner) {
                Step::RunFrame(input) => joiner.run(&input),
                Step::Ended(reason) => panic!("joiner ended early at tick {tick}: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if host.frame == 600 && joiner.frame == 600 {
            break;
        }
    }
    assert_eq!((host.frame, joiner.frame), (600, 600), "paired GBA stalled");
    assert_eq!(host.hashes, joiner.hashes);
    assert_eq!(host.hashes.len(), 600);
    assert!(host.hashes.windows(2).all(|window| window[0] != window[1]));
    // No hello gate for PairedGba: both may_run from the start.
    assert!(host_engine.pairing() == Pairing::PairedGba);
}
