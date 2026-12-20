//! Real-socket integration of `CoreHost` + `LockstepEngine` over `TcpLink`.
//!
//! Two threads, two `MockCore`s and two `LockstepEngine`s talk over real
//! loopback TCP sockets. This exercises the pieces the future `Session` wiring
//! will use: libretro core -> `CoreHost` -> `LockstepEngine` -> `TcpLink`.
//! It does not touch the existing session/emu link path.

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use linkplay::engine::{Engine, Step};
use linkplay::input::ButtonMask;
use linkplay::lockstep::LockstepEngine;
use linkplay::proto::v1::{Hello, DELAY, HELLO_DEVICE, HELLO_VERSION};
use linkplay::sync::lockstep::Pairing;
use linkplay::transport::tcp::TcpLink;
use slot::link_host::CoreHost;
use slot_retro::{MockCore, RetroCore};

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

fn hello(name: &str) -> Hello {
    Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom: [0x42; 32],
        device: [0; HELLO_DEVICE],
    }
    .named(name)
}

struct SideResult {
    hashes: Vec<u64>,
    state: u64,
    core_frames_before: u64,
    core_frames_after: u64,
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral");
    listener.local_addr().unwrap().port()
}

fn run_side(
    player: u8,
    wire: Box<dyn linkplay::transport::Channel>,
    core: &mut MockCore,
    target: u64,
    own_done: Arc<AtomicBool>,
    peer_done: Arc<AtomicBool>,
) -> SideResult {
    let mut engine = LockstepEngine::pair(player, Pairing::SingleMachine(hello("peer")));
    engine.attach(wire);
    let core_frames_before = core.frames();
    let mut local = 0u64;
    let mut hashes = Vec::new();
    let mut state = 0xcbf2_9ce4_8422_2325u64;
    let deadline = Instant::now() + Duration::from_secs(30);
    while local < target {
        assert!(
            Instant::now() < deadline,
            "side {player} timed out at frame {local}"
        );
        let pads = [
            pad_for(0, local),
            pad_for(1, local),
            ButtonMask::default(),
            ButtonMask::default(),
        ];
        let step = {
            let mut host = CoreHost::new(core, local);
            host.set_pads(pads);
            engine.tick(&mut host)
        };
        match step {
            Step::RunFrame(input) => {
                assert_eq!(input.frame, local, "frames arrive in order");
                if input.frame >= DELAY {
                    let sampled_at = input.frame - DELAY;
                    assert_eq!(input.pads[0], pad_for(0, sampled_at));
                    assert_eq!(input.pads[1], pad_for(1, sampled_at));
                }
                core.run_frame_linked(input.pads[0], input.pads[1]);
                state = run_sim(state, input.frame, &input.pads);
                hashes.push(state);
                local += 1;
            }
            Step::Ended(reason) => panic!("side {player} ended early at frame {local}: {reason:?}"),
            Step::Waiting(_) | Step::Paused(_) => {
                std::thread::sleep(Duration::from_micros(100));
            }
        }
    }
    // Keep the engine (and its socket) alive until the peer has also
    // finished reading the masks already queued for its last frames.
    own_done.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !peer_done.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    SideResult {
        hashes,
        state,
        core_frames_before,
        core_frames_after: core.frames(),
    }
}

#[test]
fn core_host_and_lockstep_engine_run_600_frames_over_real_loopback_tcp() {
    let port = free_port();
    // The host must keep its socket alive until the joiner has consumed the
    // last masks it already sent; dropping TcpLink shuts the socket down.
    let host_done = Arc::new(AtomicBool::new(false));
    let joiner_done = Arc::new(AtomicBool::new(false));
    let host_own = host_done.clone();
    let host_peer = joiner_done.clone();
    let host_thread = std::thread::spawn(move || {
        let wire = TcpLink::host("127.0.0.1", port).expect("host listen/accept");
        let mut core = MockCore::new().with_state_bytes(48);
        // The host already ran a few frames before the link started; its save
        // state must carry that frame number to the joiner.
        for _ in 0..3 {
            core.run_frame_linked(ButtonMask(1), ButtonMask(2));
        }
        let result = run_side(0, Box::new(wire), &mut core, 600, host_own, host_peer);
        (result, core.save_ram())
    });

    // The joiner retries briefly until the host thread is listening.
    let mut last_error = None;
    let mut join_wire = None;
    for _ in 0..200 {
        match TcpLink::join("127.0.0.1", port) {
            Ok(wire) => {
                join_wire = Some(wire);
                break;
            }
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    let wire = join_wire.unwrap_or_else(|| panic!("joiner could not connect: {last_error:?}"));
    let mut joiner_core = MockCore::new().with_state_bytes(48);
    let joiner = run_side(
        1,
        Box::new(wire),
        &mut joiner_core,
        600,
        joiner_done.clone(),
        host_done.clone(),
    );

    let (host, _host_ram) = host_thread.join().expect("host thread");
    assert_eq!(host.hashes.len(), 600);
    assert_eq!(joiner.hashes.len(), 600);
    assert_eq!(
        host.hashes, joiner.hashes,
        "host and joiner state hashes differ"
    );
    assert_eq!(host.state, joiner.state);
    assert!(host.hashes.windows(2).all(|pair| pair[0] != pair[1]));

    // Real libretro-wrapper cores advanced: the host ran 3 frames before the
    // link and 600 during it; the joiner restored the host's MockCore state
    // (frame 3) through CoreHost::load_state, then ran the same 600 frames.
    assert_eq!(host.core_frames_before, 3);
    assert_eq!(host.core_frames_after, 603);
    assert_eq!(joiner.core_frames_before, 0);
    assert_eq!(joiner.core_frames_after, 603);
    assert_eq!(joiner_core.frames(), 603);
    assert_eq!(joiner_core.serialize().expect("joiner state").len(), 48);
    // No battery save in this mock ROM: CoreHost::save_ram returns None.
    assert!(joiner_core.save_ram().is_none());
}
