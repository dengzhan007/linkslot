use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use slot_gfx::Compositor;
use slot_input::{
    Action, Btn, Gestures, Millis, RawEvent, SourceEvent, SourceId, SourceInfo, SourcedEvent,
};
use slot_retro::{LinkChannel, Rumble, NETPACKET_RELIABLE};
use slot_store::{
    ControllerId, ControllerRegistry, Controls, Core, Platform, PlayerSlot, Shortcut, ShortcutKeys,
};
use slot_ui::FfState;

pub const RUMBLE_MIN_MS: Millis = 100;
pub const RUMBLE_MAX_MS: Millis = 150;

use crate::app::{App, FollowAnswer, LinkCapacity, Phase};
use crate::audio::{opened_sink, AudioSink, BgmDesired, BgmPlayer, Ring, Sfx};
use crate::cable::{Hello, Pairing, HELLO_VERSION};
use crate::core::{open_core_with_system_dir, LinkSetup};
use crate::emu::{CoreState, EmuHandle, Speed};
use crate::frames::FrameRef;
use crate::input::{Pad, PadLayout, PlayerRouter};
use crate::link_kind::LinkKind;
use crate::persist;
use crate::prefetch::Prefetch;
use crate::rom_id::Digest;

/// A re-attach of the same cart within this window is a host restart.
const RESTART_NOTE: Duration = Duration::from_secs(20);
/// A new peer must announce pair/room mode before any cable decision.  No
/// silent pair fallback: an old peer gets an explicit "update" notice.
const LINK_MODE_WAIT: Duration = Duration::from_secs(3);

/// Whether a pair that has not armed yet should be given up: three seconds with
/// no state moving at all, or the absolute cap.  A slow 60 KB/s link moving a
/// 1 MB GBA pair state stays alive here (~17 s); the old fixed 3 s clock killed
/// it mid-transfer.
fn pair_arm_expired(total: Duration, stalled: Duration) -> bool {
    linkplay::session::timing::pair_arm_expired(total, stalled)
}

struct PendingMode {
    client_id: u16,
    transport: Box<dyn LinkChannel>,
    first: Vec<Vec<u8>>,
    since: Instant,
}

struct PendingSeat {
    transport: Box<dyn LinkChannel>,
    first: Vec<Vec<u8>>,
    since: Instant,
}

struct PendingJoin {
    seat: Option<u8>,
    client_id: u16,
    transport: Box<dyn LinkChannel>,
    first: Vec<Vec<u8>>,
    since: Instant,
}

/// Everything a single controller keeps between events.
///
/// The remap, gesture timer and held-button bookkeeping are per source, so a
/// release or a remap on one pad can never clear or re-map another pad.
struct InputState {
    slot: PlayerSlot,
    remap: crate::input::remap::Remap,
    gestures: Gestures,
    pressed: Vec<Btn>,
    custom_held: Vec<(Btn, Action)>,
    select_down: bool,
    menu_down: bool,
}

impl Default for InputState {
    fn default() -> Self {
        InputState {
            slot: PlayerSlot::None,
            remap: crate::input::remap::Remap::default(),
            gestures: Gestures::new(),
            pressed: Vec::new(),
            custom_held: Vec::new(),
            select_down: false,
            menu_down: false,
        }
    }
}

impl InputState {
    fn for_slot(slot: PlayerSlot) -> Self {
        InputState {
            slot,
            ..Default::default()
        }
    }
}

/// Session state that may be read once for a whole source-event batch.
///
/// Actions are still queued and only applied after the batch, so the app's
/// phase/platform cannot change while the events are being decoded.  Only the
/// per-button P1 OR gate runs while the batch is read.
#[derive(Clone, Copy)]
struct InputContext {
    now: Millis,
    platform: Platform,
    in_game: bool,
    /// P1's effective button layout (from the app's global setting).
    button_layout: slot_store::ButtonLayout,
    pad_layout: PadLayout,
    /// Whether the app currently accepts a non-Off button layout at all.
    layouts_active: bool,
    /// SELECT+L2/R2 is the picture chord on the MD/SFC inside a game.
    display_chord_phase: bool,
}

pub struct Session {
    root: PathBuf,
    /// 截图状态：同一时刻只允许一张在飞，成功/失败各记数。
    shots: Arc<crate::shot::Status>,
    /// 玩家按下截图后，落点和时间戳先算好，等这一帧渲染完再读像素。
    shot_pending: Option<(crate::shot::Job, Instant)>,
    /// 上一次提示过的计数，避免同一张图弹两次 toast。
    shots_saved_seen: u64,
    shots_failed_seen: u64,
    app: App,
    emu: Option<EmuHandle>,
    /// 当前核心跑的是哪张卡（`emu` 与它同生共死）。街机退出游戏时相位会
    /// 直接变回 `Phase::Arcade`，只靠 `emu.is_none()` 判断会漏掉"核心还
    /// 活着但已经换板"的情况——那样下一次插板会跳过 spawn，画面停在上一
    /// 款游戏上。
    emu_stem: Option<String>,
    /// Definitions for the running game (phase 2); unlocks are recorded by
    /// `collect_cheevos` when the emu thread reports a triggered id.
    cheevos: Option<crate::cheevos::GameSet>,
    /// The open Famicom link between games: the socket belongs to the session
    /// and a running game borrows it. `None` while a game holds it.
    link_wire: Option<Box<dyn LinkChannel>>,
    /// Room wires while a four-pad room is being assembled.  The pair-wise
    /// `link_wire` above stays untouched, so the 2P path cannot see them.
    room_wires: Vec<(u8, Box<dyn LinkChannel>)>,
    /// Cable-level frames (hello, state, masks) that the assembly-time drain
    /// read off a room wire.  The room runtime must see them once the wire is
    /// handed over: START and the host's hello/state routinely arrive in the
    /// same batch, and dropping them used to wedge both ends in `Waiting`.
    room_cable_buffer: Vec<(u8, Vec<Vec<u8>>)>,
    /// The room runtime owns the wires and both sides are stepping together.
    room_attached: bool,
    /// The last game this side announced into a room.
    room_announced: Option<(Digest, u8)>,
    /// The host said every seat is ready; only then may a joiner hand its wire
    /// to `RoomClient`.
    room_remote_start: bool,
    /// The frame announced by a late-join host before the SEAT.
    room_join_frame: Option<u64>,
    /// The host is holding the join request for its A/B confirmation.  Keep
    /// waiting past the normal 3 s SEAT handshake.
    room_join_pending: bool,
    /// Host-side request for a still picture to show joiners while they sit in
    /// the room page, before the live room runtime starts.
    room_preview_rx: Option<Receiver<Vec<u8>>>,
    room_preview_sent: HashSet<u8>,
    /// When the host first had a peer to collect, so three joiners can say
    /// which game they are on before the room hands the wires over.
    room_join_at: Option<Instant>,
    /// The last roster broadcast to a joiner, so it is only sent on change.
    room_roster_sent: Option<Vec<crate::cable::RoomRosterEntry>>,
    /// The last device-name packet broadcast, so it goes out once per change
    /// instead of once per frame.
    room_name_sent: Option<Vec<u8>>,
    /// Whether this joiner has already told the host it is ready.
    room_ready_sent: bool,
    /// A just-connected joiner's socket waiting for the host's LINK_MODE.
    pending_mode: Option<PendingMode>,
    /// Host-side wires waiting for the joiner's LINK_JOIN before they enter a
    /// pair cable or a room seat.
    pending_joins: Vec<PendingJoin>,
    /// Last name and ready flag seen per seat, to ignore the repeats.
    room_seen_name: Vec<Option<String>>,
    room_seen_ready: Vec<bool>,
    /// Last time the 4-player room summary was written, so debug logs show the
    /// seats/ready/armed state without one line per frame.
    room_status_at: Option<Instant>,
    /// A Famicom joiner's socket waiting for the host's SEAT packet.
    pending_seat: Option<PendingSeat>,
    /// A cable is attached to the game that is running.
    link_attached: bool,
    /// The last last-run.txt body written, so it is only touched on change.
    run_marker: Option<String>,
    /// Waiting for both ends to be restored before the first locked frame.
    link_handshake: Option<Instant>,
    /// Last state-hand-over progress seen, and when it last moved.  A pair's
    /// pause is kept alive while a 1 MB hand-over is still moving; only a
    /// stalled transfer (or a transfer that never arms at all) is dropped.
    link_state_seen: u64,
    link_state_at: Instant,
    /// The game the other side announced, and the one we announced last.
    peer_game: Option<crate::cable::GameStart>,
    /// The last same-cart/different-core pair already warned about.
    core_noted: Option<(Digest, u8, u8)>,
    /// The last game identity this side sent.  The core is part of it: a
    /// joiner that switches cores for the same cart must re-announce.
    announced: Option<(Digest, u8)>,
    /// Keepalive: when anything was last heard, and when we last pinged.
    last_heard: Instant,
    pinged: Instant,
    /// When the session took the socket back, so an older peer that never
    /// announces still gets the old "attach and let the hello decide" path.
    wire_since: Option<Instant>,
    /// A cart this side already said no to (or could not find), so the peer's
    /// repeated announce does not reopen the question every frame.
    refused_rom: Option<Digest>,
    /// A cross-version pair admitted right now (gpSP only).  Kept for the data
    /// probe and the end-of-session verdict; cleared when the pair detaches.
    cross: Option<CrossAttempt>,
    /// The pair was refused or blocked this session; do not ask again.
    cross_refused: Option<Digest>,
    /// The pair was blocked and the hint has already been said once.
    cross_noted: Option<Digest>,
    /// The last game that could not link, so the hint is said once per cart.
    solo_noted: Option<String>,
    /// The game this host is waiting for a peer to join, so the hint is said
    /// once rather than every frame.
    waiting_noted: Option<Digest>,
    /// The pause reason last logged, so sync_speed only speaks on change.
    speed_note: Option<&'static str>,
    /// Whether the peer has ever spoken on this socket: a session from this
    /// version pings and announces, an old one says nothing at all.
    peer_alive: bool,
    /// The game we announced last, so a new game restarts the grace period.
    game_seen: Option<Digest>,
    /// The host sends its clock once per socket and once per attach.
    time_sent: bool,
    /// A cart the player agreed to switch to: stop asking until it lands.
    following: Option<Digest>,
    /// The rom the peer last stopped, and when: a quick re-attach of the same
    /// cart means the host restarted it, which the joiner is told about.
    ended_rom: Option<Digest>,
    ended_at: Option<Instant>,
    /// Cable frames that arrived before the game attached: the hand-over to
    /// the cable must replay them, or a hello sent a moment early is lost and
    /// a Famicom/SFC/MD pair never starts.
    pending_wire: Vec<Vec<u8>>,
    /// When the cable was handed the socket, so a hello that never arrives can
    /// time out and retry instead of freezing both ends.
    attached_at: Option<Instant>,
    sink: Box<dyn AudioSink>,
    bgm: BgmPlayer,
    bgm_hold_until: Option<Instant>,
    switch_sfx_cfg: crate::audio::switch_sfx::SwitchSfxConfig,
    switch_sfx_gen: u64,
    switch_sfx_stamp: Option<(std::time::SystemTime, u64)>,
    switch_sfx_cache: std::collections::HashMap<String, Vec<i16>>,
    /// P1's merged input mask, fed to controller port 0 and to the app.
    pad: Pad,
    dpad_guard: crate::input::dpad_guard::DpadGuard,
    /// P2–P4 core input masks, indexed by port - 1.
    secondary_pads: [Pad; 3],
    /// Per-source input state, one entry per live controller.
    inputs: HashMap<ControllerId, InputState>,
    /// Per-controller profiles; the built-in pad migrated into it at boot.
    registry: ControllerRegistry,
    /// Player-slot assignments and the per-player OR merge.
    router: PlayerRouter,
    rewinding: bool,
    fast: bool,
    motor: u16,
    pulse: Option<(Millis, u16)>,
    prefetch: Prefetch,
    /// A requested in-place restart has dropped the old core and is waiting for
    /// the replacement to finish loading.
    restart_in_place: bool,
    reloading: bool,
    driven: bool,
}

/// A cross-version pair (two different ROMs on gpSP) that is attached now.
///
/// This is the evidence the session hands to the app when the pair detaches:
/// when game data first flowed, how long the pair ran, how many bytes crossed.
/// A pair with no evidence is a pair that never got past the menus.
struct CrossAttempt {
    pair: crate::link_trust::PairId,
    own: String,
    peer: String,
    attached_at: Instant,
    first_data_ms: Option<u64>,
    last_bytes: (u64, u64),
}

impl Session {
    pub fn boot(root: PathBuf) -> Self {
        Self::boot_with(root, opened_sink())
    }

    pub fn boot_with(root: PathBuf, sink: Box<dyn AudioSink>) -> Self {
        // Loading the registry also migrates the old global controls.txt /
        // shortcuts.txt into the built-in profile exactly once.
        let registry = ControllerRegistry::load(&root);
        log_custom_shortcuts(&registry.builtin().shortcuts);
        let switch_sfx_cfg = crate::audio::switch_sfx::read_config(&root);
        let switch_sfx_stamp = std::fs::metadata(crate::audio::switch_sfx::config_path(&root))
            .ok()
            .and_then(|m| m.modified().ok().map(|t| (t, m.len())));
        let mut app = App::boot(&root);
        app.start_rom_index();
        let bgm = BgmPlayer::new(sink.ring());
        app.set_bgm_rhythm_source(bgm.rhythm_handle());
        let mut inputs = HashMap::new();
        inputs.insert(
            ControllerId::builtin(),
            InputState::for_slot(PlayerSlot::P1),
        );
        let mut router = PlayerRouter::default();
        router.assign(ControllerId::builtin(), PlayerSlot::P1);
        Session {
            app,
            root,
            shots: Arc::new(crate::shot::Status::default()),
            shot_pending: None,
            shots_saved_seen: 0,
            shots_failed_seen: 0,
            emu: None,
            emu_stem: None,
            cheevos: None,
            link_wire: None,
            room_wires: Vec::new(),
            room_cable_buffer: Vec::new(),
            room_attached: false,
            room_announced: None,
            room_remote_start: false,
            room_join_frame: None,
            room_join_pending: false,
            room_preview_rx: None,
            room_preview_sent: HashSet::new(),
            room_join_at: None,
            room_roster_sent: None,
            room_name_sent: None,
            room_ready_sent: false,
            pending_mode: None,
            pending_joins: Vec::new(),
            room_seen_name: vec![None; crate::room::MAX_SEATS as usize],
            room_seen_ready: vec![false; crate::room::MAX_SEATS as usize],
            room_status_at: None,
            pending_seat: None,
            link_attached: false,
            link_handshake: None,
            link_state_seen: 0,
            link_state_at: Instant::now(),
            run_marker: None,
            peer_game: None,
            core_noted: None,
            announced: None,
            last_heard: Instant::now(),
            pinged: Instant::now(),
            wire_since: None,
            refused_rom: None,
            cross: None,
            cross_refused: None,
            cross_noted: None,
            solo_noted: None,
            waiting_noted: None,
            speed_note: None,
            peer_alive: false,
            game_seen: None,
            time_sent: false,
            following: None,
            ended_rom: None,
            ended_at: None,
            pending_wire: Vec::new(),
            attached_at: None,
            bgm,
            bgm_hold_until: None,
            switch_sfx_cfg,
            switch_sfx_gen: 0,
            switch_sfx_stamp,
            switch_sfx_cache: std::collections::HashMap::new(),
            sink,
            pad: Pad::default(),
            dpad_guard: crate::input::dpad_guard::DpadGuard::default(),
            secondary_pads: std::array::from_fn(|_| Pad::default()),
            inputs,
            registry,
            router,
            rewinding: false,
            fast: false,
            motor: 0,
            pulse: None,
            prefetch: Prefetch::default(),
            restart_in_place: false,
            reloading: false,
            driven: false,
        }
    }

    pub fn play_sfx(&mut self, sfx: Sfx) {
        if sfx == Sfx::Eject {
            // Wait until the eject click finishes before fading shelf BGM back in.
            let secs = (sfx.lead() + sfx.tail() + 0.08).max(0.15);
            self.bgm_hold_until = Some(Instant::now() + Duration::from_secs_f32(secs));
        }
        let ring = self.sink.ring();
        let rate = ring.sample_rate();
        if rate == 0 {
            return;
        }
        let mut samples = sfx.render(rate);
        crate::audio::volume::apply(&mut samples, self.app.output_volume());
        ring.mix(&samples);
    }

    fn reload_switch_sfx_if_needed(&mut self) {
        let gen = self.app.sfx_generation();
        let stamp = self.app.root().and_then(|root| {
            std::fs::metadata(crate::audio::switch_sfx::config_path(root))
                .ok()
                .and_then(|m| m.modified().ok().map(|t| (t, m.len())))
        });
        let gen_changed = gen != 0 && gen != self.switch_sfx_gen;
        let file_changed = stamp != self.switch_sfx_stamp;
        if !gen_changed && !file_changed {
            return;
        }
        self.switch_sfx_gen = gen;
        self.switch_sfx_stamp = stamp;
        if let Some(root) = self.app.root() {
            self.switch_sfx_cfg = crate::audio::switch_sfx::read_config(root);
        }
        self.switch_sfx_cache.clear();
    }

    pub fn play_switch_sfx(&mut self, target: &str) {
        self.reload_switch_sfx_if_needed();
        if !self.switch_sfx_cfg.enabled {
            return;
        }
        let spec = crate::audio::switch_sfx::resolve_spec(&self.switch_sfx_cfg, None, target);
        self.mix_switch_sound(&spec);
    }

    /// Plays the shared cartridge-switch tick.  `preview` carries the builtin
    /// spec chosen on the handheld so the audition is immediate; ordinary shelf
    /// steps use the persisted `cart_sfx` choice (or stay silent when `off`).
    pub fn play_cart_switch_sfx(&mut self, preview: Option<&'static str>) {
        self.reload_switch_sfx_if_needed();
        let spec = match preview {
            Some(spec) => spec.to_string(),
            None => match crate::audio::switch_sfx::cart_sfx_spec(&self.switch_sfx_cfg.cart_sfx) {
                Some(spec) => spec.to_string(),
                None => return,
            },
        };
        self.mix_switch_sound(&spec);
    }

    /// Mixes one platform-switch / cartridge-switch spec over the running BGM
    /// (same cache and volume for both families of switch sounds).
    fn mix_switch_sound(&mut self, spec: &str) {
        if spec.is_empty() || spec == "none" {
            return;
        }
        let ring = self.sink.ring();
        let rate = ring.sample_rate();
        if rate == 0 {
            return;
        }
        let cache_key = format!("{spec}@{rate}");
        let base = self.switch_sfx_cache.entry(cache_key).or_insert_with(|| {
            crate::audio::switch_sfx::render_spec_stereo(
                self.app.root(),
                &spec,
                rate,
                1.0,
            )
        });
        if base.is_empty() {
            return;
        }
        let mut samples = base.clone();
        let gain = (self.switch_sfx_cfg.volume as f32 / 100.0).clamp(0.0, 1.0);
        if (gain - 1.0).abs() > 0.001 {
            for s in &mut samples {
                *s = (*s as f32 * gain).clamp(-32768.0, 32767.0) as i16;
            }
        }
        crate::audio::volume::apply(&mut samples, self.app.output_volume());
        ring.mix(&samples);
    }

    pub fn audio_queued(&self) -> usize {
        self.sink.ring().queued_frames()
    }

    pub fn audio_ring(&self) -> std::sync::Arc<Ring> {
        self.sink.ring()
    }

    pub fn rumble(&mut self, strength: u16) {
        if strength == self.motor {
            return;
        }
        self.motor = strength;
        self.app.set_rumble(strength);
    }

    pub fn prefetching(&self) -> Option<&std::path::Path> {
        self.prefetch.reading()
    }

    pub fn core_rumble(&self) -> Option<&Rumble> {
        self.emu.as_ref().map(EmuHandle::rumble)
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    pub fn emu(&self) -> Option<&EmuHandle> {
        self.emu.as_ref()
    }

    /// The controller profiles the running session is using (tests, settings
    /// UI diagnostics).
    pub fn controller_registry(&self) -> &ControllerRegistry {
        &self.registry
    }

    /// Whether one player currently holds a logical button after the
    /// player-wide OR merge (used by the input routing tests and diagnostics).
    pub fn player_held(&self, slot: PlayerSlot, btn: Btn) -> bool {
        self.router.held(slot, btn)
    }

    /// Publish the core's rotation request to the app, which owns the picture
    /// geometry.  The worker learns it while loading, so this runs every frame
    /// and only writes when the answer changes (one atomic load otherwise).
    ///
    /// `None` is "the core never asked": the app then keeps the DAT's flag as a
    /// fallback.  With no emulator at all (shelf, menus, between games) the
    /// rotation is cleared, so a finished TATE board cannot leak its geometry
    /// into the next cartridge.
    pub fn sync_core_rotation(&mut self) {
        let rotation = self.emu.as_ref().and_then(EmuHandle::rotation);
        if self.app.core_rotation() != rotation {
            self.app.set_core_rotation(rotation);
        }
    }

    /// Publish the size of the frame the core actually hands over, so the app can
    /// crop the black margin the wrapper pads the machine canvas with.  Cleared
    /// between games, exactly like the rotation.
    pub fn sync_core_picture(&mut self) {
        let picture = self.emu.as_ref().and_then(EmuHandle::video_size);
        if self.app.core_picture() != picture {
            self.app.set_core_picture(picture);
        }
    }

    pub fn set_driven(&mut self, driven: bool) {
        self.driven = driven;
        if let Some(emu) = &self.emu {
            emu.set_driven(driven);
        }
    }

    pub fn step_emulator(&self, present: Duration, timeout: Duration) -> bool {
        self.emu.as_ref().is_some_and(|emu| {
            emu.tick(present);
            emu.wait_frame(timeout)
        })
    }

    pub fn frame(&self) -> Option<FrameRef> {
        self.emu.as_ref().and_then(|e| e.latest_frame())
    }

    pub fn core_settling(&self) -> bool {
        self.emu
            .as_ref()
            .is_some_and(|e| e.state() == CoreState::Loading)
    }

    pub fn has_core(&self) -> bool {
        self.emu.is_some()
    }

    pub fn frame_ready(&self) -> bool {
        self.emu.as_ref().is_some_and(EmuHandle::frame_ready)
    }

    pub fn frames_published(&self) -> u64 {
        self.emu.as_ref().map_or(0, EmuHandle::published_count)
    }

    pub fn observed_speed(&self) -> Option<Speed> {
        self.emu.as_ref().map(EmuHandle::observed_speed)
    }

    pub fn frames_taken(&self) -> u64 {
        self.emu.as_ref().map_or(0, EmuHandle::frames_taken)
    }

    /// Why the core is currently paused, for the host trace log.
    pub fn pause_reason(&self) -> Option<&'static str> {
        self.speed_note
    }

    /// Whether the hold-to-rewind key is down.  The emu thread is told this
    /// every frame; exposed for tests and diagnostics.
    pub fn rewinding(&self) -> bool {
        self.rewinding
    }

    pub fn game_visible(&self) -> bool {
        self.app.game_visible()
    }

    /// Feed raw built-in-pad events.
    ///
    /// Existing callers and tests keep this entry point: it is the built-in
    /// source wrapper around [`Session::feed_source_events`], so all the old
    /// single-controller behavior is unchanged.
    pub fn feed(&mut self, events: impl IntoIterator<Item = RawEvent>, now: Millis) {
        self.feed_source_events(
            events.into_iter().map(|event| {
                SourceEvent::Event(SourcedEvent {
                    source: SourceId::builtin(),
                    event,
                })
            }),
            now,
        );
    }

    /// Feed a source-aware batch: controllers appearing, their button edges,
    /// and disconnects, in the order the backend produced them.
    ///
    /// A source's `Up` only clears that source's state.  P1's logical game
    /// buttons are then merged with the player-wide OR before they reach the
    /// app/pad; P2–P4 go straight to their own core input port.
    pub fn feed_source_events(
        &mut self,
        events: impl IntoIterator<Item = SourceEvent>,
        now: Millis,
    ) {
        let ctx = InputContext {
            now,
            platform: self.app.platform(),
            in_game: self.app.in_game(),
            button_layout: self.app.button_layout_for(self.app.platform()),
            pad_layout: self.pad_layout(),
            layouts_active: self.playing() && !self.showing_polaroids(),
            display_chord_phase: matches!(self.app.platform(), Platform::Md | Platform::Sfc)
                && matches!(self.app.phase(), Phase::Playing { .. }),
        };
        self.ensure_builtin_source();
        self.app.set_select_held(self.p1_select_held());

        // Which P1 sources are holding MENU.  The first press opens the menu;
        // a second P1 pad pressing MENU while it is already held must not open
        // it again (the plan's OR rule for system actions).
        let mut menu_holders: BTreeSet<ControllerId> = self
            .inputs
            .iter()
            .filter(|(_, state)| state.slot == PlayerSlot::P1 && state.menu_down)
            .map(|(id, _)| id.clone())
            .collect();

        let mut actions = Vec::new();
        for event in events {
            match event {
                SourceEvent::Connected(info) => {
                    let released = self.connect_source(info);
                    self.release_router_edges(released, ctx.pad_layout, &mut actions);
                }
                SourceEvent::Disconnected(source) => {
                    let id = controller_id(&source);
                    self.app.set_controller_connected(&id, false);
                    let released = self.release_source_actions(&id, &ctx, &menu_holders);
                    for action in released {
                        self.queue_source_action(&id, action, ctx.pad_layout, &mut actions);
                    }
                    self.inputs.remove(&id);
                    let dangling = self.router.disconnect(&id);
                    self.release_router_edges(dangling, ctx.pad_layout, &mut actions);
                    menu_holders.remove(&id);
                }
                SourceEvent::Event(sourced) => {
                    let id = controller_id(&sourced.source);
                    if !self.inputs.contains_key(&id) {
                        // Normally Connected comes first; accept an event that
                        // raced ahead of it as a fresh connection.
                        let info = SourceInfo {
                            id: sourced.source.clone(),
                            name: id.to_string(),
                            vendor: 0,
                            product: 0,
                        };
                        let released = self.connect_source(info);
                        self.release_router_edges(released, ctx.pad_layout, &mut actions);
                    }
                    let select_held = self.p1_select_held();
                    let mut per = self.feed_one(&id, sourced.event, &ctx, select_held);
                    // The P1 system layer is OR-merged too: while one P1 pad
                    // already holds MENU, a second one pressing it must not
                    // open a second menu (or cancel the first one's hold).
                    let other_menu = menu_holders.iter().any(|other| other != &id);
                    if other_menu {
                        per.retain(|action| {
                            !matches!(
                                action,
                                Action::QuickMenu
                                    | Action::GameMenu
                                    | Action::MenuUp
                                    | Action::Eject
                            )
                        });
                    }
                    for action in per {
                        self.queue_source_action(&id, action, ctx.pad_layout, &mut actions);
                    }
                    let held = self
                        .inputs
                        .get(&id)
                        .is_some_and(|state| state.slot == PlayerSlot::P1 && state.menu_down);
                    if held {
                        menu_holders.insert(id.clone());
                    } else {
                        menu_holders.remove(&id);
                    }
                }
                SourceEvent::Analog(sourced) => {
                    let id = controller_id(&sourced.source);
                    if !self.inputs.contains_key(&id) {
                        let info = SourceInfo {
                            id: sourced.source.clone(),
                            name: id.to_string(),
                            vendor: 0,
                            product: 0,
                        };
                        let released = self.connect_source(info);
                        self.release_router_edges(released, ctx.pad_layout, &mut actions);
                    }
                    let mut stick = self.router.source_stick(&id);
                    match sourced.event.axis {
                        slot_input::AnalogAxis::LeftX => stick.x = sourced.event.value,
                        slot_input::AnalogAxis::LeftY => stick.y = sourced.event.value,
                        slot_input::AnalogAxis::RightX => stick.rx = sourced.event.value,
                        slot_input::AnalogAxis::RightY => stick.ry = sourced.event.value,
                    }
                    self.router.set_stick(&id, stick);
                }
            }
            self.app.set_select_held(self.p1_select_held());
        }

        // Timer-driven gestures belong to the P1 system player only.  With
        // two P1 sources only the first menu holder owns the hold-to-eject.
        let p1_sources: Vec<ControllerId> = self
            .inputs
            .iter()
            .filter(|(_, state)| state.slot == PlayerSlot::P1)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &p1_sources {
            let Some(state) = self.inputs.get_mut(id) else {
                continue;
            };
            let mut ticked = state.gestures.tick(now);
            if menu_holders.len() > 1 && menu_holders.iter().next() != Some(id) {
                ticked.retain(|action| !matches!(action, Action::Eject));
            }
            for action in ticked {
                self.queue_source_action(id, action, ctx.pad_layout, &mut actions);
            }
        }

        for action in actions {
            self.act(action);
        }
        // Gesture actions can be emitted one feed late (a SELECT hold becomes a
        // chord): re-align the app with the physical key before the pad is
        // rebuilt, or a stale synthetic SELECT-down keeps splitting L/R.
        self.app.set_select_held(self.p1_select_held());
        self.sync_input_reload();
        self.sync_pad();
    }

    /// Create/enforce the built-in source.  It is always P1 and cannot be
    /// reassigned, but a node disconnect may have removed its runtime state.
    fn ensure_builtin_source(&mut self) {
        let builtin = ControllerId::builtin();
        if !self.inputs.contains_key(&builtin) {
            self.inputs
                .insert(builtin.clone(), InputState::for_slot(PlayerSlot::P1));
        }
        if let Some(state) = self.inputs.get_mut(&builtin) {
            state.slot = PlayerSlot::P1;
        }
        if self.router.slot_of(&builtin) != PlayerSlot::P1 {
            let pad_layout = self.pad_layout();
            let released = self.router.assign(builtin, PlayerSlot::P1);
            let mut actions = Vec::new();
            self.release_router_edges(released, pad_layout, &mut actions);
            for action in actions {
                self.act(action);
            }
        }
    }

    /// Register a controller.  An external pad gets its profile created on the
    /// first connection and keeps the player slot assigned to it afterwards.
    fn connect_source(&mut self, info: SourceInfo) -> Vec<(PlayerSlot, Btn)> {
        let id = controller_id(&info.id);
        if id.is_builtin() {
            self.ensure_builtin_source();
            return Vec::new();
        }
        let slot = self
            .registry
            .ensure_external(id.clone(), info.name.clone(), info.vendor, info.product)
            .player;
        let state = self.inputs.entry(id.clone()).or_default();
        state.slot = slot;
        self.app.set_controller_connected(&id, true);
        eprintln!(
            "slot: controller {id} (\"{}\") -> {}",
            info.name,
            slot.label()
        );
        self.router.assign(id, slot)
    }

    /// The slot a live source currently plays in.
    fn source_slot(&self, id: &ControllerId) -> PlayerSlot {
        self.router.slot_of(id)
    }

    fn p1_select_held(&self) -> bool {
        self.inputs
            .values()
            .any(|state| state.slot == PlayerSlot::P1 && state.select_down)
    }

    fn queue_source_action(
        &mut self,
        source: &ControllerId,
        action: Action,
        pad_layout: PadLayout,
        out: &mut Vec<Action>,
    ) {
        let slot = self.source_slot(source);
        if slot == PlayerSlot::P1 {
            match action {
                Action::GbaDown(btn) => {
                    if self.router.press(source, btn) {
                        out.push(action);
                    }
                }
                Action::GbaUp(btn) => {
                    if self.router.release(source, btn) {
                        out.push(action);
                    }
                }
                _ => out.push(action),
            }
            return;
        }
        let Some(port) = slot.port() else {
            return;
        };
        let Some(pad) = self.secondary_pads.get_mut(port - 1) else {
            return;
        };
        pad.apply_for(action, pad_layout);
    }

    /// Route an `Up` the router already decided on (a slot change or a
    /// disconnect released it directly).  P1's edges join the caller's action
    /// queue so they stay ordered with the source's own synthetic releases;
    /// P2–P4 only own a pad mask, which can be cleared at once.
    fn release_router_edges(
        &mut self,
        released: Vec<(PlayerSlot, Btn)>,
        pad_layout: PadLayout,
        out: &mut Vec<Action>,
    ) {
        for (slot, btn) in released {
            if slot == PlayerSlot::P1 {
                out.push(Action::GbaUp(btn));
            } else if let Some(port) = slot.port() {
                if let Some(pad) = self.secondary_pads.get_mut(port - 1) {
                    pad.apply_for(Action::GbaUp(btn), pad_layout);
                }
            }
        }
    }

    /// A pad went away: feed synthetic releases through its own pipeline so its
    /// rewind/fast-forward latch and game buttons stop, then drop all remaining
    /// contributions.  No other source's state is touched.
    fn release_source_actions(
        &mut self,
        id: &ControllerId,
        ctx: &InputContext,
        menu_holders: &BTreeSet<ControllerId>,
    ) -> Vec<Action> {
        let pressed = match self.inputs.get(id) {
            Some(state) => state.pressed.clone(),
            None => Vec::new(),
        };
        let mut actions = Vec::new();
        for btn in pressed {
            if !self.inputs.contains_key(id) {
                break;
            }
            let select_held = self.p1_select_held();
            actions.extend(self.feed_one(id, RawEvent::Up(btn), ctx, select_held));
        }
        if let Some(state) = self.inputs.get_mut(id) {
            actions.extend(state.gestures.tick(ctx.now));
            // A latched fast-forward must not outlive the pad that armed it.
            actions.extend(state.gestures.drop_ff_latch());
            state.pressed.clear();
            state.custom_held.clear();
            state.select_down = false;
            state.menu_down = false;
        }
        let other_menu =
            self.inputs.iter().any(|(other, state)| {
                other != id && state.slot == PlayerSlot::P1 && state.menu_down
            }) || menu_holders.iter().any(|other| other != id);
        if other_menu {
            // Another P1 pad still holds MENU: this disconnect must not fire
            // the hold-to-eject or cancel the menu hold.
            actions.retain(|action| {
                !matches!(
                    action,
                    Action::QuickMenu | Action::MenuUp | Action::GameMenu | Action::Eject
                )
            });
        }
        actions
    }

    /// Reload every saved profile and apply assignment changes to the running
    /// session.  The settings UI's "controllers changed" flag calls this; it is
    /// also a public manual trigger for hosts that have no App flag.
    pub fn reload_controllers(&mut self) {
        self.registry.reload();
        log_custom_shortcuts(&self.registry.builtin().shortcuts);
        self.sync_controller_slots();
    }

    /// Re-read the App's reload flags once per frame.
    fn sync_input_reload(&mut self) {
        let mut reload = self.app.take_controllers_reload();
        reload |= self.app.take_controls_reload();
        reload |= self.app.take_shortcut_reload();
        if reload {
            self.reload_controllers();
        }
    }

    fn sync_controller_slots(&mut self) {
        let pad_layout = self.pad_layout();
        let ids: Vec<ControllerId> = self.inputs.keys().cloned().collect();
        let mut released = Vec::new();
        for id in ids {
            let slot = if id.is_builtin() {
                PlayerSlot::P1
            } else {
                self.registry
                    .get(&id)
                    .map_or(PlayerSlot::None, |profile| profile.player)
            };
            if let Some(state) = self.inputs.get_mut(&id) {
                state.slot = slot;
            }
            released.extend(self.router.assign(id, slot));
        }
        let mut actions = Vec::new();
        self.release_router_edges(released, pad_layout, &mut actions);
        for action in actions {
            self.act(action);
        }
    }

    /// Decode one raw event for its own source and return the actions the
    /// player should see.  Per-source state means a release or remap on one
    /// pad cannot clear or remap another pad.
    fn feed_one(
        &mut self,
        source: &ControllerId,
        ev: RawEvent,
        ctx: &InputContext,
        select_held: bool,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let (controls, shortcuts) = match self.registry.get(source) {
            Some(profile) => (profile.controls, profile.shortcuts),
            None => (Controls::default(), ShortcutKeys::default()),
        };
        // The factory shortcut table is the gesture layer itself: SELECT+Up,
        // SELECT+R1, MENU+key ... are handled there with chord bookkeeping.
        // Only a table the user actually changed is consulted first.  This
        // keeps the old "no shortcuts.txt" behavior now that the built-in
        // profile always carries a migrated copy of the factory defaults.
        let shortcuts = (shortcuts != ShortcutKeys::default()).then_some(shortcuts);
        let profile_layout = if source.is_builtin() {
            ctx.button_layout
        } else {
            self.registry
                .get(source)
                .map_or(slot_store::ButtonLayout::Off, |profile| profile.layout)
        };
        let layout = if ctx.layouts_active {
            profile_layout
        } else {
            slot_store::ButtonLayout::Off
        };
        // The map is per cartridge platform: a GBA-only remap must leave the
        // Famicom games on their own buttons.  A machine's own map only counts
        // inside a running game: the shelf and menus keep the fallback map.
        let controls = if ctx.in_game {
            controls.effective(ctx.platform)
        } else {
            controls.fallback_only()
        };
        let Some(state) = self.inputs.get_mut(source) else {
            return actions;
        };
        let slot = state.slot;

        // The MD six-button C/Z and the SFC's own L/R reach the game as plain
        // shoulders; SELECT+L2/R2 is the picture chord on both.  Claim it before
        // the shortcut table, and only for the P1 system player.  It is claimed
        // per source: a SELECT on another pad must not arm this pad's chord.
        if slot == PlayerSlot::P1 && ctx.display_chord_phase && select_held {
            match ev {
                RawEvent::Down(btn @ (Btn::L2 | Btn::R2)) => {
                    self.app.set_select_held(true);
                    self.app.apply(Action::GbaDown(btn));
                    self.pad.apply_for(Action::GbaUp(btn), ctx.pad_layout);
                    return actions;
                }
                RawEvent::Up(btn @ (Btn::L2 | Btn::R2)) => {
                    // Do not swallow the release.  A shoulder that was already
                    // held (rewind / fast-forward) before SELECT armed the chord
                    // never came through this branch on its press, so the
                    // gesture layer still needs the release to stop it.
                    self.app.apply(Action::GbaUp(btn));
                    self.pad.apply_for(Action::GbaUp(btn), ctx.pad_layout);
                }
                _ => {}
            }
        }
        if let RawEvent::Up(btn) = ev {
            let mut consumed = false;
            if let Some(at) = state.custom_held.iter().position(|(held, _)| *held == btn) {
                let (_, action) = state.custom_held.remove(at);
                consumed = true;
                if let Some(release) = custom_release(action) {
                    actions.push(release);
                }
            }
            state.pressed.retain(|held| *held != btn);
            if btn == Btn::Select {
                state.select_down = false;
            }
            if btn == Btn::Menu {
                state.menu_down = false;
            }
            if consumed {
                return actions;
            }
        }
        if let RawEvent::Down(btn) = ev {
            let was_held = state.pressed.contains(&btn);
            if !was_held {
                state.pressed.push(btn);
            }
            if btn == Btn::Select {
                state.select_down = true;
            } else if btn == Btn::Menu {
                state.menu_down = true;
            } else if !was_held && slot == PlayerSlot::P1 {
                if let Some(action) = shortcuts.and_then(|keys| {
                    custom_shortcut(
                        &keys,
                        btn,
                        state.select_down,
                        state.menu_down,
                        &state.pressed,
                    )
                }) {
                    if state.menu_down {
                        // MENU opens the game menu on the press.  A MENU+key
                        // custom shortcut owns that press: drop the still-queued
                        // QuickMenu and dismiss a menu opened a frame earlier.
                        actions.retain(|queued| !matches!(queued, Action::QuickMenu));
                        self.app.dismiss_in_game_menu();
                    }
                    // One line per custom shortcut press: when a stray binding
                    // makes START save a state, the log says so.
                    eprintln!(
                        "slot: shortcut: {action:?} from {btn:?} (source {source}, select={} menu={})",
                        state.select_down, state.menu_down
                    );
                    state.custom_held.push((btn, action));
                    actions.push(action);
                    return actions;
                }
            }
        }

        if slot == PlayerSlot::P1 {
            if let Some(ev) = state.remap.feed_with(ev, layout, &controls) {
                actions.extend(state.gestures.feed(ev, ctx.now));
            }
        } else if slot != PlayerSlot::None {
            // P2–P4 are pure game players: no gestures, no shortcuts, no menu.
            if let Some(ev) = state.remap.feed_with(ev, layout, &controls) {
                match ev {
                    RawEvent::Down(btn) => actions.push(Action::GbaDown(btn)),
                    RawEvent::Up(btn) => actions.push(Action::GbaUp(btn)),
                }
            }
        }
        actions
    }

    /// 当前核心用哪张按键表：只有 FBNeo（街机 / NeoGeo）走六键布局，
    /// 其余核心仍是卡带的同名映射。
    fn pad_layout(&self) -> PadLayout {
        // The Mega Drive gets its own table: libretro's B/Y/A are MD A/B/C, so
        // the stock ids make the panel labels lie (A plays C).
        if self.app.platform() == slot_store::Platform::Md {
            return PadLayout::Md;
        }
        match self.app.core() {
            slot_store::Core::Fbneo => PadLayout::Arcade,
            _ => PadLayout::Default,
        }
    }

    fn sync_pad(&mut self) {
        for btn in self.app.taken_buttons() {
            self.pad.apply(Action::GbaUp(*btn));
        }
        if self.emu.is_none() {
            for pad in &mut self.secondary_pads {
                pad.clear();
            }
        }
        if let Some(emu) = &self.emu {
            let now_ms = crate::boot_time::ms().max(0.0) as u64;
            let filtered = self
                .dpad_guard
                .filter(self.pad.mask(), self.app.dpad_guard(), now_ms);
            emu.set_input_port(0, pad_mask(filtered, self.app.arcade_coin_down()));
            for (at, pad) in self.secondary_pads.iter().enumerate() {
                emu.set_input_port(at + 1, pad.mask());
            }
            emu.set_stick_port(0, self.router.stick(PlayerSlot::P1));
            emu.set_stick_port(1, self.router.stick(PlayerSlot::P2));
            emu.set_stick_port(2, self.router.stick(PlayerSlot::P3));
            emu.set_stick_port(3, self.router.stick(PlayerSlot::P4));
        }
    }

    fn bridge_link(&mut self, f: impl FnOnce(&mut App)) {
        let had_link = self.app.link_active();
        f(&mut self.app);
        if had_link && !self.app.link_active() {
            if let Some(emu) = &self.emu {
                emu.end_link();
            }
        }
    }

    /// Persist the ids the emu thread just triggered and show one notice per
    /// newly unlocked achievement. The record file is the source of truth; a
    /// failed write still leaves the runtime's in-memory dedupe intact.
    ///
    /// 这一局用过金手指就**只把 id 抽掉、不落盘也不弹**（核心那边的解锁状态仍在，
    /// 所以同一局里再关掉金手指也不会补发）。
    fn collect_cheevos(&mut self) {
        let Some(emu) = &self.emu else {
            return;
        };
        let numeric = emu.take_cheevos();
        if numeric.is_empty() {
            return;
        }
        if self.app.achievements_locked() {
            return;
        }
        let Some(set) = self.cheevos.clone() else {
            return;
        };
        let mut ids = Vec::new();
        for id in numeric {
            if let Some(rule) = set.rule(id) {
                ids.push(rule.id.clone());
            }
        }
        if ids.is_empty() {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        match crate::cheevos::record(&self.root, &set.game, &ids, now) {
            Ok(newly) => {
                for id in newly {
                    if let Some(rule) = set.rules.iter().find(|rule| rule.id == id) {
                        let badge = crate::cheevos::badge_rgba(
                            &self.root,
                            &set.game,
                            rule,
                            slot_ui::notice::BADGE_PX,
                        );
                        self.app.queue_achievement_notice(
                            "成就解锁",
                            format!("{} · +{}", rule.title, rule.points),
                            badge,
                        );
                    }
                }
            }
            Err(error) => eprintln!("slot: achievements: {error}"),
        }
    }

    fn act(&mut self, action: Action) {
        if trace() {
            eprintln!("slot: {action:?} in {:?}", self.app.phase());
        }
        if action == Action::Screenshot {
            self.request_shot();
        }
        match action {
            Action::RewindStart => self.rewinding = true,
            Action::RewindStop => self.rewinding = false,
            Action::FfStart => self.fast = true,
            Action::FfStop => self.fast = false,
            _ => {}
        }
        let menu = self.overlaid();
        let select_held = self.p1_select_held();
        self.bridge_link(|app| {
            // The gesture layer may emit a synthetic SELECT-up when it turns
            // the hold into a chord. The physical key is still down: keep the
            // MD display chord armed until the real release.
            if select_held {
                app.set_select_held(true);
            }
            app.apply(action)
        });
        if matches!(
            action,
            Action::VolumeUp | Action::VolumeDown | Action::MuteToggle
        ) {
            if let Some(emu) = &self.emu {
                emu.set_volume(self.app.output_volume());
            }
        }
        if menu || self.overlaid() {
            self.pad.clear();
        self.dpad_guard.reset();
        } else if self.app.takes_from_the_game(action) {
            if let Action::GbaDown(btn) | Action::GbaUp(btn) = action {
                self.pad.apply_for(Action::GbaUp(btn), self.pad_layout());
            }
        } else {
            self.pad.apply_for(action, self.pad_layout());
        }
        self.sync_rumble();
    }

    /// 玩家按下截图：把落点和时间戳算好，等这一帧渲染完再读像素。
    ///
    /// 同一时刻只允许一张在飞：整屏读回会逼 GPU 同步，连按没有意义，还会把
    /// 两帧的读回叠在一起。
    fn request_shot(&mut self) {
        let Some(stem) = self.app.seated_cart().map(|cart| cart.stem.clone()) else {
            return;
        };
        let stamp = slot_store::format_stamp(self.app.wall_secs());
        let Some(job) = crate::shot::target(&self.root, self.app.platform(), &stem, &stamp) else {
            eprintln!("slot: shot: {stem} 同一秒的截图文件名用光了");
            return;
        };
        if !self.shots.begin() {
            eprintln!("slot: shot: 上一张还在写卡，这次按键丢掉");
            return;
        }
        self.shot_pending = Some((job, Instant::now()));
    }

    /// 渲染线程这一帧的最后一件事：把整屏像素读回来交给写卡线程。
    ///
    /// 必须在 `surface.swap()` 之前调用——此刻默认帧缓冲里就是面板上那一帧
    /// （遮罩、边框、护眼增益全在）。
    pub(crate) fn capture_shot(&mut self, compositor: &Compositor, window: (u32, u32)) {
        let Some((job, _)) = self.shot_pending.take() else {
            return;
        };
        let rgba = compositor.read_default_frame(window);
        if rgba.is_empty() {
            self.shots.finish(false);
            return;
        }
        crate::shot::spawn(job, rgba, window, self.shots.clone());
    }

    /// 写卡线程完成时给玩家一句话：成功只在图真正落盘之后才说。
    fn poll_shots(&mut self) {
        // 按下之后一帧都没渲染就作废（关机、切换前端）：不弹失败，只把名额
        // 放掉，免得下一局再也截不了图。
        if let Some((_, since)) = &self.shot_pending {
            if since.elapsed() > Duration::from_secs(1) {
                self.shot_pending = None;
                self.shots.cancel();
                eprintln!("slot: shot: 这一帧没有渲染，截图请求作废");
            }
        }
        let (saved, failed) = self.shots.counts();
        if saved != self.shots_saved_seen {
            self.shots_saved_seen = saved;
            self.app.shot_toast(true);
        }
        if failed != self.shots_failed_seen {
            self.shots_failed_seen = failed;
            self.app.shot_toast(false);
        }
    }

    /// Read the host's first mode announcement.  Pair/room is a property of the
    /// socket, not something the joiner may infer from a SEAT timeout.
    fn poll_pending_mode(&mut self) -> bool {
        let Some(mut pending) = self.pending_mode.take() else {
            return false;
        };
        let mut mode = None;
        let mut budget = 8usize;
        while budget > 0 {
            match pending.transport.try_recv() {
                Some(frame) => {
                    budget -= 1;
                    if let Some(decoded) = crate::cable::decode_link_mode_game(&frame) {
                        mode = Some(decoded);
                        break;
                    }
                    pending.first.push(frame);
                }
                None => break,
            }
        }
        if let Some((version, mode, capacity, peer_game)) = mode {
            if version != crate::cable::LINK_PROTOCOL_VERSION {
                crate::link_log::warn(format!(
                    "link: peer protocol version {version} != {}; refusing the link",
                    crate::cable::LINK_PROTOCOL_VERSION
                ));
                self.app.link_incompatible(true);
                return true;
            }
            // The handshake carries the host's cart: refuse a different game
            // before this socket becomes a cable, not after its 1 MB state has
            // overwritten this game's save (2026-12-05: a Ruby host attached to
            // a Sapphire joiner, and the room's characters came out wrong).
            if mode == crate::cable::LinkMode::Pair && self.cable_link() {
                if let (Some(own), Some(peer)) = (self.current_game(), peer_game) {
                    if !own.agrees(&peer) {
                        crate::link_log::warn(format!(
                            "link: the host is playing {:?} ({}), this device is on {:?} ({}); refusing the pair before any state moves",
                            peer.name,
                            crate::rom_id::digest_hex(&peer.rom),
                            own.name,
                            crate::rom_id::digest_hex(&own.rom)
                        ));
                        self.app.game_mismatch();
                        return true;
                    }
                }
            }
            match mode {
                crate::cable::LinkMode::Pair => {
                    // A joiner may still hold Four from an earlier room; the
                    // host has explicitly said this socket is a pair cable.
                    self.app.set_link_capacity(LinkCapacity::Two);
                    crate::link_log::debug("link: host mode=pair");
                    self.begin_pair_wire(pending.client_id, pending.first, pending.transport);
                }
                crate::cable::LinkMode::Room => {
                    if capacity < LinkCapacity::Four.count() || !self.app.four_pad_capable() {
                        crate::link_log::warn(format!(
                            "link: host mode=room capacity={capacity}, but this machine/game cannot join it"
                        ));
                        self.app.link_incompatible(false);
                        return true;
                    }
                    crate::link_log::debug(format!(
                        "link: host mode=room capacity={capacity}; waiting for SEAT"
                    ));
                    self.pending_seat = Some(PendingSeat {
                        transport: pending.transport,
                        first: pending.first,
                        since: Instant::now(),
                    });
                }
            }
            return true;
        }
        if pending.since.elapsed() >= LINK_MODE_WAIT {
            crate::link_log::warn("link: no LINK_MODE from the host; refusing an old protocol");
            self.app.link_incompatible(true);
            return true;
        }
        self.pending_mode = Some(pending);
        false
    }

    /// Hand a late room wire to the emulator, which snapshots the core at its
    /// current room frame and adds the seat there.
    fn poll_late_room_joiner(&mut self) {
        let Some((seat, mut wire)) = self.app.take_late_room_joiner() else {
            return;
        };
        let Some(game) = self.current_game() else {
            crate::link_log::warn("room: late joiner has no current game; closing the wire");
            wire.send_end();
            self.app.release_room_seat(seat);
            return;
        };
        wire.send(NETPACKET_RELIABLE, &crate::cable::game_start_packet(&game));
        wire.send(NETPACKET_RELIABLE, &crate::cable::room_start_packet());
        // The host's own name, so a late joiner's page names the host instead of
        // falling back to "对方": the normal name packet only goes out while the
        // room is still assembling, and this wire skipped that window.
        let device = self
            .app
            .root()
            .map(crate::linkcfg::read_device_name)
            .unwrap_or_else(crate::linkcfg::default_device_name);
        wire.send(NETPACKET_RELIABLE, &crate::cable::name_packet(&device));
        let Some(emu) = &self.emu else {
            crate::link_log::warn("room: late joiner without an emulator");
            wire.send_end();
            self.app.release_room_seat(seat);
            return;
        };
        if !self.room_attached {
            // The room was empty and the host kept playing solo.  Start a
            // fresh room runtime from the current game and put this joiner
            // straight into it instead of sending the host back to the lobby.
            emu.begin_room_host(vec![(seat, wire)], self.link_pairing());
            self.room_attached = true;
            self.link_attached = true;
            self.app.room_peer_joined(seat, None);
            self.app.mark_room_started_from_join();
            self.app.link_paired_now(true);
            self.room_roster_sent = None;
            self.app.room_late_joined(seat);
            crate::link_log::debug(format!(
                "room: late seat {seat} started a room from the host's solo game"
            ));
            return;
        }
        match emu.add_room_seat(seat, wire) {
            Some(Ok(frame)) => {
                crate::link_log::debug(format!("room: late seat {seat} added at frame {frame}"));
                self.app.room_peer_joined(seat, None);
                self.room_roster_sent = None;
                self.app.close_room_panel();
                self.app.room_late_joined(seat);
            }
            Some(Err(error)) => {
                crate::link_log::warn(format!("room: could not add late seat {seat}: {error}"));
                self.app.room_late_join_failed(seat);
                self.app.release_room_seat(seat);
                self.app.close_room_panel();
            }
            None => {
                crate::link_log::warn("room: emulator did not answer the late-seat join");
                self.app.room_late_join_failed(seat);
                self.app.release_room_seat(seat);
                self.app.close_room_panel();
            }
        }
    }

    /// Validate the joiner's LINK_JOIN before handing its wire to a host pair or
    /// a room seat.  This is what lets a new host reject an old client too,
    /// instead of only the other way around.
    fn poll_pending_joins(&mut self) {
        if self.pending_joins.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.pending_joins);
        let mut keep = Vec::new();
        for mut join in pending.drain(..) {
            let mut hello = None;
            let mut budget = 8usize;
            while budget > 0 {
                match join.transport.try_recv() {
                    Some(frame) => {
                        budget -= 1;
                        if let Some(decoded) = crate::cable::decode_link_join_game(&frame) {
                            hello = Some(decoded);
                            break;
                        }
                        join.first.push(frame);
                    }
                    None => break,
                }
            }
            match hello {
                Some((version, flags, peer_game)) => {
                    if version != crate::cable::LINK_PROTOCOL_VERSION {
                        crate::link_log::warn(format!(
                            "link: joiner protocol version {version} != {}; refusing it",
                            crate::cable::LINK_PROTOCOL_VERSION
                        ));
                        if let Some(seat) = join.seat {
                            self.app.room_incompatible(seat, true);
                        } else {
                            self.app.link_incompatible(true);
                        }
                        continue;
                    }
                    if join.seat.is_none() && self.cable_link() {
                        // The joiner's cart rides in LINK_JOIN so a different
                        // game is refused here, before the pair cable opens and
                        // a state from another game is pushed at it.
                        if let (Some(own), Some(peer)) = (self.current_game(), peer_game) {
                            if !own.agrees(&peer) {
                                crate::link_log::warn(format!(
                                    "link: the joiner is playing {:?} ({}), this device is on {:?} ({}); refusing the pair before any state moves",
                                    peer.name,
                                    crate::rom_id::digest_hex(&peer.rom),
                                    own.name,
                                    crate::rom_id::digest_hex(&own.rom)
                                ));
                                self.app.game_mismatch();
                                continue;
                            }
                        }
                    }
                    if let Some(seat) = join.seat {
                        if flags & crate::cable::LINK_JOIN_FOUR_PAD == 0 {
                            crate::link_log::warn(format!(
                                "room: seat {seat} is not four-pad capable; refusing it"
                            ));
                            self.app.room_incompatible(seat, false);
                            continue;
                        }
                        self.room_wires
                            .push((seat, Box::new(ReplayLink::new(join.first, join.transport))));
                        crate::link_log::debug(format!("room: seat {seat} protocol verified"));
                    } else {
                        self.begin_pair_wire(join.client_id, join.first, join.transport);
                    }
                }
                None => {
                    if join.since.elapsed() < LINK_MODE_WAIT {
                        keep.push(join);
                    } else {
                        crate::link_log::warn("link: no LINK_JOIN from the joiner; refusing it");
                        if let Some(seat) = join.seat {
                            self.app.room_incompatible(seat, true);
                        } else {
                            self.app.link_incompatible(true);
                        }
                    }
                }
            }
        }
        self.pending_joins = keep;
    }

    /// Start the ordinary pair-wise session on a socket that did not announce
    /// a four-pad room.
    fn begin_pair_wire(
        &mut self,
        client_id: u16,
        first: Vec<Vec<u8>>,
        transport: Box<dyn LinkChannel>,
    ) {
        // Every link is a session now: the socket is kept between games, so it
        // starts life here rather than inside a worker; `sync_link` hands it to
        // whichever game is running.
        self.link_wire = Some(Box::new(ReplayLink::new(first, transport)));
        self.link_attached = false;
        self.link_handshake = None;
        self.peer_game = None;
        self.app.set_peer_game(None);
        self.announced = None;
        self.peer_alive = false;
        self.game_seen = None;
        self.time_sent = false;
        self.following = None;
        self.ended_rom = None;
        self.ended_at = None;
        self.pending_wire.clear();
        self.attached_at = None;
        self.wire_since = Some(Instant::now());
        // The keepalive clock starts when there is a socket to keep alive, not
        // when the app booted: a device that has been on the shelf for a minute
        // must not call a fresh peer silent.
        self.last_heard = Instant::now();
        self.pinged = Instant::now();
        self.refused_rom = None;
        crate::link_log::debug(format!(
            "link: session socket open ({} client_id {client_id} platform={:?} core={:?} seated={:?} phase={:?})",
            if self.cable_link() { "cable" } else { "netpacket" },
            self.app.platform(),
            self.app.core(),
            self.app.seated_cart().map(|cart| cart.stem.clone()),
            self.app.phase(),
        ));
        // "Linked" is the moment the joiner's clock should match the host.
        self.send_time_sync();
    }

    pub fn update(&mut self, dt: f32) {
        self.poll_shots();
        // An arcade link is a two-machine lockstep with no protocol-level
        // desync check yet: at least record a video/state signature every two
        // seconds, so a divergence shows up in the two logs instead of a
        // silently different picture.
        if let Some(emu) = &self.emu {
            emu.set_link_probe(
                self.app.link_active()
                    && (self.app.arcade_link() || self.app.single_machine_link()),
            );
        }
        self.bridge_link(|app| app.update(dt));
        if let Some(emu) = &self.emu {
            emu.set_volume(self.app.output_volume());
        }
        self.collect_cheevos();
        let progress = self
            .emu
            .as_ref()
            .map(|emu| emu.achievement_progress())
            .unwrap_or_default();
        self.app.set_achievement_progress(progress);
        let progress = self
            .emu
            .as_ref()
            .map(|emu| emu.achievement_progress())
            .unwrap_or_default();
        self.app.set_achievement_progress(progress);
        if !self.app.link_active() {
            self.pending_mode = None;
            self.pending_joins.clear();
            self.pending_seat = None;
        }
        self.poll_pending_joins();
        if self.poll_pending_mode() {
            return;
        }
        if self.app.link_client_id() == Some(0) && (self.room_attached || self.app.room_solo_open())
        {
            self.poll_late_room_joiner();
        }
        if let Some(pending) = self.pending_seat.take() {
            let mut pending = pending;
            let mut seat = None;
            // Read up to eight frames per pass, but keep reading on later
            // passes: capping on the collected total stopped looking once
            // eight unrelated frames had piled up, and a SEAT trailing them
            // was never seen before the fallback fired.
            let mut budget = 8usize;
            while budget > 0 {
                match pending.transport.try_recv() {
                    Some(frame) => {
                        budget -= 1;
                        if let Some(start) = crate::cable::decode_game_start(&frame) {
                            self.app.set_peer_game(Some(start));
                            continue;
                        }
                        if crate::cable::is_room_start(&frame) {
                            self.room_remote_start = true;
                            self.app.room_remote_start();
                            continue;
                        }
                        if crate::cable::is_room_pending(&frame) {
                            self.room_join_pending = true;
                            self.app.set_room_join_pending(true);
                            crate::link_log::debug(
                                "room: host is holding the join for confirmation",
                            );
                            continue;
                        }
                        if let Some(frame) = crate::cable::decode_room_frame(&frame) {
                            self.room_join_frame = Some(frame);
                            crate::link_log::debug(format!(
                                "room: late join frame={frame}; waiting for SEAT"
                            ));
                            continue;
                        }
                        if let Some(reason) = crate::cable::decode_room_reject(&frame) {
                            self.app.room_join_rejected(reason);
                            return;
                        }
                        if crate::cable::is_room_end(&frame) {
                            crate::link_log::debug(
                                "room: host ended the room before a SEAT arrived",
                            );
                            self.app.end_link();
                            return;
                        }
                        if let Some((assigned, capacity)) = crate::cable::decode_seat(&frame) {
                            seat = Some((assigned, capacity));
                            break;
                        }
                        pending.first.push(frame);
                    }
                    None => break,
                }
            }
            if let Some((assigned, capacity)) = seat {
                // The wire is new even when this joiner was in a room before.
                // Name and READY are one-shot on the session, so forgetting to
                // reset these flags leaves the fresh host looking at a seat
                // with `name=None` / not ready forever.
                self.room_name_sent = None;
                self.room_ready_sent = false;
                self.app.set_room_seat(assigned, capacity);
                if self.app.platform() == Platform::Fc {
                    // fceumm needs the Four Score device on its extra ports;
                    // FBNeo already polls four ports for a four-player set.
                    if let Some(emu) = &self.emu {
                        emu.enable_four_player(true);
                    }
                }
                self.room_wires.push((
                    assigned,
                    Box::new(ReplayLink::new(pending.first, pending.transport)),
                ));
                crate::link_log::debug(format!(
                    "room: joined seat {assigned} capacity {capacity} after waiting for SEAT"
                ));
            } else {
                let wait = if self.room_join_pending {
                    Duration::from_secs(25)
                } else {
                    Duration::from_secs(3)
                };
                if pending.since.elapsed() < wait {
                    self.pending_seat = Some(pending);
                    return;
                }
                crate::link_log::warn("link: host said room mode but never sent a SEAT");
                self.app.link_incompatible(false);
            }
        }
        if self.app.link_capacity().is_four()
            && self.four_pad_room()
            && self.app.link_client_id() == Some(0)
        {
            let wires = self.app.take_link_transports();
            if !wires.is_empty() {
                crate::link_log::debug(format!("room: session accepted {} wire(s)", wires.len()));
                for (seat, transport) in wires {
                    self.pending_joins.push(PendingJoin {
                        seat: Some(seat as u8),
                        client_id: 0,
                        transport,
                        first: Vec::new(),
                        since: Instant::now(),
                    });
                }
            }
        } else if let Some((client_id, mut transport)) = self.app.take_link_transport() {
            if client_id == 0 {
                // The host has already sent LINK_MODE; wait for the joiner's
                // LINK_JOIN before starting the pair cable, so an old client is
                // rejected on this side too.
                self.pending_joins.push(PendingJoin {
                    seat: None,
                    client_id,
                    transport,
                    first: Vec::new(),
                    since: Instant::now(),
                });
            } else {
                // Announce our protocol/capability first.  The host validates
                // it before assigning a room seat.  Our game rides along so the
                // pair host can refuse a different cart before its cable opens.
                let join = match self.current_game() {
                    Some(game) => {
                        crate::cable::link_join_packet_with_game(self.app.four_pad_capable(), &game)
                    }
                    None => crate::cable::link_join_packet(self.app.four_pad_capable()).to_vec(),
                };
                transport.send(NETPACKET_RELIABLE, &join);
                // Never guess pair vs room from a timeout.  The host sends
                // LINK_MODE as the first frame on every accepted socket.
                self.pending_mode = Some(PendingMode {
                    client_id,
                    transport,
                    first: Vec::new(),
                    since: Instant::now(),
                });
                crate::link_log::debug("link: waiting for the host's LINK_MODE");
            }
        }
        if let Some(codes) = self.app.cheat_pending.take() {
            if let Some(emu) = &self.emu {
                emu.set_cheats(codes);
            }
        }
        if let Some(p) = self.app.take_gb_palette() {
            if let Some(emu) = &self.emu {
                emu.set_option("mgba_gb_colors", p.core_name());
            }
        }
        if let Some(on) = self.app.take_colour_correction() {
            if let Some((key, value)) = crate::core::colour_option(self.app.core(), on) {
                if let Some(emu) = &self.emu {
                    emu.set_option(key, value);
                }
            }
        }
        // FC 的「无精灵限制」：Web 设置页改的是卡上的文件，掌机每秒比一次值，
        // 变化时把新值推给正在跑的 fceumm（它每帧读 GET_VARIABLE_UPDATE）。
        if let Some(on) = self.app.take_fc_no_sprite_limit() {
            if self.app.core() == Core::Nes {
                if let Some(emu) = &self.emu {
                    emu.set_option(
                        crate::core::FC_NO_SPRITE_LIMIT_OPTION,
                        crate::core::fc_sprite_limit_value(on),
                    );
                }
            }
        }
        if let Some((stem, serial)) = self.app.take_link_reload() {
            self.reload_for_link(&stem, serial);
        }
        let resync = self.emu.as_ref().is_some_and(EmuHandle::take_link_resync);
        if self.app.link_active() {
            if self.emu.as_ref().is_some_and(EmuHandle::peer_mismatch) {
                if self.session_link() {
                    // Session: the cart differs, the pair does not. Drop the
                    // cable, keep the socket, and say so once.
                    self.detach_link(true);
                    self.bridge_link(|app| app.game_mismatch());
                } else {
                    self.bridge_link(|app| app.game_mismatch());
                }
            } else if self.emu.as_ref().is_some_and(EmuHandle::bios_mismatch) {
                self.bridge_link(|app| app.bios_mismatch());
            } else if self.emu.as_ref().is_some_and(EmuHandle::peer_ended) {
                if self.session_link() {
                    // The cable is done even when the room is not: hand the
                    // socket back so a live host can re-arm its listener.
                    self.detach_link(true);
                }
                self.bridge_link(|app| app.peer_ended());
            } else if resync {
                if self.session_link() && self.link_attached {
                    // Frame lockstep was lost (one end restarted its cable).
                    // Drop this cable; the session re-announces and the next
                    // attach re-sends a fresh state, so both ends start at
                    // frame 0 together. No masks can fix a frame-number skew.
                    crate::link_log::warn(
                        "link: the cable lost frame lockstep; re-arming from a fresh state",
                    );
                    self.detach_link(true);
                }
            } else if self.emu.as_ref().is_some_and(EmuHandle::link_lost) {
                if self.session_link() && self.link_attached {
                    // A cable that stalls is not necessarily a dead peer: the
                    // other end may be loading, paused or between carts. Drop
                    // the cable and keep the session; keepalive (five seconds
                    // of silence) is what ends a session.
                    crate::link_log::warn("link: the cable stalled; detaching, the session stays");
                    self.detach_link(true);
                } else {
                    self.app.peer_lost();
                }
            }
        }
        if let Some(sfx) = self.app.take_sfx() {
            self.play_sfx(sfx);
        }
        if let Some(target) = self.app.take_switch_sfx() {
            self.play_switch_sfx(target);
        }
        if let Some(preview) = self.app.take_cart_switch_sfx() {
            self.play_cart_switch_sfx(preview);
        }
        self.sync_link();
        self.sync_core();
        self.sync_reload();
        self.sync_run_marker();
        if !self.has_core() {
            let p1_sources: Vec<ControllerId> = self
                .inputs
                .iter()
                .filter(|(_, state)| state.slot == PlayerSlot::P1)
                .map(|(id, _)| id.clone())
                .collect();
            for id in p1_sources {
                let dropped = match self.inputs.get_mut(&id) {
                    Some(state) => state.gestures.drop_ff_latch(),
                    None => Vec::new(),
                };
                for action in dropped {
                    self.act(action);
                }
            }
        }
        let ready = self.emu.as_ref().is_some_and(EmuHandle::has_published);
        if ready && !self.app.game_ready() {
            launch("first frame shown");
        }
        self.app.set_game_ready(ready);
        self.sync_speed();
        self.sync_rewind_hud();
        self.sync_ff_hud();
        self.sync_rumble();
        self.sync_input_reload();
        self.sync_pad();
        self.sync_bgm();
        let now = self.app.now();
        self.prefetch.browse(self.app.browsed_rom(), now);
    }

    fn sync_bgm(&mut self) {
        let root = self.app.root().map(std::path::Path::to_path_buf);
        if let Some(idx) = self.app.take_bgm_select() {
            self.bgm.select_track(root.as_deref(), idx);
        } else if let Some(forward) = self.app.take_bgm_skip() {
            let _ = self.bgm.skip(root.as_deref(), forward);
        }
        if let Some(cur) = self.bgm.current_track() {
            if self.app.bgm_track_name() != Some(cur.as_str()) {
                self.app.set_bgm_track_name(Some(cur));
            }
        }
        let holding_eject = self
            .bgm_hold_until
            .is_some_and(|until| Instant::now() < until);
        if !holding_eject {
            self.bgm_hold_until = None;
        }
        let emu_live = self.emu.as_ref().is_some_and(EmuHandle::has_published);
        let active = self.app.bgm_allowed() && !holding_eject && !self.has_core();
        self.bgm.update(
            root.as_deref(),
            BgmDesired {
                active,
                hard_stop: emu_live,
                mode: self.app.bgm_mode(),
                bgm_volume: self.app.bgm_volume(),
                master_volume: self.app.output_volume(),
                muted: self.app.muted(),
                platform: self.app.bgm_platform().map(str::to_string),
            },
        );
        self.app.set_bgm_rhythm_active(self.bgm.is_rhythm_active());
    }

    fn sync_rumble(&mut self) {
        let asked = match &self.emu {
            Some(emu) if self.playing() && self.app.rumble_enabled() => emu.rumble().strength(),
            _ => {
                self.pulse = None;
                return self.rumble(0);
            }
        };
        let now = self.app.now();
        let want = match (asked, self.pulse) {
            (0, Some((at, strength))) if now.saturating_sub(at) < RUMBLE_MIN_MS => strength,
            (0, _) => {
                self.pulse = None;
                0
            }
            (asked, Some((at, _))) => {
                self.pulse = Some((at, asked));
                if now.saturating_sub(at) < RUMBLE_MAX_MS {
                    asked
                } else {
                    0
                }
            }
            (asked, None) => {
                self.pulse = Some((now, asked));
                asked
            }
        };
        self.rumble(want);
    }

    fn sync_ff_hud(&mut self) {
        let latched = self
            .inputs
            .values()
            .any(|state| state.slot == PlayerSlot::P1 && state.gestures.ff_latched());
        let ff = match (self.actually_fast_forwarding(), latched) {
            (false, _) => FfState::Off,
            (true, false) => FfState::Held,
            (true, true) => FfState::Latched,
        };
        self.app.set_ff(ff);
    }

    fn sync_rewind_hud(&mut self) {
        let fill = self
            .actually_rewinding()
            .then(|| self.emu.as_ref().map(EmuHandle::rewind_fill))
            .flatten();
        match fill {
            Some(fill) => self.app.show_rewind(fill),
            None => self.app.hide_rewind(),
        }
    }

    fn actually_rewinding(&self) -> bool {
        self.rewinding && self.playing() && self.app.may_rewind()
    }

    fn actually_fast_forwarding(&self) -> bool {
        self.fast && self.playing() && self.app.may_fast_forward()
    }

    pub fn fast_forwarding(&self) -> bool {
        self.actually_fast_forwarding()
    }

    fn inserting(&self) -> bool {
        matches!(self.app.phase(), Phase::Inserting { .. })
    }

    fn showing_polaroids(&self) -> bool {
        matches!(self.app.phase(), Phase::Polaroids { .. })
    }

    fn overlaid(&self) -> bool {
        self.showing_polaroids() || self.held()
    }

    fn playing(&self) -> bool {
        matches!(self.app.phase(), Phase::Playing { .. }) && !self.held()
    }

    fn held(&self) -> bool {
        self.app.utility.is_some()
            || self.app.guide_open()
            || self.app.power_menu().is_some()
            || self.app.game_menu_open()
            || self.app.shutting_down()
    }

    fn dozing(&self) -> bool {
        matches!(self.app.phase(), Phase::Doze { .. })
    }

    fn ejecting(&self) -> bool {
        matches!(self.app.phase(), Phase::Ejecting { .. })
    }

    fn sync_speed(&mut self) {
        if let Some(emu) = &self.emu {
            emu.set_fast_steps(u32::from(self.app.ff_speed()));
            emu.set_ff_sound(self.app.ff_sound());
            // One pause reason wins, and it is logged when it changes: "why is
            // the linked game not stepping" is the first question a link bug
            // asks.
            let pause = if self.inserting() {
                Some("inserting")
            } else if self.ejecting() {
                Some("ejecting")
            } else if self.showing_polaroids() {
                Some("polaroids")
            } else if self.dozing() {
                Some("doze")
            } else if self.link_handshake.is_some() {
                Some("handshake")
            } else if self.held() && !self.app.link_paired() && !self.app.room_started() {
                Some("menu")
            } else {
                None
            };
            if pause != self.speed_note {
                match pause {
                    Some(reason) => crate::link_log::debug(format!(
                        "link: pausing the core ({reason}) attached={} paired={} phase={:?}",
                        self.link_attached,
                        self.app.link_paired(),
                        self.app.phase()
                    )),
                    None => crate::link_log::debug(format!(
                        "link: core running attached={} paired={} handshake={}",
                        self.link_attached,
                        self.app.link_paired(),
                        self.link_handshake.is_some()
                    )),
                }
                self.speed_note = pause;
            }
            emu.set_speed(if pause.is_some() {
                Speed::Paused
            } else if self.actually_fast_forwarding() {
                Speed::Fast
            } else {
                Speed::Normal
            });
            emu.set_rewinding(self.actually_rewinding());
            emu.set_turbo(self.app.turbo());
            emu.set_rewind_recording(self.app.records_rewind());
        }
    }

    fn no_core() -> bool {
        std::env::var_os("SLOT_NO_CORE").is_some_and(|v| v != "0")
    }

    /// 卸掉核心：`emu` 和"它跑的是哪张卡"必须一起清，否则下次插板会误以为
    /// 核心还在跑同一张卡。
    fn drop_core(&mut self) {
        self.emu = None;
        self.cheevos = None;
        self.emu_stem = None;
    }

    /// The `last-run.txt` body for this state; `None` means no marker at all (the
    /// shelf with no link is the only fully clean state).
    fn run_marker_text(cart: Option<&str>, linked: bool) -> Option<String> {
        match (cart, linked) {
            (Some(stem), true) => Some(format!("cart={stem}\nlinked=1\n")),
            (Some(stem), false) => Some(format!("cart={stem}\nlinked=0\n")),
            (None, true) => Some("linked=1\n".to_string()),
            (None, false) => None,
        }
    }
    /// Keep linkSlot/Config/last-run.txt in step with the game and the link.
    /// The file exists only while a game runs or a link is open, so one left
    /// behind at the next boot means this run died instead of exiting.
    fn sync_run_marker(&mut self) {
        // Shutdown already removed the marker; do not recreate it for the one
        // or two frames the game may still run while the screen fades.
        if self.app.shutting_down() {
            if self.run_marker.take().is_some() {
                crate::linkcfg::clear_last_run(&self.root);
            }
            return;
        }
        let in_game = matches!(
            self.app.phase(),
            Phase::Playing { .. } | Phase::Inserting { .. } | Phase::Ejecting { .. }
        );
        let cart = self
            .app
            .seated_cart()
            .filter(|_| in_game)
            .map(|cart| cart.stem.clone());
        let linked = self.app.link_active();
        let text = Self::run_marker_text(cart.as_deref(), linked);
        if text != self.run_marker {
            match &text {
                Some(text) => crate::linkcfg::write_last_run(&self.root, text),
                None => crate::linkcfg::clear_last_run(&self.root),
            }
            self.run_marker = text;
        }
    }
    fn sync_core(&mut self) {
        if Self::no_core() {
            return;
        }
        // A restart drops the old worker and opens a fresh one.  A card restarts
        // in place (`Playing`, no animation); a cabinet restarts through
        // `Inserting` so the loading bar is on screen while the core re-opens.
        if matches!(
            self.app.phase(),
            Phase::Playing { .. } | Phase::Inserting { .. }
        ) && self.app.take_restart_pending()
        {
            if self.link_attached {
                self.detach_link(true);
            }
            // The replacement core starts without the codes of the old one;
            // carry the still-enabled rows into its first CHEAT_PENDING frame.
            let codes: Vec<String> = self
                .app
                .cheat_rows
                .iter()
                .filter(|cheat| cheat.enabled)
                .map(|cheat| cheat.code.clone())
                .collect();
            self.app.cheat_pending = Some(codes);
            self.drop_core();
            // 机台重开走的是 Inserting：核心要是开不起来，得按"开不了机"处理
            // （红字 + 回 attract），不能当原位重启静默失败。
            self.restart_in_place = matches!(self.app.phase(), Phase::Playing { .. });
        }
        let stem = match self.app.phase() {
            Phase::Shelf => {
                self.drop_core();
                self.restart_in_place = false;
                return;
            }
            // 街机玩完退回柜子：相位直接变回 `Phase::Arcade`（中间没有 Shelf），
            // 这里必须卸掉核心，否则它会带着上一款游戏的画面继续跑。
            Phase::Arcade { .. } => {
                self.drop_core();
                self.restart_in_place = false;
                return;
            }
            Phase::Inserting { cart, .. } => cart.clone(),
            Phase::Playing { .. } if self.restart_in_place => {
                let Some(cart) = self.app.seated_cart() else {
                    self.restart_in_place = false;
                    return;
                };
                cart.stem.clone()
            }
            _ => return,
        };
        // 核心必须对得上要跑的那张卡：换卡带 / 换街机板时把旧核心卸了重开，
        // 不能只看 `emu.is_none()`。
        if self.emu.is_none() || self.emu_stem.as_deref() != Some(stem.as_str()) {
            self.drop_core();
            let (_, serial) = self.app.link_mode(&stem);
            self.spawn_core(&stem, serial);
            self.emu_stem = Some(stem.clone());
        }
        match self.emu.as_ref().map(EmuHandle::state) {
            Some(CoreState::Loading) => {}
            Some(CoreState::Ready) => {
                if self.restart_in_place {
                    self.restart_in_place = false;
                    self.app.on_core_restarted();
                }
                if let (true, Some(p), Some(emu)) =
                    (self.app.palette_live(), self.app.gb_palette(), &self.emu)
                {
                    emu.set_option("mgba_gb_colors", p.core_name());
                }
                // Remember the switch layout the core reported, so the service
                // door can list (and next launch re-apply) the same switches.
                if let Some(layout) = self.emu.as_ref().and_then(|emu| emu.dip_layout()) {
                    let mut records = crate::service::read_records(&self.root);
                    if records.set(&stem).dips.as_deref() != Some(layout.as_str()) {
                        records.set_dip(&stem, &layout);
                        if let Err(error) = crate::service::write_records(&self.root, &records) {
                            eprintln!("slot: arcade dips: {error}");
                        }
                    }
                }
                self.app.on_core_ready()
            }
            Some(CoreState::Failed) | None => {
                self.drop_core();
                if self.restart_in_place {
                    self.restart_in_place = false;
                    self.app.on_restart_failed();
                } else {
                    self.app.on_core_failed();
                }
            }
        }
    }

    /// Kick off the Fast-Resume core/ROM/save-state load before the EGL surface
    /// opens (e.g. while BaseOS's framebuffer boot animation is playing).
    /// Call `set_driven(true)` beforehand so the worker finishes loading and
    /// unserializing `resume.state`, then pauses at frame 0 until the main loop
    /// calls `step_emulator()`.
    pub fn prestart_fast_resume(&mut self) {
        let stem = match self.app.phase() {
            Phase::Inserting { cart, .. } => cart.clone(),
            _ => return,
        };
        if self.emu.is_none() || self.emu_stem.as_deref() != Some(stem.as_str()) {
            self.drop_core();
            let (_, serial) = self.app.link_mode(&stem);
            self.spawn_core(&stem, serial);
            self.emu_stem = Some(stem);
        }
    }

    fn spawn_core(&mut self, stem: &str, serial: &'static str) {
        let Some((rom, platform)) = self
            .app
            .seated_cart()
            .filter(|c| c.stem == stem)
            .map(|c| (c.rom.clone(), c.platform))
        else {
            return;
        };
        let recorded = slot_store::core_for(&self.root, stem);
        let core = slot_store::core_for_platform(&self.root, stem, platform);
        // Only a *recorded* core that no longer exists is worth a toast.  A
        // fresh card has no record at all, and `core_for` then answers with the
        // default core — which on an arcade/NeoGeo card is simply not installed,
        // so warning there claimed "core missing" for a launch that was fine.
        let has_record = slot_store::read_selected_cores(&self.root).contains_key(stem);
        if has_record && recorded != core && !recorded.is_available(&self.root) {
            self.app.note_missing_core();
        }
        let cheevos = if crate::cheevos::has_defs(&self.root, platform.dir_name()) {
            let sha256 = crate::rom_id::digest_hex(&self.app.cart_hash(stem, &rom));
            match crate::cheevos::load_for_game(&self.root, platform.dir_name(), &sha256, stem) {
                Ok(set) => set,
                Err(error) => {
                    eprintln!("slot: achievements: {error}");
                    None
                }
            }
        } else {
            None
        };
        if let Some(set) = &cheevos {
            if let Err(error) = crate::cheevos::ensure_record(&self.root, &set.game) {
                eprintln!("slot: achievements: {error}");
            }
        }
        let rules = cheevos.as_ref().map(|set| set.rules.clone());
        launch(&format!("opening {stem} on {}", core.as_str()));
        self.app.set_core(core);
        self.app.set_platform(platform);
        self.app
            .set_video_mode(crate::video_mode::video_mode_for_on(
                &self.root,
                stem,
                slot_ui::canvas(),
            ));
        // 色板只对纯 DMG 卡有效：CGB 增强卡会按 CGB 模式跑，DMG 调色板无效。
        // 这里按卡带头记下来，快捷菜单里（phase 已不是 Playing）也能给出正确答案。
        self.app.set_palette_capable(
            matches!(platform, Platform::Gb | Platform::Gbc) && crate::core::dmg_only(&rom),
        );
        // 主机画面按 CRT 的 4:3 还是按源像素铺，也是开局读一次（Web 设置写的就是它）。
        self.app
            .set_console_aspect(crate::picture_aspect::read(&self.root));
        let resume = (!self.app.starting_clean())
            .then(|| persist::read_resume(&self.root, platform, core, stem))
            .flatten();
        launch("resume state read");
        crate::boot_time::mark("load resume.state");
        let player = self.app.link_player();
        // mGBA's cable needs the player before load; armGBA's netpacket link
        // needs Link Mode Separate and the port before load. gpSP needs
        // neither (its serial option is applied by `apply_core_options`).
        let link = match core {
            Core::Mgba => player.map(|player| LinkSetup::Mgba { player }),
            Core::Nes if self.app.link_four_player() => Some(LinkSetup::FcFourPlayer),
            Core::Armgba => self.app.armgba_link().map(|kind| LinkSetup::Armgba {
                wireless: kind == LinkKind::Wireless,
            }),
            _ => None,
        };
        // What the app compares a later pick against: the cart's serial for
        // gpSP, the netpacket port for armGBA, and the plain serial otherwise.
        let loaded = match link {
            Some(LinkSetup::Armgba { wireless }) => {
                if wireless {
                    "wireless"
                } else {
                    "cable"
                }
            }
            _ => serial,
        };
        self.app.set_link_loaded(loaded);
        crate::link_log::debug(format!(
            "link: opening {stem:?} core={} platform={platform:?} serial={serial} loaded={loaded} player={player:?} link={link:?} clean={}",
            core.as_str(),
            self.app.starting_clean()
        ));
        let palette = crate::core::palette_for(self.app.gb_palette(), platform, &rom, player);
        self.app.set_palette_live(palette.is_some());
        // 街机的 BIOS 在 `BIOS/fbneo/`：用 `launch_plan` 算出的 system 目录覆盖
        // 默认的 `BIOS/`；其余机种拿到 `None`，行为与以前一致。
        let system_dir = crate::arcade::launch_plan(&self.root, platform, stem, "").system_dir;
        let mut opened = open_core_with_system_dir(
            &self.root,
            core,
            platform,
            serial,
            self.app.colour_correction(),
            palette,
            link,
            system_dir.as_deref(),
        );
        // DIP switches have to be answered while `retro_load_game` runs, so the
        // stored value (if the board has one) goes in before the worker spawns.
        if let Some(dips) = crate::service::read_records(&self.root).set(stem).dips {
            opened.core.set_dips(&dips);
        }
        self.app.set_named_core(opened.named);
        launch("core opened");
        crate::boot_time::mark("load core");
        let sav = persist::read_sav(&self.root, platform, stem);
        launch("save read");
        let ring = self.sink.ring();
        crate::boot_time::mark("load rom");
        let emu = match player
            .filter(|_| platform == Platform::Gba && core == slot_store::Core::Mgba)
        {
            Some(p) => {
                EmuHandle::spawn_linked_with_cheevos(opened.core, rom, ring, sav, resume, p, rules)
            }
            None => EmuHandle::spawn_with_cheevos(opened.core, rom, ring, sav, resume, rules),
        };
        emu.set_volume(self.app.output_volume());
        // The Super Famicom has real X/Y buttons, so they go to the core like
        // the Mega Drive's six-button C/Z instead of becoming turbo A/B.  The
        // same holds for an arcade board / NeoGeo: its third and fourth buttons
        // (C/D) are X/Y on this pad, so treating them as turbo aliases made
        // both dead.  Only the Famicom and the Game Boys use X/Y as turbo keys.
        let direct_xy = !platform.xy_is_turbo();
        emu.set_direct_xy(direct_xy);
        if direct_xy {
            eprintln!("slot: input: X/Y reach the core as real buttons");
        }
        emu.set_driven(self.driven);
        self.app.set_snapshot(Box::new(emu.snapshot()));
        self.emu = Some(emu);
        self.cheevos = cheevos;
    }

    /// How the cable for the cart in the slot is shaped.
    ///
    /// Everything with a paired core keeps mGBA's two-GBA link. A Famicom,
    /// Super Famicom or Mega Drive is one machine played by two pads, so its
    /// cable carries the game's identity instead: the ROM hash is what tells
    /// two carts apart, and it is read once, here, on the frame the transport
    /// arrives.
    fn link_pairing(&self) -> Pairing {
        if !(self.app.single_machine_link() || self.app.arcade_link()) {
            return Pairing::PairedGba;
        }
        let cart = self.app.seated_cart();
        let device = self
            .app
            .root()
            .map(crate::linkcfg::read_device_name)
            .unwrap_or_else(crate::linkcfg::default_device_name);
        let hello = Hello {
            version: HELLO_VERSION,
            platform: self.app.platform().index() as u8,
            core: self.app.core().index() as u8,
            // Same cached hash `current_game` uses: the background index or
            // the per-stem cache answers instantly, and only a cold cart pays
            // for the full read.
            rom: cart.map_or([0u8; 32], |cart| self.app.cart_hash(&cart.stem, &cart.rom)),
            device: [0; crate::cable::HELLO_DEVICE],
        }
        .named(&device);
        Pairing::SingleMachine(hello)
    }

    /// Whether the open link is a session: one socket that outlives the game,
    /// rather than a connection opened per cart.
    ///
    /// Every machine qualifies now: the cable covers the Famicom, the Super
    /// Famicom and mGBA, and gpSP's netpacket keeps the same socket while its
    /// per-game link state is rebuilt on each insert.
    fn session_link(&self) -> bool {
        self.app.link_active()
    }

    /// Whether this session runs on the lockstep cable (state transfer and a
    /// joint start) rather than gpSP's netpacket (each side's own save).
    ///
    /// Follows the core the current game runs on, not the platform: the host's
    /// choice can move a session from mGBA to gpSP between carts. A Famicom,
    /// Super Famicom or Mega Drive always runs on the cable: its core has no
    /// netpacket hooks, and one console with two pads is exactly what the
    /// cable models.
    /// A four-pad room runs on the Famicom (Four Score) or on an arcade cabinet
    /// whose set really seats four; both feed `run_frame_pads`, the only
    /// difference is that FBNeo polls the extra ports by itself.
    fn four_pad_room(&self) -> bool {
        matches!(self.app.platform(), Platform::Fc) || self.app.arcade_room()
    }

    fn cable_link(&self) -> bool {
        self.app.single_machine_link()
            || self.app.arcade_link()
            || self.app.core() == slot_store::Core::Mgba
    }

    /// The game this side is in right now, as the other end has to see it.
    /// A game that cannot link is not a session game: it runs solo and the
    /// peer is told nothing about it.
    fn current_game(&self) -> Option<crate::cable::GameStart> {
        self.app.current_game()
    }

    /// One frame of session upkeep: listen, announce, attach, detach.
    ///
    /// Runs before `sync_core`, because that is what drops the worker the
    /// socket would otherwise die with.
    fn sync_link(&mut self) {
        if !self.app.link_active() {
            // The app ended the session through one of its own exits (menu,
            // peer timeout, bios mismatch, cancel, shutdown). Tear the room
            // state down here as well: `sync_room` is only ever reached while
            // the link is active, so its own cleanup branch can no longer run,
            // and a stale `room_attached` used to wedge every later room
            // assembly (and make a fresh 2P handshake kill the whole session).
            if self.room_attached || !self.room_wires.is_empty() {
                self.stop_room_runtime();
            }
            // No session: whatever socket is still around is stale.
            self.finish_cross();
            if self.link_attached {
                if let Some(emu) = &self.emu {
                    let _ = emu.release_transport();
                }
            }
            // Tell a pair peer the link is over before the socket (and the
            // radio under it) goes: a close can be lost with the access point.
            if let Some(wire) = self.link_wire.as_mut() {
                wire.send_end();
            }
            self.link_attached = false;
            self.link_handshake = None;
            self.peer_game = None;
            self.announced = None;
            self.core_noted = None;
            self.link_wire = None;
            self.room_wires.clear();
            self.room_cable_buffer.clear();
            self.room_remote_start = false;
            self.room_join_frame = None;
            self.room_join_pending = false;
            // The goodbye is on the wires now; the radio may go down.
            self.app.link_closed();
            return;
        }
        if self.app.link_capacity().is_four() && self.four_pad_room() {
            self.sync_room();
            return;
        }
        if !self.session_link() {
            return;
        }
        // A host keeps its room open across a dropped peer.  The app owns the
        // listener because it also owns the UI/session identity; the session
        // only asks it to re-arm when no transport is live.  `pending_seat`
        // holds one that is live but still in the room-SEAT grace: re-arming
        // there starts `link host` again, which resets the hotspot AP under the
        // connected peer (the pair then never exchanges cable hello).
        if self.app.link_client_id() == Some(0)
            && self.link_wire.is_none()
            && !self.link_attached
            && self.pending_seat.is_none()
        {
            self.app.ensure_host_waiting();
        }
        if self.link_attached && !matches!(self.app.phase(), Phase::Playing { .. }) {
            self.detach_link(true);
        }
        // A cart that cannot link runs solo, and the player is told once.
        if matches!(self.app.phase(), Phase::Playing { .. }) && !self.app.game_can_link() {
            let stem = self.app.seated_cart().map(|cart| cart.stem.clone());
            if stem.is_some() && self.solo_noted != stem {
                self.solo_noted = stem;
                self.app.note_solo_game();
            }
        }
        self.pump_link();
        if let Some(emu) = &self.emu {
            if let Some(peer) = emu.peer_hello() {
                self.app.set_link_peer(&peer.device_name());
            }
            for frame in emu.take_link_controls() {
                self.link_control(&frame);
            }
        }
        // P2: act on the answer the player gave to "join the host's game?".
        if let Some(answer) = self.app.take_follow_answer() {
            match answer {
                FollowAnswer::Accept => {
                    crate::link_log::debug("link: following the host into its game");
                    self.following = self.peer_game.as_ref().map(|peer| peer.rom);
                }
                FollowAnswer::Refuse(reason) => {
                    if let Some(peer) = self.peer_game.clone() {
                        self.refused_rom = Some(peer.rom);
                    }
                    self.refuse_follow(reason);
                }
            }
        }
        // Cross-version consent: "continue" attaches, "cancel" tells the peer.
        if let Some(answer) = self.app.take_link_answer() {
            self.answer_cross(answer);
        }
        // P3: a session with no game still has to notice a dead peer, and a
        // silent one has to be asked. Both directions only happen while this
        // side is the one holding the socket.
        self.keepalive();
        if self.link_attached {
            // The status page's "waiting for game data" / "connected" line,
            // and the cross-version record's evidence.
            self.poll_cross_probe();
            // A Famicom/SFC/MD pair cannot step until each end has the other's
            // hello. If it never arrives (it can be eaten while the peer is
            // still in the session window) retry the attach instead of
            // sitting frozen until the stall kills the session.
            if self.hello_overdue() {
                crate::link_log::warn(
                    "link: attached but the peer's hello never arrived; re-attaching",
                );
                self.detach_link(true);
                return;
            }
            self.poll_handshake();
            return;
        }
        match self.current_game() {
            Some(game) => {
                self.announce(&game);
                let agreed = self
                    .peer_game
                    .as_ref()
                    .is_some_and(|peer| game.agrees(peer));
                if agreed {
                    self.attach_link(&game);
                } else {
                    // Two different carts on gpSP may still be two compatible
                    // games; the trust list decides whether this pair tries.
                    // `sync_cross` only speaks when this side has something to
                    // do (ask, attach, or a blocked pair); otherwise the old
                    // same-cart fallbacks still run.
                    let candidate = self
                        .peer_game
                        .clone()
                        .is_some_and(|peer| self.cross_candidate(&game, &peer));
                    if candidate && self.sync_cross(&game) {
                        return;
                    }
                    if self.app.link_client_id() == Some(0) && self.waiting_noted != Some(game.rom)
                    {
                        // The host started a game; say once that it is waiting
                        // rather than looking stuck.
                        self.waiting_noted = Some(game.rom);
                        self.app.link_waiting_peer();
                    }
                }
            }
            None => self.announced = None,
        }
        self.consider_follow();
        self.attach_without_announce();
    }

    // ---- cross-version link (two different carts on gpSP) -----------------

    /// Whether two different carts may use the gpSP netpacket link.
    ///
    /// Only GBA + gpSP + the cable, and only when both ends run the same
    /// machine and core.  mGBA sends a whole pair state (same game only), and
    /// the single-machine/arcade cables are one console with two pads.
    fn cross_candidate(
        &self,
        own: &crate::cable::GameStart,
        peer: &crate::cable::GameStart,
    ) -> bool {
        self.app.platform() == Platform::Gba
            && self.app.core() == Core::Gpsp
            && self.app.link_kind() == LinkKind::Cable
            && own.platform == peer.platform
            && own.core == peer.core
            && own.rom != peer.rom
    }

    fn cross_pair(
        own: &crate::cable::GameStart,
        peer: &crate::cable::GameStart,
    ) -> crate::link_trust::PairId {
        crate::link_trust::PairId::new(&own.rom, &peer.rom)
    }

    /// The pre-attach decision for a cross-version pair.  `true` means this
    /// side acted (attached, asked, or refused) and the old same-cart fallbacks
    /// must not run; `false` falls through to them.
    fn sync_cross(&mut self, own: &crate::cable::GameStart) -> bool {
        let Some(peer) = self.peer_game.clone() else {
            return false;
        };
        if !self.cross_candidate(own, &peer) || self.cross_refused == Some(peer.rom) {
            return false;
        }
        let pair = Self::cross_pair(own, &peer);
        match self.app.link_trust().policy() {
            crate::link_trust::Policy::Off => false,
            crate::link_trust::Policy::Auto => {
                if self.app.cross_verdict(&pair) == Some(crate::link_trust::Verdict::Blocked) {
                    if self.cross_noted != Some(peer.rom) {
                        self.cross_noted = Some(peer.rom);
                        crate::link_log::debug(
                            "link: cross-version pair is blocked; keeping the same-cart rules",
                        );
                    }
                    false
                } else {
                    self.attach_cross(own, &peer);
                    true
                }
            }
            crate::link_trust::Policy::Ask => {
                if self.app.link_ask_pending() {
                    return true;
                }
                match self.app.cross_verdict(&pair) {
                    Some(crate::link_trust::Verdict::Allowed) => {
                        self.attach_cross(own, &peer);
                        true
                    }
                    Some(crate::link_trust::Verdict::Blocked) => {
                        self.app.ask_cross_blocked(&pair, &own.name, &peer.name);
                        true
                    }
                    Some(crate::link_trust::Verdict::Pending) => {
                        self.app.ask_cross_pending(&pair, &own.name, &peer.name);
                        true
                    }
                    None => {
                        self.app.ask_cross(
                            &own.name,
                            &peer.name,
                            self.app.link_client_id() == Some(0),
                        );
                        true
                    }
                }
            }
        }
    }

    /// The player answered (or a question timed out).  "Continue" attaches and
    /// "Cancel" tells the peer with the ordinary `Declined` refusal, which even
    /// an older build understands.
    fn answer_cross(&mut self, answer: crate::app::LinkAnswer) {
        let Some(own) = self.current_game() else {
            return;
        };
        let Some(peer) = self.peer_game.clone() else {
            return;
        };
        if !self.cross_candidate(&own, &peer) {
            return;
        }
        match answer {
            crate::app::LinkAnswer::Continue => self.attach_cross(&own, &peer),
            crate::app::LinkAnswer::Cancel => {
                self.refused_rom = Some(peer.rom);
                self.cross_refused = Some(peer.rom);
                self.refuse_follow(crate::cable::FollowRefusal::Declined);
                crate::link_log::debug(
                    "link: cross-version declined; both sides keep their own cart",
                );
            }
        }
    }

    fn attach_cross(&mut self, own: &crate::cable::GameStart, peer: &crate::cable::GameStart) {
        let pair = Self::cross_pair(own, peer);
        self.attach_link(own);
        if !self.link_attached {
            return;
        }
        let verified = self.app.cross_verdict(&pair) == Some(crate::link_trust::Verdict::Allowed);
        self.app.set_link_cross(true, verified);
        self.app.set_link_data(crate::app::LinkDataState::Waiting);
        self.app.note_cross_attempt(&pair, &own.name, &peer.name);
        self.cross = Some(CrossAttempt {
            pair,
            own: own.name.clone(),
            peer: peer.name.clone(),
            attached_at: Instant::now(),
            first_data_ms: None,
            last_bytes: (0, 0),
        });
        crate::link_log::debug(format!(
            "link: cross-version attached own={:?} peer={:?} verified={verified}",
            own.name, peer.name
        ));
    }

    /// Feed the status page and the verdict record.  Netpacket links only: the
    /// lockstep cable has its own counters and never crosses versions.
    fn poll_cross_probe(&mut self) {
        if self.cable_link() {
            return;
        }
        let Some(emu) = &self.emu else {
            return;
        };
        let (rx, tx) = emu.link_bytes();
        let total = rx.saturating_add(tx);
        self.app.set_link_data(if total > 0 {
            crate::app::LinkDataState::Flowing
        } else {
            crate::app::LinkDataState::Waiting
        });
        let Some(cross) = &mut self.cross else {
            return;
        };
        cross.last_bytes = (rx, tx);
        if cross.first_data_ms.is_none() && total > 0 {
            let ms = cross.attached_at.elapsed().as_millis() as u64;
            cross.first_data_ms = Some(ms);
            crate::link_log::debug(format!(
                "link: cross-version first game data after {ms} ms (rx={rx} tx={tx})"
            ));
        }
    }

    /// The pair is gone: record the evidence and let the app ask its verdict.
    fn finish_cross(&mut self) {
        let Some(cross) = self.cross.take() else {
            return;
        };
        let last = self
            .emu
            .as_ref()
            .map(EmuHandle::link_bytes)
            .unwrap_or(cross.last_bytes);
        let bytes = last.0.saturating_add(last.1);
        let secs = cross.attached_at.elapsed().as_secs();
        let outcome = if bytes > 0 {
            crate::link_trust::Outcome::Data
        } else if secs < 2 {
            crate::link_trust::Outcome::Network
        } else {
            crate::link_trust::Outcome::NoData
        };
        self.app.set_link_cross(false, false);
        self.app.set_link_data(crate::app::LinkDataState::Unknown);
        self.app.finish_cross(
            &cross.pair,
            &cross.own,
            &cross.peer,
            outcome,
            bytes,
            secs,
            cross.first_data_ms.unwrap_or(0),
        );
        crate::link_log::debug(format!(
            "link: cross-version ended outcome={} bytes={bytes} secs={secs}",
            outcome.as_str()
        ));
    }
    /// Assemble a four-pad room and, once everyone is on the same cart, hand
    /// the wires to the room runtime.
    ///
    /// This deliberately runs beside the pair-wise `link_wire` path: a room
    /// has up to three sockets and its own seat/state barrier, and the 2P
    /// cable must not be disturbed by it.
    fn sync_room(&mut self) {
        // An ended link never reaches here: `sync_link` cleans the room up
        // before it stops calling us, so the old inactive-session branch that
        // lived here was unreachable. Keep that invariant loud.
        debug_assert!(self.app.link_active());

        if self
            .room_status_at
            .map_or(true, |at| at.elapsed() >= Duration::from_secs(1))
        {
            self.room_status_at = Some(Instant::now());
            let peers: Vec<String> = self
                .app
                .room_peers()
                .iter()
                .map(|peer| {
                    format!(
                        "{}:{}:{}",
                        peer.seat,
                        if peer.ready { "R" } else { "-" },
                        peer.name.as_deref().unwrap_or("?")
                    )
                })
                .collect();
            crate::link_log::debug(format!(
                "room: status client={:?} capacity={} attached={} wires={} started={} remote_start={} ready={} peers=[{}]",
                self.app.link_client_id(),
                self.app.link_capacity().count(),
                self.room_attached,
                self.room_wires.len(),
                self.app.room_started(),
                self.room_remote_start,
                self.app.room_ready_count(),
                peers.join(",")
            ));
        }

        // Before the room runtime starts there is no shared cable to report a
        // lost peer.  A host that restarts its cart (or a joiner that drops)
        // closes the wire while the other side is still sitting on the room
        // page; detect it here instead of leaving the page frozen forever.
        if !self.room_attached {
            let closed: Vec<u8> = self
                .room_wires
                .iter()
                .filter_map(|(seat, wire)| wire.is_closed().then_some(*seat))
                .collect();
            if !closed.is_empty() {
                if self.app.link_client_id() == Some(0) {
                    for seat in closed {
                        if let Some(at) = self.room_wires.iter().position(|(s, _)| *s == seat) {
                            self.room_wires.remove(at);
                        }
                        let lost = crate::cable::seat_lost_packet(seat);
                        for (_, wire) in &mut self.room_wires {
                            wire.send(NETPACKET_RELIABLE, &lost);
                        }
                        self.app.room_peer_lost(seat);
                        self.app.release_room_seat(seat);
                        self.room_roster_sent = None;
                        self.room_join_at = if self.room_wires.is_empty() {
                            None
                        } else {
                            self.room_join_at
                        };
                        crate::link_log::warn(format!(
                            "room: seat {seat} left before the room started; removed"
                        ));
                    }
                } else {
                    crate::link_log::warn(
                        "room: host closed the room before start; reconnecting the joiner",
                    );
                    self.stop_room_runtime();
                    self.app.reconnect_room();
                    return;
                }
            }
        }

        if self.room_attached {
            if let Some(emu) = &self.emu {
                if let Some(seat) = emu.take_room_seat_lost() {
                    crate::link_log::warn(format!("room: seat {seat} left after the grace"));
                    self.app.room_peer_lost(seat);
                    self.app.release_room_seat(seat);
                }
                if emu.peer_ended() && self.app.link_capacity().is_four() && self.app.link_active()
                {
                    crate::link_log::warn("room: host changed cart; reconnecting the joiner");
                    self.stop_room_runtime();
                    self.app.reconnect_room();
                    return;
                }
                if (emu.link_lost() || emu.peer_ended())
                    && !(self.app.link_client_id() == Some(0) && self.app.room_peers().is_empty())
                {
                    crate::link_log::warn("room: the shared cable ended");
                    self.end_room();
                    return;
                }
            }
            if self.app.link_client_id() == Some(0) {
                // A late joiner's name arrives on the room runtime's wire (the
                // session no longer owns it), so take it back from the worker
                // and repaint before sending the roster out.
                if let Some(emu) = &self.emu {
                    let names = emu.take_room_names();
                    for (seat, name) in names {
                        crate::link_log::debug(format!("room: seat {seat} name={name:?}"));
                        self.app.room_peer_joined(seat, Some(&name));
                    }
                }
                self.broadcast_room_roster();
            } else if let Some(emu) = &self.emu {
                if let Some(packet) = emu.take_room_roster() {
                    if let Some(entries) = crate::cable::decode_roster(&packet) {
                        self.app.apply_room_roster(&entries);
                    }
                }
            }
            if self.app.link_client_id() == Some(0)
                && self.app.link_active()
                && self.app.room_peers().is_empty()
            {
                // A live room with no seats is not a dead link: keep the host
                // listener and let the host continue solo.
                self.stop_room_runtime();
                self.app.room_back_to_solo();
                return;
            }
            self.poll_handshake();
            return;
        }

        let mut frames = Vec::new();
        for (seat, wire) in &mut self.room_wires {
            while let Some(frame) = wire.try_recv() {
                frames.push((*seat, frame));
            }
        }
        for (seat, frame) in frames {
            if let Some((assigned, capacity)) = crate::cable::decode_seat(&frame) {
                // Once the room has started the seat is settled: a late SEAT
                // must not knock the joiner back to the room page.
                if self.room_remote_start || self.app.room_started() {
                    crate::link_log::debug(format!(
                        "room: ignoring seat packet assigned={assigned} after start"
                    ));
                    continue;
                }
                crate::link_log::debug(format!(
                    "room: seat packet assigned={assigned} capacity={capacity}"
                ));
                self.app.set_room_seat(assigned, capacity);
            } else if let Some(name) = crate::cable::decode_name(&frame) {
                // The name packet repeats until the room arms; only a change
                // is worth a log line, a roster update or a peer rename.
                let slot = seat as usize;
                let seen = self.room_seen_name.get(slot).and_then(|v| v.as_deref());
                if seen != Some(name.as_str()) {
                    crate::link_log::debug(format!("room: seat {seat} name={name:?}"));
                    if let Some(entry) = self.room_seen_name.get_mut(slot) {
                        *entry = Some(name.clone());
                    }
                    if self.app.link_client_id() == Some(0) {
                        self.app.room_peer_joined(seat, Some(&name));
                        // A joiner that just arrived still needs the roster
                        // even when nobody's name changed.
                        self.room_roster_sent = None;
                    } else {
                        self.app.set_link_peer(&name);
                    }
                }
            } else if let Some(ready) = crate::cable::decode_room_ready(&frame) {
                let slot = seat as usize;
                if self.room_seen_ready.get(slot).copied() != Some(ready) {
                    crate::link_log::debug(format!("room: seat {seat} ready packet={ready}"));
                    if let Some(entry) = self.room_seen_ready.get_mut(slot) {
                        *entry = ready;
                    }
                    if ready && self.app.link_client_id() == Some(0) {
                        self.app.room_peer_ready(seat);
                        self.room_roster_sent = None;
                    }
                }
            } else if let Some(state) = crate::cable::decode_room_preview(&frame) {
                if self.app.link_client_id() != Some(0) {
                    if let Some(emu) = &self.emu {
                        crate::link_log::debug(format!(
                            "room: applying host preview bytes={}",
                            state.len()
                        ));
                        emu.request_load(state.to_vec());
                    }
                }
            } else if crate::cable::is_room_leave(&frame) {
                if self.app.link_client_id() == Some(0) {
                    crate::link_log::debug(format!("room: seat {seat} left cleanly"));
                    if let Some(at) = self.room_wires.iter().position(|(s, _)| *s == seat) {
                        self.room_wires.remove(at);
                    }
                    let lost = crate::cable::seat_lost_packet(seat);
                    for (_, wire) in &mut self.room_wires {
                        wire.send(NETPACKET_RELIABLE, &lost);
                    }
                    self.app.room_peer_lost(seat);
                    self.app.release_room_seat(seat);
                    self.room_roster_sent = None;
                    self.room_join_at = if self.room_wires.is_empty() {
                        None
                    } else {
                        self.room_join_at
                    };
                }
            } else if crate::cable::is_room_start(&frame) {
                crate::link_log::debug(format!("room: start packet from seat {seat}"));
                self.room_remote_start = true;
                self.app.room_remote_start();
            } else if let Some(start) = crate::cable::decode_game_start(&frame) {
                if self.app.link_client_id() == Some(0) {
                    self.app.room_peer_game(seat, Some(start));
                } else {
                    self.app.set_peer_game(Some(start));
                }
            } else if let Some(entries) = crate::cable::decode_roster(&frame) {
                self.app.apply_room_roster(&entries);
            } else if crate::cable::is_room_end(&frame) {
                crate::link_log::debug(format!("room: end packet from seat {seat}"));
                if self.app.link_client_id() != Some(0) {
                    self.app.room_late_join();
                    self.end_room();
                    return;
                }
                self.app.room_peer_lost(seat);
            } else {
                // A cable frame (hello, state chunks, the first pads) landed on
                // a room wire before the attach.  Hold it for the runtime that
                // gets the socket; dropping it left both sides waiting forever.
                self.buffer_room_frame(seat, frame);
            }
        }

        if self.app.link_client_id() == Some(0) {
            if let Some(seat) = self.app.take_room_kick() {
                if let Some(at) = self.room_wires.iter().position(|(s, _)| *s == seat) {
                    self.room_wires.remove(at);
                    let lost = crate::cable::seat_lost_packet(seat);
                    for (_, wire) in &mut self.room_wires {
                        wire.send(NETPACKET_RELIABLE, &lost);
                    }
                    self.app.room_peer_lost(seat);
                    self.app.release_room_seat(seat);
                    self.room_roster_sent = None;
                    self.room_join_at = if self.room_wires.is_empty() {
                        None
                    } else {
                        self.room_join_at
                    };
                    crate::link_log::debug(format!("room: host removed seat {seat}"));
                }
            }
        }

        let Some(own) = self.current_game() else {
            self.room_announced = None;
            return;
        };
        // Announce every pass, not only on change: a joiner that joins after
        // the host started the room must still hear which cart it is on.
        let packet = crate::cable::game_start_packet(&own);
        for (_, wire) in &mut self.room_wires {
            wire.send(NETPACKET_RELIABLE, &packet);
        }
        self.room_announced = Some((own.rom, own.core));
        if self.app.link_client_id() == Some(0)
            && !self.room_wires.is_empty()
            && !self.app.room_started()
        {
            // After a host cart switch the room page was closed by the eject;
            // bring it back once the replacement cart is running.  Once the
            // room has started it must stay closed: reopening it here ate the
            // host's first in-game A press and made the host press twice.
            self.app.show_room_panel();
        }
        let device = self
            .app
            .root()
            .map(crate::linkcfg::read_device_name)
            .unwrap_or_else(crate::linkcfg::default_device_name);
        let name_packet = crate::cable::name_packet(&device);
        if self.room_name_sent.as_ref() != Some(&name_packet) {
            for (_, wire) in &mut self.room_wires {
                wire.send(NETPACKET_RELIABLE, &name_packet);
            }
            self.room_name_sent = Some(name_packet.clone());
        }
        // Readiness is a one-shot packet, but only once a wire exists: a joiner
        // that readied on its SEAT can still be waiting for the transport to be
        // handed to the session, and marking it "sent" there lost the packet
        // for good (the host then waited for that seat forever).
        if self.app.link_client_id() != Some(0) && self.app.room_ready() {
            if !self.room_ready_sent && !self.room_wires.is_empty() {
                let ready = crate::cable::room_ready_packet(true);
                for (_, wire) in &mut self.room_wires {
                    wire.send(NETPACKET_RELIABLE, &ready);
                }
                self.room_ready_sent = true;
            }
        }

        if self.app.link_client_id() == Some(0) {
            let roster: Vec<crate::cable::RoomRosterEntry> = self
                .app
                .room_peers()
                .iter()
                .map(|peer| crate::cable::RoomRosterEntry {
                    seat: peer.seat,
                    ready: peer.ready,
                    name: peer.name.clone().unwrap_or_default(),
                    game: peer
                        .game
                        .as_ref()
                        .map(|game| game.name.clone())
                        .or_else(|| peer.game_name.clone())
                        .unwrap_or_default(),
                })
                .collect();
            if self.room_roster_sent.as_ref() != Some(&roster) {
                crate::link_log::debug(format!("room: roster sent entries={}", roster.len()));
                let packet = crate::cable::roster_packet(&roster);
                for (_, wire) in &mut self.room_wires {
                    wire.send(NETPACKET_RELIABLE, &packet);
                }
                self.room_roster_sent = Some(roster);
            }
        }

        if self.app.link_client_id() == Some(0)
            && !self.app.room_started()
            && std::env::var_os("SLOT_ROOM_PREVIEW").is_some()
        {
            // While the card table is still open, give each new joiner the
            // host's current picture.  The 2P cable does this at attach; the
            // 4P room otherwise left joiners looking at their own game until
            // the host pressed start.
            if self.room_preview_rx.is_none()
                && self
                    .room_wires
                    .iter()
                    .any(|(seat, _)| !self.room_preview_sent.contains(seat))
            {
                if let Some(emu) = &self.emu {
                    self.room_preview_rx = Some(emu.request_state());
                }
            }
            if let Some(rx) = self.room_preview_rx.take() {
                match rx.try_recv() {
                    Ok(state) => {
                        let packet = crate::cable::room_preview_packet(&state);
                        for (seat, wire) in &mut self.room_wires {
                            if !self.room_preview_sent.contains(seat) {
                                wire.send(NETPACKET_RELIABLE, &packet);
                                self.room_preview_sent.insert(*seat);
                            }
                        }
                        crate::link_log::debug(format!(
                            "room: sent preview state bytes={} seats={}",
                            state.len(),
                            self.room_preview_sent.len()
                        ));
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        self.room_preview_rx = Some(rx);
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
                }
            }
        }

        if self.app.link_client_id() == Some(0) {
            if !self.app.room_started() {
                return;
            }
            if self.room_wires.is_empty() {
                self.room_join_at = None;
            } else if self.room_join_at.is_none() {
                self.room_join_at = Some(Instant::now());
            }
            let peers = self.app.room_peers().to_vec();
            let mut ready = Vec::new();
            let mut keep = Vec::new();
            for (seat, wire) in self.room_wires.drain(..) {
                let agrees = peers
                    .iter()
                    .find(|peer| peer.seat == seat)
                    .is_some_and(|peer| {
                        peer.ready && peer.game.as_ref().is_some_and(|game| own.agrees(game))
                    });
                if agrees {
                    ready.push((seat, wire));
                } else {
                    keep.push((seat, wire));
                }
            }
            if ready.is_empty() {
                self.room_wires = keep;
                return;
            }
            // Give the other connected seats a moment to announce the same
            // cart; otherwise the first reply would start a one-player room.
            let waited = self
                .room_join_at
                .is_some_and(|at| at.elapsed() >= Duration::from_millis(750));
            if !keep.is_empty() && !waited {
                self.room_wires = keep;
                self.room_wires.extend(ready);
                return;
            }
            self.room_wires = keep;
            self.room_join_at = None;
            let peers: Vec<String> = self
                .app
                .room_peers()
                .iter()
                .map(|peer| {
                    format!(
                        "{}:{}:{}",
                        peer.seat,
                        if peer.ready { "R" } else { "-" },
                        peer.name.as_deref().unwrap_or("?")
                    )
                })
                .collect();
            crate::link_log::debug(format!(
                "room: host start ready={} kept={} capacity={} peers=[{}]",
                ready.len(),
                self.room_wires.len(),
                self.app.link_capacity().count(),
                peers.join(",")
            ));
            let start_packet = crate::cable::room_start_packet();
            for (_, wire) in &mut ready {
                wire.send(NETPACKET_RELIABLE, &start_packet);
            }
            // Wires that never agreed on the cart must not get START: the
            // joiner would close its room page for a room it cannot enter,
            // and after the attach nobody reads that socket again, so the
            // frame inbox just piles up and the peer hangs.  Tell them the
            // room started without them and drop the sockets instead; the
            // joiner sees an honest "late" and can wait for the next room.
            if !self.room_wires.is_empty() {
                let end_packet = crate::cable::room_end_packet();
                for (_, wire) in &mut self.room_wires {
                    wire.send(NETPACKET_RELIABLE, &end_packet);
                    wire.send_end();
                }
                self.room_wires.clear();
            }
            // Wrap the ready wires with any pre-attach cable frames *before*
            // borrowing `self.emu`, so the replay builder's `&mut self` does
            // not collide with the emulator borrow.
            let ready: Vec<(u8, Box<dyn LinkChannel>)> = ready
                .into_iter()
                .map(|(seat, wire)| (seat, self.take_room_replay(seat, wire)))
                .collect();
            self.room_cable_buffer.clear();
            if let Some(emu) = &self.emu {
                // The host has to run the same hardware as the joiners, or the
                // two sides diverge on the very first frame: the joiners poll
                // four Famicom pads while a host that never turned the extra
                // ports on keeps reading two.
                if self.app.link_capacity().is_four() && self.app.platform() == Platform::Fc {
                    // Only the Famicom has to be told: FBNeo already polls
                    // four ports for a four-player set.
                    emu.enable_four_player(true);
                }
                emu.begin_room_host(ready, self.link_pairing());
                self.room_attached = true;
                self.link_attached = true;
                // A room is a paired run just like the 2P cable: rewind, load
                // state and fast-forward must stay locked while seats share it,
                // or this side desynchronises from the locked frame stream.
                self.app.link_paired_now(true);
                // The room runtime itself refuses to step until every cable is
                // armed, so it does not need the 2P handshake pause: that pause
                // would also stop the state/READY exchange it is waiting for.
                self.link_handshake = None;
            } else {
                crate::link_log::warn("room: host start had no emulator");
            }
        } else {
            let Some(host_game) = self.app.peer_game().cloned() else {
                return;
            };
            if !own.agrees(&host_game) || self.room_wires.is_empty() {
                return;
            }
            if !self.room_remote_start {
                return;
            }
            let (seat, wire) = self.room_wires.remove(0);
            let wire = self.take_room_replay(seat, wire);
            self.room_cable_buffer.clear();
            crate::link_log::debug(format!(
                "room: joiner start seat={seat} capacity={} host_game={:?} own={}",
                self.app.link_capacity().count(),
                host_game.name,
                own.name
            ));
            if let Some(emu) = &self.emu {
                // The shared cable is live: this machine is in the room, even
                // when the SEAT arrived after ROOM_START (late join).  Clearing
                // the room page alone left `room_started` false, and the app
                // update put the page back over the running game every frame.
                self.app.mark_room_started_from_join();
                emu.enable_four_player(true);
                emu.begin_room_client_at(
                    seat,
                    self.app.link_capacity().count(),
                    self.link_pairing(),
                    wire,
                    self.room_join_frame.take().unwrap_or(0),
                );
                self.room_attached = true;
                self.link_attached = true;
                // See the host branch: the room locks its frames, so the
                // solo-only time machines must stay off.
                self.app.link_paired_now(true);
                self.link_handshake = None;
            }
        }
    }

    /// Send the current room roster to every seat.  The host calls this when
    /// the roster changes (a late seat, a lost seat, a joiner's name); joiners
    /// never answer — a miss is repaired by the next change.
    fn broadcast_room_roster(&mut self) {
        let Some(emu) = &self.emu else {
            return;
        };
        let roster: Vec<crate::cable::RoomRosterEntry> = self
            .app
            .room_peers()
            .iter()
            .map(|peer| crate::cable::RoomRosterEntry {
                seat: peer.seat,
                ready: peer.ready,
                name: peer.name.clone().unwrap_or_default(),
                game: peer
                    .game
                    .as_ref()
                    .map(|game| game.name.clone())
                    .or_else(|| peer.game_name.clone())
                    .unwrap_or_default(),
            })
            .collect();
        if self.room_roster_sent.as_ref() == Some(&roster) {
            return;
        }
        let packet = crate::cable::roster_packet(&roster);
        emu.broadcast_room(&packet);
        crate::link_log::debug(format!("room: roster broadcast entries={}", roster.len()));
        self.room_roster_sent = Some(roster);
    }

    fn stop_room_runtime(&mut self) {
        // The emulator owns the wires of a started room: it says ROOM_END (host)
        // or ROOM_LEAVE (joiner) on every seat and waits for the write before
        // dropping them.  This has to finish before the radio goes down, which
        // `app.link_closed()` does after this method returns.
        if let Some(emu) = &self.emu {
            emu.end_link();
        }
        // Wires still queued for the room assembly (the room never started, or
        // a joiner whose seat is not handed over yet) are the session's: say
        // goodbye on them here, and wait for the write for the same reason.
        let host = self
            .app
            .link_client_id()
            .map_or(self.app.link_ended_as_host(), |id| id == 0);
        let goodbye = if host {
            crate::cable::room_end_packet()
        } else {
            crate::cable::room_leave_packet()
        };
        for (_, wire) in &mut self.room_wires {
            wire.send_sync(NETPACKET_RELIABLE, &goodbye);
        }
        self.room_attached = false;
        self.link_attached = false;
        self.link_handshake = None;
        self.room_wires.clear();
        self.room_cable_buffer.clear();
        self.app.link_paired_now(false);
        self.room_announced = None;
        self.room_join_at = None;
        self.room_roster_sent = None;
        self.room_name_sent = None;
        self.room_ready_sent = false;
        for name in self.room_seen_name.iter_mut() {
            *name = None;
        }
        for ready in self.room_seen_ready.iter_mut() {
            *ready = false;
        }
        self.room_status_at = None;
        self.room_remote_start = false;
        self.room_join_frame = None;
        self.room_join_pending = false;
        self.room_preview_rx = None;
        self.room_preview_sent.clear();
        crate::link_log::debug("room: runtime stopped");
    }

    /// Hold a cable-level frame read off a room wire during assembly so the
    /// room runtime can still read it after the handover.
    fn buffer_room_frame(&mut self, seat: u8, frame: Vec<u8>) {
        // A pre-attach window is normally a handful of frames; only a wire
        // left unread for a long time reaches this cap. Replaying a long
        // stale window would only deliver out-of-date pads, so drop it and
        // let the room's wait watchdog handle the failed prime.
        const ROOM_BUFFER_FRAMES: usize = 1024;
        let total: usize = self.room_cable_buffer.iter().map(|(_, f)| f.len()).sum();
        if total >= ROOM_BUFFER_FRAMES {
            crate::link_log::warn("room: pre-attach frame buffer overflow; dropping it");
            self.room_cable_buffer.clear();
            return;
        }
        if let Some((_, frames)) = self.room_cable_buffer.iter_mut().find(|(s, _)| *s == seat) {
            frames.push(frame);
        } else {
            self.room_cable_buffer.push((seat, vec![frame]));
        }
    }

    /// Put the frames a seat sent before its attach back in front of the wire,
    /// mirroring the `ReplayLink` the 2P attach uses.
    fn take_room_replay(&mut self, seat: u8, wire: Box<dyn LinkChannel>) -> Box<dyn LinkChannel> {
        let at = self.room_cable_buffer.iter().position(|(s, _)| *s == seat);
        let frames = at.map_or_else(Vec::new, |at| self.room_cable_buffer.remove(at).1);
        if frames.is_empty() {
            return wire;
        }
        crate::link_log::debug(format!(
            "room: replaying {} cable frames that arrived before the attach",
            frames.len()
        ));
        Box::new(ReplayLink::new(frames, wire))
    }

    fn end_room(&mut self) {
        crate::link_log::debug("room: ending the room and the link session");
        self.stop_room_runtime();
        self.bridge_link(|app| app.end_link());
    }

    /// An older peer never says which game it started: after a short grace
    /// period the socket is handed over anyway, exactly as before this
    /// session existed. The cable's own hello and the BIOS/state checks still
    /// decide whether the pair can run.
    fn attach_without_announce(&mut self) {
        if self.link_attached || self.link_wire.is_none() {
            return;
        }
        // A peer from this version pings and will announce its game: wait for
        // it rather than guessing. Only a silent peer (an older build) gets
        // the blind hand-over, after a grace period measured from *this*
        // game's start, not from when the socket opened.
        if self.peer_alive {
            return;
        }
        let Some(game) = self.current_game() else {
            self.game_seen = None;
            return;
        };
        if self.game_seen != Some(game.rom) {
            self.game_seen = Some(game.rom);
            self.wire_since = Some(Instant::now());
            crate::link_log::debug(format!(
                "link: waiting for the peer to announce {:?} (old-peer grace)",
                game.name
            ));
            return;
        }
        if self.peer_game.is_some() {
            return;
        }
        let Some(since) = self.wire_since else {
            self.wire_since = Some(Instant::now());
            return;
        };
        if since.elapsed() < Duration::from_millis(1500) {
            return;
        }
        // This path is only reachable for a peer that completed LINK_MODE /
        // LINK_JOIN, so the cart check it skips cannot be "an old peer without
        // a hello".  Log enough to tell "nothing arrived" from "frames arrived
        // but none of them was a GAME_START": the 2026-12-05 GBA pair took this
        // path on both ends within 1.5 s although both sides announced.
        crate::link_log::warn(format!(
            "link: the peer never announced, attaching anyway (grace {} ms, last frame {} ms ago, wire {} ms, phase {:?}, client {})",
            since.elapsed().as_millis(),
            self.last_heard.elapsed().as_millis(),
            self.wire_since.map(|at| at.elapsed().as_millis()).unwrap_or(0),
            self.app.phase(),
            self.app.link_client_id().unwrap_or(0),
        ));
        self.attach_link(&game);
    }

    /// The host shares its clock; the joiner takes it.
    fn send_time_sync(&mut self) {
        if self.app.link_client_id() != Some(0) {
            return;
        }
        if self.time_sent {
            return;
        }
        let (utc, offset_min) = self.app.clock_sync_payload();
        let Some(wire) = self.link_wire.as_mut() else {
            return;
        };
        wire.send(
            NETPACKET_RELIABLE,
            &crate::cable::time_sync_packet(utc, offset_min),
        );
        self.time_sent = true;
        crate::link_log::debug(format!(
            "link: shared the clock utc={utc} offset={offset_min}"
        ));
    }

    /// Answer the peer's invitation with one of the refusals.
    fn refuse_follow(&mut self, reason: crate::cable::FollowRefusal) {
        self.app.clear_follow();
        if let Some(wire) = self.link_wire.as_mut() {
            wire.send(NETPACKET_RELIABLE, &crate::cable::refuse_packet(reason));
        }
        crate::link_log::debug(format!("link: refused to follow ({reason:?})"));
    }

    /// The peer started a game this side is not in: offer to switch, or say
    /// why we cannot.
    /// Same platform and ROM but a different core: the host's state blob is
    /// core-specific, so the joiner adopts the host's core when this device
    /// has it. A peer that cannot switch is refused instead of stalling.
    fn note_core_mismatch(&mut self, peer: &crate::cable::GameStart) -> bool {
        let Some(own) = self.current_game() else {
            return false;
        };
        if own.platform != peer.platform || own.rom != peer.rom || own.core == peer.core {
            return false;
        }
        let key = (peer.rom, own.core, peer.core);
        let first = self.core_noted != Some(key);
        self.core_noted = Some(key);
        let Some(own_core) = core_from_index(own.core) else {
            return true;
        };
        let Some(peer_core) = core_from_index(peer.core) else {
            return true;
        };
        if self.app.link_client_id() == Some(0) {
            // The host keeps its own core and game: the joiner is the one that
            // adopts it, then re-announces.  Just note it once and wait.
            if first {
                crate::link_log::warn(format!(
                    "link: joiner is on another core (own={} peer={}); waiting for its switch",
                    own_core.id(),
                    peer_core.id()
                ));
            }
            return true;
        }
        if !first {
            return true;
        }
        let platform = Platform::ALL
            .into_iter()
            .find(|candidate| candidate.index() as u8 == peer.platform);
        let peer_core_here = platform
            .is_some_and(|platform| peer_core.runs(platform) && peer_core.is_available(&self.root));
        if peer_core_here {
            if let Some(stem) =
                self.app
                    .find_follow_cart_named(peer.platform, peer.core, peer.rom, &peer.name)
            {
                crate::link_log::debug(format!(
                    "link: same cart, different core (own={} peer={}); offering the switch",
                    own_core.id(),
                    peer_core.id()
                ));
                self.app.ask_follow(&peer.name, &stem, peer.core);
                return true;
            }
        }
        crate::link_log::warn(format!(
            "link: same cart, different core (own={} peer={})",
            own_core.id(),
            peer_core.id()
        ));
        self.refused_rom = Some(peer.rom);
        self.refuse_follow(crate::cable::FollowRefusal::Busy);
        self.bridge_link(|app| app.core_mismatch(own_core, peer_core));
        true
    }

    fn consider_follow(&mut self) {
        let Some(peer) = self.peer_game.clone() else {
            return;
        };
        if self.app.follow_pending() {
            return;
        }
        // A switch already agreed to is in flight: asking again would flash a
        // second question under the insert.
        if self.following == Some(peer.rom) {
            return;
        }
        if self.app.link_client_id() == Some(0) {
            // The host owns the core choice.  A joiner that arrives on another
            // core is offered the switch on its side; the host keeps playing
            // and attaches once that side re-announces with the host's core.
            return;
        }
        if self.current_game().is_some_and(|own| own.agrees(&peer)) {
            return;
        }
        if self.note_core_mismatch(&peer) {
            return;
        }
        if self.refused_rom == Some(peer.rom) {
            return;
        }
        match self
            .app
            .find_follow_cart_named(peer.platform, peer.core, peer.rom, &peer.name)
        {
            Some(stem) => {
                crate::link_log::debug(format!(
                    "link: offering to switch to {:?} (cart {stem:?})",
                    peer.name
                ));
                self.app.ask_follow(&peer.name, &stem, peer.core)
            }
            None => {
                // No cart here and no cart transfer any more: tell the host
                // this side cannot follow, instead of stalling the session.
                crate::link_log::warn(format!(
                    "link: no local cart for {:?} (rom={})",
                    peer.name,
                    crate::rom_id::digest_hex(&peer.rom)
                ));
                self.refused_rom = Some(peer.rom);
                self.refuse_follow(crate::cable::FollowRefusal::MissingRom);
            }
        }
    }

    /// One ping a second while no game holds the socket; five seconds of
    /// silence means the peer is gone even though no frame was ever owed.
    fn keepalive(&mut self) {
        const PING_EVERY: Duration = Duration::from_secs(1);
        const QUIET: Duration = Duration::from_secs(5);
        if self.link_attached {
            return;
        }
        // Nothing to keep alive: no socket yet, or one the app already gave
        // up on. Without this the quiet check would fire every frame forever.
        if self.link_wire.is_none() {
            return;
        }
        if self.last_heard.elapsed() >= QUIET {
            crate::link_log::warn(format!(
                "link: the peer went quiet after {} ms",
                self.last_heard.elapsed().as_millis()
            ));
            self.link_wire = None;
            self.peer_game = None;
            self.announced = None;
            self.app.peer_lost();
            return;
        }
        if self.pinged.elapsed() < PING_EVERY {
            return;
        }
        if let Some(wire) = self.link_wire.as_mut() {
            wire.send(NETPACKET_RELIABLE, &crate::cable::ping_packet());
            self.pinged = Instant::now();
        }
    }

    /// Tell the peer which cart this side is running.
    fn announce(&mut self, game: &crate::cable::GameStart) {
        let Some(wire) = self.link_wire.as_mut() else {
            return;
        };
        if self.announced == Some((game.rom, game.core)) {
            return;
        }
        wire.send(NETPACKET_RELIABLE, &crate::cable::game_start_packet(game));
        self.announced = Some((game.rom, game.core));
        crate::link_log::debug(format!(
            "link: announced game {:?} platform={} core={} rom={}",
            game.name,
            game.platform,
            game.core,
            crate::rom_id::digest_hex(&game.rom)
        ));
    }

    /// Both ends are on the same cart: open the cable across the session's
    /// socket and hold both sides still until the pair is armed.
    fn attach_link(&mut self, game: &crate::cable::GameStart) {
        // The joiner may have started its clock from a sleep since the session
        // opened; re-share it with every attach while the socket is still here.
        self.send_time_sync();
        let Some(wire) = self.link_wire.take() else {
            return;
        };
        let Some(emu) = &self.emu else {
            self.link_wire = Some(wire);
            return;
        };
        // Frames the peer sent while we were still in the session window (its
        // hello, its ready, the first masks) go in front of the live socket.
        let pending = std::mem::take(&mut self.pending_wire);
        let wire: Box<dyn LinkChannel> = if pending.is_empty() {
            wire
        } else {
            crate::link_log::debug(format!(
                "link: replaying {} cable frames that arrived before the attach",
                pending.len()
            ));
            Box::new(ReplayLink::new(pending, wire))
        };
        let client_id = self.app.link_client_id().unwrap_or(0);
        if self.cable_link() {
            let pairing = self.link_pairing();
            emu.begin_cable(client_id as u8, wire, pairing);
            // The hand-over's progress clock starts here.  A transfer that is
            // still moving keeps the pause; one that never moves is dropped by
            // `poll_handshake` after a short grace.
            self.link_state_seen = emu.link_state_progress();
            self.link_state_at = Instant::now();
            // Both ends hold still until the pair is armed; running earlier
            // would leave the joiner a few frames behind.
            self.link_handshake = Some(Instant::now());
        } else {
            // netpacket: gpSP's own handshake owns the timing, and each side
            // keeps its own save — the session only keeps the socket.
            emu.begin_link(client_id, wire);
            self.link_handshake = None;
        }
        self.link_attached = true;
        self.attached_at = Some(Instant::now());
        self.following = None;
        self.app.clear_follow();
        self.app.set_link_game(Some(game.name.clone()));
        self.app.link_paired_now(true);
        self.app.link_joined();
        // The host stopped this very cart a moment ago: this attach is its
        // restart, and the joiner's screen is about to jump back to the start.
        if client_id != 0
            && self.ended_rom == Some(game.rom)
            && self.ended_at.is_some_and(|at| at.elapsed() < RESTART_NOTE)
        {
            crate::link_log::debug("link: the host restarted the cart; telling the player");
            self.app.link_restarted();
        }
        self.ended_rom = None;
        self.ended_at = None;
        self.waiting_noted = None;
        crate::link_log::debug(format!(
            "link: attached to {:?} ({} player={client_id} rom={})",
            game.name,
            if self.cable_link() {
                "cable"
            } else {
                "netpacket"
            },
            crate::rom_id::digest_hex(&game.rom)
        ));
    }

    /// Close the cable, keep the session.
    fn detach_link(&mut self, tell_peer: bool) {
        self.finish_cross();
        if self.link_attached {
            if let Some(emu) = &self.emu {
                match emu.release_transport() {
                    Some(wire) => self.link_wire = Some(wire),
                    // A room holds its wires inside the runtime, never in the
                    // transport slot: an empty answer there is normal.
                    None if self.room_attached => {}
                    None => {
                        // The worker never handed the socket back: it is gone
                        // with the transport, and a session whose persistent
                        // link died must not sit with a stopped keepalive.
                        crate::link_log::warn(
                            "link: the transport did not come back on detach; the session is gone",
                        );
                        self.link_wire = None;
                        self.app.peer_lost();
                    }
                }
            }
            self.link_attached = false;
            crate::link_log::debug("link: detached from the game, session kept");
        }
        self.link_handshake = None;
        self.attached_at = None;
        self.pending_wire.clear();
        self.wire_since = Some(Instant::now());
        self.peer_game = None;
        self.announced = None;
        self.app.set_link_game(None);
        self.app.set_peer_game(None);
        self.app.link_paired_now(false);
        if tell_peer {
            if let Some(wire) = self.link_wire.as_mut() {
                wire.send(NETPACKET_RELIABLE, &crate::cable::game_end_packet());
            }
        }
    }

    /// Read whatever the peer sent while no game held the socket.
    fn pump_link(&mut self) {
        let mut frames = Vec::new();
        let mut closed = false;
        if let Some(wire) = self.link_wire.as_mut() {
            while let Some(frame) = wire.try_recv() {
                frames.push(frame);
            }
            closed = wire.is_closed();
        }
        if !frames.is_empty() {
            self.last_heard = Instant::now();
        }
        for frame in &frames {
            if crate::cable::is_control(frame) {
                self.link_control(frame);
            } else if crate::cable::is_resync(frame) {
                // A re-arm request from the cable we just dropped: the attach
                // that follows already starts from a fresh state, so replaying
                // it would only make the new cable detach again.
                crate::link_log::debug("link: dropped a stale re-arm request");
            } else if crate::cable::is_sig(frame) {
                // A live cable compares signatures itself; one that arrives
                // between games describes a cable that no longer exists.
                crate::link_log::debug("link: dropped a stale state signature");
            } else {
                // A cable frame that beat the attach: keep it so the hand-over
                // can replay it. Losing a one-shot hello used to freeze a
                // Famicom/SFC/MD pair until the stall made it disconnect.
                self.keep_cable_frame(frame);
            }
        }
        if closed {
            self.link_wire = None;
            self.announced = None;
            self.app.peer_lost();
        }
    }

    /// Buffer a cable frame from the session window, with a bound so a peer
    /// that screams masks cannot grow the session without limit.
    fn keep_cable_frame(&mut self, frame: &[u8]) {
        // A single-machine hand-over carries the host's whole save state, and an
        // arcade/NeoGeo state runs to several hundred KiB.  The old 256 KiB
        // ceiling truncated exactly that transfer, so the joiner could never
        // prime (and the retry then glued two partial states together).
        const MAX_FRAMES: usize = 512;
        const MAX_BYTES: usize = 4 * 1024 * 1024;
        let bytes: usize = self.pending_wire.iter().map(Vec::len).sum();
        if self.pending_wire.len() >= MAX_FRAMES || bytes + frame.len() > MAX_BYTES {
            return;
        }
        self.pending_wire.push(frame.to_vec());
    }

    fn link_control(&mut self, frame: &[u8]) {
        self.last_heard = Instant::now();
        if !self.peer_alive {
            self.peer_alive = true;
            crate::link_log::debug(format!(
                "link: the peer is a session too (first frame {} bytes)",
                frame.len()
            ));
        }
        // Session-layer control frames are classified by LinkPlay
        // (`linkplay::session::control`); the UI/policy reactions stay here.
        use linkplay::session::ControlFrame;
        match linkplay::session::classify_control(frame) {
            Some(ControlFrame::GameStart(start)) => {
                // A refusal sticks to that cart only: a new game reopens the
                // question, the same one does not nag on every announce.
                if self.refused_rom != Some(start.rom) {
                    self.refused_rom = None;
                }
                // The same rule for the cross-version question: a different cart
                // on the peer may be a different verdict.
                if self.cross_refused != Some(start.rom) {
                    self.cross_refused = None;
                }
                if self.cross_noted != Some(start.rom) {
                    self.cross_noted = None;
                }
                let agrees = self.current_game().is_some_and(|own| own.agrees(&start));
                self.peer_game = Some(start.clone());
                self.app.set_peer_game(Some(start.clone()));
                // Answer with our own cart: the other side may have joined after
                // this one announced, and it needs to know what to compare against.
                if let Some(game) = self.current_game() {
                    self.announce(&game);
                }
                if self.note_core_mismatch(&start) {
                    return;
                }
                crate::link_log::debug(format!(
                    "link: peer plays {:?} platform={} core={} rom={} agrees={agrees}",
                    start.name,
                    start.platform,
                    start.core,
                    crate::rom_id::digest_hex(&start.rom)
                ));
            }
            Some(ControlFrame::Ping) => {
                if let Some(wire) = self.link_wire.as_mut() {
                    wire.send(NETPACKET_RELIABLE, &linkplay::session::pong_reply());
                }
            }
            Some(ControlFrame::Pong) => {}
            Some(ControlFrame::Refused(reason)) => {
                crate::link_log::debug(format!("link: peer refused a follow ({reason:?})"));
                self.app.link_refused(reason);
            }
            Some(ControlFrame::TimeSync { utc, offset_min }) => {
                if self.app.link_client_id() != Some(0) {
                    crate::link_log::debug(format!(
                        "link: clock taken from the host utc={utc} offset={offset_min}"
                    ));
                    self.app.apply_clock_sync(utc, offset_min);
                }
            }
            Some(ControlFrame::PeerEnded) => {
                crate::link_log::debug("link: peer ended its game");
                self.ended_rom = self.peer_game.as_ref().map(|peer| peer.rom);
                self.ended_at = Some(Instant::now());
                self.following = None;
                self.peer_game = None;
                self.app.set_peer_game(None);
                if self.link_attached {
                    self.detach_link(false);
                }
            }
            None => {}
        }
    }
    /// Hold both ends until the cable is armed, then let them run.
    ///
    /// Running before the peer has restored would step the host's machine on
    /// its own and leave the joiner a few frames behind — the pair would start
    /// out desynced. `armed` means "the joiner has my state and I have its
    /// ready", which is exactly the moment both may step together.
    /// A single-machine cable (FC/SFC/MD) is gated on the peer's hello: if the
    /// cable has been attached for a while and no hello arrived, hand it back
    /// and retry.
    fn hello_overdue(&self) -> bool {
        const HELLO_WAIT: Duration = Duration::from_secs(2);
        // A room joiner cannot know its seat until the host sends SEAT, and the
        // host may still be wiring the seats before it.  Two seconds made a
        // fourth joiner tear the socket down and re-attach several times.
        const ROOM_HELLO_WAIT: Duration = Duration::from_secs(8);
        let wait = if self.app.four_pad_capable() {
            ROOM_HELLO_WAIT
        } else {
            HELLO_WAIT
        };
        if !(self.app.single_machine_link() || self.app.arcade_link()) {
            return false;
        }
        let Some(at) = self.attached_at else {
            return false;
        };
        let missing = self
            .emu
            .as_ref()
            .is_some_and(|emu| emu.peer_hello().is_none());
        missing && at.elapsed() >= wait
    }

    fn poll_handshake(&mut self) {
        let Some(since) = self.link_handshake else {
            return;
        };
        let Some(emu) = &self.emu else {
            self.link_handshake = None;
            return;
        };
        if emu.link_armed() {
            self.link_handshake = None;
            crate::link_log::debug(format!(
                "link: pair armed after {} ms",
                since.elapsed().as_millis()
            ));
            return;
        }
        if self.room_attached {
            // A room joiner has to wait for the host to start the room, which
            // cannot happen until every seat has readied up; three seconds is a
            // pair-shaped expectation and made joiners drop back to solo while
            // the host was still collecting seats.
            let wait = if self.app.four_pad_capable() {
                Duration::from_secs(20)
            } else {
                Duration::from_secs(3)
            };
            if since.elapsed() >= wait {
                crate::link_log::warn(format!(
                    "link: the room never armed after {} ms, back to solo",
                    since.elapsed().as_millis()
                ));
                self.end_room();
            }
            return;
        }
        // A pair's hand-over is not fixed-size in time: the GBA pair state is
        // ~1 MB and a 60 KB/s hotspot needs ~17 s for it.  The clock that
        // matters is "state is no longer moving", with a hard cap so a corrupt
        // transfer that keeps being resent cannot loop forever.
        let progress = emu.link_state_progress();
        if progress != self.link_state_seen {
            self.link_state_seen = progress;
            self.link_state_at = Instant::now();
        }
        let stalled = self.link_state_at.elapsed();
        if !pair_arm_expired(since.elapsed(), stalled) {
            return;
        }
        crate::link_log::warn(format!(
            "link: the pair never armed after {} ms ({} ms without state progress, {} bytes / {} frames moved), back to solo",
            since.elapsed().as_millis(),
            stalled.as_millis(),
            progress,
            emu.link_frames_in()
        ));
        self.detach_link(true);
        self.app.link_sync_failed();
    }

    fn reload_for_link(&mut self, stem: &str, serial: &'static str) {
        eprintln!(
            "slot: link: loading {stem} again with serial={serial} armgba={:?}",
            self.app.armgba_link()
        );
        if self.emu.is_some() {
            self.app.flush_resume();
        }
        self.drop_core();
        self.spawn_core(stem, serial);
        self.emu_stem = Some(stem.to_string());
        self.reloading = true;
    }

    fn sync_reload(&mut self) {
        if !self.reloading {
            return;
        }
        match self.emu.as_ref().map(EmuHandle::state) {
            Some(CoreState::Loading) => {}
            Some(CoreState::Ready) => {
                self.reloading = false;
                self.app.link_reload_done();
            }
            Some(CoreState::Failed) | None => {
                self.reloading = false;
                self.drop_core();
                self.app.link_reload_failed();
                if let Some((stem, serial)) = self.app.take_link_reload() {
                    self.reload_for_link(&stem, serial);
                }
            }
        }
    }
}

pub(crate) fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SLOT_TRACE").is_some())
}

/// Name every shortcut that differs from the factory chord.  A single-key
/// binding on a face button (save state on START, say) is legal but surprising:
/// it fires during play and the game never sees the key, so it belongs in the log.
fn log_custom_shortcuts(keys: &slot_store::ShortcutKeys) {
    let factory = slot_store::ShortcutKeys::default();
    for shortcut in slot_store::Shortcut::ALL {
        let Some(binding) = keys.get(shortcut) else {
            continue;
        };
        if Some(binding) == factory.get(shortcut) {
            continue;
        }
        let chord = match binding.modifier {
            Some(slot_store::Modifier::Select) => format!("select+{}", device_key(binding.button)),
            Some(slot_store::Modifier::Menu) => format!("menu+{}", device_key(binding.button)),
            Some(slot_store::Modifier::Button(first)) => {
                format!("{}+{}", device_key(first), device_key(binding.button))
            }
            None => device_key(binding.button).to_string(),
        };
        eprintln!("slot: shortcut: {:?} = {chord}", shortcut);
    }
}

/// //x/y/l1/... for the shortcut log line.
fn device_key(device: slot_store::Device) -> &'static str {
    match device {
        slot_store::Device::Up => "up",
        slot_store::Device::Down => "down",
        slot_store::Device::Left => "left",
        slot_store::Device::Right => "right",
        slot_store::Device::A => "a",
        slot_store::Device::B => "b",
        slot_store::Device::X => "x",
        slot_store::Device::Y => "y",
        slot_store::Device::L1 => "l1",
        slot_store::Device::R1 => "r1",
        slot_store::Device::L2 => "l2",
        slot_store::Device::R2 => "r2",
        slot_store::Device::Select => "select",
        slot_store::Device::Start => "start",
    }
}

fn launch(step: &str) {
    eprintln!("slot: launch: {step} at {:.1} ms", crate::boot_time::ms());
}

fn device_btn(device: slot_store::Device) -> Btn {
    match device {
        slot_store::Device::Up => Btn::Up,
        slot_store::Device::Down => Btn::Down,
        slot_store::Device::Left => Btn::Left,
        slot_store::Device::Right => Btn::Right,
        slot_store::Device::A => Btn::A,
        slot_store::Device::B => Btn::B,
        slot_store::Device::X => Btn::X,
        slot_store::Device::Y => Btn::Y,
        slot_store::Device::L1 => Btn::L1,
        slot_store::Device::R1 => Btn::R1,
        slot_store::Device::L2 => Btn::L2,
        slot_store::Device::R2 => Btn::R2,
        slot_store::Device::Select => Btn::Select,
        slot_store::Device::Start => Btn::Start,
    }
}

/// Map a backend source onto the stable controller identity stored in profiles.
fn controller_id(source: &SourceId) -> ControllerId {
    match source {
        SourceId::Builtin => ControllerId::builtin(),
        SourceId::External(key) => ControllerId::external(key.clone()),
    }
}

/// Match a custom shortcut binding for a freshly pressed physical button.  The
/// caller suppresses MENU's quick menu when the binding owns that press.
fn custom_shortcut(
    keys: &ShortcutKeys,
    physical: Btn,
    select: bool,
    menu: bool,
    pressed: &[Btn],
) -> Option<Action> {
    Shortcut::ALL.into_iter().find_map(|shortcut| {
        let binding = keys.get(shortcut)?;
        if device_btn(binding.button) != physical {
            return None;
        }
        let matches = match binding.modifier {
            Some(slot_store::Modifier::Select) => select,
            Some(slot_store::Modifier::Menu) => menu,
            Some(slot_store::Modifier::Button(first)) => {
                let first = device_btn(first);
                first != physical && pressed.contains(&first)
            }
            None => {
                !select
                    && !menu
                    && !(physical == Btn::R2 && shortcut == Shortcut::FastForward)
                    && !(physical == Btn::L2 && shortcut == Shortcut::Rewind)
            }
        };
        matches.then(|| match shortcut {
            Shortcut::SaveState => Action::SaveState,
            Shortcut::LoadState => Action::LoadState,
            Shortcut::BrightnessUp => Action::BrightnessUp,
            Shortcut::BrightnessDown => Action::BrightnessDown,
            Shortcut::BlueLightDown => Action::BlueLightDown,
            Shortcut::BlueLightUp => Action::BlueLightUp,
            Shortcut::ColorCorrection => Action::ColourCorrectionToggle,
            Shortcut::PaletteBack => Action::PalettePrev,
            Shortcut::PaletteNext => Action::PaletteNext,
            Shortcut::ShaderNext => Action::ShaderNext,
            Shortcut::ShaderBack => Action::ShaderPrev,
            Shortcut::FastForward => Action::FfStart,
            Shortcut::Rewind => Action::RewindStart,
            Shortcut::Screenshot => Action::Screenshot,
        })
    })
}

fn custom_release(action: Action) -> Option<Action> {
    match action {
        Action::FfStart => Some(Action::FfStop),
        Action::RewindStart => Some(Action::RewindStop),
        _ => None,
    }
}

/// 交给核心的按键掩码：玩家的按键 + 机台面板上投过的币（补发的那一下 SELECT）。
///
/// FBNeo 的投币输入就是 SELECT，所以开局前在柜面上投的币，核心起来后由 `app`
/// 按脉冲补发，这里只负责把它并进玩家自己的按键里。
fn pad_mask(pad: slot_retro::ButtonMask, coin_down: bool) -> slot_retro::ButtonMask {
    if coin_down {
        slot_retro::ButtonMask(pad.0 | slot_retro::ButtonMask::SELECT)
    } else {
        pad
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slot_store::{Binding, Device, Modifier};

    /// The 2026-12-05 GBA pair died at a fixed 3 s while 1 MB of state was
    /// still moving; a transfer that keeps moving must not be dropped, but one
    /// that stops has to be.
    #[test]
    fn a_slow_hand_over_stays_alive_until_it_stops_moving() {
        // 60 KB/s, 1 MB: ~17 s of transfer, still moving.
        assert!(!pair_arm_expired(
            Duration::from_secs(17),
            Duration::from_millis(80)
        ));
        // The peer stopped moving state three seconds ago.
        assert!(pair_arm_expired(
            Duration::from_secs(4),
            Duration::from_secs(3)
        ));
        // A corrupt transfer that keeps being resent forever still has a cap.
        assert!(pair_arm_expired(linkplay::session::timing::PAIR_ARM_CAP, Duration::from_millis(50)));
    }

    #[test]
    fn a_panel_coin_is_a_select_bit_on_top_of_the_players_keys() {
        use slot_retro::ButtonMask;
        // 补币那一下：只多出 SELECT，玩家按着的键一个不少。
        assert_eq!(
            pad_mask(ButtonMask(ButtonMask::UP | ButtonMask::A), true).0,
            (ButtonMask::UP | ButtonMask::A | ButtonMask::SELECT),
            "补币脉冲没落到 SELECT 位上"
        );
        assert_eq!(
            pad_mask(ButtonMask(0), true).0,
            ButtonMask::SELECT,
            "空手补币也要按出 SELECT"
        );
        // 没在补币时原样透传（松开就是松开）。
        let held = ButtonMask(ButtonMask::START);
        assert_eq!(pad_mask(held, false).0, held.0);
    }

    #[test]
    fn a_custom_select_shortcut_wins() {
        let mut keys = ShortcutKeys::default();
        keys.set(
            Shortcut::BrightnessUp,
            Binding::with(Modifier::Select, Device::X),
        );
        assert_eq!(
            custom_shortcut(&keys, Btn::X, true, false, &[]),
            Some(Action::BrightnessUp)
        );
        assert_eq!(custom_shortcut(&keys, Btn::Up, true, false, &[]), None);
    }

    #[test]
    fn a_button_pair_shortcut_waits_for_both_buttons() {
        let mut keys = ShortcutKeys::default();
        keys.set(
            Shortcut::SaveState,
            Binding::with(Modifier::Button(Device::L1), Device::R1),
        );
        assert_eq!(
            custom_shortcut(&keys, Btn::R1, false, false, &[Btn::L1]),
            Some(Action::SaveState)
        );
        assert_eq!(custom_shortcut(&keys, Btn::R1, false, false, &[]), None);
    }

    #[test]
    fn menu_and_plain_shortcuts_are_matched_by_their_modifier() {
        let mut keys = ShortcutKeys::default();
        keys.set(
            Shortcut::SaveState,
            Binding::with(Modifier::Menu, Device::X),
        );
        keys.set(Shortcut::FastForward, Binding::plain(Device::X));
        assert_eq!(
            custom_shortcut(&keys, Btn::X, false, true, &[]),
            Some(Action::SaveState)
        );
        assert_eq!(
            custom_shortcut(&keys, Btn::X, false, false, &[]),
            Some(Action::FfStart)
        );
        // SELECT+X is the factory screenshot chord, so a MENU+X or plain X row
        // must not steal it.
        assert_eq!(
            custom_shortcut(&keys, Btn::X, true, false, &[]),
            Some(Action::Screenshot)
        );
    }
}

/// A socket whose first frames come from a queue: used when the peer sent
/// cable traffic before this side attached to the game.
struct ReplayLink {
    first: std::collections::VecDeque<Vec<u8>>,
    inner: Box<dyn LinkChannel>,
}

impl ReplayLink {
    fn new(first: Vec<Vec<u8>>, inner: Box<dyn LinkChannel>) -> Self {
        Self {
            first: first.into(),
            inner,
        }
    }
}

impl LinkChannel for ReplayLink {
    fn send(&mut self, flags: i32, buf: &[u8]) {
        self.inner.send(flags, buf);
    }

    fn send_sync(&mut self, flags: i32, buf: &[u8]) -> bool {
        self.inner.send_sync(flags, buf)
    }

    fn peer_tag(&self) -> Option<u32> {
        self.inner.peer_tag()
    }

    fn state_bytes_out(&self) -> u64 {
        self.inner.state_bytes_out()
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.first.pop_front().or_else(|| self.inner.try_recv())
    }

    fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    fn send_end(&mut self) {
        self.inner.send_end();
    }

    fn peer_ended(&self) -> bool {
        self.inner.peer_ended()
    }
}

#[cfg(test)]
mod replay_tests {
    use super::*;
    use slot_retro::LoopbackLink;

    #[test]
    fn cable_frames_buffered_before_the_attach_are_replayed_first() {
        let mut inner = LoopbackLink::default();
        inner.send(NETPACKET_RELIABLE, b"live-1");
        inner.send(NETPACKET_RELIABLE, b"live-2");
        let mut link = ReplayLink::new(vec![b"hello".to_vec(), b"ready".to_vec()], Box::new(inner));
        assert_eq!(link.try_recv().as_deref(), Some(&b"hello"[..]));
        assert_eq!(link.try_recv().as_deref(), Some(&b"ready"[..]));
        assert_eq!(link.try_recv().as_deref(), Some(&b"live-1"[..]));
        assert_eq!(link.try_recv().as_deref(), Some(&b"live-2"[..]));
        assert_eq!(link.try_recv(), None);
        // Sending still reaches the live peer.
        link.send(NETPACKET_RELIABLE, b"out");
        assert!(!link.is_closed());
    }
}
#[cfg(test)]
mod run_marker_tests {
    use super::Session;

    #[test]
    fn the_marker_only_exists_for_a_game_or_a_link() {
        assert_eq!(Session::run_marker_text(None, false), None);
        assert_eq!(
            Session::run_marker_text(None, true).as_deref(),
            Some("linked=1\n")
        );
        assert_eq!(
            Session::run_marker_text(Some("Emerald"), false).as_deref(),
            Some("cart=Emerald\nlinked=0\n")
        );
        assert_eq!(
            Session::run_marker_text(Some("Emerald"), true).as_deref(),
            Some("cart=Emerald\nlinked=1\n")
        );
    }
}

/// Map a `GameStart`/`Hello` core byte back to the enum.
fn core_from_index(index: u8) -> Option<slot_store::Core> {
    slot_store::Core::EVERY
        .into_iter()
        .find(|core| core.index() == usize::from(index))
}
