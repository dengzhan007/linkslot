//! Session-level fault injection for `LockstepEngine` (P5 slice).
//!
//! The engine talks through two queue-backed endpoints the test owns, so a
//! test can tamper with the wire between ticks: corrupt one byte of a state
//! chunk, drop a chunk, inject junk frames, or close the transport mid-match.
//! Recovery must come from the protocol itself (checksum + periodic state
//! resend) and both ends must still produce identical per-frame hashes.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use linkplay::engine::{EndReason, Engine, FrameInput, Host, HostError, LeaveReason, Step};
use linkplay::input::ButtonMask;
use linkplay::lockstep::LockstepEngine;
use linkplay::proto::v1::*;
use linkplay::sync::lockstep::Pairing;
use linkplay::transport::Channel;

type Queue = Arc<Mutex<VecDeque<Vec<u8>>>>;

struct Endpoint {
    inbound: Queue,
    outbound: Queue,
    closed: Arc<AtomicBool>,
}

impl Channel for Endpoint {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        if !self.closed.load(Ordering::SeqCst) {
            self.outbound.lock().unwrap().push_back(buf.to_vec());
        }
    }
    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.inbound.lock().unwrap().pop_front()
    }
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

struct Net {
    to_host: Queue,
    to_joiner: Queue,
    host_closed: Arc<AtomicBool>,
}

fn net() -> Net {
    Net {
        to_host: Arc::new(Mutex::new(VecDeque::new())),
        to_joiner: Arc::new(Mutex::new(VecDeque::new())),
        host_closed: Arc::new(AtomicBool::new(false)),
    }
}

impl Net {
    fn engines(&self) -> (LockstepEngine, LockstepEngine) {
        let mut host = LockstepEngine::pair(0, Pairing::SingleMachine(hello()));
        host.attach(Box::new(Endpoint {
            inbound: self.to_host.clone(),
            outbound: self.to_joiner.clone(),
            closed: self.host_closed.clone(),
        }));
        let mut joiner = LockstepEngine::pair(1, Pairing::SingleMachine(hello()));
        joiner.attach(Box::new(Endpoint {
            inbound: self.to_joiner.clone(),
            outbound: self.to_host.clone(),
            closed: Arc::new(AtomicBool::new(false)),
        }));
        (host, joiner)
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
    hashes: Vec<u64>,
    /// Assert the deterministic pad pattern for every frame (false after a
    /// re-arm, where the first sampled masks come from pre-reset host frames).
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
        assert_eq!(
            input.frame, self.frame,
            "state={:#x} strict={}",
            self.state, self.strict_pads
        );
        if self.frame >= DELAY && self.strict_pads {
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

/// Ticks both ends until `target` frames each (or a bounded number of ticks).
fn drive(
    host_engine: &mut LockstepEngine,
    join_engine: &mut LockstepEngine,
    host: &mut SimHost,
    joiner: &mut SimHost,
    target: u64,
    mut between: impl FnMut(u32),
) -> u32 {
    for tick in 0..300_000u32 {
        if host.frame < target {
            match host_engine.tick(host) {
                Step::RunFrame(input) => host.run(&input),
                Step::Ended(reason) => panic!("host ended at tick {tick}: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        // The wire is observable here: whatever the host just sent is queued
        // for the joiner and has not been consumed yet.
        between(tick);
        if joiner.frame < target {
            match join_engine.tick(joiner) {
                Step::RunFrame(input) => joiner.run(&input),
                Step::Ended(reason) => panic!("joiner ended at tick {tick}: {reason:?}"),
                Step::Waiting(_) | Step::Paused(_) => {}
            }
        }
        if host.frame >= target && joiner.frame >= target {
            return tick;
        }
    }
    panic!(
        "pair stalled at host {} joiner {}",
        host.frame, joiner.frame
    );
}

/// Removes the first queued packet matching `pred`, optionally corrupting or
/// dropping it. Returns true when something was tampered with.
fn tamper(queue: &Queue, pred: impl Fn(&[u8]) -> bool, mode: Tamper) -> bool {
    let mut q = queue.lock().unwrap();
    let Some(pos) = q.iter().position(|packet| pred(packet)) else {
        return false;
    };
    let mut packet = q.remove(pos).unwrap();
    match mode {
        Tamper::Drop => {}
        Tamper::Flip(offset) => {
            let at = offset.min(packet.len().saturating_sub(1));
            packet[at] ^= 0x55;
            q.insert(pos, packet);
        }
    }
    true
}

#[derive(Copy, Clone)]
enum Tamper {
    Drop,
    Flip(usize),
}

const fn is_state_chunk(index: u8) -> impl Fn(&[u8]) -> bool {
    move |packet: &[u8]| {
        packet.len() > 2
            && (packet[0] == KIND_STATE || packet[0] == KIND_STATE_END)
            && packet[1] == index
    }
}

#[test]
fn a_corrupted_state_chunk_is_healed_by_the_hosts_periodic_resend() {
    let net = net();
    let (mut host_engine, mut join_engine) = net.engines();
    let mut host = SimHost::new(0xcbf2_9ce4_8422_2325);
    let mut joiner = SimHost::new(0);
    let mut corrupted = false;
    drive(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        80,
        |_tick| {
            // Flip one payload byte of the first state's final chunk. The joiner
            // must reject it on checksum; only the host's periodic resend (after
            // STATE_RESEND_TICKS) can heal the transfer.
            if !corrupted
                && tamper(
                    &net.to_joiner,
                    |packet| packet.first() == Some(&KIND_STATE_END),
                    Tamper::Flip(4),
                )
            {
                corrupted = true;
            }
        },
    );
    assert!(corrupted, "the test never corrupted a state chunk");
    assert_eq!(host.hashes.len(), 80);
    assert_eq!(host.hashes, joiner.hashes);
    assert_eq!(host.state, joiner.state);
}

#[test]
fn a_dropped_state_chunk_is_resent_and_the_pair_still_reaches_600_frames() {
    let net = net();
    let (mut host_engine, mut join_engine) = net.engines();
    let mut host = SimHost::new(0x1234_5678_9abc_def0);
    let mut joiner = SimHost::new(0);
    let mut dropped = false;
    drive(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        600,
        |_tick| {
            if !dropped && tamper(&net.to_joiner, is_state_chunk(0), Tamper::Drop) {
                dropped = true;
            }
        },
    );
    assert!(dropped);
    assert_eq!(host.hashes.len(), 600);
    assert_eq!(host.hashes, joiner.hashes);
    assert!(host.hashes.windows(2).all(|w| w[0] != w[1]));
}

#[test]
fn junk_frames_injected_on_both_wires_never_disturb_the_match() {
    let net = net();
    let (mut host_engine, mut join_engine) = net.engines();
    let mut host = SimHost::new(0x0fed_cba9_8765_4321);
    let mut joiner = SimHost::new(0);
    let mut injected = 0u32;
    drive(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        120,
        |tick| {
            if tick % 11 == 0 {
                let junk: &[u8] = match tick % 33 {
                    0 => &[0xff, 0x00, 0x13],
                    11 => &[KIND_HELLO, HELLO_VERSION],
                    _ => &[KIND_MASK, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                };
                net.to_host.lock().unwrap().push_back(junk.to_vec());
                net.to_joiner.lock().unwrap().push_back(junk.to_vec());
                injected += 2;
            }
        },
    );
    assert!(injected > 10);
    assert_eq!(host.hashes, joiner.hashes);
    assert_eq!(host.hashes.len(), 120);
}

#[test]
fn closing_the_transport_mid_match_ends_the_engine() {
    let net = net();
    let (mut host_engine, mut join_engine) = net.engines();
    let mut host = SimHost::new(0x5555_6666_7777_8888);
    let mut joiner = SimHost::new(0);
    drive(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        50,
        |_| {},
    );
    assert_eq!(host.hashes, joiner.hashes);
    // The peer vanishes: the host's next observation is Ended(PeerLeft).
    net.host_closed.store(true, Ordering::SeqCst);
    let step = host_engine.tick(&mut host);
    assert_eq!(step, Step::Ended(EndReason::PeerLeft));
    assert_eq!(
        host_engine.tick(&mut host),
        Step::Ended(EndReason::PeerLeft)
    );
    // A clean local leave also reports a final state and sends GAME_END.
    join_engine.leave(LeaveReason::User);
}

#[test]
fn a_stalled_host_rearms_both_ends_from_a_fresh_state() {
    let net = net();
    let (mut host_engine, mut join_engine) = net.engines();
    let mut host = SimHost::new(0x1111_2222_3333_4444);
    let mut joiner = SimHost::new(0);
    host.strict_pads = false;
    joiner.strict_pads = false;
    drive(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        20,
        |_| {},
    );
    assert_eq!((host.frame, joiner.frame), (20, 20));
    assert_eq!(host.hashes, joiner.hashes);

    // The joiner stops ticking (wire stays open). The host runs ahead through
    // the masks already queued for it, then stalls waiting for more. After
    // RESYNC_AFTER stalls it asks both ends to re-arm.
    let mut resync_from = None;
    for _ in 0..400u32 {
        match host_engine.tick(&mut host) {
            Step::RunFrame(input) => host.run(&input),
            Step::Paused(linkplay::engine::PauseReason::Resync { from_frame }) => {
                resync_from = Some(from_frame);
                break;
            }
            Step::Ended(reason) => panic!("host ended while waiting to re-arm: {reason:?}"),
            Step::Waiting(_) | Step::Paused(_) => {}
        }
    }
    let from_frame = resync_from.expect("host never reached RESYNC_AFTER stalls");
    assert!(from_frame >= 20, "resync started at frame {from_frame}");
    assert_eq!(host_engine.status().resyncs, 1);
    // Whatever the host had executed when it re-armed is the fresh state both
    // ends restart from.
    let fresh_state = host.state;

    let target = 30u64;
    let mut restarted_host = false;
    let mut restarted_joiner = false;
    for _ in 0..20_000u32 {
        if !(restarted_host && host.frame >= target) {
            match host_engine.tick(&mut host) {
                Step::RunFrame(input) => {
                    if !restarted_host && input.frame == 0 && host.frame != 0 {
                        host.frame = 0;
                        host.hashes.clear();
                        restarted_host = true;
                    }
                    host.run(&input);
                }
                Step::Ended(reason) => panic!("host ended after re-arm: {reason:?}"),
                _ => {}
            }
        }
        if !(restarted_joiner && joiner.frame >= target) {
            match join_engine.tick(&mut joiner) {
                Step::RunFrame(input) => {
                    if !restarted_joiner && input.frame == 0 && joiner.frame != 0 {
                        joiner.frame = 0;
                        joiner.hashes.clear();
                        restarted_joiner = true;
                        assert_eq!(
                            joiner.state, fresh_state,
                            "the joiner must restore the host's fresh state on re-arm"
                        );
                    }
                    joiner.run(&input);
                }
                Step::Ended(reason) => panic!("joiner ended after re-arm: {reason:?}"),
                _ => {}
            }
        }
        if restarted_host && restarted_joiner && host.frame >= target && joiner.frame >= target {
            break;
        }
    }
    assert!(
        restarted_host && restarted_joiner,
        "both ends must restart from frame 0"
    );
    assert_eq!((host.frame, joiner.frame), (target, target));
    assert_eq!(host.hashes.len(), target as usize);
    assert_eq!(host.hashes, joiner.hashes, "post-resync hashes diverged");
    assert_eq!(host.state, joiner.state);
    assert_eq!(host_engine.status().resyncs, 1);
}

#[test]
fn legacy_resync_mode_reports_pause_without_rearming_and_surfaces_resync_frames() {
    let net = net();
    let (mut host_engine, mut join_engine) = net.engines();
    host_engine.set_auto_rearm(false);
    join_engine.set_auto_rearm(false);
    let mut host = SimHost::new(0x2222_3333_4444_5555);
    let mut joiner = SimHost::new(0);
    host.strict_pads = false;
    joiner.strict_pads = false;
    drive(
        &mut host_engine,
        &mut join_engine,
        &mut host,
        &mut joiner,
        10,
        |_| {},
    );
    assert_eq!(host.hashes, joiner.hashes);
    assert!(host_engine.armed());

    // A RESYNC from the peer is handed to the session layer, not acted on.
    assert!(join_engine.send_control(&resync_packet()));
    let mut surfaced = false;
    for _ in 0..20 {
        if let Step::RunFrame(input) = host_engine.tick(&mut host) {
            host.run(&input);
        }
        if host_engine
            .take_session_frames()
            .iter()
            .any(|f| is_resync(f))
        {
            surfaced = true;
            break;
        }
    }
    assert!(surfaced, "legacy mode must surface RESYNC frames");
    assert_eq!(host_engine.status().resyncs, 0);

    // With the joiner quiet, the stalled host pauses for the session to
    // detach, keeps its cable (no internal re-arm) and finally ends as Lost.
    let mut paused = false;
    let mut stalled_at = None;
    let mut lost = false;
    for _ in 0..600u32 {
        match host_engine.tick(&mut host) {
            Step::Paused(linkplay::engine::PauseReason::Resync { from_frame }) => {
                paused = true;
                stalled_at = Some(from_frame);
            }
            Step::Ended(EndReason::Lost) => {
                lost = true;
                break;
            }
            Step::Ended(reason) => panic!("unexpected end: {reason:?}"),
            Step::RunFrame(input) => {
                if input.frame == 0 && host.frame != 0 {
                    panic!("legacy mode re-armed internally (frame reset to 0)");
                }
                host.run(&input);
            }
            _ => {}
        }
    }
    assert!(paused, "host never reported Paused(Resync)");
    assert!(stalled_at.unwrap() >= 10);
    assert!(lost, "a stalled legacy cable must eventually end as Lost");
    assert_eq!(host_engine.status().resyncs, 1);
}

#[test]
fn hello_is_repeated_while_the_peer_has_not_answered() {
    let net = net();
    let (mut host_engine, _join_engine) = net.engines();
    let mut host = SimHost::new(7);
    for _ in 0..70u32 {
        let _ = host_engine.tick(&mut host);
    }
    let hellos = net
        .to_joiner
        .lock()
        .unwrap()
        .iter()
        .filter(|packet| packet.first() == Some(&KIND_HELLO))
        .count();
    assert!(hellos >= 3, "expected periodic HELLO resends, saw {hellos}");
    assert_eq!(host_engine.peer_hello(), None);
    assert!(!host_engine.armed());
    assert_eq!(host_engine.frames_in(), 0);
    assert_eq!(host_engine.state_bytes_in(), 0);
}
