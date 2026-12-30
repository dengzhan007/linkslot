use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering,
};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::cable;
use linkplay::engine::{
    EndReason, Engine, Host, HostError, PauseReason, Phase, Step, WaitReason,
};
use linkplay::lockstep::LockstepEngine;
use linkplay::room_engine::RoomEngine;
use slot_cheevos::{Event, Runtime};
use slot_retro::{
    ButtonMask, Link, LinkChannel, RetroCore, Rumble, Stick, MAX_FRAME_H, MAX_FRAME_W,
    NETPACKET_RELIABLE,
};

use crate::audio::Ring;
use crate::drc::{drc_ratio, drc_target};
use crate::frames::{FrameRef, Frames};
use crate::link_state;
use crate::persist::Snapshot;
use crate::resample::Resampler;
use crate::rewind::{RewindThread, REWIND_BYTES};

const PRESENT: Duration = Duration::from_nanos(16_666_667);

/// Windows wakes a sleeping thread on a 15.6 ms grid unless the process asks
/// for a finer one, and a present lasts 16.7 ms: the worker would sleep
/// through half of every frame and the game would run at half speed on the
/// host. Asking for a 1 ms resolution while the emulator runs is what keeps
/// the host on the device's pace.
#[cfg(windows)]
mod timer {
    #[link(name = "winmm")]
    extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
        fn timeEndPeriod(period: u32) -> u32;
    }

    pub struct Resolution;

    impl Resolution {
        pub fn new() -> Self {
            unsafe { timeBeginPeriod(1) };
            Resolution
        }
    }

    impl Drop for Resolution {
        fn drop(&mut self) {
            unsafe { timeEndPeriod(1) };
        }
    }
}

pub const FAST_STEPS: u32 = 6;

pub const FAST_STEPS_MAX: u32 = 6;

/// The libretro controller ports this frontend feeds every frame: P1..P4.
///
/// A four-player multitap core reads all of them through
/// [`RetroCore::run_frame_pads`]; solo cores simply get zeros on the ports they
/// do not have.
pub const INPUT_PORTS: usize = 4;

const FAST_TARGET: Duration = Duration::from_micros(14_000);

const COST_BLEND: u32 = 4;

const SNAPSHOT_EVERY: u32 = 2;

const STALL: Duration = Duration::from_millis(25);

const RATE_WINDOW: u32 = 300;

const TRACE_EVERY: u64 = 300;

const MAX_LINK_PACKETS_PER_PRESENT: u32 = 256;

const ANSWER_WAIT: Duration = Duration::from_secs(2);

const STOP_WAIT: Duration = Duration::from_secs(10);

/// How long a four-pad room may stay un-armed (a seat not primed or not
/// ready) before both ends treat the shared cable as lost.  Generous: a joiner
/// loading a fresh cart legitimately sits in `Waiting` for seconds.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Speed {
    Paused,
    Normal,
    Fast,
}

impl Speed {
    fn from_u8(v: u8) -> Speed {
        match v {
            0 => Speed::Paused,
            1 => Speed::Normal,
            _ => Speed::Fast,
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum CoreState {
    Loading,
    Ready,
    Failed,
}

pub struct EmuHandle {
    frames: Arc<Frames>,
    shared: Arc<Shared>,
    cmds: Sender<Cmd>,
    join: Option<JoinHandle<()>>,
    rumble: Rumble,
    link: Link,
}

enum Cmd {
    Load(Vec<u8>),
    Save(Sender<Vec<u8>>),
    Sav(Sender<Option<Vec<u8>>>),
    Thumb(Sender<Option<Vec<u8>>>),
    BeginLink(u16, Box<dyn LinkChannel>),
    EndLink(Option<Sender<()>>),
    BeginCable(u8, Box<dyn LinkChannel>, cable::Pairing),
    /// Turn the Famicom's P3/P4 ports on after the core is already loaded.
    FourPlayer(bool),
    /// Host side of an FC four-pad room: one wire per joiner.
    BeginRoomHost(Vec<(u8, Box<dyn LinkChannel>)>, cable::Pairing),
    /// Joiner side of an FC four-pad room.
    BeginRoomClient {
        seat: u8,
        capacity: u8,
        pairing: cable::Pairing,
        transport: Box<dyn LinkChannel>,
        frame: u64,
    },
    /// Add one late seat to the already running host room, snapshotting the
    /// core at the room's current frame.
    RoomAddSeat {
        seat: u8,
        transport: Box<dyn LinkChannel>,
        reply: Sender<Result<u64, String>>,
    },
    /// Send one session-level packet (the room roster) to every room seat.
    /// Fire-and-forget: the host never waits for the joiners.
    RoomBroadcast(Vec<u8>),
    /// Hand the socket back to the session, which keeps it between games.
    ReleaseTransport(Sender<Option<Box<dyn LinkChannel>>>),
    SetOption(String, String),
    Cheats(Vec<String>),
}

struct Shared {
    /// One mask per libretro controller port: P1..P4.  The worker reads all
    /// four every present and hands them to `run_frame_pads`.
    input: [AtomicU16; INPUT_PORTS],
    /// One analog stick per libretro controller port.  Separated from the
    /// button mask because libretro answers `DEVICE_ANALOG` independently.
    stick: [[AtomicI32; 4]; INPUT_PORTS],
    speed: AtomicU8,
    observed: AtomicU8,
    state: AtomicU8,
    rewind: AtomicBool,
    rewind_fill: AtomicU8,
    turbo: AtomicBool,
    /// Mega Drive's X/Y are real pad buttons, not the FC/SFC turbo keys.
    direct_xy: AtomicBool,
    recording: AtomicBool,
    stop: AtomicBool,
    volume: AtomicU8,
    fast_steps: AtomicU32,
    ff_sound: AtomicBool,
    published: AtomicU64,
    resume_refused: AtomicBool,
    sav_refused: AtomicBool,
    link_lost: AtomicBool,
    /// A room seat left after its grace period; stored as seat + 1 so 0 means
    /// "nothing".
    room_seat_lost: AtomicU8,
    /// One end lost frame lockstep and asked both ends to re-arm the cable.
    link_resync: AtomicBool,
    linked: AtomicU64,
    /// Game bytes the netpacket link has carried so far.  The cross-version
    /// probe reads these to tell "the two games are talking" from "both sides
    /// are still in their own menus" — a cross-version link has no other
    /// evidence of progress.
    link_rx: AtomicU64,
    link_tx: AtomicU64,
    link_rx_packets: AtomicU64,
    link_tx_packets: AtomicU64,
    link_active: AtomicBool,
    peer_ended: AtomicBool,
    bios_mismatch: AtomicBool,
    /// The newest room roster a joiner received from the host, waiting for the
    /// session to repaint its room page.
    room_roster: Mutex<Option<Vec<u8>>>,
    /// Device names joiners sent to a room host, waiting for the session.
    room_names: Mutex<Vec<(u8, String)>>,
    /// HELLO observation of the active pair: local identity, peer identity and
    /// mismatch flag (LinkPlay `HelloWatch`).
    hello_watch: linkplay::transport::hello_watch::HelloWatch,
    driven: AtomicBool,
    /// Log a video/state signature every two seconds: set when a two-machine
    /// link wants the lockstep watchdog on (arcade), never for solo play.
    link_probe: AtomicBool,
    /// Whether state signatures may be sent and compared for this session.
    /// Paired handhelds are two independent machines, and some cores (GPGX)
    /// have non-deterministic savestates, so the probe alone must not turn
    /// state-signature packets into resync triggers.
    link_state_sig: AtomicBool,
    /// The latest save-state signature, and the cable frame it belongs to.
    /// Both ends number cable frames the same way, so the two can be compared.
    sig_frame: AtomicU64,
    sig_value: AtomicU64,
    locked: AtomicBool,
    has_wire: AtomicBool,
    present_ns: AtomicU64,
    requested: AtomicBool,
    /// 核心这次真正交出来的画面尺寸（`video_geom`），不含机种画布两侧的补边。
    ///
    /// 街机柜的画布是 512×256，而板子从 320×224 到 448×224 不等：wrapper 把画面
    /// 居中塞进画布、四周补黑。铺屏时按这个尺寸裁掉补边，画面才既完整又不变形。
    video_w: AtomicU32,
    video_h: AtomicU32,
    /// Session frames (game start/end) the worker saw but must not act on.
    /// The app drains this each frame; the transport belongs to the session.
    controls: Mutex<Vec<Vec<u8>>>,
    /// Set while the open cable is armed (both ends restored); the session
    /// only lifts its handshake pause once this is true.
    link_armed: AtomicBool,
    /// How far the current save-state hand-over has got: bytes the host's
    /// socket actually wrote, or state bytes the joiner's cable accepted.  The
    /// session keeps the pair paused while this grows and only gives up when it
    /// stops, so a slow 1 MB GBA hand-over is not mistaken for a dead pair.
    link_state_progress: AtomicU64,
    /// Frames the pair cable has accepted, for the hand-over timeout log: it
    /// separates "the state never arrived" from "nothing at all arrived".
    link_frames_in: AtomicU64,
    /// Bumped whenever a fresh pair engine is attached, so the worker's
    /// unarmed-pair watchdog starts its clock over.
    cable_epoch: AtomicU64,

    clock: Mutex<Clock>,
    clocked: Condvar,
    /// Achievements triggered by the emu thread, drained by the session.
    pending_cheevos: Mutex<Vec<u32>>,
    /// Measured progress for the active achievements: (numeric, value, target).
    ach_progress: Mutex<Vec<(u32, u32, u32)>>,
    /// A state load needs the achievement hit state cleared.
    cheevos_reset: AtomicBool,
    /// The DIP switch layout the core reported at load (`"0|1|0"`), for the
    /// service door to list and the session to persist.
    dip_layout: Mutex<Option<String>>,
    /// The rotation the core asked for at load (libretro 0..=3).  The sentinel
    /// `u32::MAX` means "the core never asked", which is different from "it
    /// asked for 0": one keeps the DAT fallback, the other turns it off.
    rotation: AtomicU32,
}

/// `Shared::rotation` while the core has not asked for a turn.
const NO_ROTATION_ASKED: u32 = u32::MAX;

#[derive(Default)]
struct Clock {
    tick: u64,
    done: u64,
}

impl Shared {
    fn new() -> Self {
        Shared {
            input: std::array::from_fn(|_| AtomicU16::new(0)),
            stick: std::array::from_fn(|_| std::array::from_fn(|_| AtomicI32::new(0))),
            speed: AtomicU8::new(Speed::Paused as u8),
            observed: AtomicU8::new(Speed::Paused as u8),
            state: AtomicU8::new(CoreState::Loading as u8),
            rewind: AtomicBool::new(false),
            rewind_fill: AtomicU8::new(0),
            turbo: AtomicBool::new(false),
            direct_xy: AtomicBool::new(false),
            recording: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            volume: AtomicU8::new(100),
            fast_steps: AtomicU32::new(FAST_STEPS),
            ff_sound: AtomicBool::new(false),
            published: AtomicU64::new(0),
            resume_refused: AtomicBool::new(false),
            sav_refused: AtomicBool::new(false),
            link_lost: AtomicBool::new(false),
            room_seat_lost: AtomicU8::new(0),
            link_resync: AtomicBool::new(false),
            linked: AtomicU64::new(0),
            link_rx: AtomicU64::new(0),
            link_tx: AtomicU64::new(0),
            link_rx_packets: AtomicU64::new(0),
            link_tx_packets: AtomicU64::new(0),
            link_active: AtomicBool::new(false),
            peer_ended: AtomicBool::new(false),
            bios_mismatch: AtomicBool::new(false),
            room_roster: Mutex::new(None),
            room_names: Mutex::new(Vec::new()),
            hello_watch: linkplay::transport::hello_watch::HelloWatch::new(),
            driven: AtomicBool::new(false),
            link_probe: AtomicBool::new(false),
            link_state_sig: AtomicBool::new(false),
            sig_frame: AtomicU64::new(0),
            sig_value: AtomicU64::new(0),
            locked: AtomicBool::new(false),
            has_wire: AtomicBool::new(false),
            present_ns: AtomicU64::new(PRESENT.as_nanos() as u64),
            requested: AtomicBool::new(false),
            video_w: AtomicU32::new(0),
            video_h: AtomicU32::new(0),
            controls: Mutex::new(Vec::new()),
            link_armed: AtomicBool::new(false),
            link_state_progress: AtomicU64::new(0),
            link_frames_in: AtomicU64::new(0),
            cable_epoch: AtomicU64::new(0),

            clock: Mutex::new(Clock::default()),
            clocked: Condvar::new(),
            pending_cheevos: Mutex::new(Vec::new()),
            ach_progress: Mutex::new(Vec::new()),
            cheevos_reset: AtomicBool::new(false),
            dip_layout: Mutex::new(None),
            rotation: AtomicU32::new(NO_ROTATION_ASKED),
        }
    }
}

impl EmuHandle {
    pub fn spawn(
        core: Box<dyn RetroCore>,
        rom: PathBuf,
        ring: Arc<Ring>,
        sav: Option<Vec<u8>>,
        resume: Option<Vec<u8>>,
    ) -> Self {
        Self::spawn_as(core, rom, ring, sav, resume, None, None)
    }

    pub fn spawn_with_cheevos(
        core: Box<dyn RetroCore>,
        rom: PathBuf,
        ring: Arc<Ring>,
        sav: Option<Vec<u8>>,
        resume: Option<Vec<u8>>,
        cheevos: Option<Vec<crate::cheevos::Rule>>,
    ) -> Self {
        Self::spawn_as(core, rom, ring, sav, resume, None, cheevos)
    }

    pub fn spawn_linked(
        core: Box<dyn RetroCore>,
        rom: PathBuf,
        ring: Arc<Ring>,
        sav: Option<Vec<u8>>,
        resume: Option<Vec<u8>>,
        player: u8,
    ) -> Self {
        Self::spawn_as(core, rom, ring, sav, resume, Some(player), None)
    }

    pub fn spawn_linked_with_cheevos(
        core: Box<dyn RetroCore>,
        rom: PathBuf,
        ring: Arc<Ring>,
        sav: Option<Vec<u8>>,
        resume: Option<Vec<u8>>,
        player: u8,
        cheevos: Option<Vec<crate::cheevos::Rule>>,
    ) -> Self {
        Self::spawn_as(core, rom, ring, sav, resume, Some(player), cheevos)
    }

    fn spawn_as(
        core: Box<dyn RetroCore>,
        rom: PathBuf,
        ring: Arc<Ring>,
        sav: Option<Vec<u8>>,
        resume: Option<Vec<u8>>,
        player: Option<u8>,
        cheevos: Option<Vec<crate::cheevos::Rule>>,
    ) -> Self {
        let rumble = core.rumble();
        let link = core.net();
        let frames = Frames::new((MAX_FRAME_W * MAX_FRAME_H * 4) as usize);
        let shared = Arc::new(Shared::new());
        let (tx, rx) = channel();
        let worker = Worker {
            frames: frames.clone(),
            shared: shared.clone(),
            cmds: rx,
            player,
        };
        let worker_link = link.clone();
        let join = std::thread::Builder::new()
            .name("slot-emu".into())
            .spawn(move || worker.run(core, rom, ring, sav, resume, worker_link, cheevos))
            .ok();
        if join.is_none() {
            shared
                .state
                .store(CoreState::Failed as u8, Ordering::Release);
        }
        EmuHandle {
            frames,
            shared,
            cmds: tx,
            join,
            rumble,
            link,
        }
    }

    /// Drain achievement ids triggered since the last call.
    pub fn take_cheevos(&self) -> Vec<u32> {
        self.shared
            .pending_cheevos
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default()
    }

    /// Measured progress for the running game's achievements.
    pub fn achievement_progress(&self) -> Vec<(u32, u32, u32)> {
        self.shared
            .ach_progress
            .lock()
            .map(|progress| progress.clone())
            .unwrap_or_default()
    }

    pub fn rumble(&self) -> &Rumble {
        &self.rumble
    }

    pub fn net(&self) -> &Link {
        &self.link
    }

    pub fn linked_frames(&self) -> u64 {
        self.shared.linked.load(Ordering::Relaxed)
    }

    /// `(received, sent)`: game bytes the netpacket link (gpSP/arqGBA) carried
    /// since it opened.  Zero on the lockstep cable, which keeps its own
    /// counters elsewhere.
    pub fn link_bytes(&self) -> (u64, u64) {
        (
            self.shared.link_rx.load(Ordering::Relaxed),
            self.shared.link_tx.load(Ordering::Relaxed),
        )
    }

    /// Full netpacket counters (packets, bytes, active) for diagnostics.
    pub fn link_stats(&self) -> slot_retro::LinkStats {
        slot_retro::LinkStats {
            rx_packets: self.shared.link_rx_packets.load(Ordering::Relaxed),
            tx_packets: self.shared.link_tx_packets.load(Ordering::Relaxed),
            rx_bytes: self.shared.link_rx.load(Ordering::Relaxed),
            tx_bytes: self.shared.link_tx.load(Ordering::Relaxed),
            active: self.shared.link_active.load(Ordering::Relaxed),
        }
    }

    pub fn link_lost(&self) -> bool {
        self.shared.link_lost.load(Ordering::Relaxed)
    }

    /// The room host removed a seat after its grace period.
    pub fn take_room_seat_lost(&self) -> Option<u8> {
        let value = self.shared.room_seat_lost.swap(0, Ordering::Relaxed);
        (value > 0).then(|| value - 1)
    }

    /// Take the "both ends must re-arm the cable" flag, if it was set.
    pub fn take_link_resync(&self) -> bool {
        self.shared.link_resync.swap(false, Ordering::Relaxed)
    }

    pub fn peer_ended(&self) -> bool {
        self.shared.peer_ended.load(Ordering::Relaxed)
    }

    pub fn bios_mismatch(&self) -> bool {
        self.shared.bios_mismatch.load(Ordering::Relaxed)
    }

    /// The two ends are not the same machine, core or game.
    pub fn peer_mismatch(&self) -> bool {
        self.shared.hello_watch.mismatch()
    }

    /// What the other end said it was, once its hello has landed.
    pub fn peer_hello(&self) -> Option<cable::Hello> {
        self.shared.hello_watch.peer_hello()
    }

    /// Take the socket back out of the worker.
    ///
    /// A persistent link owns its transport across games, so the worker that
    /// borrowed it has to hand it over before it is dropped — dropping the
    /// `LinkChannel` closes the connection the whole session rests on.
    pub fn release_transport(&self) -> Option<Box<dyn LinkChannel>> {
        let (tx, rx) = channel();
        request(&self.cmds, &self.shared, Cmd::ReleaseTransport(tx));
        // The worker answers between commands; a big `unserialize` of a freshly
        // received room state can hold it for a second. 500 ms used to drop the
        // socket here while the worker still held it, leaving a half-dead
        // session whose keepalive then quietly stopped.
        let wire = rx.recv_timeout(Duration::from_millis(2000)).ok().flatten();
        self.clear_link_outcome();
        wire
    }

    /// Forget the previous cable's terminal flags when the session lets go of
    /// it. Without this a stale `link_lost` from the peer that was just killed
    /// can be observed by the session right after it attaches the next joiner,
    /// before the worker has processed the queued `BeginCable`, and tear the
    /// fresh link down again.
    fn clear_link_outcome(&self) {
        clear_link_outcome(&self.shared);
    }

    /// Session frames the worker saw while a cable was open.
    pub fn take_link_controls(&self) -> Vec<Vec<u8>> {
        let mut controls = self
            .shared
            .controls
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        std::mem::take(&mut *controls)
    }

    /// The newest room roster a joiner received, if the session has not taken it.
    pub fn take_room_roster(&self) -> Option<Vec<u8>> {
        self.shared
            .room_roster
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    /// Device names room joiners sent to the host since the last poll.
    pub fn take_room_names(&self) -> Vec<(u8, String)> {
        let mut names = self
            .shared
            .room_names
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        std::mem::take(&mut *names)
    }

    /// Both ends are ready: the joiner has the host's state and the host has
    /// the joiner's ready. The session holds the pause until this is true.
    pub fn link_armed(&self) -> bool {
        self.shared.link_armed.load(Ordering::Relaxed)
    }

    /// Bytes of the current save-state hand-over that have actually moved.
    /// Grows while the host writes to its socket or the joiner accepts chunks;
    /// the session uses it to tell a slow link from a dead one.
    pub fn link_state_progress(&self) -> u64 {
        self.shared.link_state_progress.load(Ordering::Relaxed)
    }

    /// Frames the pair cable has accepted so far.
    pub fn link_frames_in(&self) -> u64 {
        self.shared.link_frames_in.load(Ordering::Relaxed)
    }

    pub fn begin_link(&self, client_id: u16, transport: Box<dyn LinkChannel>) {
        self.clear_link_outcome();
        request(
            &self.cmds,
            &self.shared,
            Cmd::BeginLink(client_id, transport),
        );
    }

    pub fn begin_cable(&self, player: u8, transport: Box<dyn LinkChannel>, pairing: cable::Pairing) {
        self.clear_link_outcome();
        request(
            &self.cmds,
            &self.shared,
            Cmd::BeginCable(player, transport, pairing),
        );
    }

    pub fn begin_room_host(
        &self,
        joiners: Vec<(u8, Box<dyn LinkChannel>)>,
        pairing: cable::Pairing,
    ) {
        self.clear_link_outcome();
        request(
            &self.cmds,
            &self.shared,
            Cmd::BeginRoomHost(joiners, pairing),
        );
    }

    pub fn begin_room_client(
        &self,
        seat: u8,
        capacity: u8,
        pairing: cable::Pairing,
        transport: Box<dyn LinkChannel>,
    ) {
        self.clear_link_outcome();
        self.begin_room_client_at(seat, capacity, pairing, transport, 0);
    }

    /// A late joiner starts at the frame announced by the host.
    pub fn begin_room_client_at(
        &self,
        seat: u8,
        capacity: u8,
        pairing: cable::Pairing,
        transport: Box<dyn LinkChannel>,
        frame: u64,
    ) {
        request(
            &self.cmds,
            &self.shared,
            Cmd::BeginRoomClient {
                seat,
                capacity,
                pairing,
                transport,
                frame,
            },
        );
    }

    /// Add a late seat to a running host room.  Returns the host frame at
    /// which the new seat must start.
    pub fn add_room_seat(
        &self,
        seat: u8,
        transport: Box<dyn LinkChannel>,
    ) -> Option<Result<u64, String>> {
        let (tx, rx) = channel();
        if !request(
            &self.cmds,
            &self.shared,
            Cmd::RoomAddSeat {
                seat,
                transport,
                reply: tx,
            },
        ) {
            return None;
        }
        answer(rx, "room seat")
    }

    /// Send one session-level packet (the room roster) to every room seat.
    /// Fire-and-forget: nothing is awaited and a miss is fixed by the next
    /// roster change, so the host's frame loop never stalls on it.
    pub fn broadcast_room(&self, packet: &[u8]) {
        request(
            &self.cmds,
            &self.shared,
            Cmd::RoomBroadcast(packet.to_vec()),
        );
    }

    /// Close the cable/room, waiting (briefly) for the worker to say goodbye on
    /// the wires first.  The session takes the radio down right after this
    /// returns, and a goodbye that is still in the socket's queue when the
    /// radio goes would never reach the joiners.
    pub fn end_link(&self) {
        let (tx, rx) = channel();
        if !request(&self.cmds, &self.shared, Cmd::EndLink(Some(tx))) {
            return;
        }
        // A worker busy with a large unserialize can be late; the goodbye is
        // small, so a short bound is enough and a missed ack must not wedge the
        // caller (the room watchdog is the backstop).
        let _ = rx.recv_timeout(Duration::from_millis(400));
    }

    pub fn enable_four_player(&self, on: bool) {
        request(&self.cmds, &self.shared, Cmd::FourPlayer(on));
    }

    pub fn set_cheats(&self, codes: Vec<String>) { request(&self.cmds, &self.shared, Cmd::Cheats(codes)); }

    pub fn set_option(&self, key: &str, value: &str) {
        request(
            &self.cmds,
            &self.shared,
            Cmd::SetOption(key.to_owned(), value.to_owned()),
        );
    }

    pub fn set_driven(&self, driven: bool) {
        self.shared.driven.store(driven, Ordering::Relaxed);
        self.shared.clocked.notify_all();
    }

    /// The save-state signature this end last recorded, with its cable frame.
    pub fn state_sig(&self) -> Option<(u64, u64)> {
        let frame = self.shared.sig_frame.load(Ordering::Relaxed);
        let value = self.shared.sig_value.load(Ordering::Relaxed);
        (frame != 0 && value != 0).then_some((frame, value))
    }

    /// Turn the lockstep watchdog on while a two-machine link runs: it logs a
    /// video/state signature every two seconds so the two ends' logs can be
    /// diffed for a divergence.
    pub fn set_link_probe(&self, on: bool) {
        self.shared.link_probe.store(on, Ordering::Relaxed);
    }

    /// Allow or forbid state-signature packets for the active link.  Only
    /// single-machine/arcade sessions with a deterministic core turn this on.
    pub fn set_link_state_sig(&self, on: bool) {
        self.shared.link_state_sig.store(on, Ordering::Relaxed);
    }

    pub fn locked(&self) -> bool {
        self.shared.locked.load(Ordering::Acquire)
    }

    pub fn tick(&self, present: Duration) {
        self.shared
            .present_ns
            .store(present.as_nanos() as u64, Ordering::Relaxed);
        let mut clock = self.shared.clock.lock().unwrap_or_else(|e| e.into_inner());
        clock.tick += 1;
        self.shared.clocked.notify_all();
    }

    pub fn wait_frame(&self, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        let mut clock = self.shared.clock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let will_lock = !self.shared.stop.load(Ordering::Relaxed)
                && self.state() == CoreState::Ready
                && self.shared.driven.load(Ordering::Relaxed)
                && Speed::from_u8(self.shared.speed.load(Ordering::Acquire)) == Speed::Normal
                && !self.shared.rewind.load(Ordering::Relaxed)
                && !self.shared.has_wire.load(Ordering::Relaxed);
            if !self.locked() && !will_lock {
                return false;
            }
            if clock.done >= clock.tick {
                return true;
            }
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return false;
            };
            clock = match self.shared.clocked.wait_timeout(clock, left) {
                Ok((c, _)) => c,
                Err(e) => e.into_inner().0,
            };
        }
    }

    /// Feed the input mask of one libretro controller port: 0 = P1 .. 3 = P4.
    ///
    /// A port the core does not have is ignored rather than panicking: the
    /// session may route more controllers than the core has ports to take.
    /// The latency trace only ever follows P1, which is the player the on-screen
    /// timing is measured for.
    pub fn set_input_port(&self, port: usize, mask: ButtonMask) {
        let Some(slot) = self.shared.input.get(port) else {
            return;
        };
        let before = slot.swap(mask.0, Ordering::Relaxed);
        if port == 0 {
            crate::latency::applied(before, mask.0);
        }
    }

    /// The mask last written for one controller port.  A port the core does not
    /// have reads as "nothing pressed".
    pub fn input_port(&self, port: usize) -> ButtonMask {
        ButtonMask(
            self.shared
                .input
                .get(port)
                .map_or(0, |slot| slot.load(Ordering::Relaxed)),
        )
    }

    /// Set one controller port's analog stick.  Out-of-range ports are ignored.
    pub fn set_stick_port(&self, port: usize, stick: Stick) {
        let Some(axis) = self.shared.stick.get(port) else {
            return;
        };
        axis[0].store(i32::from(stick.x), Ordering::Relaxed);
        axis[1].store(i32::from(stick.y), Ordering::Relaxed);
        axis[2].store(i32::from(stick.rx), Ordering::Relaxed);
        axis[3].store(i32::from(stick.ry), Ordering::Relaxed);
    }

    /// The analog stick last written for one port; missing ports are centred.
    pub fn stick_port(&self, port: usize) -> Stick {
        self.shared.stick.get(port).map_or(Stick::ZERO, |axis| Stick {
            x: axis[0].load(Ordering::Relaxed) as i16,
            y: axis[1].load(Ordering::Relaxed) as i16,
            rx: axis[2].load(Ordering::Relaxed) as i16,
            ry: axis[3].load(Ordering::Relaxed) as i16,
        })
    }

    /// P1 shorthand for the single-controller callers.
    pub fn set_input(&self, mask: ButtonMask) {
        self.set_input_port(0, mask);
    }

    /// P1 shorthand for the single-controller callers.
    pub fn input(&self) -> ButtonMask {
        self.input_port(0)
    }

    pub fn latest_frame(&self) -> Option<FrameRef> {
        self.frames.latest()
    }

    /// 核心真正交出来的画面尺寸；`None` 表示还没有帧。
    ///
    /// 机种画布可能比它大（街机的 512×256 画布装 320×224 的板子），多出来的
    /// 是 wrapper 补的黑边，铺屏时要按这个尺寸裁掉。
    pub fn video_size(&self) -> Option<(u32, u32)> {
        let w = self.shared.video_w.load(Ordering::Relaxed);
        let h = self.shared.video_h.load(Ordering::Relaxed);
        (w > 0 && h > 0).then_some((w, h))
    }

    pub fn set_speed(&self, speed: Speed) {
        let prev = self.shared.speed.swap(speed as u8, Ordering::Release);
        if prev == Speed::Paused as u8 && speed != Speed::Paused {
            let _clock = self.shared.clock.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.clocked.notify_all();
        }
    }

    pub fn has_published(&self) -> bool {
        self.shared.published.load(Ordering::Relaxed) > 0
    }

    pub fn frame_ready(&self) -> bool {
        self.frames.is_ready()
    }

    pub fn frames_taken(&self) -> u64 {
        self.frames.taken()
    }

    pub fn published_count(&self) -> u64 {
        self.shared.published.load(Ordering::Relaxed)
    }

    pub fn observed_speed(&self) -> Speed {
        Speed::from_u8(self.shared.observed.load(Ordering::Acquire))
    }

    pub fn set_volume(&self, level: u8) {
        self.shared.volume.store(level.min(100), Ordering::Relaxed);
    }

    pub fn set_fast_steps(&self, steps: u32) {
        self.shared
            .fast_steps
            .store(steps.clamp(1, FAST_STEPS_MAX), Ordering::Relaxed);
    }

    pub fn fast_steps(&self) -> u32 {
        self.shared.fast_steps.load(Ordering::Relaxed)
    }

    pub fn set_ff_sound(&self, on: bool) {
        self.shared.ff_sound.store(on, Ordering::Relaxed);
    }

    pub fn ff_sound(&self) -> bool {
        self.shared.ff_sound.load(Ordering::Relaxed)
    }

    pub fn set_rewinding(&self, on: bool) {
        self.shared.rewind.store(on, Ordering::Relaxed);
    }

    pub fn set_turbo(&self, on: bool) {
        self.shared.turbo.store(on, Ordering::Relaxed);
    }

    /// MD has real X/Y buttons; the FC/SFC turbo remap would otherwise erase
    /// them before the core (and the link peer) ever sees them.
    pub fn set_direct_xy(&self, on: bool) {
        self.shared.direct_xy.store(on, Ordering::Relaxed);
    }

    /// Whether X/Y reach the core as themselves instead of the turbo keys.
    /// Exposed for tests and diagnostics.
    pub fn direct_xy(&self) -> bool {
        self.shared.direct_xy.load(Ordering::Relaxed)
    }

    pub fn set_rewind_recording(&self, on: bool) {
        self.shared.recording.store(on, Ordering::Relaxed);
    }

    pub fn rewind_fill(&self) -> u8 {
        self.shared.rewind_fill.load(Ordering::Relaxed)
    }

    pub fn state(&self) -> CoreState {
        match self.shared.state.load(Ordering::Acquire) {
            0 => CoreState::Loading,
            1 => CoreState::Ready,
            _ => CoreState::Failed,
        }
    }

    pub fn request_state(&self) -> Receiver<Vec<u8>> {
        let (tx, rx) = channel();
        request(&self.cmds, &self.shared, Cmd::Save(tx));
        rx
    }

    pub fn request_load(&self, state: Vec<u8>) {
        request(&self.cmds, &self.shared, Cmd::Load(state));
    }

    /// The DIP switch layout the core reported at load, if it asked.
    pub fn dip_layout(&self) -> Option<String> {
        self.shared
            .dip_layout
            .lock()
            .ok()
            .and_then(|layout| layout.clone())
    }

    /// The rotation the core asked for at load, if it asked at all.
    ///
    /// `None` (the core never asked) is not the same as `Some(0)` (it asked for
    /// no turn): a board whose DAT says vertical still honours that while the
    /// core is silent, but a core that explicitly says 0 wins.
    pub fn rotation(&self) -> Option<u32> {
        match self.shared.rotation.load(Ordering::Acquire) {
            NO_ROTATION_ASKED => None,
            asked => Some(asked),
        }
    }

    pub fn snapshot(&self) -> EmuSnapshot {
        EmuSnapshot {
            cmds: self.cmds.clone(),
            shared: self.shared.clone(),
        }
    }
}

#[derive(Clone)]
pub struct EmuSnapshot {
    cmds: Sender<Cmd>,
    shared: Arc<Shared>,
}

impl Snapshot for EmuSnapshot {
    fn state(&self) -> Option<Vec<u8>> {
        let (tx, rx) = channel();
        request(&self.cmds, &self.shared, Cmd::Save(tx)).then_some(())?;
        answer(rx, "state")
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        let (tx, rx) = channel();
        request(&self.cmds, &self.shared, Cmd::Sav(tx)).then_some(())?;
        answer(rx, "save ram").flatten()
    }

    fn thumb(&self) -> Option<Vec<u8>> {
        let (tx, rx) = channel();
        request(&self.cmds, &self.shared, Cmd::Thumb(tx)).then_some(())?;
        answer(rx, "thumbnail").flatten()
    }

    fn load(&self, state: Vec<u8>) {
        request(&self.cmds, &self.shared, Cmd::Load(state));
    }

    fn resume_trusted(&self) -> bool {
        !self.shared.resume_refused.load(Ordering::Acquire)
    }

    fn save_ram_trusted(&self) -> bool {
        !self.shared.sav_refused.load(Ordering::Acquire)
    }
}

fn answer<T>(rx: Receiver<T>, what: &str) -> Option<T> {
    match rx.recv_timeout(ANSWER_WAIT) {
        Ok(v) => Some(v),
        Err(RecvTimeoutError::Timeout) => {
            eprintln!(
                "slot: emu: no {what} after {} s, the core is not answering",
                ANSWER_WAIT.as_secs()
            );
            None
        }
        Err(RecvTimeoutError::Disconnected) => None,
    }
}

fn clear_link_outcome(shared: &Shared) {
    shared.link_lost.store(false, Ordering::Relaxed);
    shared.peer_ended.store(false, Ordering::Relaxed);
    shared.bios_mismatch.store(false, Ordering::Relaxed);
    shared.link_resync.store(false, Ordering::Relaxed);
}

fn request(cmds: &Sender<Cmd>, shared: &Shared, cmd: Cmd) -> bool {
    if cmds.send(cmd).is_err() {
        return false;
    }
    shared.requested.store(true, Ordering::Release);
    let _clock = shared.clock.lock().unwrap_or_else(|e| e.into_inner());
    shared.clocked.notify_all();
    true
}

enum Wait {
    Tick(u64),
    Request,
    Late,
}

impl Drop for EmuHandle {
    fn drop(&mut self) {
        eprintln!("slot: emu: stopping at {:.1} ms", crate::boot_time::ms());
        self.shared.stop.store(true, Ordering::Relaxed);
        {
            let _clock = self.shared.clock.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.clocked.notify_all();
        }
        if let Some(join) = self.join.take() {
            let deadline = Instant::now() + STOP_WAIT;
            while !join.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if !join.is_finished() {
                eprintln!(
                    "slot: emu: the core has not stopped after {} s",
                    STOP_WAIT.as_secs()
                );
                #[cfg(feature = "device")]
                unsafe {
                    libc::_exit(75)
                };
            }
            let _ = join.join();
        }
        eprintln!("slot: emu: stopped at {:.1} ms", crate::boot_time::ms());
    }
}

struct Worker {
    frames: Arc<Frames>,
    shared: Arc<Shared>,
    cmds: Receiver<Cmd>,
    player: Option<u8>,
}

/// The libretro core + worker state seen through LinkPlay's [`Host`] boundary
/// while a pair [`LockstepEngine`] drives the cable.
struct WorkerHost<'a> {
    core: &'a mut dyn RetroCore,
    shared: &'a Shared,
    input: ButtonMask,
    player: u8,
    pairing: cable::Pairing,
    cheevos: Option<&'a mut CheevoRuntime>,
}

impl Host for WorkerHost<'_> {
    fn frame(&self) -> u64 {
        self.shared.linked.load(Ordering::Relaxed)
    }

    fn poll_input(&mut self) -> [ButtonMask; 4] {
        let mut pads = [ButtonMask::default(); 4];
        let local = usize::from(self.player);
        if local < pads.len() {
            pads[local] = self.input;
        }
        pads
    }

    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        match self.core.serialize() {
            Ok(state) => {
                eprintln!("slot: cable: sending {} bytes of state", state.len());
                Ok(state)
            }
            Err(error) => {
                eprintln!("slot: cable: the core would not serialize: {error}");
                Err(HostError::SaveState(error.to_string()))
            }
        }
    }

    fn load_state(&mut self, state: &[u8]) -> Result<(), HostError> {
        match self.pairing {
            cable::Pairing::PairedGba => {
                let own = self.core.serialize().unwrap_or_default();
                if !link_state::same_bios(state, &own) {
                    eprintln!("slot: cable: the host runs another GBA BIOS");
                    self.shared.bios_mismatch.store(true, Ordering::Relaxed);
                    return Err(HostError::LoadState(
                        "the host runs another GBA BIOS".into(),
                    ));
                }
                match self.core.unserialize(state) {
                    Ok(()) => {
                        if let Some(cheevos) = self.cheevos.as_deref_mut() {
                            cheevos.reset();
                        }
                        eprintln!(
                            "slot: cable: restored {} bytes, running the host's game",
                            state.len()
                        );
                        Ok(())
                    }
                    Err(error) => {
                        eprintln!("slot: cable: the state would not decode: {error}");
                        Err(HostError::LoadState(error.to_string()))
                    }
                }
            }
            cable::Pairing::SingleMachine(_) => {
                if self.shared.hello_watch.mismatch() {
                    // Do not touch the core with another game's state.  The
                    // engine still finishes its handshake tick (so our HELLO
                    // reaches the peer) and the worker drops the wire on the
                    // mismatch step right after this tick.
                    return Ok(());
                }
                match self.core.unserialize(state) {
                    Ok(()) => {
                        if let Some(cheevos) = self.cheevos.as_deref_mut() {
                            cheevos.reset();
                        }
                        eprintln!(
                            "slot: cable: restored {} bytes, running the host's game",
                            state.len()
                        );
                        Ok(())
                    }
                    Err(error) => {
                        eprintln!("slot: cable: the state would not decode: {error}");
                        Err(HostError::LoadState(error.to_string()))
                    }
                }
            }
        }
    }

    fn save_ram(&mut self) -> Option<Vec<u8>> {
        self.core.save_ram()
    }

    fn load_save_ram(&mut self, save: &[u8]) -> Result<(), HostError> {
        if self.shared.hello_watch.mismatch() {
            return Ok(());
        }
        // The old cable handed the RAM to the core and kept going even when the
        // core refused it; only the log records the refusal.
        if let Err(error) = self.core.load_save_ram(save) {
            eprintln!("slot: cable: the save was refused: {error}");
        }
        Ok(())
    }

    fn on_event(&mut self, _event: &linkplay::engine::Event) {}
}

/// The libretro core + worker state seen through LinkPlay's [`Host`] boundary
/// while a [`RoomEngine`] drives a four-pad room.
struct RoomWorkerHost<'a> {
    core: &'a mut dyn RetroCore,
    shared: &'a Shared,
    input: ButtonMask,
    frame: u64,
    /// Set when the room reported a lost seat during this tick.
    seat_lost: Option<u8>,
}

impl Host for RoomWorkerHost<'_> {
    fn frame(&self) -> u64 {
        self.frame
    }

    fn poll_input(&mut self) -> [ButtonMask; 4] {
        // The room reads the local mask from seat 0 for host and joiner alike;
        // the room itself puts the other seats on the wire.
        [
            self.input,
            ButtonMask::default(),
            ButtonMask::default(),
            ButtonMask::default(),
        ]
    }

    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        self.core
            .serialize()
            .map_err(|error| HostError::SaveState(error.to_string()))
    }

    fn load_state(&mut self, state: &[u8]) -> Result<(), HostError> {
        // A refused state makes `FrameCore::restore_state` answer false, which
        // ends the joiner room with `Failed` (just like the old CoreAdapter).
        self.core
            .unserialize(state)
            .map_err(|error| HostError::LoadState(error.to_string()))
    }

    fn save_ram(&mut self) -> Option<Vec<u8>> {
        self.core.save_ram()
    }

    fn load_save_ram(&mut self, save: &[u8]) -> Result<(), HostError> {
        self.core
            .load_save_ram(save)
            .map_err(|error| HostError::LoadState(error.to_string()))
    }

    fn on_event(&mut self, event: &linkplay::engine::Event) {
        if let linkplay::engine::Event::SeatLeft { seat, .. } = event {
            self.seat_lost = Some(*seat);
            self.shared
                .room_seat_lost
                .store(*seat + 1, Ordering::Relaxed);
        }
    }
}

impl Worker {
    /// Every controller port's mask for the frame about to run.
    fn pads(&self) -> [ButtonMask; INPUT_PORTS] {
        std::array::from_fn(|port| ButtonMask(self.shared.input[port].load(Ordering::Relaxed)))
    }

    /// Every controller port's analog stick for the frame about to run.
    fn sticks(&self) -> [Stick; INPUT_PORTS] {
        std::array::from_fn(|port| Stick {
            x: self.shared.stick[port][0].load(Ordering::Relaxed) as i16,
            y: self.shared.stick[port][1].load(Ordering::Relaxed) as i16,
            rx: self.shared.stick[port][2].load(Ordering::Relaxed) as i16,
            ry: self.shared.stick[port][3].load(Ordering::Relaxed) as i16,
        })
    }

    fn for_core(&self, state: Vec<u8>) -> Vec<u8> {
        match self.player {
            Some(_) if !link_state::is_pair(&state) => link_state::pair(&state),
            _ => state,
        }
    }

    fn for_card(&self, state: Vec<u8>) -> Vec<u8> {
        self.player
            .and_then(|p| link_state::local(&state, p))
            .unwrap_or(state)
    }

    /// Tick the pair engine once and hand its non-lockstep traffic to the
    /// session shared slots.  Returns the engine step and whether the peer
    /// turned out to be a different single-machine game (the caller drops the
    /// engine/wire like the old `drop_link` path).
    fn tick_cable(
        &self,
        engine: &mut LockstepEngine,
        core: &mut dyn RetroCore,
        cheevos: &mut Option<CheevoRuntime>,
        sig_history: &mut linkplay::session::sig::SigHistory,
        input: ButtonMask,
    ) -> (Step, bool) {
        let player = engine.player();
        let pairing = engine.pairing();
        let step = {
            let mut host = WorkerHost {
                core,
                shared: &self.shared,
                input,
                player,
                pairing,
                cheevos: cheevos.as_mut(),
            };
            engine.tick(&mut host)
        };
        for frame in engine.take_session_frames() {
            use linkplay::session::sig::EngineFrame;
            match linkplay::session::sig::classify_engine_frame(&frame) {
                EngineFrame::Resync => {
                    self.shared.link_resync.store(true, Ordering::Relaxed);
                }
                EngineFrame::Sig { at, peer } => {
                    if self.shared.link_state_sig.load(Ordering::Relaxed) {
                        if let Some(ours) = sig_history.conflict(at, peer) {
                            crate::link_log::warn(format!(
                                "link: desync at frame {at}: ours={ours:016x} peer={peer:016x}"
                            ));
                            self.shared.link_resync.store(true, Ordering::Relaxed);
                        }
                    }
                }
                EngineFrame::Control => {
                    self.shared
                        .controls
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .push(frame);
                }
                EngineFrame::Other => {}
            }
        }
        let mut mismatch = false;
        if let cable::Pairing::SingleMachine(mine) = pairing {
            if let Some(peer) = engine.peer_hello() {
                if self.shared.hello_watch.observe_peer(&mine, &peer) {
                    eprintln!(
                        "slot: cable: the peer is another game \
                         (platform {} core {} rom {})",
                        peer.platform,
                        peer.core,
                        crate::rom_id::digest_hex(&peer.rom)
                    );
                    mismatch = true;
                }
            }
        }
        self.shared
            .link_armed
            .store(engine.armed(), Ordering::Relaxed);
        if let Step::Ended(reason) = &step {
            let closed = engine.wire_is_closed();
            let peer_ended = engine.wire_peer_ended();
            match *reason {
                EndReason::PeerLeft => {
                    if closed {
                        self.shared.link_lost.store(true, Ordering::Relaxed);
                    }
                    if peer_ended || !closed {
                        self.shared.peer_ended.store(true, Ordering::Relaxed);
                    }
                }
                EndReason::Lost => {
                    self.shared.link_lost.store(true, Ordering::Relaxed);
                }
                EndReason::Error | EndReason::RoomClosed => {
                    if !self.shared.bios_mismatch.load(Ordering::Relaxed)
                        && !self.shared.hello_watch.mismatch()
                    {
                        self.shared.link_lost.store(true, Ordering::Relaxed);
                    }
                }
                EndReason::Left => {}
            }
        }
        (step, mismatch)
    }

    fn run(
        self,
        mut core: Box<dyn RetroCore>,
        rom: PathBuf,
        ring: Arc<Ring>,
        sav: Option<Vec<u8>>,
        resume: Option<Vec<u8>>,
        link: Link,
        cheevos: Option<Vec<crate::cheevos::Rule>>,
    ) {
        #[cfg(windows)]
        let _timer = timer::Resolution::new();
        eprintln!(
            "slot: emu: loading {} at {:.1} ms",
            rom.display(),
            crate::boot_time::ms()
        );
        if let Err(e) = core.load(&rom) {
            eprintln!("slot: {e}");
            self.shared
                .state
                .store(CoreState::Failed as u8, Ordering::Release);
            return;
        }
        // Diagnostic only: isolates ROM/core loading from save-state restore
        // when measuring Fast-Resume. Buffered in boot_time's in-memory marks;
        // no formatting or extra SD writes happen here before the first frame.
        crate::boot_time::mark("emu core loaded");
        // A TATE board names its turn while loading.  Keep the fact that the
        // core never asked (sentinel) apart from "asked for no turn".
        if let Some(rotation) = core.rotation() {
            eprintln!("slot: core: rotation {rotation}");
            self.shared.rotation.store(rotation, Ordering::Release);
        }
        // Cores with DIP switches answer the layout question while loading.
        if let Some(layout) = core.dip_layout() {
            eprintln!("slot: core: dip switches {layout}");
            if let Ok(mut slot) = self.shared.dip_layout.lock() {
                *slot = Some(layout);
            }
        }
        if let Some(sav) = sav {
            eprintln!(
                "slot: emu: save ram, {} bytes, at {:.1} ms",
                sav.len(),
                crate::boot_time::ms()
            );
            if let Err(e) = core.load_save_ram(&sav) {
                eprintln!("slot: save ram: {e}");
                self.shared.sav_refused.store(true, Ordering::Release);
            }
        }
        crate::boot_time::mark("emu save restored");
        if let Some(resume) = resume {
            eprintln!(
                "slot: emu: resume state, {} bytes, at {:.1} ms",
                resume.len(),
                crate::boot_time::ms()
            );
            // P2: achievement runtime reset point (boot resume state).
            if let Err(e) = core.unserialize(&self.for_core(resume)) {
                eprintln!("slot: resume: {e}");
                self.shared.resume_refused.store(true, Ordering::Release);
            }
        }
        crate::boot_time::mark("emu resume restored");
        let av = core.av_info();
        let device_hz = match ring.sample_rate() {
            0 => av.sample_rate,
            hz => hz as f64,
        };
        let core_hz = match av.fps {
            fps if fps > 0.0 => av.sample_rate / (fps * PRESENT.as_secs_f64()),
            _ => av.sample_rate,
        };
        let mut resampler = Resampler::new(core_hz, device_hz);
        ring.clear_faults();
        self.shared
            .state
            .store(CoreState::Ready as u8, Ordering::Release);
        eprintln!("slot: emu: ready at {:.1} ms", crate::boot_time::ms());

        let mut out = Vec::new();
        let mut gated = (false, false);
        let rewind = RewindThread::spawn(REWIND_BYTES);
        let mut since_snapshot = 0;
        let mut cost = FrameCost::seed();
        let mut post_cost = PRESENT - FAST_TARGET;
        let mut fast_span: Option<(Instant, Duration)> = None;
        let mut deadline = Instant::now();
        let mut served = 0u64;
        let mut ticked = false;
        let mut paced = 0u64;
        let mut scale = 0.0f64;
        let mut rate = TickRate::new(Instant::now(), 0);
        let mut stalled = false;
        let mut turbo_frame = 0u32;
        let mut transport: Option<Box<dyn LinkChannel>> = None;
        let mut cable: Option<LockstepEngine> = None;
        let mut room: Option<RoomEngine> = None;
        let mut room_armed = false;
        // When the room last reported `Waiting` on a step. The room refuses
        // to step until every seat is primed and ready; if that never
        // happens (a frame lost during assembly, a peer stuck on its menu)
        // the old code waited forever with both screens frozen.
        let mut room_watch = linkplay::session::watchdog::RoomWaitWatchdog::new();
        let mut cable_presents = 0u32;
        let mut cable_stalls = 0u32;
        let mut cable_waits = 0u32;
        let mut cable_said = Instant::now();
        let mut cable_core = Duration::ZERO;
        let mut cable_wait = Duration::ZERO;
        // A frame the engine produced on a handshake tick before the current
        // present could run it (paused handshake, speed pause): it is executed
        // on the first frame slot instead of being dropped.
        let mut frame_gate = linkplay::session::frame_gate::FrameGate::new();
        // Watchdog for an unarmed pair whose engine is still waiting for the
        // peer's state/ready (the engine only counts stalls after arming).
        let mut pair_watch = linkplay::session::watchdog::PairWatchdog::new(Instant::now());
        // The last few state signatures we sent, so a peer's signature for the
        // same frame can be compared after it arrives.
        let mut sig_history = linkplay::session::sig::SigHistory::new();
        let mut probe_bucket = u64::MAX;
        let mut ff = (0u32, 0u32, Duration::ZERO, Instant::now());
        let mut cheevos = cheevos.and_then(CheevoRuntime::new);
        while !self.shared.stop.load(Ordering::Relaxed) {
            // Requests are satisfied by draining the queue below. Clear the
            // wake flag first so a paused free-running worker (driven == false)
            // cannot keep seeing a stale request and spin without sleeping.
            self.shared.requested.store(false, Ordering::Release);
            for cmd in self.cmds.try_iter() {
                self.apply(cmd, core.as_mut(), &mut transport, &mut cable, &mut room, &link);
            }
            let cable_epoch_now = self.shared.cable_epoch.load(Ordering::Relaxed);
            frame_gate.sync_session(cable.is_some(), cable_epoch_now);
            // How far a save-state hand-over has got: bytes the host's socket
            // actually wrote, or chunks the joiner's cable accepted.  The
            // session samples this instead of a fixed clock, so a slow (but
            // moving) 1 MB GBA hand-over is not mistaken for a dead pair.
            let state_progress = transport
                .as_ref()
                .map(|wire| wire.state_bytes_out())
                .unwrap_or(0)
                .max(
                    cable
                        .as_ref()
                        .map(|engine| {
                            engine
                                .state_bytes_in()
                                .max(engine.wire_state_bytes_out())
                        })
                        .unwrap_or(0),
                );
            self.shared
                .link_state_progress
                .store(state_progress, Ordering::Relaxed);
            self.shared.link_frames_in.store(
                cable
                    .as_ref()
                    .map(|engine| engine.frames_in())
                    .unwrap_or(0),
                Ordering::Relaxed,
            );
            // A command may have started or stopped the room runtime on this
            // very iteration; a stale wait timer must not make the next
            // `Waiting` look overdue.
            if room.is_none() {
                room_watch.clear();
            }
            if self.shared.cheevos_reset.swap(false, Ordering::Relaxed) {
                if let Some(cheevos) = cheevos.as_mut() {
                    cheevos.reset();
                }
            }
            // Session-level room traffic: names a joiner sent to the host, and
            // the roster the host sent to a joiner.  The room runtime owns the
            // transports, so it surfaces them here and the session polls the
            // shared slots.  Nothing is answered.
            if let Some(engine) = room.as_mut() {
                let names = engine.take_names();
                if !names.is_empty() {
                    self.shared
                        .room_names
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .extend(names);
                }
                if let Some(packet) = engine.take_roster() {
                    *self
                        .shared
                        .room_roster
                        .lock()
                        .unwrap_or_else(|error| error.into_inner()) = Some(packet);
                }
            }

            let mut drop_link = false;
            if let Some(room) = room.as_ref() {
                self.shared
                    .link_armed
                    .store(room.armed(), Ordering::Relaxed);
            } else if let Some(engine) = cable.as_ref() {
                // The session holds its handshake pause until both ends say
                // they have each other's state.
                self.shared
                    .link_armed
                    .store(engine.armed(), Ordering::Relaxed);
            }
            if room.is_none() {
                let mut cable_mismatch = false;
                if let Some(engine) = cable.as_mut() {
                    // Keep the old transport-close/peer-ended observation: the
                    // engine sees the same wire flags on its next tick.
                    if engine.wire_peer_ended() {
                        self.shared.peer_ended.store(true, Ordering::Relaxed);
                    }
                    if engine.wire_is_closed() {
                        self.shared.link_lost.store(true, Ordering::Relaxed);
                    }
                    let ended = engine.status().phase == Phase::Ended;
                    // Advance the handshake before the frame section; once armed
                    // the engine is only ticked in a frame slot so pauses do not
                    // burn its stall budget.
                    if !ended && !engine.armed() && frame_gate.idle_for_handshake() {
                        let input = ButtonMask(self.shared.input[0].load(Ordering::Relaxed));
                        let (step, mismatch) = self.tick_cable(
                            engine,
                            core.as_mut(),
                            &mut cheevos,
                            &mut sig_history,
                            input,
                        );
                        if mismatch {
                            cable_mismatch = true;
                        }
                        match step {
                            Step::RunFrame(input) => frame_gate.stage(input),
                            Step::Paused(PauseReason::Resync { from_frame }) => {
                                self.shared.link_resync.store(true, Ordering::Relaxed);
                                crate::link_log::warn(format!(
                                    "cable: no peer masks for {} frames at frame {from_frame}; asking both ends to re-arm",
                                    engine.stalled()
                                ));
                            }
                            Step::Paused(_) | Step::Ended(_) | Step::Waiting(_) => {}
                        }
                        self.shared
                            .link_armed
                            .store(engine.armed(), Ordering::Relaxed);
                    }
                    if !ended && !engine.armed() {
                        let epoch = self.shared.cable_epoch.load(Ordering::Relaxed);
                        let progress = engine
                            .state_bytes_in()
                            .wrapping_add(engine.wire_state_bytes_out())
                            .wrapping_add(engine.frames_in())
                            .wrapping_add(u64::from(engine.peer_hello().is_some()));
                        pair_watch.observe(Instant::now(), epoch, progress);
                        let may_run = match engine.pairing() {
                            cable::Pairing::PairedGba => true,
                            cable::Pairing::SingleMachine(mine) => engine
                                .peer_hello()
                                .is_some_and(|peer| mine.agrees(&peer)),
                        };
                        if may_run
                            && self.speed() != Speed::Paused
                            && pair_watch.idle_for(Instant::now()) >= PRESENT * cable::QUIET_FRAMES
                        {
                            if !self.shared.link_lost.load(Ordering::Relaxed) {
                                crate::link_log::warn(format!(
                                    "cable: no peer progress for {} frames at frame {}; calling the pair lost",
                                    cable::QUIET_FRAMES,
                                    engine.frame()
                                ));
                            }
                            self.shared.link_lost.store(true, Ordering::Relaxed);
                        }
                    }
                }
                if cable_mismatch {
                    drop_link = true;
                }
            }
            if let Some(t) = transport.as_mut() {
                // Engine traffic runs through the engine's wire; this slot is
                // only the netpacket session or a wire handed back after detach.
                if cable.is_none() {
                    drain_transport(t.as_mut(), &link, MAX_LINK_PACKETS_PER_PRESENT);
                }
                if t.peer_ended() {
                    self.shared.peer_ended.store(true, Ordering::Relaxed);
                }
                if t.is_closed() {
                    self.shared.link_lost.store(true, Ordering::Relaxed);
                }
            }
            if drop_link {
                // Hand the transport back rather than half-running a link: the
                // app sees the flag and ends the session properly.  A peer
                // mismatch dropped its wire too, like the old drop_link.
                cable = None;
                transport = None;
                self.shared.link_armed.store(false, Ordering::Relaxed);
            }
            core.pump_link();
            flush_outbound(&mut transport, &link);
            // Cached for the session's probe: two atomic stores a frame is
            // cheaper than the session asking through a channel.
            let stats = link.stats();
            self.shared.link_rx.store(stats.rx_bytes, Ordering::Relaxed);
            self.shared.link_tx.store(stats.tx_bytes, Ordering::Relaxed);
            self.shared
                .link_rx_packets
                .store(stats.rx_packets, Ordering::Relaxed);
            self.shared
                .link_tx_packets
                .store(stats.tx_packets, Ordering::Relaxed);
            self.shared
                .link_active
                .store(stats.active, Ordering::Relaxed);

            let speed = self.speed();
            self.shared.observed.store(speed as u8, Ordering::Release);
            let ff_sound = self.shared.ff_sound.load(Ordering::Relaxed);
            let rewinding = speed != Speed::Paused && self.shared.rewind.load(Ordering::Relaxed);
            let gate = (
                speed == Speed::Fast && !ff_sound,
                speed == Speed::Paused || rewinding,
            );
            if gate != gated {
                ring.set_muted(gate.0);
                ring.set_idle(gate.1);
                gated = gate;
            }
            self.shared
                .has_wire
                .store(transport.is_some() || cable.is_some(), Ordering::Relaxed);
            let lock = self.shared.driven.load(Ordering::Relaxed)
                && speed == Speed::Normal
                && !rewinding
                && transport.is_none()
                && cable.is_none();
            if lock != self.shared.locked.load(Ordering::Relaxed) {
                self.shared.locked.store(lock, Ordering::Release);
                deadline = Instant::now();
                rate.restart(deadline, self.current_tick());
                self.shared.clocked.notify_all();
            }
            let pads = self.pads();
            let sticks = self.sticks();
            // P1 stays the player the latency trace measures, and the player
            // the two-machine cable samples.
            let input = pads[0];
            crate::latency::emu_frame(input.0);
            let mut span = 1u32;
            let mut rewind_cost = Duration::ZERO;
            let ceiling = match speed {
                Speed::Paused => 0,
                Speed::Normal if lock && !ticked => 0,
                Speed::Normal => 1,
                Speed::Fast => self.shared.fast_steps.load(Ordering::Relaxed),
            };
            // A paused or rewinding pass never consults the room runtime;
            // the watchdog must not age while nobody is waiting on a step.
            if rewinding || ceiling == 0 {
                room_watch.clear();
            }
            if rewinding {
                if let Some(state) = rewind.pop() {
                    // P2: achievement runtime reset point (rewind).
                    if let Some(cheevos) = cheevos.as_mut() {
                        cheevos.reset();
                    }
                    if let Err(e) = core.unserialize(&state) {
                        eprintln!("slot: rewind: {e}");
                    }
                    core.set_frame_skip(false);
                    // Rewind rebuilds the picture, not the input: every port is
                    // idle for this one frame, as P1 always was.
                    core.run_frame_pads([ButtonMask::default(); INPUT_PORTS]);
                    self.publish(&*core, core.video_xrgb8888());
                }
                self.shared
                    .rewind_fill
                    .store(rewind.fill(), Ordering::Relaxed);
                let _ = core.take_audio();
            } else if ceiling > 0 {
                let mut room_waiting = false;
                let one = FAST_TARGET.saturating_sub(post_cost);
                if speed == Speed::Fast {
                    span = cost.span(one, ceiling);
                }
                let ceiling = ceiling * span;
                let budget = one + PRESENT * (span - 1);
                let began = Instant::now();
                let mut ran = 0u32;
                let (mut skipped, mut drawn) = (None::<Duration>, Duration::ZERO);
                loop {
                    ran += 1;
                    let last = ran >= ceiling || cost.last(began.elapsed(), budget);
                    let pads = frame_pads(
                        pads,
                        self.shared.turbo.load(Ordering::Relaxed),
                        self.shared.direct_xy.load(Ordering::Relaxed),
                        turbo_frame,
                    );
                    turbo_frame = turbo_frame.wrapping_add(1);
                    // Frame skip exists to catch up in fast forward.  A room
                    // runs exactly one frame per step, so skipping there only
                    // meant the host's video buffer never got refreshed: the
                    // core advanced while its window kept the first picture.
                    core.set_frame_skip(room.is_none() && !last);
                    let frame_began = Instant::now();
                    let armed_now = room.as_ref().is_some_and(|runtime| runtime.armed());
                    if armed_now != room_armed {
                        room_armed = armed_now;
                        crate::link_log::debug(format!(
                            "room: armed={armed_now} linked={}",
                            self.shared.linked.load(Ordering::Relaxed)
                        ));
                    }
                    if let Some(runtime) = room.as_mut() {
                        let (step, lost_seat) = {
                            let frame = runtime.frame();
                            let mut host = RoomWorkerHost {
                                core: &mut *core,
                                shared: &self.shared,
                                input,
                                frame,
                                seat_lost: None,
                            };
                            let step = runtime.tick(&mut host);
                            (step, host.seat_lost)
                        };
                        match step {
                            Step::RunFrame(frame_input) => {
                                core.run_frame_pads(frame_input.pads);
                                room_watch.clear();
                                let linked = self.shared.linked.fetch_add(1, Ordering::Relaxed) + 1;
                                if linked % 60 == 0 {
                                    match runtime {
                                        RoomEngine::Host(_) => crate::link_log::debug(format!(
                                            "room: host frame={} linked={linked} pads={:?}",
                                            frame_input.frame,
                                            frame_input.pads.map(|pad| pad.0)
                                        )),
                                        RoomEngine::Client(client) => crate::link_log::debug(
                                            format!(
                                                "room: client seat={} frame={} linked={linked} pads={:?}",
                                                client.seat(),
                                                frame_input.frame,
                                                frame_input.pads.map(|pad| pad.0)
                                            ),
                                        ),
                                    }
                                }
                            }
                            Step::Waiting(WaitReason::Seat) => {
                                room_watch.clear();
                                if let Some(seat) = lost_seat {
                                    crate::link_log::warn(format!(
                                        "room: host seat {seat} was lost"
                                    ));
                                }
                                if runtime.seat_count() == 0 {
                                    self.shared.link_lost.store(true, Ordering::Relaxed);
                                }
                                break;
                            }
                            Step::Waiting(_) => {
                                room_waiting = true;
                                stalled = true;
                                // A room that cannot arm in time is lost, not
                                // merely slow: without this the screens stayed
                                // frozen forever when a prime frame went missing.
                                match room_watch.poll(Instant::now()) {
                                    linkplay::session::watchdog::RoomWaitPoll::Waiting => {}
                                    linkplay::session::watchdog::RoomWaitPoll::TimedOut => {
                                        crate::link_log::warn(match runtime {
                                            RoomEngine::Host(_) => {
                                                "room: the host never saw every seat arm; ending the wait"
                                            }
                                            RoomEngine::Client(_) => {
                                                "room: the joiner never got its prime from the host; ending the wait"
                                            }
                                        });
                                        self.shared.link_lost.store(true, Ordering::Relaxed);
                                    }
                                }
                                break;
                            }
                            Step::Ended(EndReason::RoomClosed | EndReason::PeerLeft) => {
                                self.shared.peer_ended.store(true, Ordering::Relaxed);
                                break;
                            }
                            Step::Ended(EndReason::Error | EndReason::Lost) => {
                                crate::link_log::warn("room: the joiner could not apply the state");
                                self.shared.link_lost.store(true, Ordering::Relaxed);
                                break;
                            }
                            Step::Ended(EndReason::Left) | Step::Paused(_) => {
                                stalled = true;
                                break;
                            }
                        }
                    } else if cable.is_some() {
                        let mut stop = false;
                        let mut drop_cable = false;
                        if let Some(engine) = cable.as_mut() {
                            let waited = Instant::now();
                            let mut skipped_tick = false;
                            let step = if let Some(frame_input) = frame_gate.take() {
                                Step::RunFrame(frame_input)
                            } else if engine.status().phase == Phase::Ended {
                                skipped_tick = true;
                                Step::Waiting(WaitReason::PeerInput)
                            } else if !engine.armed() {
                                skipped_tick = true;
                                Step::Waiting(WaitReason::PeerState)
                            } else {
                                let (step, mismatch) = self.tick_cable(
                                    engine,
                                    core.as_mut(),
                                    &mut cheevos,
                                    &mut sig_history,
                                    input,
                                );
                                drop_cable = mismatch;
                                step
                            };
                            if skipped_tick {
                                if engine.status().phase != Phase::Ended {
                                    let may_run = match engine.pairing() {
                                        cable::Pairing::PairedGba => true,
                                        cable::Pairing::SingleMachine(mine) => engine
                                            .peer_hello()
                                            .is_some_and(|peer| mine.agrees(&peer)),
                                    };
                                    if may_run {
                                        cable_stalls += 1;
                                    } else {
                                        cable_waits += 1;
                                    }
                                }
                                stalled = true;
                                stop = true;
                            } else {
                                cable_wait += waited.elapsed();
                                match step {
                                    Step::RunFrame(frame_input) => {
                                        core.run_frame_linked(
                                            frame_input.pads[0],
                                            frame_input.pads[1],
                                        );
                                        self.shared.linked.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Step::Waiting(reason) => {
                                        match reason {
                                            WaitReason::PeerInput => {
                                                cable_stalls += 1;
                                                let stalls = engine.stalled();
                                                if stalls == 1 {
                                                    crate::link_log::warn(format!(
                                                        "cable: stall at frame {} primed={} peer_ready={} peer_hello={}",
                                                        engine.frame(),
                                                        engine.primed(),
                                                        engine.peer_ready(),
                                                        engine.peer_hello().is_some()
                                                    ));
                                                }
                                                if stalls % 30 == 0 {
                                                    crate::link_log::debug(format!(
                                                        "cable: waiting for peer masks frame={} waits={stalls}",
                                                        engine.frame()
                                                    ));
                                                }
                                            }
                                            _ => {
                                                cable_waits += 1;
                                                if cable_waits % 60 == 1 {
                                                    crate::link_log::debug(format!(
                                                        "cable: not ready to step at frame {} primed={} peer_ready={} peer_hello={}",
                                                        engine.frame(),
                                                        engine.primed(),
                                                        engine.peer_ready(),
                                                        engine.peer_hello().is_some()
                                                    ));
                                                }
                                            }
                                        }
                                        stalled = true;
                                        stop = true;
                                    }
                                    Step::Paused(PauseReason::Resync { from_frame }) => {
                                        self.shared.link_resync.store(true, Ordering::Relaxed);
                                        crate::link_log::warn(format!(
                                            "cable: no peer masks for {} frames at frame {from_frame}; asking both ends to re-arm",
                                            engine.stalled()
                                        ));
                                        stalled = true;
                                        stop = true;
                                    }
                                    Step::Paused(_) => {
                                        stalled = true;
                                        stop = true;
                                    }
                                    Step::Ended(_) => {
                                        stalled = true;
                                        stop = true;
                                    }
                                }
                            }
                        }
                        if drop_cable {
                            cable = None;
                        }
                        if stop {
                            break;
                        }
                    } else {
                        core.run_frame_analog(pads, sticks);
                    }
                    if let Some(cheevos) = cheevos.as_mut() {
                        cheevos.frame(core.as_ref(), &self.shared);
                        let progress = cheevos.progress();
                        if let Ok(mut shared_progress) = self.shared.ach_progress.lock() {
                            if *shared_progress != progress {
                                *shared_progress = progress;
                            }
                        }
                    }
                    let took = frame_began.elapsed();
                    if last {
                        drawn = took;
                    } else {
                        skipped = Some(skipped.map_or(took, |w| w.max(took)));
                    }
                    if last {
                        break;
                    }
                }
                let core_time = began.elapsed();
                cost.measured(skipped, drawn);
                if cable.is_some() {
                    cable_presents += 1;
                    cable_core += core_time;
                    if cable_said.elapsed() >= Duration::from_secs(5) {
                        let secs = cable_said.elapsed().as_secs_f32();
                        eprintln!(
                            "slot: cable: {} presents, {} stalled, {:.1} fps, {:.1} ms core ({:.1} ms waiting) of {:.1} ms present",
                            cable_presents,
                            cable_stalls,
                            (cable_presents - cable_stalls) as f32 / secs,
                            cable_core.as_secs_f32() * 1000.0 / cable_presents as f32,
                            cable_wait.as_secs_f32() * 1000.0 / cable_presents as f32,
                            secs * 1000.0 / cable_presents as f32,
                        );
                        cable_presents = 0;
                        cable_stalls = 0;
                        cable_core = Duration::ZERO;
                        cable_wait = Duration::ZERO;
                        cable_said = Instant::now();
                    }
                }
                fast_span = Some((began, core_time));
                if speed != Speed::Fast {
                    ff = (0, 0, Duration::ZERO, Instant::now());
                } else if crate::session::trace() {
                    ff = (ff.0 + 1, ff.1 + ran, ff.2 + core_time, ff.3);
                    if ff.0 == 300 {
                        let secs = ff.3.elapsed().as_secs_f32();
                        eprintln!(
                            "slot: ff: {:.1} frames a present, {:.0} fps, {:.1} ms core of {:.1} ms present, {:.1} ms after",
                            ff.1 as f32 / 300.0,
                            ff.1 as f32 / secs,
                            ff.2.as_secs_f32() * 1000.0 / 300.0,
                            secs * 1000.0 / 300.0,
                            post_cost.as_secs_f32() * 1000.0,
                        );
                        ff = (0, 0, Duration::ZERO, Instant::now());
                    }
                }
                flush_outbound(&mut transport, &link);
                self.publish(&*core, core.video_xrgb8888());
                let linked_now = self.shared.linked.load(Ordering::Relaxed);
                let published_now = self.shared.published.load(Ordering::Relaxed);
                // Sample on the shared frame counter, so two machines log the
                // same number and their state signatures can be compared.  A
                // room counts `linked`, a two-machine cable counts published
                // frames; taking the larger covers both.  A netpacket link
                // keeps `linked` at 0, so it is bucketed by `published_now`
                // instead of being sampled every frame forever.
                let sample = probe_sample_due(linked_now, published_now, &mut probe_bucket);
                let probe_on = self.shared.link_probe.load(Ordering::Relaxed);
                let probing = std::env::var_os("SLOT_LINK_PROBE").is_some() || probe_on;
                if sample && probing {
                    let video = core.video_xrgb8888();
                    let mut sig = 0xcbf2_9ce4_8422_2325u64;
                    for byte in video.iter().step_by(64) {
                        sig ^= *byte as u64;
                        sig = sig.wrapping_mul(0x100_0000_01b3);
                    }
                    let video_bytes = video.len();
                    // Does the core itself move while its video stands still?
                    let state_sig = match core.serialize() {
                        Ok(state) => {
                            let mut s = 0xcbf2_9ce4_8422_2325u64;
                            for byte in state.iter().step_by(8) {
                                s ^= *byte as u64;
                                s = s.wrapping_mul(0x100_0000_01b3);
                            }
                            Some(s)
                        }
                        Err(_) => None,
                    };
                    let shown = state_sig.map_or("err".to_string(), |s| format!("{s:016x}"));
                    let stats = link.stats();
                    crate::link_log::debug(format!(
                        "link: probe video={sig:016x} state={shown} epoch={} geom={:?} ptr={:x} bytes={video_bytes} linked={linked_now} published={published_now} net_rx_packets={} net_tx_packets={} net_rx_bytes={} net_tx_bytes={} net_active={}",
                        core.video_epoch(),
                        core.video_geom(),
                        core.video_ptr(),
                        stats.rx_packets,
                        stats.tx_packets,
                        stats.rx_bytes,
                        stats.tx_bytes,
                        stats.active
                    ));
                    // A two-machine link swaps its state signature every two
                    // seconds so the two ends can catch a silent divergence.
                    // Only the session-enabled probe may do this, and only on
                    // cores whose whole-machine state is deterministic: a
                    // bare SLOT_LINK_PROBE env var stays log-only for paired
                    // handhelds, and GPGX never sends state signatures.
                    let state_sig_allowed =
                        probe_on && self.shared.link_state_sig.load(Ordering::Relaxed);
                    if state_sig_allowed {
                        if let Some(state) = state_sig {
                            if linked_now != 0 && linked_now % 120 == 0 {
                                self.shared.sig_frame.store(linked_now, Ordering::Relaxed);
                                self.shared.sig_value.store(state, Ordering::Relaxed);
                                sig_history.record(linked_now, state);
                                let packet = cable::sig_packet(linked_now, state);
                                if let Some(engine) = cable.as_mut() {
                                    engine.send_control(&packet);
                                } else if let Some(t) = transport.as_deref_mut() {
                                    t.send(NETPACKET_RELIABLE, &packet);
                                }
                            }
                        }
                    }
                }
                self.frame_done(served);

                // Record during fast forward too, so a rewind started right
                // after a fast-forward stretch walks back through it instead
                // of jumping to the trigger point.  Fast-forward is the one
                // place where serialize()/LZ4 must not compete with the 2x
                // frame budget: mGBA's ~400 KB state takes longer to save than
                // one emulated frame, and doing it every 2 presents used to
                // inflate `post_cost` enough to force `span = 2` (30 Hz
                // presents = visible stutter).  Sample every 8 presents and
                // never block on a busy rewind thread; the exact snapshot
                // time is also excluded from the pacing feedback below.
                if cable.is_some()
                    || !self.shared.recording.load(Ordering::Relaxed)
                {
                    since_snapshot = 0;
                } else {
                    since_snapshot += 1;
                    let every = if speed == Speed::Fast {
                        SNAPSHOT_EVERY * 4
                    } else {
                        SNAPSHOT_EVERY
                    };
                    if since_snapshot >= every {
                        since_snapshot = 0;
                        let snapshot_began = Instant::now();
                        if let Ok(state) = core.serialize() {
                            if speed == Speed::Fast {
                                let _ = rewind.try_push(state);
                            } else {
                                rewind.push(state);
                            }
                            self.shared
                                .rewind_fill
                                .store(rewind.fill(), Ordering::Relaxed);
                        }
                        rewind_cost = snapshot_began.elapsed();
                    }
                }

                // A 4-player room waiting for a peer/state is a long, intentional
                // pause: no audio is being produced, so the output ring must not
                // count the silence as underruns.  The normal Paused gate covers
                // menus; this covers the room's HostStep/ClientStep Waiting.
                if room_waiting {
                    ring.set_idle(true);
                } else if speed != Speed::Paused {
                    ring.set_idle(false);
                }
                let audio = core.take_audio();
                if speed == Speed::Normal || ff_sound {
                    let target = drc_target(ring.capacity_frames());
                    let queued = ring.queued_frames();
                    if lock && scale == 0.0 {
                        scale = self.shared.present_ns.load(Ordering::Relaxed) as f64
                            / PRESENT.as_nanos() as f64;
                    }
                    let base = if lock { scale } else { 1.0 };
                    resampler.set_ratio(
                        drc_ratio(queued, target) * base * f64::from(span) / f64::from(ran),
                    );
                    resampler.process(&audio, &mut out);
                    crate::audio::volume::apply(
                        &mut out,
                        self.shared.volume.load(Ordering::Relaxed),
                    );
                    ring.push_blocking(&out);
                    paced += 1;
                    if crate::session::trace() && paced.is_multiple_of(TRACE_EVERY) {
                        let (dropped, starved) = (ring.overruns(), ring.underruns());
                        eprintln!(
                            "slot: audio: {queued}/{target} queued, {dropped} dropped, {starved} starved, locked {lock} at {scale:.5}"
                        );
                    }
                }
            }

            if let Some((began, core_time)) = fast_span.take() {
                let overhead = began
                    .elapsed()
                    .saturating_sub(core_time)
                    .saturating_sub(rewind_cost);
                post_cost = blend(post_cost, overhead);
            }
            self.frame_done(served);
            if lock {
                let patience = if stalled { PRESENT } else { STALL };
                let until = Instant::now() + patience;
                loop {
                    match self.next_tick(served, until) {
                        Wait::Tick(tick) => {
                            served = tick;
                            stalled = false;
                            if let Some(measured) = rate.served(Instant::now(), tick) {
                                scale = measured;
                            }
                        }
                        Wait::Request => {
                            for cmd in self.cmds.try_iter() {
                                self.apply(cmd, core.as_mut(), &mut transport, &mut cable, &mut room, &link);
                            }
                            continue;
                        }
                        Wait::Late => {
                            rate.stalled();
                            stalled = true;
                        }
                    }
                    break;
                }
                ticked = true;
                continue;
            }
            ticked = false;
            deadline += PRESENT * span;
            let now = Instant::now();
            match deadline.checked_duration_since(now) {
                Some(wait) if speed == Speed::Paused => {
                    let clock = self.shared.clock.lock().unwrap_or_else(|e| e.into_inner());
                    if !self.shared.stop.load(Ordering::Relaxed)
                        && !self.shared.requested.load(Ordering::Acquire)
                        && self.speed() == Speed::Paused
                    {
                        let _ = self.shared.clocked.wait_timeout(clock, wait);
                    }
                    // Waking early for a request must not leave the pacing
                    // deadline ahead of the real clock, or every skipped sleep
                    // would compound into a multi-minute stall later.
                    deadline = Instant::now();
                }
                Some(wait) => std::thread::sleep(wait),
                None => deadline = now,
            }
        }
        for cmd in self.cmds.try_iter() {
            self.apply(cmd, core.as_mut(), &mut transport, &mut cable, &mut room, &link);
        }
        ring.set_muted(false);
        ring.set_idle(false);
        let (dropped, starved) = (ring.overruns(), ring.underruns());
        if dropped > 0 || starved > 0 || crate::session::trace() {
            eprintln!("slot: audio: {dropped} samples dropped, {starved} starved");
        }
    }

    /// Drop any session-level room traffic left from the previous room.
    fn clear_room_notes(&self) {
        *self
            .shared
            .room_roster
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = None;
        self.shared
            .room_names
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    fn apply(
        &self,
        cmd: Cmd,
        core: &mut dyn RetroCore,
        transport: &mut Option<Box<dyn LinkChannel>>,
        cable: &mut Option<LockstepEngine>,
        room: &mut Option<RoomEngine>,
        link: &Link,
    ) {
        match cmd {
            Cmd::Save(reply) => match core.serialize() {
                Ok(state) => {
                    let _ = reply.send(self.for_card(state));
                }
                Err(e) => eprintln!("slot: {e}"),
            },
            Cmd::Load(state) => {
                // P2: the run loop resets the achievement runtime after this
                // command; apply() only has &self.
                self.shared
                    .cheevos_reset
                    .store(true, Ordering::Relaxed);
                if let Err(e) = core.unserialize(&self.for_core(state)) {
                    eprintln!("slot: {e}");
                }
            }
            Cmd::Sav(reply) => {
                let _ = reply.send(core.save_ram());
            }
            Cmd::Thumb(reply) => {
                let (w, h) = core.frame_size();
                let _ = reply.send(crate::thumb::png(core.video_xrgb8888(), w, h));
            }
            Cmd::BeginLink(client_id, t) => {
                *room = None;
                self.shared.link_lost.store(false, Ordering::Relaxed);
                self.shared.room_seat_lost.store(0, Ordering::Relaxed);
                self.shared.peer_ended.store(false, Ordering::Relaxed);
                self.shared.bios_mismatch.store(false, Ordering::Relaxed);
                link.clear();
                self.shared.link_rx.store(0, Ordering::Relaxed);
                self.shared.link_tx.store(0, Ordering::Relaxed);
                self.shared.link_rx_packets.store(0, Ordering::Relaxed);
                self.shared.link_tx_packets.store(0, Ordering::Relaxed);
                self.shared.link_active.store(false, Ordering::Relaxed);
                core.start_link(client_id);
                link.set_active(true);
                *transport = Some(t);
            }
            Cmd::BeginCable(player, t, pairing) => {
                *room = None;
                crate::link_log::debug(format!(
                    "cable: begin player={player} pairing={}",
                    if matches!(pairing, cable::Pairing::SingleMachine(_)) {
                        "single"
                    } else {
                        "gba"
                    }
                ));
                self.shared.link_lost.store(false, Ordering::Relaxed);
                self.shared.room_seat_lost.store(0, Ordering::Relaxed);
                self.shared.peer_ended.store(false, Ordering::Relaxed);
                self.shared.bios_mismatch.store(false, Ordering::Relaxed);
                self.shared.hello_watch.clear_mismatch();
                self.shared.link_armed.store(false, Ordering::Relaxed);
                // The engine sends HELLO / serialises / streams the state on
                // its first tick, and owns the wire from here on.
                let mut engine = LockstepEngine::pair(player, pairing);
                engine.set_auto_rearm(false);
            engine.set_progress_aware_state_resend(true);
                self.shared.hello_watch.set_local(match pairing {
                    cable::Pairing::SingleMachine(hello) => Some(hello),
                    cable::Pairing::PairedGba => None,
                });
                let watch = self.shared.hello_watch.clone();
                engine.attach(Box::new(watch.wrap(t)));
                *cable = Some(engine);
                *transport = None;
                self.shared.cable_epoch.fetch_add(1, Ordering::Relaxed);
            }
            Cmd::BeginRoomHost(joiners, pairing) => {
                self.clear_room_notes();
                self.shared.link_lost.store(false, Ordering::Relaxed);
                self.shared.room_seat_lost.store(0, Ordering::Relaxed);
                self.shared.peer_ended.store(false, Ordering::Relaxed);
                self.shared.bios_mismatch.store(false, Ordering::Relaxed);
                self.shared.hello_watch.clear_mismatch();
                self.shared.link_armed.store(false, Ordering::Relaxed);
                *cable = None;
                *transport = None;
                let payload = match core.serialize() {
                    Ok(state) => {
                        let mut sig = 0xcbf2_9ce4_8422_2325u64;
                        for byte in state.iter() {
                            sig ^= *byte as u64;
                            sig = sig.wrapping_mul(0x100_0000_01b3);
                        }
                        crate::link_log::debug(format!(
                            "room: host state bytes={} sig={:016x}",
                            state.len(),
                            sig
                        ));
                        cable::single_payload(&state, core.save_ram().as_deref())
                    }
                    Err(error) => {
                        crate::link_log::warn(format!(
                            "room: the core would not serialize: {error}"
                        ));
                        self.shared.link_lost.store(true, Ordering::Relaxed);
                        return;
                    }
                };
                crate::link_log::debug(format!(
                    "room: host opening with {} joiners, {} bytes of state",
                    joiners.len(),
                    payload.len()
                ));
                match RoomEngine::host(pairing, joiners, &payload) {
                    Ok(engine) => {
                        crate::link_log::debug(format!(
                            "room: host runtime open seats={} state={}",
                            engine.seat_count(),
                            payload.len()
                        ));
                        *room = Some(engine);
                    }
                    Err(error) => {
                        crate::link_log::warn(format!(
                            "room: could not open the host room: {error:?}"
                        ));
                        self.shared.link_lost.store(true, Ordering::Relaxed);
                    }
                }
            }
            Cmd::BeginRoomClient {
                seat,
                capacity,
                pairing,
                transport: wire,
                frame,
            } => {
                self.clear_room_notes();
                self.shared.link_lost.store(false, Ordering::Relaxed);
                self.shared.room_seat_lost.store(0, Ordering::Relaxed);
                self.shared.peer_ended.store(false, Ordering::Relaxed);
                self.shared.bios_mismatch.store(false, Ordering::Relaxed);
                self.shared.hello_watch.clear_mismatch();
                self.shared.link_armed.store(false, Ordering::Relaxed);
                *cable = None;
                *transport = None;
                crate::link_log::debug(format!(
                    "room: joiner opening seat={seat} capacity={capacity} frame={frame}"
                ));
                match RoomEngine::client_at(seat, capacity, pairing, wire, frame) {
                    Ok(engine) => {
                        crate::link_log::debug(format!("room: joiner runtime open seat={seat}"));
                        *room = Some(engine);
                    }
                    Err(error) => {
                        crate::link_log::warn(format!(
                            "room: could not open the joiner room: {error:?}"
                        ));
                        self.shared.link_lost.store(true, Ordering::Relaxed);
                    }
                }
            }
            Cmd::RoomAddSeat {
                seat,
                transport: wire,
                reply,
            } => {
                let result = match room.as_mut() {
                    Some(engine) if engine.is_host() => match core.serialize() {
                        Ok(state) => {
                            let payload = cable::single_payload(&state, core.save_ram().as_deref());
                            match engine.add_seat(seat, wire, &payload) {
                                Ok(Some(frame)) => {
                                    self.shared.link_armed.store(false, Ordering::Relaxed);
                                    Ok(frame)
                                }
                                Ok(None) => Err("the game is not running a host room".into()),
                                Err(error) => Err(error),
                            }
                        }
                        Err(error) => Err(format!("the core would not serialize: {error}")),
                    },
                    _ => Err("the game is not running a host room".into()),
                };
                let _ = reply.send(result);
            }
            Cmd::RoomBroadcast(packet) => {
                if let Some(engine) = room.as_mut() {
                    engine.broadcast(&packet);
                }
            }
            Cmd::FourPlayer(on) => core.enable_four_player(on),
            Cmd::Cheats(codes) => core.set_cheats(&codes),
            Cmd::SetOption(key, value) => {
                core.set_option(&key, &value);
            }
            Cmd::EndLink(reply) => {
                self.clear_room_notes();
                self.shared.link_lost.store(false, Ordering::Relaxed);
                self.shared.room_seat_lost.store(0, Ordering::Relaxed);
                self.shared.peer_ended.store(false, Ordering::Relaxed);
                self.shared.bios_mismatch.store(false, Ordering::Relaxed);
                self.shared.hello_watch.clear_mismatch();
                self.shared.link_armed.store(false, Ordering::Relaxed);
                // The room is about to be dropped.  `ROOM_END`/`ROOM_LEAVE`
                // has to be on the wire first, or the joiners sit frozen until
                // their own watchdog fires (and the radio goes down next,
                // which would have made a queued goodbye impossible anyway).
                if let Some(engine) = room.as_mut() {
                    engine.goodbye();
                }
                if let Some(mut engine) = cable.take() {
                    if let Some(wire) = engine.take_wire() {
                        *transport = Some(wire);
                    }
                }
                *room = None;
                core.stop_link();
                if let Some(t) = transport.as_mut() {
                    t.send_end();
                }
                *transport = None;
                link.clear();
                link.set_active(false);
                if let Some(reply) = reply {
                    let _ = reply.send(());
                }
            }
            // The session wants the socket back: close the cable but leave the
            // connection open, so the next game can attach to the same peer.
            Cmd::ReleaseTransport(reply) => {
                if let Some(mut engine) = cable.take() {
                    if let Some(wire) = engine.take_wire() {
                        *transport = Some(wire);
                    }
                }
                *room = None;
                self.shared.link_armed.store(false, Ordering::Relaxed);
                core.stop_link();
                // netpacket (gpSP) keeps its own state machine; stopping the
                // link and dropping the transport is what lets the session
                // hold the socket for the next cart.
                link.set_active(false);
                link.clear();
                crate::link_log::debug("cable: released back to the session");
                let taken = transport.take();
                if taken.is_some() {
                    eprintln!("slot: link: the session took the socket back");
                }
                clear_link_outcome(&self.shared);
                let _ = reply.send(taken);
            }
        }
    }

    fn frame_done(&self, served: u64) {
        let mut clock = self.shared.clock.lock().unwrap_or_else(|e| e.into_inner());
        if clock.done < served {
            clock.done = served;
            self.shared.clocked.notify_all();
        }
    }

    fn current_tick(&self) -> u64 {
        self.shared
            .clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tick
    }

    fn next_tick(&self, served: u64, until: Instant) -> Wait {
        let mut clock = self.shared.clock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if clock.tick > served {
                return Wait::Tick(clock.tick);
            }
            if self.shared.requested.swap(false, Ordering::AcqRel) {
                return Wait::Request;
            }
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return Wait::Late;
            };
            if self.shared.stop.load(Ordering::Relaxed)
                || !self.shared.driven.load(Ordering::Relaxed)
            {
                return Wait::Late;
            }
            clock = match self.shared.clocked.wait_timeout(clock, left) {
                Ok((c, _)) => c,
                Err(e) => e.into_inner().0,
            };
        }
    }

    /// Hand the core's finished frame to the renderer, carrying the size its
    /// own core reports. A fixed 240x160 buffer used to be enough because every
    /// machine's frame was that one; a Famicom's 256x224 is not.
    fn publish(&self, core: &dyn RetroCore, video: &[u8]) {
        let (w, h) = core.frame_size();
        // What the core actually handed over, before the wrapper centred it in
        // the machine canvas.  The renderer crops the padding back off with it.
        let (pw, ph, _) = core.video_geom();
        self.shared.video_w.store(pw, Ordering::Relaxed);
        self.shared.video_h.store(ph, Ordering::Relaxed);
        let mut buf = self.frames.take_write();
        buf.clear();
        buf.extend_from_slice(video);
        self.frames.publish(buf, crate::frames::FrameSize { w, h });
        self.shared.published.fetch_add(1, Ordering::Relaxed);
        crate::latency::published();
    }

    fn speed(&self) -> Speed {
        Speed::from_u8(self.shared.speed.load(Ordering::Relaxed))
    }
}

/// Whether the probe should emit a sample this frame.  Rooms/cables sample
/// every frame while `linked <= 240`; a netpacket link (`linked == 0`) is
/// bucketed every 120 published frames so it cannot log once per frame.
fn probe_sample_due(linked: u64, published: u64, last_bucket: &mut u64) -> bool {
    let bucket = if linked != 0 {
        linked / 120
    } else {
        published / 120
    };
    let changed = *last_bucket != bucket;
    *last_bucket = bucket;
    (linked != 0 && linked <= 240) || changed
}

fn flush_outbound(transport: &mut Option<Box<dyn LinkChannel>>, link: &Link) {
    let Some(t) = transport.as_deref_mut() else {
        return;
    };
    while let Some(packet) = link.take_outbound() {
        t.send(NETPACKET_RELIABLE, &packet);
    }
}

fn blend(estimate: Duration, measured: Duration) -> Duration {
    (estimate * (COST_BLEND - 1) + measured) / COST_BLEND
}

struct FrameCost {
    skip: Duration,
    draw: Duration,
    seeded: bool,
}

impl FrameCost {
    fn seed() -> Self {
        FrameCost {
            skip: PRESENT,
            draw: PRESENT,
            seeded: true,
        }
    }

    fn last(&self, elapsed: Duration, budget: Duration) -> bool {
        elapsed + self.skip + self.draw > budget
    }

    fn frames(&self, budget: Duration, ceiling: u32) -> u32 {
        let mut elapsed = Duration::ZERO;
        let mut ran = 0;
        loop {
            ran += 1;
            let last = ran >= ceiling || self.last(elapsed, budget);
            elapsed += if last { self.draw } else { self.skip };
            if last {
                return ran;
            }
        }
    }

    fn span(&self, budget: Duration, ceiling: u32) -> u32 {
        if self.seeded {
            return 1;
        }
        if self.frames(budget, ceiling) < ceiling {
            2
        } else {
            1
        }
    }

    fn measured(&mut self, skip: Option<Duration>, draw: Duration) {
        if self.seeded {
            self.seeded = false;
            self.draw = draw;
            self.skip = skip.unwrap_or(draw).min(draw);
            return;
        }
        let follow = |estimate: Duration, seen: Duration| {
            if seen > estimate {
                seen
            } else {
                blend(estimate, seen)
            }
        };
        self.draw = follow(self.draw, draw);
        self.skip = match skip {
            Some(skip) => follow(self.skip, skip),
            None => self.skip.min(self.draw),
        };
    }
}

struct TickRate {
    began: Instant,
    start_tick: u64,
    clean: bool,
}

impl TickRate {
    fn new(now: Instant, tick: u64) -> Self {
        TickRate {
            began: now,
            start_tick: tick,
            clean: true,
        }
    }

    fn restart(&mut self, now: Instant, tick: u64) {
        *self = TickRate::new(now, tick);
    }

    fn stalled(&mut self) {
        self.clean = false;
    }

    fn served(&mut self, now: Instant, tick: u64) -> Option<f64> {
        let ticks = tick.saturating_sub(self.start_tick);
        if ticks < u64::from(RATE_WINDOW) {
            return None;
        }
        let present = (now - self.began).as_secs_f64() / ticks as f64;
        let clean = self.clean;
        self.restart(now, tick);
        clean.then(|| present / PRESENT.as_secs_f64())
    }
}

fn drain_transport(transport: &mut dyn LinkChannel, link: &Link, cap: u32) {
    for _ in 0..cap {
        let Some(packet) = transport.try_recv() else {
            break;
        };
        link.push_inbound(packet);
    }
}

/// The one place a physical mask becomes the mask the core (and the cable)
/// sees.  A `direct_xy` platform (the Mega Drive's six-button X/Z, the Super
/// Famicom's X/Y, an arcade board's C/D) keeps those bits; the Famicom and the
/// Game Boys use them for turbo A/B instead.  [`slot_store::Platform::xy_is_turbo`]
/// decides which, since getting it wrong leaves a real button dead.
fn frame_input(input: ButtonMask, turbo: bool, direct_xy: bool, frame: u32) -> ButtonMask {
    if direct_xy {
        input
    } else if turbo {
        input.turbo(frame)
    } else {
        input.without_turbo()
    }
}

/// The four masks one emulated frame runs with: P1's turbo / direct-XY
/// treatment applies to every port, so a second Famicom pad gets the same
/// turbo keys instead of leaking X/Y through to the core.
fn frame_pads(
    pads: [ButtonMask; INPUT_PORTS],
    turbo: bool,
    direct_xy: bool,
    frame: u32,
) -> [ButtonMask; INPUT_PORTS] {
    pads.map(|pad| frame_input(pad, turbo, direct_xy, frame))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slot_retro::LoopbackLink;

    const PANEL: Duration = Duration::from_micros(16_760);

    #[test]
    fn a_direct_xy_platform_keeps_x_and_y_as_real_buttons() {
        let x_and_y = ButtonMask(ButtonMask::X | ButtonMask::Y);
        assert_eq!(frame_input(x_and_y, false, true, 0), x_and_y);
        assert_eq!(frame_input(x_and_y, true, true, 0), x_and_y);
    }

    #[test]
    fn releasing_a_link_clears_terminal_flags_before_the_next_attach() {
        let shared = Shared::new();
        shared.link_lost.store(true, Ordering::Relaxed);
        shared.peer_ended.store(true, Ordering::Relaxed);
        shared.bios_mismatch.store(true, Ordering::Relaxed);
        shared.link_resync.store(true, Ordering::Relaxed);
        clear_link_outcome(&shared);
        assert!(!shared.link_lost.load(Ordering::Relaxed));
        assert!(!shared.peer_ended.load(Ordering::Relaxed));
        assert!(!shared.bios_mismatch.load(Ordering::Relaxed));
        assert!(!shared.link_resync.load(Ordering::Relaxed));
    }

    /// 街机 / NeoGeo 的四键：X/Y 就是核心的第三、四键（C/D），连发不能把它们吃掉。
    ///
    /// 这条以前只认得 MD / SFC，于是 NeoGeo 的 C/D 永远按不出来：连发关着时
    /// X/Y 被 `without_turbo` 直接剥掉，开着时又被当成 A/B 的连发。
    #[test]
    fn an_arcade_pad_never_turns_its_third_and_fourth_button_into_turbo() {
        let x_and_y = ButtonMask(ButtonMask::X | ButtonMask::Y);
        for platform in [
            slot_store::Platform::Arcade,
            slot_store::Platform::Neogeo,
            slot_store::Platform::Sfc,
            slot_store::Platform::Md,
        ] {
            assert!(!platform.xy_is_turbo(), "{platform:?} must pass X/Y through");
            let direct = !platform.xy_is_turbo();
            assert_eq!(frame_input(x_and_y, true, direct, 0), x_and_y, "{platform:?}");
            assert_eq!(frame_input(x_and_y, false, direct, 0), x_and_y, "{platform:?}");
        }
        for platform in [
            slot_store::Platform::Fc,
            slot_store::Platform::Gb,
            slot_store::Platform::Gbc,
            slot_store::Platform::Gba,
        ] {
            assert!(platform.xy_is_turbo(), "{platform:?} keeps the turbo keys");
        }
    }

    #[test]
    fn the_famicom_still_uses_x_and_y_for_turbo() {
        let x_and_y = ButtonMask(ButtonMask::X | ButtonMask::Y);
        let off = frame_input(x_and_y, false, false, 0);
        assert_eq!(off.0 & (ButtonMask::X | ButtonMask::Y), 0);
        let on = frame_input(x_and_y, true, false, 0);
        assert_ne!(on.0 & ButtonMask::A, 0);
        assert_ne!(on.0 & ButtonMask::B, 0);
    }

    fn frames_in(cost: &FrameCost, budget: Duration, ceiling: u32) -> u32 {
        cost.frames(budget, ceiling)
    }

    #[test]
    fn a_core_that_cannot_reach_its_ceiling_in_one_refresh_spans_two() {
        let cost = FrameCost {
            skip: ms(4.8),
            draw: ms(5.7),
            seeded: false,
        };
        assert_eq!(cost.span(ms(11.9), 6), 2);
        assert!(frames_in(&cost, ms(11.9) + PRESENT, 12) >= 5);
    }

    #[test]
    fn an_unmeasured_core_keeps_one_refresh() {
        let cost = FrameCost::seed();
        assert_eq!(cost.span(ms(11.9), 6), 1);
    }

    #[test]
    fn a_core_that_reaches_its_ceiling_keeps_one_refresh() {
        let cost = FrameCost {
            skip: ms(1.2),
            draw: ms(2.0),
            seeded: false,
        };
        assert_eq!(cost.span(ms(11.9), 6), 1);
    }

    fn ms(ms: f64) -> Duration {
        Duration::from_secs_f64(ms / 1000.0)
    }

    #[test]
    fn a_core_whose_skipped_frames_fit_runs_more_than_one_a_present() {
        let cost = FrameCost {
            skip: ms(4.8),
            draw: ms(5.7),
            seeded: false,
        };
        assert_eq!(frames_in(&cost, ms(11.9), 6), 2);
    }

    #[test]
    fn cheap_frames_run_up_to_the_ceiling() {
        let cost = FrameCost {
            skip: ms(1.2),
            draw: ms(2.0),
            seeded: false,
        };
        assert_eq!(frames_in(&cost, ms(11.9), 6), 6);
    }

    #[test]
    fn a_present_never_plans_past_its_budget() {
        let cost = FrameCost {
            skip: ms(4.8),
            draw: ms(5.7),
            seeded: false,
        };
        for budget in [5.0, 8.0, 11.9, 14.0, 20.0] {
            let n = frames_in(&cost, ms(budget), 6);
            let planned = cost.skip * (n - 1) + cost.draw;
            assert!(
                n == 1 || planned <= ms(budget),
                "{n} frames plan {planned:?} into {budget} ms"
            );
        }
    }

    #[test]
    fn with_no_skipped_frame_yet_the_skip_estimate_follows_the_drawn_one() {
        let mut cost = FrameCost::seed();
        for _ in 0..12 {
            cost.measured(None, ms(3.6));
        }
        assert_eq!(cost.skip, cost.draw);
        assert!(frames_in(&cost, ms(13.6), 6) > 1);
    }

    #[test]
    fn a_slow_frame_raises_its_estimate_at_once_and_a_fast_one_lowers_it_slowly() {
        let mut cost = FrameCost {
            skip: ms(4.0),
            draw: ms(5.0),
            seeded: false,
        };
        cost.measured(Some(ms(9.0)), ms(5.0));
        assert_eq!(cost.skip, ms(9.0));
        cost.measured(Some(ms(1.0)), ms(5.0));
        assert!(cost.skip > ms(6.0) && cost.skip < ms(9.0));
        cost.measured(None, ms(5.0));
        assert!(
            cost.skip <= cost.draw,
            "a skipped frame was costed above a drawn one"
        );
    }

    fn run_window(rate: &mut TickRate, start: Instant, ticks_per_frame: u64) -> Option<f64> {
        let mut scale = None;
        let mut tick = rate.start_tick;
        while scale.is_none() {
            tick += ticks_per_frame;
            scale = rate.served(start + PANEL * (tick - rate.start_tick) as u32, tick);
        }
        scale
    }

    fn near_panel(scale: Option<f64>) -> bool {
        scale.is_some_and(|s| (s - PANEL.as_secs_f64() / PRESENT.as_secs_f64()).abs() < 1e-3)
    }

    #[test]
    fn a_worker_serving_two_ticks_a_frame_still_measures_the_panel() {
        let start = Instant::now();
        let mut rate = TickRate::new(start, 0);
        let scale = run_window(&mut rate, start, 2);
        assert!(near_panel(scale), "measured {scale:?}");
    }

    #[test]
    fn a_pause_before_the_lock_returns_is_not_measured() {
        let start = Instant::now();
        let mut rate = TickRate::new(start, 0);
        rate.served(start + PANEL * 10, 10);
        let back = start + PANEL * 10 + Duration::from_secs(6);
        rate.restart(back, 370);
        let scale = run_window(&mut rate, back, 1);
        assert!(near_panel(scale), "measured {scale:?}");
    }

    #[test]
    fn a_window_with_a_stall_is_dropped() {
        let start = Instant::now();
        let mut rate = TickRate::new(start, 0);
        rate.stalled();
        let first: Vec<_> = (1..=u64::from(RATE_WINDOW))
            .filter_map(|t| rate.served(start + PANEL * t as u32, t))
            .collect();
        assert!(first.is_empty(), "a stalled window gave {first:?}");
        let next = start + PANEL * RATE_WINDOW;
        assert!(near_panel(run_window(&mut rate, next, 1)));
    }

    #[test]
    fn drain_transport_stops_at_the_cap_and_leaves_the_rest_queued() {
        let mut transport = LoopbackLink::default();
        for i in 0..10u8 {
            transport.send(0, &[i]);
        }
        let link = Link::default();

        drain_transport(&mut transport, &link, 4);

        let mut got = Vec::new();
        while let Some(p) = link.take_inbound() {
            got.push(p[0]);
        }
        assert_eq!(
            got,
            vec![0, 1, 2, 3],
            "the cap must stop the drain, not just slow it"
        );
        assert_eq!(
            transport.try_recv(),
            Some(vec![4]),
            "packets past the cap must stay queued in the transport, not be dropped"
        );
    }

    #[test]
    fn drain_transport_moves_everything_under_the_cap() {
        let mut transport = LoopbackLink::default();
        transport.send(0, b"one");
        transport.send(0, b"two");
        let link = Link::default();

        drain_transport(&mut transport, &link, MAX_LINK_PACKETS_PER_PRESENT);

        assert_eq!(link.take_inbound().as_deref(), Some(&b"one"[..]));
        assert_eq!(link.take_inbound().as_deref(), Some(&b"two"[..]));
        assert_eq!(link.take_inbound(), None);
    }

    /// A handle whose worker never started.  The input masks live in `Shared`,
    /// so the port API can be tested without loading a core or running frames.
    fn detached_handle() -> EmuHandle {
        EmuHandle {
            frames: Frames::new(16),
            shared: Arc::new(Shared::new()),
            cmds: channel().0,
            join: None,
            rumble: Rumble::default(),
            link: Link::default(),
        }
    }

    #[test]
    fn every_controller_port_holds_its_own_mask() {
        let handle = detached_handle();
        let masks = [
            ButtonMask(ButtonMask::A),
            ButtonMask(ButtonMask::B),
            ButtonMask(ButtonMask::START),
            ButtonMask(ButtonMask::UP | ButtonMask::X),
        ];
        for (port, mask) in masks.iter().enumerate() {
            handle.set_input_port(port, *mask);
        }
        for (port, mask) in masks.iter().enumerate() {
            assert_eq!(handle.input_port(port), *mask, "port {port}");
        }

        // Rewriting one port must not disturb the others.
        handle.set_input_port(2, ButtonMask(ButtonMask::SELECT));
        assert_eq!(handle.input_port(0), masks[0]);
        assert_eq!(handle.input_port(1), masks[1]);
        assert_eq!(handle.input_port(2), ButtonMask(ButtonMask::SELECT));
        assert_eq!(handle.input_port(3), masks[3]);
    }

    #[test]
    fn the_single_pad_api_is_port_zero() {
        let handle = detached_handle();
        let p1 = ButtonMask(ButtonMask::LEFT | ButtonMask::A);
        handle.set_input(p1);
        assert_eq!(handle.input(), p1);
        assert_eq!(handle.input_port(0), p1);

        // A second player's pad must never leak into the P1 wrappers.
        handle.set_input_port(1, ButtonMask(ButtonMask::R));
        assert_eq!(handle.input(), p1);
        handle.set_input_port(0, ButtonMask(ButtonMask::B));
        assert_eq!(handle.input_port(0), ButtonMask(ButtonMask::B));
        assert_eq!(handle.input_port(1), ButtonMask(ButtonMask::R));
    }

    #[test]
    fn a_port_the_core_does_not_have_is_ignored() {
        let handle = detached_handle();
        handle.set_input_port(0, ButtonMask(ButtonMask::A));
        handle.set_input_port(INPUT_PORTS, ButtonMask(ButtonMask::B));
        handle.set_input_port(usize::MAX, ButtonMask(ButtonMask::START));

        assert_eq!(handle.input_port(0), ButtonMask(ButtonMask::A));
        for port in 1..INPUT_PORTS {
            assert_eq!(
                handle.input_port(port),
                ButtonMask::default(),
                "port {port}"
            );
        }
        assert_eq!(handle.input_port(INPUT_PORTS), ButtonMask::default());
        assert_eq!(handle.input_port(usize::MAX), ButtonMask::default());
    }

    #[test]
    fn every_controller_port_holds_its_own_analog_stick() {
        let handle = detached_handle();
        let sticks = [
            Stick {
                x: -1234,
                y: 5678,
                rx: -11,
                ry: 12,
            },
            Stick {
                x: 32000,
                y: -32000,
                rx: -30000,
                ry: 29000,
            },
            Stick {
                x: 1,
                y: 2,
                rx: 3,
                ry: 4,
            },
            Stick::ZERO,
        ];
        for (port, stick) in sticks.iter().enumerate() {
            handle.set_stick_port(port, *stick);
        }
        for (port, stick) in sticks.iter().enumerate() {
            assert_eq!(handle.stick_port(port), *stick, "port {port}");
        }
        handle.set_stick_port(
            9,
            Stick {
                x: 1,
                y: 1,
                rx: 1,
                ry: 1,
            },
        );
        assert_eq!(handle.stick_port(9), Stick::ZERO);
    }

    #[test]
    fn the_worker_reads_all_four_ports_each_frame() {
        let (_tx, rx) = channel();
        let shared = Arc::new(Shared::new());
        let worker = Worker {
            frames: Frames::new(16),
            shared: shared.clone(),
            cmds: rx,
            player: None,
        };
        let masks = [
            ButtonMask(ButtonMask::A),
            ButtonMask(ButtonMask::B),
            ButtonMask(ButtonMask::X),
            ButtonMask(ButtonMask::Y),
        ];
        for (port, mask) in masks.iter().enumerate() {
            shared.input[port].store(mask.0, Ordering::Relaxed);
        }
        assert_eq!(worker.pads(), masks);
    }

    #[test]
    fn every_port_gets_the_same_turbo_treatment() {
        let xy = ButtonMask(ButtonMask::X | ButtonMask::Y);
        let no_turbo = frame_pads([xy; INPUT_PORTS], false, false, 0);
        for (port, pad) in no_turbo.iter().enumerate() {
            assert_eq!(
                pad.0 & (ButtonMask::X | ButtonMask::Y),
                0,
                "port {port} leaked turbo keys to the core"
            );
        }
        let turbo = frame_pads([xy; INPUT_PORTS], true, false, 0);
        for (port, pad) in turbo.iter().enumerate() {
            assert!(
                pad.0 & ButtonMask::A != 0 && pad.0 & ButtonMask::B != 0,
                "port {port} lost its turbo keys: {pad:?}"
            );
        }
        assert_eq!(
            frame_pads([xy; INPUT_PORTS], false, true, 0),
            [xy; INPUT_PORTS],
            "a direct-XY platform must keep X/Y on every port"
        );
    }

    #[test]
    fn netpacket_probe_samples_are_bucketed_instead_of_every_frame() {
        let mut bucket = u64::MAX;
        assert!(probe_sample_due(0, 0, &mut bucket), "first frame logs once");
        for published in 1..120 {
            assert!(
                !probe_sample_due(0, published, &mut bucket),
                "netpacket linked=0 must not log every frame (published {published})"
            );
        }
        assert!(
            probe_sample_due(0, 120, &mut bucket),
            "the next 120-frame bucket must log"
        );
        assert!(!probe_sample_due(0, 239, &mut bucket));
        assert!(probe_sample_due(0, 240, &mut bucket));
    }

    #[test]
    fn room_probe_still_samples_every_frame_during_the_early_window() {
        let mut bucket = u64::MAX;
        for linked in 1..=240 {
            assert!(
                probe_sample_due(linked, 1, &mut bucket),
                "linked frame {linked} should be sampled for exact divergence"
            );
        }
        let mut bucket = 2;
        assert!(
            !probe_sample_due(241, 1, &mut bucket),
            "after the early window sampling returns to 120-frame buckets"
        );
        assert!(probe_sample_due(360, 1, &mut bucket));
    }
}

/// The active per-game achievement runtime. Created on the emu thread so the
/// borrowed SYSTEM_RAM slice never crosses a thread boundary.
struct CheevoRuntime {
    runtime: Runtime,
    rules: HashMap<u32, crate::cheevos::Rule>,
    unlocked: HashSet<u32>,
}

impl CheevoRuntime {
    fn new(rules: Vec<crate::cheevos::Rule>) -> Option<Self> {
        let mut runtime = Runtime::new()?;
        let mut active = HashMap::new();
        for rule in rules {
            match runtime.activate(rule.numeric, &rule.condition) {
                Ok(()) => {
                    active.insert(rule.numeric, rule);
                }
                Err(error) => eprintln!("slot: achievement {:?} skipped: {error}", rule.id),
            }
        }
        if active.is_empty() {
            return None;
        }
        Some(Self {
            runtime,
            rules: active,
            unlocked: HashSet::new(),
        })
    }

    fn frame(&mut self, core: &dyn RetroCore, shared: &Shared) {
        for event in self
            .runtime
            .frame_with(|address, out| core.read_memory(address, out))
        {
            if event.event != Event::Triggered || !self.rules.contains_key(&event.id) {
                continue;
            }
            if self.unlocked.insert(event.id) {
                if let Ok(mut pending) = shared.pending_cheevos.lock() {
                    pending.push(event.id);
                }
            }
        }
    }

    fn progress(&self) -> Vec<(u32, u32, u32)> {
        self.rules
            .keys()
            .filter_map(|id| {
                self.runtime
                    .measured(*id)
                    .map(|(value, target)| (*id, value, target))
            })
            .collect()
    }

    fn reset(&mut self) {
        self.runtime.reset();
    }
}
