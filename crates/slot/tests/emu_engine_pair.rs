//! The pair cable runtime runs on `LockstepEngine`: the worker supplies the
//! core through `Host`, the engine owns the wire, and the frontend still sees
//! the old session shared slots (controls, resync, peer flags, socket handback).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static PROBE_ENV_LOCK: Mutex<()> = Mutex::new(());
use std::time::{Duration, Instant};

use slot::audio::Ring;
use slot::cable::{Hello, LinkMode, Pairing};
use slot::emu::{CoreState, EmuHandle, Speed};
use slot_retro::{AvInfo, ButtonMask, CoreError, LinkChannel, MockCore, RetroCore};

#[derive(Default)]
struct Wire {
    host_to_join: VecDeque<Vec<u8>>,
    join_to_host: VecDeque<Vec<u8>>,
}

struct End {
    wire: Arc<Mutex<Wire>>,
    host: bool,
}

impl LinkChannel for End {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        let mut wire = self.wire.lock().unwrap();
        if self.host {
            wire.host_to_join.push_back(buf.to_vec());
        } else {
            wire.join_to_host.push_back(buf.to_vec());
        }
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        let mut wire = self.wire.lock().unwrap();
        if self.host {
            wire.join_to_host.pop_front()
        } else {
            wire.host_to_join.pop_front()
        }
    }
}

struct SeenCore {
    inner: MockCore,
    last_pads: Arc<Mutex<[ButtonMask; 4]>>,
    state_loads: Arc<AtomicUsize>,
    ram_loads: Arc<AtomicUsize>,
}

impl SeenCore {
    fn new() -> (
        Self,
        Arc<Mutex<[ButtonMask; 4]>>,
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
    ) {
        let last_pads = Arc::new(Mutex::new([ButtonMask::default(); 4]));
        let state_loads = Arc::new(AtomicUsize::new(0));
        let ram_loads = Arc::new(AtomicUsize::new(0));
        (
            Self {
                inner: MockCore::new(),
                last_pads: last_pads.clone(),
                state_loads: state_loads.clone(),
                ram_loads: ram_loads.clone(),
            },
            last_pads,
            state_loads,
            ram_loads,
        )
    }
}

impl RetroCore for SeenCore {
    fn load(&mut self, rom: &Path) -> Result<(), CoreError> {
        self.inner.load(rom)
    }

    fn run_frame(&mut self, input: ButtonMask) {
        self.inner.run_frame(input);
    }

    fn run_frame_pads(&mut self, pads: [ButtonMask; 4]) {
        *self.last_pads.lock().unwrap() = pads;
        self.inner.run_frame_pads(pads);
    }

    fn video_xrgb8888(&self) -> &[u8] {
        self.inner.video_xrgb8888()
    }

    fn take_audio(&mut self) -> Vec<i16> {
        self.inner.take_audio()
    }

    fn serialize(&mut self) -> Result<Vec<u8>, CoreError> {
        self.inner.serialize()
    }

    fn unserialize(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.state_loads.fetch_add(1, Ordering::SeqCst);
        self.inner.unserialize(data)
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        self.inner.save_ram()
    }

    fn load_save_ram(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.ram_loads.fetch_add(1, Ordering::SeqCst);
        self.inner.load_save_ram(data)
    }

    fn av_info(&self) -> AvInfo {
        self.inner.av_info()
    }

    fn frame_size(&self) -> (u32, u32) {
        self.inner.frame_size()
    }
}

struct TaggedCore {
    inner: MockCore,
    tag: u8,
}

impl TaggedCore {
    fn new(tag: u8) -> Self {
        Self {
            inner: MockCore::new(),
            tag,
        }
    }
}

impl RetroCore for TaggedCore {
    fn load(&mut self, rom: &Path) -> Result<(), CoreError> {
        self.inner.load(rom)
    }

    fn run_frame(&mut self, input: ButtonMask) {
        self.inner.run_frame(input);
    }

    fn run_frame_pads(&mut self, pads: [ButtonMask; 4]) {
        self.inner.run_frame_pads(pads);
    }

    fn video_xrgb8888(&self) -> &[u8] {
        self.inner.video_xrgb8888()
    }

    fn take_audio(&mut self) -> Vec<i16> {
        self.inner.take_audio()
    }

    fn serialize(&mut self) -> Result<Vec<u8>, CoreError> {
        let mut state = self.inner.serialize()?;
        // A core whose whole-machine savestate contains one end-specific byte
        // that does not affect emulation (the GPGX failure mode).
        state.push(self.tag);
        Ok(state)
    }

    fn unserialize(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let state = data
            .len()
            .checked_sub(1)
            .map(|len| &data[..len])
            .ok_or_else(|| CoreError::State("tagged state missing its tag byte".into()))?;
        self.inner.unserialize(state)
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        self.inner.save_ram()
    }

    fn load_save_ram(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.inner.load_save_ram(data)
    }

    fn av_info(&self) -> AvInfo {
        self.inner.av_info()
    }

    fn frame_size(&self) -> (u32, u32) {
        self.inner.frame_size()
    }
}

fn spawn<C: RetroCore + 'static>(core: C) -> EmuHandle {
    let emu = EmuHandle::spawn(
        Box::new(core),
        std::path::PathBuf::from("mock"),
        Arc::new(Ring::new(4096)),
        None,
        None,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while emu.state() == CoreState::Loading {
        assert!(Instant::now() < deadline, "the core never settled");
        std::thread::sleep(Duration::from_millis(5));
    }
    emu
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn single(platform: u8, core: u8, rom: [u8; 32]) -> Pairing {
    Pairing::SingleMachine(Hello {
        version: slot::cable::HELLO_VERSION,
        platform,
        core,
        rom,
        device: [0; slot::cable::HELLO_DEVICE],
    })
}

#[test]
fn the_worker_drives_a_pair_through_the_engine_and_keeps_session_semantics() {
    let wire = Arc::new(Mutex::new(Wire::default()));
    let (host_core, host_pads, _host_state_loads, _host_ram_loads) = SeenCore::new();
    let (join_core, join_pads, _join_state_loads, _join_ram_loads) = SeenCore::new();
    let host = spawn(host_core);
    let join = spawn(join_core);
    let hello = single(3, 2, [7u8; 32]);

    host.begin_cable(
        0,
        Box::new(End {
            wire: wire.clone(),
            host: true,
        }),
        hello,
    );
    join.begin_cable(
        1,
        Box::new(End {
            wire: wire.clone(),
            host: false,
        }),
        hello,
    );
    let p1 = ButtonMask(ButtonMask::A);
    let p2 = ButtonMask(ButtonMask::B);
    host.set_input(p1);
    join.set_input(p2);
    host.set_speed(Speed::Normal);
    join.set_speed(Speed::Normal);

    wait_for("both ends armed and running", || {
        host.link_armed() && join.link_armed() && host.linked_frames() >= 12 && join.linked_frames() >= 12
    });
    assert_eq!(host.peer_hello(), Some(match hello {
        Pairing::SingleMachine(hello) => hello,
        Pairing::PairedGba => unreachable!(),
    }));
    assert_eq!(join.peer_hello(), host.peer_hello());
    // Both local pads reach both consoles in seat order (P1 = host input,
    // P2 = joiner input), even though each worker reads its pad from port 0.
    wait_for("the linked pads to flow through the engine", || {
        *host_pads.lock().unwrap() == [p1, p2, ButtonMask::default(), ButtonMask::default()]
            && *join_pads.lock().unwrap()
                == [p1, p2, ButtonMask::default(), ButtonMask::default()]
    });

    // Session controls are surfaced through the shared queue.
    let mode = slot::cable::link_mode_packet(LinkMode::Pair, 2).to_vec();
    wire.lock().unwrap().host_to_join.push_back(mode.clone());
    let mut seen = Vec::new();
    wait_for("the control frame to reach the session", || {
        seen.extend(join.take_link_controls());
        seen.iter().any(|frame| frame == &mode)
    });

    // A RESYNC is passed through with auto-rearm off (legacy detach flow).
    wire.lock()
        .unwrap()
        .host_to_join
        .push_back(slot::cable::resync_packet().to_vec());
    wait_for("the resync flag", || join.take_link_resync());

    // The peer's GAME_END ends the engine and surfaces as peer_ended; the wire
    // is still handed back to the session on release.
    wire.lock()
        .unwrap()
        .join_to_host
        .push_back(slot::cable::game_end_packet().to_vec());
    wait_for("the peer end to surface", || host.peer_ended());
    let released = host.release_transport();
    assert!(released.is_some(), "the engine's wire was not handed back");
    assert!(!host.link_armed());

    host.end_link();
    join.end_link();
}

#[test]
fn a_mismatched_single_machine_state_never_reaches_the_joiner_core() {
    let wire = Arc::new(Mutex::new(Wire::default()));
    let (host_core, _host_pads, host_state_loads, host_ram_loads) = SeenCore::new();
    let (join_core, _join_pads, join_state_loads, join_ram_loads) = SeenCore::new();
    let host = spawn(host_core);
    let join = spawn(join_core);
    host.begin_cable(
        0,
        Box::new(End {
            wire: wire.clone(),
            host: true,
        }),
        single(3, 2, [7u8; 32]),
    );
    join.begin_cable(
        1,
        Box::new(End {
            wire: wire.clone(),
            host: false,
        }),
        single(3, 2, [9u8; 32]),
    );
    host.set_speed(Speed::Normal);
    join.set_speed(Speed::Normal);

    wait_for("both ends to notice the mismatch", || {
        host.peer_mismatch() && join.peer_mismatch()
    });
    assert_eq!(host.linked_frames(), 0);
    assert_eq!(join.linked_frames(), 0);
    assert_eq!(
        join_state_loads.load(Ordering::SeqCst),
        0,
        "the joiner loaded another game's state into its core"
    );
    assert_eq!(
        join_ram_loads.load(Ordering::SeqCst),
        0,
        "the joiner applied another game's save RAM"
    );
    assert_eq!(host_state_loads.load(Ordering::SeqCst), 0);
    assert_eq!(host_ram_loads.load(Ordering::SeqCst), 0);
    host.end_link();
    join.end_link();
}

/// Regression for GBC《口袋妖怪 水晶》: `SLOT_LINK_PROBE=1` is a log-only
/// diagnostic and must not make a paired handheld compare whole-machine
/// savestates or raise `link_resync`.
#[test]
fn a_paired_handheld_under_env_probe_never_resyncs_on_state_bytes() {
    let _guard = PROBE_ENV_LOCK.lock().unwrap();
    let previous = std::env::var_os("SLOT_LINK_PROBE");
    // SAFETY: guarded by PROBE_ENV_LOCK for this test binary; no other thread
    // reads the probe env var in this test.
    unsafe {
        std::env::set_var("SLOT_LINK_PROBE", "1");
    }
    let wire = Arc::new(Mutex::new(Wire::default()));
    let host = spawn(TaggedCore::new(0));
    let join = spawn(TaggedCore::new(1));
    host.begin_cable(
        0,
        Box::new(End {
            wire: wire.clone(),
            host: true,
        }),
        Pairing::PairedGba,
    );
    join.begin_cable(
        1,
        Box::new(End {
            wire: wire.clone(),
            host: false,
        }),
        Pairing::PairedGba,
    );
    host.set_speed(Speed::Normal);
    join.set_speed(Speed::Normal);
    wait_for("a paired link past the first signature frame", || {
        host.linked_frames() >= 260 && join.linked_frames() >= 260
    });
    assert!(
        !host.take_link_resync() && !join.take_link_resync(),
        "SLOT_LINK_PROBE made a paired handheld treat state-byte differences as desync"
    );
    host.end_link();
    join.end_link();
    // SAFETY: same guard as above; restore the caller's environment.
    unsafe {
        match previous {
            Some(value) => std::env::set_var("SLOT_LINK_PROBE", value),
            None => std::env::remove_var("SLOT_LINK_PROBE"),
        }
    }
}

/// Regression for MD/GPGX: a single-machine session with state signatures
/// disabled (the GPGX policy) keeps lockstep/video checks but never sends or
/// compares whole-machine state signatures, so differing savestate bytes do
/// not trigger a resync.
#[test]
fn a_single_machine_without_state_sig_permission_ignores_state_byte_differences() {
    let wire = Arc::new(Mutex::new(Wire::default()));
    let host = spawn(TaggedCore::new(0));
    let join = spawn(TaggedCore::new(1));
    host.set_link_probe(true);
    host.set_link_state_sig(false);
    join.set_link_probe(true);
    join.set_link_state_sig(false);
    host.begin_cable(
        0,
        Box::new(End {
            wire: wire.clone(),
            host: true,
        }),
        single(5, 6, [7u8; 32]),
    );
    join.begin_cable(
        1,
        Box::new(End {
            wire: wire.clone(),
            host: false,
        }),
        single(5, 6, [7u8; 32]),
    );
    host.set_speed(Speed::Normal);
    join.set_speed(Speed::Normal);
    wait_for("a single-machine link past the first signature frame", || {
        host.linked_frames() >= 260 && join.linked_frames() >= 260
    });
    assert!(
        !host.take_link_resync() && !join.take_link_resync(),
        "a session with state signatures disabled must not resync on savestate bytes"
    );
    host.end_link();
    join.end_link();
}
