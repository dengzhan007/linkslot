use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slot_gfx::Compositor;
use slot_input::{
    Action, Btn, Gestures, Millis, RawEvent, SourceEvent, SourceId, SourceInfo, SourcedEvent,
};
use slot_retro::{LinkChannel, Rumble};
use slot_store::{
    ControllerId, ControllerRegistry, Controls, Core, Modifier, Platform, PlayerSlot, Shortcut,
    ShortcutKeys,
};
use slot_ui::FfState;

pub const RUMBLE_MIN_MS: Millis = 100;
pub const RUMBLE_MAX_MS: Millis = 150;

use crate::app::{App, FollowAnswer, LinkCapacity, Phase};
use crate::audio::{opened_sink, AudioSink, BgmDesired, BgmPlayer, Ring, Sfx};
use crate::cable::Pairing;
use crate::core::{open_core_with_system_dir, LinkSetup};
use crate::emu::{CoreState, EmuHandle, Speed};
use crate::frames::FrameRef;
use crate::input::{Pad, PadLayout, PlayerRouter};
use crate::link_kind::LinkKind;
use crate::persist;
use crate::prefetch::Prefetch;

/// A new peer must announce pair/room mode before any cable decision. No
/// silent pair fallback: an old peer gets an explicit "update" notice.
const LINK_MODE_WAIT: Duration = linkplay::session::timing::LINK_MODE_WAIT;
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
    /// Inside an ONS game SELECT is the core's mouse modifier, so it must
    /// bypass the P1 shortcut/chord layer (including custom shortcuts).
    ons_mouse: bool,
    /// The shortcut-mapping popup is waiting for a physical key or SELECT
    /// chord. Capturable presses go straight to it as raw GbaDown/GbaUp so
    /// L2/R2 (normally rewind/fast-forward) and SELECT chords can be recorded.
    shortcut_capture: bool,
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



    /// The last last-run.txt body written, so it is only touched on change.
    run_marker: Option<String>,
    /// LinkPlay-owned session-window state: control channel/keepalive, game
    /// announcer, old-peer grace, host clock sharing, room broadcast throttles,
    /// replay buffer, preview seats and the pair hand-over stall clock.
    /// The App/UI orchestration, wires and emulator stay in this slot `Session`.
    link_session: linkplay::session::Session,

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
    /// Next periodic netpacket traffic log for the attached netpacket link.
    net_stats_at: Option<Instant>,
    driven: bool,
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
        let mut app = App::boot_with_controllers(&root, Some(registry.clone()));
        // ROM SHA-256 is computed on demand (when launching achievements,
        // LinkPlay, or cart transfer) and persisted to rom_sha256.tsv, so
        // booting never scans or hashes the whole card.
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
            link_session: linkplay::session::Session::new(Instant::now()),
            run_marker: None,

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
            net_stats_at: None,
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
        self.link_session.speed_note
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

    /// Whether this session already has live input state for `source`.
    pub fn source_known(&self, source: &SourceId) -> bool {
        self.inputs.contains_key(&controller_id(source))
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
        self.feed_source_events_resolved(events, now, |_| None);
    }

    /// Feed a source-aware batch, resolving a missing leading `Connected`
    /// event through the input backend's live metadata catalog.
    ///
    /// Host mode polls raw buttons on its desktop before the game frontend
    /// exists. A controller first pressed there can therefore arrive without
    /// its original `Connected(SourceInfo)`. The resolver recovers the kernel
    /// name instead of creating a profile named `bt:...`; a source with no
    /// catalog entry keeps the old id fallback.
    pub fn feed_source_events_resolved<E, F>(
        &mut self,
        events: E,
        now: Millis,
        resolve: F,
    ) where
        E: IntoIterator<Item = SourceEvent>,
        F: Fn(&SourceId) -> Option<SourceInfo>,
    {
        let ctx = InputContext {
            now,
            platform: self.app.platform(),
            in_game: self.app.in_game(),
            button_layout: self.app.button_layout_for(self.app.platform()),
            pad_layout: self.pad_layout(),
            layouts_active: self.playing() && !self.showing_polaroids(),
            display_chord_phase: matches!(self.app.platform(), Platform::Md | Platform::Sfc)
                && matches!(self.app.phase(), Phase::Playing { .. }),
            ons_mouse: self.app.platform() == Platform::Ons && self.app.in_game(),
            shortcut_capture: self.app.shortcut_capturing(),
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
                        let info = resolve(&sourced.source).unwrap_or_else(|| SourceInfo {
                            id: sourced.source.clone(),
                            name: id.to_string(),
                            vendor: 0,
                            product: 0,
                        });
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
                        let dropped: Vec<Action> = per
                            .iter()
                            .copied()
                            .filter(|action| {
                                matches!(
                                    action,
                                    Action::QuickMenu
                                        | Action::GameMenu
                                        | Action::MenuUp
                                        | Action::Eject
                                )
                            })
                            .collect();
                        if crate::menu_diag::enabled() && !dropped.is_empty() {
                            crate::menu_diag::log(
                                "session-filter",
                                format!(
                                    "source={id} another P1 source already holds MENU: holders={menu_holders:?} dropped={dropped:?}"
                                ),
                            );
                        }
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
                        let info = resolve(&sourced.source).unwrap_or_else(|| SourceInfo {
                            id: sourced.source.clone(),
                            name: id.to_string(),
                            vendor: 0,
                            product: 0,
                        });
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
            state.gestures.set_select_passthrough(ctx.ons_mouse);
            let mut ticked = state.gestures.tick(now);
            if menu_holders.len() > 1 && menu_holders.iter().next() != Some(id) {
                if crate::menu_diag::enabled()
                    && ticked.iter().any(|a| crate::menu_diag::is_menu_action(*a))
                {
                    crate::menu_diag::log(
                        "session-tick-filter",
                        format!(
                            "source={id} not first menu holder: holders={menu_holders:?} before={ticked:?}"
                        ),
                    );
                }
                ticked.retain(|action| !matches!(action, Action::Eject));
            }
            if crate::menu_diag::enabled()
                && ticked.iter().any(|a| crate::menu_diag::is_menu_action(*a))
            {
                crate::menu_diag::log(
                    "session-tick",
                    format!("source={id} now={now} -> {ticked:?}"),
                );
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
            state.gestures.set_select_passthrough(ctx.ons_mouse);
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
            let dropped: Vec<Action> = actions
                .iter()
                .copied()
                .filter(|action| {
                    matches!(
                        action,
                        Action::QuickMenu | Action::MenuUp | Action::GameMenu | Action::Eject
                    )
                })
                .collect();
            if crate::menu_diag::enabled() && !dropped.is_empty() {
                crate::menu_diag::log(
                    "session-release-filter",
                    format!(
                        "source={id} released while another P1 holds MENU: dropped={dropped:?}"
                    ),
                );
            }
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
        let (suppressed_chords, plain_rewind, plain_fast_forward) =
            shortcut_gesture_overrides(shortcuts.as_ref());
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
        state.gestures.set_factory_shortcut_overrides(
            &suppressed_chords,
            plain_rewind,
            plain_fast_forward,
        );
        state.gestures.set_select_passthrough(ctx.ons_mouse);
        let slot = state.slot;
        let raw_menu = crate::menu_diag::enabled() && crate::menu_diag::is_menu_raw(ev);
        if raw_menu {
            crate::menu_diag::log(
                "session-in",
                format!(
                    "source={source} slot={slot:?} raw={ev:?} now={} select_down={} menu_down={} pressed={:?} custom_held={:?}",
                    ctx.now, state.select_down, state.menu_down, state.pressed, state.custom_held
                ),
            );
        }
        let p1_menu = raw_menu && slot == PlayerSlot::P1;

        // The MD six-button C/Z and the SFC's own L/R reach the game as plain
        // shoulders; SELECT+L2/R2 is the picture chord on both.  Claim it before
        // the shortcut table, and only for the P1 system player.  It is claimed
        // per source: a SELECT on another pad must not arm this pad's chord.
        // An explicit custom shortcut on SELECT+L2/R2 wins over the factory
        // MD/SFC picture chord; otherwise the display chord keeps priority.
        let event_btn = match ev {
            RawEvent::Down(btn) | RawEvent::Up(btn) => btn,
        };
        // While the shortcut-mapping popup asks for a key, deliver raw game
        // buttons to it instead of running the shortcut/gesture layers:
        // - plain L2/R2 would otherwise become RewindStart/FfStart and never
        //   reach the popup;
        // - SELECT+button would fire an existing shortcut instead of being
        //   recorded, and SELECT itself would not be seen as the chord modifier.
        // MENU (finish capture), volume, power and lid keep their normal path.
        if slot == PlayerSlot::P1 && ctx.shortcut_capture && is_capture_button(event_btn) {
            match ev {
                RawEvent::Down(btn) => {
                    let already = state.pressed.contains(&btn);
                    if !already {
                        state.pressed.push(btn);
                    }
                    if btn == Btn::Select {
                        state.select_down = true;
                    }
                    if !already {
                        actions.push(Action::GbaDown(btn));
                    }
                    return actions;
                }
                RawEvent::Up(btn) => {
                    state.pressed.retain(|held| *held != btn);
                    if btn == Btn::Select {
                        state.select_down = false;
                    }
                    actions.push(Action::GbaUp(btn));
                    return actions;
                }
            }
        }
        let custom_display_chord = matches!(event_btn, Btn::L2 | Btn::R2)
            && shortcuts.is_some_and(|keys| {
                custom_shortcut_entry(
                    &keys,
                    event_btn,
                    select_held,
                    state.menu_down,
                    &state.pressed,
                )
                .is_some()
            });
        if slot == PlayerSlot::P1 && ctx.display_chord_phase && select_held && !custom_display_chord {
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
                if raw_menu {
                    crate::menu_diag::log(
                        "session-custom-release",
                        format!("source={source} raw={ev:?} swallowed as release of captured shortcut"),
                    );
                }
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
            } else if !was_held && slot == PlayerSlot::P1 && !(ctx.ons_mouse && state.select_down) {
                if let Some((action, modifier)) = shortcuts.and_then(|keys| {
                    custom_shortcut_entry(
                        &keys,
                        btn,
                        state.select_down,
                        state.menu_down,
                        &state.pressed,
                    )
                }) {
                    if modifier == Some(Modifier::Select) {
                        state.gestures.note_select_chord();
                    }
                    if state.menu_down {
                        // A MENU+key custom shortcut owns that press: drop the
                        // still-queued QuickMenu intent and cancel any pending
                        // or already-open in-game menu from the press.
                        if crate::menu_diag::enabled() {
                            crate::menu_diag::log(
                                "session-custom",
                                format!(
                                    "source={source} slot={slot:?} physical={btn:?} shortcut={action:?} -> consume MENU press and drop QuickMenu"
                                ),
                            );
                        }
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
            let mapped = state.remap.feed_with(ev, layout, &controls);
            if p1_menu {
                crate::menu_diag::log(
                    "session-map",
                    format!("source={source} raw={ev:?} mapped={mapped:?}"),
                );
            }
            if let Some(ev) = mapped {
                let emitted = state.gestures.feed(ev, ctx.now);
                if crate::menu_diag::enabled()
                    && (p1_menu || emitted.iter().any(|a| crate::menu_diag::is_menu_action(*a)))
                {
                    crate::menu_diag::log(
                        "session-gesture",
                        format!(
                            "source={source} now={} mapped={ev:?} -> {emitted:?}",
                            ctx.now
                        ),
                    );
                }
                actions.extend(emitted);
            } else if p1_menu {
                crate::menu_diag::log(
                    "session-map-drop",
                    format!("source={source} raw={ev:?} swallowed by controls/remap"),
                );
            }
        } else if slot != PlayerSlot::None {
            // P2–P4 are pure game players: no gestures, no shortcuts, no menu.
            if raw_menu {
                crate::menu_diag::log(
                    "session-ignore",
                    format!("source={source} slot={slot:?} raw={ev:?} is not P1; not a system MENU source"),
                );
            }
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
        // 黑框浮层打开时游戏照常跑（能看到着色器/帧混合的实时效果），但按键全给浮层，
        // 不能让方向键或 A/B 漏进核心。
        if self.app.shader_panel_open() {
            self.pad.clear();
        }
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
        if crate::menu_diag::enabled() && crate::menu_diag::is_menu_action(action) {
            crate::menu_diag::log(
                "session-act",
                format!(
                    "action={action:?} phase={:?} overlaid={} shader_panel={} utility_is_game_menu={}",
                    self.app.phase(),
                    self.overlaid(),
                    self.app.shader_panel_open(),
                    self.app.utility_is_game_menu(),
                ),
            );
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
        let menu = self.overlaid() || self.app.shader_panel_open();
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
        if menu || self.overlaid() || self.app.shader_panel_open() {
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
        let Some(mut pending) = self.link_session.take_pending_mode() else {
            return false;
        };
        let mut budget = linkplay::session::handshake::HANDSHAKE_SCAN_BUDGET;
        let opening = linkplay::session::handshake::scan_link_opening(
            pending.transport.as_mut(),
            &mut pending.first,
            &mut budget,
        );
        let decoded = match opening {
            Some(linkplay::session::handshake::LinkOpening::Rejected(reason)) => {
                crate::link_log::warn(format!(
                    "link: host rejected the join before LINK_MODE reason={reason}"
                ));
                self.app.room_join_rejected(reason);
                return true;
            }
            Some(linkplay::session::handshake::LinkOpening::Mode(decoded)) => decoded,
            None => {
                if pending.since.elapsed() >= LINK_MODE_WAIT {
                    crate::link_log::warn("link: no LINK_MODE from the host; refusing an old protocol");
                    self.app.link_incompatible(true);
                    return true;
                }
                self.link_session.restore_pending_mode(pending);
                return false;
            }
        };
        {
            use linkplay::session::handshake::ModeDecision;
            let (version, _, _, peer_game) = decoded.clone();
            let own = self.current_game();
            let decision = linkplay::session::handshake::decide_mode(
                decoded,
                self.cable_link(),
                own.as_ref(),
                self.app.four_pad_capable(),
            );
            match decision {
                ModeDecision::VersionMismatch => {
                    crate::link_log::warn(format!(
                        "link: peer protocol version {version} != {}; refusing the link",
                        crate::cable::LINK_PROTOCOL_VERSION
                    ));
                    self.app.link_incompatible(true);
                }
                ModeDecision::GameMismatch => {
                    if let (Some(own), Some(peer)) = (own.as_ref(), peer_game.as_ref()) {
                        crate::link_log::warn(format!(
                            "link: the host is playing {:?} ({}), this device is on {:?} ({}); refusing the pair before any state moves",
                            peer.name,
                            crate::rom_id::digest_hex(&peer.rom),
                            own.name,
                            crate::rom_id::digest_hex(&own.rom)
                        ));
                    }
                    self.app.game_mismatch();
                }
                ModeDecision::CoreMismatch => {
                    if let (Some(own), Some(peer)) = (own.as_ref(), peer_game.as_ref()) {
                        crate::link_log::warn(format!(
                            "link: the host is playing {:?} ({}) on another core (own={}, peer={}); refusing the pair before any state moves",
                            peer.name,
                            crate::rom_id::digest_hex(&peer.rom),
                            own.core,
                            peer.core
                        ));
                        match (core_from_index(own.core), core_from_index(peer.core)) {
                            (Some(own_core), Some(peer_core)) => {
                                self.app.core_mismatch(own_core, peer_core);
                            }
                            _ => self.app.game_mismatch(),
                        }
                    } else {
                        self.app.game_mismatch();
                    }
                }
                ModeDecision::Pair => {
                    // A joiner may still hold Four from an earlier room; the
                    // host has explicitly said this socket is a pair cable.
                    self.app.set_link_capacity(LinkCapacity::Two);
                    crate::link_log::debug("link: host mode=pair");
                    self.begin_pair_wire(pending.client_id, pending.first, pending.transport);
                }
                ModeDecision::Room { capacity } => {
                    // The room pages own their own waiting state; the pair
                    // handshake row must not linger over them.
                    self.app.clear_link_waiting();
                    crate::link_log::debug(format!(
                        "link: host mode=room capacity={capacity}; waiting for SEAT"
                    ));
                    self.link_session.queue_pending_seat(
                        pending.transport,
                        pending.first,
                        Instant::now(),
                    );
                }
                ModeDecision::RoomUnsupported { capacity } => {
                    crate::link_log::warn(format!(
                        "link: host mode=room capacity={capacity}, but this machine/game cannot join it"
                    ));
                    self.app.link_incompatible(false);
                }
            }
        }
        true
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
        // The host's own name, so a late joiner's page names the host instead of
        // falling back to "对方": the normal name packet only goes out while the
        // room is still assembling, and this wire skipped that window.
        let device = self
            .app
            .root()
            .map(crate::linkcfg::read_device_name)
            .unwrap_or_else(crate::linkcfg::default_device_name);
        linkplay::session::wire_ops::greet_late_room_joiner(wire.as_mut(), &game, &device);
        let Some(emu) = &self.emu else {
            crate::link_log::warn("room: late joiner without an emulator");
            wire.send_end();
            self.app.release_room_seat(seat);
            return;
        };
        if !self.link_session.room_attached {
            // The room was empty and the host kept playing solo.  Start a
            // fresh room runtime from the current game and put this joiner
            // straight into it instead of sending the host back to the lobby.
            emu.begin_room_host(vec![(seat, wire)], self.link_pairing());
            self.link_session.late_seat_started_room();
            self.app.room_peer_joined(seat, None);
            self.app.mark_room_started_from_join();
            self.app.link_paired_now(true);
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
                self.link_session.note_late_seat_added();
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
        let mut pending = self.link_session.take_pending_joins();
        if pending.is_empty() {
            return;
        }
        let mut keep = Vec::new();
        for mut join in pending.drain(..) {
            let mut budget = linkplay::session::handshake::HANDSHAKE_SCAN_BUDGET;
            let hello = linkplay::session::handshake::scan_link_join(
                join.transport.as_mut(),
                &mut join.first,
                &mut budget,
            );
            match hello {
                Some(decoded) => {
                    use linkplay::session::handshake::JoinDecision;
                    let (version, _, peer_game) = decoded.clone();
                    let own = self.current_game();
                    let seat = join.seat;
                    let decision = linkplay::session::handshake::decide_join(
                        decoded,
                        seat,
                        self.cable_link(),
                        own.as_ref(),
                    );
                    match decision {
                        JoinDecision::VersionMismatch => {
                            crate::link_log::warn(format!(
                                "link: joiner protocol version {version} != {}; refusing it",
                                crate::cable::LINK_PROTOCOL_VERSION
                            ));
                            if let Some(seat) = seat {
                                self.app.room_incompatible(seat, true);
                            } else {
                                self.app.link_incompatible(true);
                            }
                        }
                        JoinDecision::GameMismatch => {
                            if let (Some(own), Some(peer)) = (own.as_ref(), peer_game.as_ref()) {
                                crate::link_log::warn(format!(
                                    "link: the joiner is playing {:?} ({}), this device is on {:?} ({}); refusing the pair before any state moves",
                                    peer.name,
                                    crate::rom_id::digest_hex(&peer.rom),
                                    own.name,
                                    crate::rom_id::digest_hex(&own.rom)
                                ));
                            }
                            self.app.game_mismatch();
                        }
                        JoinDecision::CoreMismatch => {
                            if let (Some(own), Some(peer)) = (own.as_ref(), peer_game.as_ref()) {
                                crate::link_log::warn(format!(
                                    "link: the joiner is playing {:?} ({}) on another core (own={}, peer={}); refusing the pair before any state moves",
                                    peer.name,
                                    crate::rom_id::digest_hex(&peer.rom),
                                    own.core,
                                    peer.core
                                ));
                                match (core_from_index(own.core), core_from_index(peer.core)) {
                                    (Some(own_core), Some(peer_core)) => {
                                        self.app.core_mismatch(own_core, peer_core);
                                    }
                                    _ => self.app.game_mismatch(),
                                }
                            } else {
                                self.app.game_mismatch();
                            }
                            if let Some(seat) = seat {
                                self.app.release_room_seat(seat);
                            }
                        }
                        JoinDecision::NotFourPad { seat } => {
                            crate::link_log::warn(format!(
                                "room: seat {seat} is not four-pad capable; refusing it"
                            ));
                            self.app.room_incompatible(seat, false);
                        }
                        JoinDecision::Seat { seat } => {
                            self.app.clear_link_waiting();
                            self.link_session.push_room_wire_replay(seat, join.first, join.transport);
                            crate::link_log::debug(format!("room: seat {seat} protocol verified"));
                        }
                        JoinDecision::Pair => {
                            self.begin_pair_wire(join.client_id, join.first, join.transport);
                        }
                    }
                }                None => {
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
        self.link_session.restore_pending_joins(keep);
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
        self.link_session
            .install_pair_wire(first, transport, Instant::now());
        self.app.set_peer_game(None);
        // LINK_MODE / LINK_JOIN is done.  Keep the remembered "resumed" flag
        // for the final confirmation, but drop the handshake row now; the
        // attach below either raises the syncing row or finishes at once.
        self.app.link_handshake_settled();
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
        self.refresh_link_probe();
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
            self.link_session.clear_pending_handshakes();
        }
        self.poll_pending_joins();
        if self.poll_pending_mode() {
            return;
        }
        if self.app.link_client_id() == Some(0) && (self.link_session.room_attached || self.app.room_solo_open())
        {
            self.poll_late_room_joiner();
        }
        if let Some(pending) = self.link_session.take_pending_seat() {
            let mut pending = pending;
            let mut seat = None;
            // Read up to eight frames per pass, but keep reading on later
            // passes: capping on the collected total stopped looking once
            // eight unrelated frames had piled up, and a SEAT trailing them
            // was never seen before the fallback fired.
            let mut budget = linkplay::session::handshake::HANDSHAKE_SCAN_BUDGET;
            use linkplay::session::room_wire::SeatEvent;
            for event in linkplay::session::room_wire::scan_seat(
                pending.transport.as_mut(),
                &mut budget,
            ) {
                match event {
                    SeatEvent::GameStart(start) => self.app.set_peer_game(Some(start)),
                    SeatEvent::RemoteStart => {
                        self.link_session.note_remote_start();
                        self.app.room_remote_start();
                    }
                    SeatEvent::Pending => {
                        self.link_session.note_room_join_pending();
                        self.app.set_room_join_pending(true);
                        crate::link_log::debug("room: host is holding the join for confirmation");
                    }
                    SeatEvent::JoinFrame(frame) => {
                        self.link_session.note_room_join_frame(frame);
                        crate::link_log::debug(format!(
                            "room: late join frame={frame}; waiting for SEAT"
                        ));
                    }
                    SeatEvent::Rejected(reason) => {
                        self.app.room_join_rejected(reason);
                        return;
                    }
                    SeatEvent::Ended => {
                        crate::link_log::debug(
                            "room: host ended the room before a SEAT arrived",
                        );
                        self.app.end_link();
                        return;
                    }
                    SeatEvent::Seat {
                        assigned,
                        capacity,
                    } => {
                        seat = Some((assigned, capacity));
                    }
                    SeatEvent::Buffered(frame) => pending.first.push(frame),
                }
            }            if let Some((assigned, capacity)) = seat {
                // The wire is new even when this joiner was in a room before.
                // Name and READY are one-shot on the session, so forgetting to
                // reset these flags leaves the fresh host looking at a seat
                // with `name=None` / not ready forever.
                self.link_session.note_fresh_room_seat();
                self.app.set_room_seat(assigned, capacity);
                if self.app.platform() == Platform::Fc {
                    // fceumm needs the Four Score device on its extra ports;
                    // FBNeo already polls four ports for a four-player set.
                    if let Some(emu) = &self.emu {
                        emu.enable_four_player(true);
                    }
                }
                self.link_session.push_room_wire_replay(assigned, pending.first, pending.transport);
                crate::link_log::debug(format!(
                    "room: joined seat {assigned} capacity {capacity} after waiting for SEAT"
                ));
            } else {
                let wait = linkplay::session::timing::seat_wait(self.link_session.room.join_pending);
                if pending.since.elapsed() < wait {
                    self.link_session.restore_pending_seat(pending);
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
                    self.link_session.queue_pending_join(Some(seat as u8), 0, transport, Instant::now());
                }
            }
        } else if let Some((client_id, transport)) = self.app.take_link_transport() {
            if client_id == 0 {
                // The host has already sent LINK_MODE; wait for the joiner's
                // LINK_JOIN before starting the pair cable, so an old client is
                // rejected on this side too.
                self.link_session.queue_pending_join(None, client_id, transport, Instant::now());
            } else {
                // Announce our protocol/capability first.  The host validates
                // it before assigning a room seat.  Our game rides along so the
                // pair host can refuse a different cart before its cable opens.
                let game = self.current_game();
                self.link_session.begin_joiner_handshake(
                    client_id,
                    transport,
                    self.app.four_pad_capable(),
                    game.as_ref(),
                    Instant::now(),
                );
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
                if self.session_link() && self.link_session.link_attached {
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
                if self.session_link() && self.link_session.link_attached {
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
            // One pause reason wins, in the priority order owned by LinkPlay
            // (`linkplay::session::pause`); it is logged when it changes: "why
            // is the linked game not stepping" is the first question a link bug asks.
            use linkplay::session::pause::{CoreSpeed, PaceInputs};
            let speed = linkplay::session::pause::core_speed(PaceInputs {
                inserting: self.inserting(),
                ejecting: self.ejecting(),
                polaroids: self.showing_polaroids(),
                dozing: self.dozing(),
                handshake: self.link_session.link_handshake.is_some(),
                held: self.held(),
                link_paired: self.app.link_paired(),
                room_started: self.app.room_started(),
                fast_forwarding: self.actually_fast_forwarding(),
            });
            let pause: Option<&'static str> = match speed {
                CoreSpeed::Paused(reason) => Some(reason.as_str()),
                CoreSpeed::Fast | CoreSpeed::Normal => None,
            };
            if pause != self.link_session.speed_note {
                match pause {
                    Some(reason) => crate::link_log::debug(format!(
                        "link: pausing the core ({reason}) attached={} paired={} phase={:?}",
                        self.link_session.link_attached,
                        self.app.link_paired(),
                        self.app.phase()
                    )),
                    None => crate::link_log::debug(format!(
                        "link: core running attached={} paired={} handshake={}",
                        self.link_session.link_attached,
                        self.app.link_paired(),
                        self.link_session.link_handshake.is_some()
                    )),
                }
                self.link_session.speed_note = pause;
            }
            emu.set_speed(match speed {
                CoreSpeed::Paused(_) => Speed::Paused,
                CoreSpeed::Fast => Speed::Fast,
                CoreSpeed::Normal => Speed::Normal,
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
                crate::linkcfg::clear_boot_fail_count(&self.root);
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
                None => {
                    crate::linkcfg::clear_last_run(&self.root);
                    crate::linkcfg::clear_boot_fail_count(&self.root);
                }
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
            if self.link_session.link_attached {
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
    /// opens (e.g. while the boot animation is playing).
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
        let Some((mut rom, platform)) = self
            .app
            .seated_cart()
            .filter(|c| c.stem == stem)
            .map(|c| (c.rom.clone(), c.platform))
        else {
            return;
        };
        let ons = platform == Platform::Ons;
        let recorded = slot_store::core_for(&self.root, stem);
        let core = slot_store::core_for_platform(&self.root, stem, platform);
        if ons {
            if !core.is_available(&self.root) {
                eprintln!("slot: ons: core {} missing", core.as_str());
                self.app.on_core_failed();
                self.app.note_missing_core();
                return;
            }
            match crate::ons::resolve_installed(&self.root, stem) {
                Ok(resolved) => {
                    if !crate::ons::check_writable(&resolved.dir) {
                        eprintln!("slot: ons: game directory is not writable: {}", resolved.dir.display());
                        self.app.on_core_failed();
                        self.app.note_missing_core();
                        return;
                    }
                    rom = resolved.script;
                }
                Err(error) => {
                    eprintln!("slot: ons: cannot resolve {stem}: {error}");
                    self.app.on_core_failed();
                    self.app.note_missing_core();
                    return;
                }
            }
        }
        // Only a *recorded* core that no longer exists is worth a toast.  A
        // fresh card has no record at all, and `core_for` then answers with the
        // default core — which on an arcade/NeoGeo card is simply not installed,
        // so warning there claimed "core missing" for a launch that was fine.
        let has_record = slot_store::read_selected_cores(&self.root).contains_key(stem);
        if has_record && recorded != core && !recorded.is_available(&self.root) {
            self.app.note_missing_core();
        }
        let cheevos = if !ons && crate::cheevos::has_defs(&self.root, platform.dir_name()) {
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
        // 先读电池存档，再决定要不要恢复 `resume.state`：如果离开游戏后电池
        // 存档被改过（比如用 Poketool 传了宝可梦），旧的 resume 一旦加载就会
        // 把旧 SRAM 写回，覆盖这些改动。指纹不一致时跳过旧 resume，把它转存
        // 进即时存档相册保留，从新电池存档冷启动。
        let sav = if ons {
            None
        } else {
            persist::read_sav(&self.root, platform, stem)
        };
        launch("save read");
        let mut resume = (!ons && !self.app.starting_clean())
            .then(|| persist::read_resume(&self.root, platform, core, stem))
            .flatten();
        if !ons
            && resume.is_some()
            && persist::resume_battery_differs(
                &self.root,
                platform,
                core,
                stem,
                sav.as_deref(),
            )
        {
            let ring = slot_store::StateRing::new(&self.root, platform, core, stem);
            let stamp = ring.next_stamp(self.app.wall_secs());
            let archived = match ring.archive_resume(&stamp) {
                Ok(Some(path)) => {
                    eprintln!(
                        "slot: resume: battery save changed, archived old resume to {}",
                        path.display()
                    );
                    true
                }
                Ok(None) => false,
                Err(e) => {
                    eprintln!("slot: resume: battery save changed, archive failed: {e}");
                    false
                }
            };
            resume = None;
            self.app.note_resume_battery_skipped(archived);
        }
        launch("resume state read");
        crate::boot_time::mark("load resume.state");
        let player = self.app.link_player();
        // mGBA's cable needs the player before load; arqGBA's netpacket link
        // needs Link Mode Separate and the port before load. gpSP needs
        // neither (its serial option is applied by `apply_core_options`).
        let link = if ons {
            None
        } else {
            match core {
                Core::Mgba => player.map(|player| LinkSetup::Mgba { player }),
                Core::Nes if self.app.link_four_player() => Some(LinkSetup::FcFourPlayer),
                Core::Arqgba => self.app.arqgba_link().map(|kind| LinkSetup::Arqgba {
                    wireless: kind == LinkKind::Wireless,
                }),
                _ => None,
            }
        };
        // What the app compares a later pick against: the cart's serial for
        // gpSP, the netpacket port for arqGBA, and the plain serial otherwise.
        let loaded = match link {
            Some(LinkSetup::Arqgba { wireless }) => {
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
        let system_dir = if ons {
            None
        } else {
            crate::arcade::launch_plan(&self.root, platform, stem, "").system_dir
        };
        let mut opened = if ons {
            crate::core::open_core_ons(&self.root, core, platform, serial, stem)
        } else {
            open_core_with_system_dir(
                &self.root,
                core,
                platform,
                serial,
                self.app.colour_correction(),
                palette,
                link,
                system_dir.as_deref(),
            )
        };
        if ons && !opened.named {
            eprintln!("slot: ons: failed to open a real core for {stem}");
            self.app.on_core_failed();
            self.app.note_missing_core();
            return;
        }
        // DIP switches have to be answered while `retro_load_game` runs, so the
        // stored value (if the board has one) goes in before the worker spawns.
        if !ons {
            if let Some(dips) = crate::service::read_records(&self.root).set(stem).dips {
                opened.core.set_dips(&dips);
            }
        }
        self.app.set_named_core(opened.named);
        launch("core opened");
        crate::boot_time::mark("load core");
        if ons {
            eprintln!(
                "slot: ons load: script={} core={} path_only=true",
                rom.display(),
                core.as_str()
            );
        }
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
        self.cheevos = if ons { None } else { cheevos };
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
        // Same cached hash `current_game` uses: the background index or
        // the per-stem cache answers instantly, and only a cold cart pays
        // for the full read.
        let rom = cart.map_or([0u8; 32], |cart| self.app.cart_hash(&cart.stem, &cart.rom));
        linkplay::session::role::link_pairing(
            self.app.single_machine_link(),
            self.app.arcade_link(),
            self.app.platform().index() as u8,
            self.app.core().index() as u8,
            rom,
            &device,
        )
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
        linkplay::session::role::four_pad_room(
            matches!(self.app.platform(), Platform::Fc),
            self.app.arcade_room(),
        )
    }

    fn cable_link(&self) -> bool {
        linkplay::session::role::cable_link(
            self.app.single_machine_link(),
            self.app.arcade_link(),
            self.app.core() == slot_store::Core::Mgba,
        )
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
    fn refresh_link_probe(&self) {
        let probe = self.app.link_active()
            && (self.app.arcade_link() || self.app.single_machine_link());
        if let Some(emu) = &self.emu {
            emu.set_link_probe(probe);
            emu.set_link_state_sig(probe && self.app.core().supports_state_sig());
        }
    }

    fn sync_link(&mut self) {
        if !self.app.link_active() {
            // The app ended the session through one of its own exits (menu,
            // peer timeout, bios mismatch, cancel, shutdown). Tear the room
            // state down here as well: `sync_room` is only ever reached while
            // the link is active, so its own cleanup branch can no longer run,
            // and a stale `room_attached` used to wedge every later room
            // assembly (and make a fresh 2P handshake kill the whole session).
            if self.link_session.room_attached || !self.link_session.room_wires.is_empty() {
                self.stop_room_runtime();
            }
            // No session: whatever socket is still around is stale.
            self.finish_cross();
            if self.link_session.link_attached {
                if let Some(emu) = &self.emu {
                    let _ = emu.release_transport();
                }
            }
            // Tell a pair peer the link is over before the socket (and the
            // radio under it) goes: a close can be lost with the access point.
            self.link_session.close_inactive_session();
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
        if self
            .link_session
            .host_needs_waiting(self.app.link_client_id() == Some(0))
        {
            self.app.ensure_host_waiting();
        }
        if self.link_session.link_attached && !matches!(self.app.phase(), Phase::Playing { .. }) {
            self.detach_link(true);
        }
        // A cart that cannot link runs solo, and the player is told once.
        if matches!(self.app.phase(), Phase::Playing { .. }) && !self.app.game_can_link() {
            let stem = self.app.seated_cart().map(|cart| cart.stem.clone());
            if self.link_session.note_solo_game(stem.as_deref()) {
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
                    self.link_session.accept_follow();
                }
                FollowAnswer::Refuse(reason) => {
                    self.link_session.refuse_follow_peer();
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
        if self.link_session.link_attached {
            // The status page's "waiting for game data" / "connected" line,
            // and the cross-version record's evidence.
            self.poll_cross_probe();
            self.poll_netpacket_stats(Instant::now());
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
                let agreed = self.link_session.peer_agrees(&game);
                if agreed {
                    self.attach_link(&game);
                } else {
                    // Two different carts on gpSP may still be two compatible
                    // games; the trust list decides whether this pair tries.
                    // `sync_cross` only speaks when this side has something to
                    // do (ask, attach, or a blocked pair); otherwise the old
                    // same-cart fallbacks still run.
                    let candidate = self.link_session.has_open_cross(
                        &game,
                        self.app.platform() == Platform::Gba,
                        self.app.core() == Core::Gpsp,
                        self.app.link_kind(),
                    );
                    if candidate && self.sync_cross(&game) {
                        return;
                    }
                    if self.app.link_client_id() == Some(0)
                        && self.link_session.note_waiting_peer(&game)
                    {
                        // The host started a game; say once that it is waiting
                        // rather than looking stuck.
                        self.app.link_waiting_peer();
                    }
                }
            }
            None => self.link_session.announcer.reset(),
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
        linkplay::session::cross::cross_candidate(
            self.app.platform() == Platform::Gba,
            self.app.core() == Core::Gpsp,
            self.app.link_kind(),
            own,
            peer,
        )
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
        let Some(peer) = self.link_session.peer_game.clone() else {
            return false;
        };
        if !self.link_session.cross_flow_open(
            own,
            &peer,
            self.app.platform() == Platform::Gba,
            self.app.core() == Core::Gpsp,
            self.app.link_kind(),
        ) {
            return false;
        }
        let pair = Self::cross_pair(own, &peer);
        use linkplay::session::cross::CrossDecision;
        let decision = linkplay::session::cross::decide_cross(
            self.app.link_trust().policy(),
            self.app.cross_verdict(&pair),
            self.app.link_ask_pending(),
        );
        match decision {
            CrossDecision::Skip => false,
            CrossDecision::BlockedSilently => {
                if self.link_session.note_cross_blocked(peer.rom) {
                    crate::link_log::debug(
                        "link: cross-version pair is blocked; keeping the same-cart rules",
                    );
                }
                false
            }
            CrossDecision::Attach => {
                self.attach_cross(own, &peer);
                true
            }
            CrossDecision::AlreadyAsking => true,
            CrossDecision::AskPending => {
                self.app.ask_cross_pending(&pair, &own.name, &peer.name);
                true
            }
            CrossDecision::AskBlocked => {
                self.app.ask_cross_blocked(&pair, &own.name, &peer.name);
                true
            }
            CrossDecision::AskNew => {
                self.app.ask_cross(
                    &own.name,
                    &peer.name,
                    self.app.link_client_id() == Some(0),
                );
                true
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
        let Some(peer) = self.link_session.peer_game.clone() else {
            return;
        };
        if !self.cross_candidate(&own, &peer) {
            return;
        }
        match answer {
            crate::app::LinkAnswer::Continue => self.attach_cross(&own, &peer),
            crate::app::LinkAnswer::Cancel => {
                self.link_session.decline_cross(peer.rom);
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
        if !self.link_session.link_attached {
            return;
        }
        let verified = self.app.cross_verdict(&pair) == Some(crate::link_trust::Verdict::Allowed);
        self.app.set_link_cross(true, verified);
        self.app.set_link_data(crate::app::LinkDataState::Waiting);
        self.app.note_cross_attempt(&pair, &own.name, &peer.name);
        self.link_session.begin_cross_attempt(own, peer, Instant::now());
        crate::link_log::debug(format!(
            "link: cross-version attached own={:?} peer={:?} verified={verified}",
            own.name, peer.name
        ));
    }

    /// Feed the status page and the verdict record.  Netpacket links only: the
    /// lockstep cable has its own counters and never crosses versions.
    /// Periodic evidence that gpSP's netpacket link is alive even though the
    /// session's shared-frame counter stays at zero: packet/byte totals in
    /// both directions and whether the core still holds the link open.
    fn poll_netpacket_stats(&mut self, now: Instant) {
        if self.cable_link() {
            self.net_stats_at = None;
            return;
        }
        if self
            .net_stats_at
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(2))
        {
            return;
        }
        let Some(emu) = &self.emu else {
            return;
        };
        self.net_stats_at = Some(now);
        let stats = emu.link_stats();
        crate::link_log::debug(format!(
            "link: netpacket rx_packets={} tx_packets={} rx_bytes={} tx_bytes={} active={} peer_alive={}",
            stats.rx_packets,
            stats.tx_packets,
            stats.rx_bytes,
            stats.tx_bytes,
            stats.active,
            !emu.peer_ended() && !emu.link_lost()
        ));
    }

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
        if let Some(ms) = self
            .link_session
            .observe_cross_data(Instant::now(), rx, tx)
        {
            crate::link_log::debug(format!(
                "link: cross-version first game data after {ms} ms (rx={rx} tx={tx})"
            ));
        }
    }

    /// The pair is gone: record the evidence and let the app ask its verdict.
    fn finish_cross(&mut self) {
        if self.link_session.cross.is_none() {
            return;
        }
        let counters = self.emu.as_ref().map(EmuHandle::link_bytes);
        let Some(done) = self
            .link_session
            .finish_cross_attempt(Instant::now(), counters)
        else {
            return;
        };
        self.app.set_link_cross(false, false);
        self.app.set_link_data(crate::app::LinkDataState::Unknown);
        self.app.finish_cross(
            &done.pair,
            &done.own,
            &done.peer,
            done.result.outcome,
            done.result.bytes,
            done.result.secs,
            done.result.first_data_ms,
        );
        crate::link_log::debug(format!(
            "link: cross-version ended outcome={} bytes={} secs={}",
            done.result.outcome.as_str(),
            done.result.bytes,
            done.result.secs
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
            .link_session
            .room_status_due(Instant::now(), Duration::from_secs(1))
        {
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
                self.link_session.room_attached,
                self.link_session.room_wires.len(),
                self.app.room_started(),
                self.link_session.room.remote_start,
                self.app.room_ready_count(),
                peers.join(",")
            ));
        }

        // Before the room runtime starts there is no shared cable to report a
        // lost peer.  A host that restarts its cart (or a joiner that drops)
        // closes the wire while the other side is still sitting on the room
        // page; detect it here instead of leaving the page frozen forever.
        if !self.link_session.room_attached {
            let closed = self.link_session.closed_room_seats();
            if !closed.is_empty() {
                if self.app.link_client_id() == Some(0) {
                    for seat in closed {
                        self.link_session.drop_room_seat(seat);
                        self.app.room_peer_lost(seat);
                        self.app.release_room_seat(seat);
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

        if self.link_session.room_attached {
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

        let frames = self.link_session.drain_room_frames();
        for (seat, frame) in frames {
            use linkplay::session::wire_ops::RoomFrameAction;
            let host = self.app.link_client_id() == Some(0);
            match self.link_session.handle_room_assembly_frame(
                seat,
                frame,
                host,
                self.app.room_started(),
            ) {
                RoomFrameAction::None => {}
                RoomFrameAction::IgnoreSeat { assigned } => {
                    crate::link_log::debug(format!(
                        "room: ignoring seat packet assigned={assigned} after start"
                    ));
                }
                RoomFrameAction::Seat {
                    assigned,
                    capacity,
                } => {
                    crate::link_log::debug(format!(
                        "room: seat packet assigned={assigned} capacity={capacity}"
                    ));
                    self.app.set_room_seat(assigned, capacity);
                }
                RoomFrameAction::NameChanged { seat, name } => {
                    crate::link_log::debug(format!("room: seat {seat} name={name:?}"));
                    if host {
                        self.app.room_peer_joined(seat, Some(&name));
                    } else {
                        self.app.set_link_peer(&name);
                    }
                }
                RoomFrameAction::ReadyChanged { seat, ready } => {
                    crate::link_log::debug(format!("room: seat {seat} ready packet={ready}"));
                    if ready && host {
                        self.app.room_peer_ready(seat);
                    }
                }
                RoomFrameAction::Preview(state) => {
                    if let Some(emu) = &self.emu {
                        crate::link_log::debug(format!(
                            "room: applying host preview bytes={}",
                            state.len()
                        ));
                        emu.request_load(state);
                    }
                }
                RoomFrameAction::Left { seat } => {
                    crate::link_log::debug(format!("room: seat {seat} left cleanly"));
                    self.app.room_peer_lost(seat);
                    self.app.release_room_seat(seat);
                }
                RoomFrameAction::RemoteStart => {
                    crate::link_log::debug(format!("room: start packet from seat {seat}"));
                    self.app.room_remote_start();
                }
                RoomFrameAction::PeerGame { seat, game } => {
                    if host {
                        self.app.room_peer_game(seat, Some(game));
                    } else {
                        self.app.set_peer_game(Some(game));
                    }
                }
                RoomFrameAction::Roster(entries) => {
                    self.app.apply_room_roster(&entries);
                }
                RoomFrameAction::End { seat } => {
                    crate::link_log::debug(format!("room: end packet from seat {seat}"));
                    if !host {
                        self.app.room_late_join();
                        self.end_room();
                        return;
                    }
                    self.app.room_peer_lost(seat);
                }
                RoomFrameAction::Cable => {}
                RoomFrameAction::BufferOverflow => {
                    crate::link_log::warn("room: pre-attach frame buffer overflow; dropping it");
                }
            }
        }
        if self.app.link_client_id() == Some(0) {
            if let Some(seat) = self.app.take_room_kick() {
                if self.link_session.has_room_seat(seat) {
                    self.link_session.drop_room_seat(seat);
                    self.app.room_peer_lost(seat);
                    self.app.release_room_seat(seat);
                    crate::link_log::debug(format!("room: host removed seat {seat}"));
                }
            }
        }

        let Some(own) = self.current_game() else {
            self.link_session.clear_room_announcement();
            return;
        };
        // Announce every pass, not only on change: a joiner that joins after
        // the host started the room must still hear which cart it is on.
        self.link_session.announce_room_game(&own);
        if self.app.link_client_id() == Some(0)
            && !self.link_session.room_wires.is_empty()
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
        self.link_session.send_device_name_to_wires(&device);
        // Readiness is a one-shot packet, but only once a wire exists: a joiner
        // that readied on its SEAT can still be waiting for the transport to be
        // handed to the session, and marking it "sent" there lost the packet
        // for good (the host then waited for that seat forever).
        if self.app.link_client_id() != Some(0) && self.app.room_ready() {
            self.link_session.send_room_ready();
        }

        if self.app.link_client_id() == Some(0) {
            let roster: Vec<crate::cable::RoomRosterEntry> = self
                .app
                .room_peers()
                .iter()
                .map(|peer| {
                    linkplay::session::roster::peer_roster_entry(
                        peer.seat,
                        peer.ready,
                        peer.name.as_deref(),
                        peer.game.as_ref().map(|game| game.name.as_str()),
                        peer.game_name.as_deref(),
                    )
                })
                .collect();
            if let Some(entries) = self.link_session.send_room_roster_to_wires(roster) {
                crate::link_log::debug(format!("room: roster sent entries={entries}"));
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
            if self.link_session.wants_room_preview(
                self.link_session
                    .room_wires
                    .iter()
                    .map(|(seat, _)| *seat),
            ) {
                if let Some(emu) = &self.emu {
                    self.link_session.set_preview_request(emu.request_state());
                }
            }
            if let Some(state) = self.link_session.poll_preview_state() {
                let bytes = state.len();
                self.link_session.send_room_preview(state);
                crate::link_log::debug(format!(
                    "room: sent preview state bytes={} seats={}",
                    bytes,
                    self.link_session.preview.sent_count()
                ));
            }        }

        if self.app.link_client_id() == Some(0) {
            if !self.app.room_started() {
                return;
            }
            let peers = self.app.room_peers().to_vec();
            let Some(mut ready) = self.link_session.take_ready_room_wires(
                Instant::now(),
                |seat| {
                    peers
                        .iter()
                        .find(|peer| peer.seat == seat)
                        .is_some_and(|peer| {
                            peer.ready && peer.game.as_ref().is_some_and(|game| own.agrees(game))
                        })
                },
            ) else {
                return;
            };            let peers: Vec<String> = self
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
                self.link_session.room_wires.len(),
                self.app.link_capacity().count(),
                peers.join(",")
            ));
            self.link_session.start_room_host(&mut ready);            // Wrap the ready wires with any pre-attach cable frames *before*
            // borrowing `self.emu`, so the replay builder's `&mut self` does
            // not collide with the emulator borrow.
            let ready: Vec<(u8, Box<dyn LinkChannel>)> = ready
                .into_iter()
                .map(|(seat, wire)| (seat, self.take_room_replay(seat, wire)))
                .collect();
            self.link_session.clear_replay();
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
                // The room runtime itself refuses to step until every cable is
                // armed, so it does not need the 2P handshake pause: that pause
                // would also stop the state/READY exchange it is waiting for.
                self.link_session.room_runtime_started();
                // A room is a paired run just like the 2P cable: rewind, load
                // state and fast-forward must stay locked while seats share it,
                // or this side desynchronises from the locked frame stream.
                self.app.link_paired_now(true);
            } else {
                crate::link_log::warn("room: host start had no emulator");
            }
        } else {
            let Some(host_game) = self.app.peer_game().cloned() else {
                return;
            };
            let Some((seat, wire)) = linkplay::session::room_wire::joiner_start_seat(
                &mut self.link_session.room_wires,
                &own,
                Some(&host_game),
                self.link_session.room.remote_start,
            ) else {
                return;
            };
            let wire = self.take_room_replay(seat, wire);
            self.link_session.clear_replay();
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
                    self.link_session.take_room_join_frame(),
                );
                self.link_session.room_runtime_started();
                // See the host branch: the room locks its frames, so the
                // solo-only time machines must stay off.
                self.app.link_paired_now(true);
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
            .map(|peer| {
                linkplay::session::roster::peer_roster_entry(
                    peer.seat,
                    peer.ready,
                    peer.name.as_deref(),
                    peer.game.as_ref().map(|game| game.name.as_str()),
                    peer.game_name.as_deref(),
                )
            })
            .collect();
        let Some((entries, packet)) = self.link_session.roster_packet_for(roster) else {
            return;
        };
        emu.broadcast_room(&packet);
        crate::link_log::debug(format!("room: roster broadcast entries={entries}"));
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
        self.link_session.stop_room_runtime(host);
        self.app.link_paired_now(false);
        crate::link_log::debug("room: runtime stopped");
    }
    /// Put the frames a seat sent before its attach back in front of the wire,
    /// mirroring the `ReplayLink` the 2P attach uses.
    fn take_room_replay(&mut self, seat: u8, wire: Box<dyn LinkChannel>) -> Box<dyn LinkChannel> {
        let (wire, frames) = self.link_session.take_room_replay_wire(seat, wire);
        if frames > 0 {
            crate::link_log::debug(format!(
                "room: replaying {frames} cable frames that arrived before the attach"
            ));
        }
        wire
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
        use linkplay::session::grace::GraceStep;
        let now = Instant::now();
        let game = self.current_game();
        let step = self.link_session.poll_old_peer_grace(
            now,
            game.as_ref().map(|game| game.rom),
            self.link_session.peer_game.is_some(),
        );
        match step {
            GraceStep::Idle | GraceStep::Waiting => {}
            GraceStep::WaitingForAnnounce => {
                if let Some(game) = game.as_ref() {
                    crate::link_log::debug(format!(
                        "link: waiting for the peer to announce {:?} (old-peer grace)",
                        game.name
                    ));
                }
                return;
            }
            GraceStep::Expired { waited } => {
                let Some(game) = game else {
                    return;
                };
                // This path is only reachable for a peer that completed LINK_MODE /
                // LINK_JOIN, so the cart check it skips cannot be "an old peer without
                // a hello".  Log enough to tell "nothing arrived" from "frames arrived
                // but none of them was a GAME_START": the 2026-12-05 GBA pair took this
                // path on both ends within 1.5 s although both sides announced.
                crate::link_log::warn(format!(
                    "link: the peer never announced, attaching anyway (grace {} ms, last frame {} ms ago, wire {} ms, phase {:?}, client {})",
                    waited.as_millis(),
                    self.link_session.control.quiet_for(now).as_millis(),
                    self.link_session
                        .grace
                        .since_elapsed(now)
                        .unwrap_or_default()
                        .as_millis(),
                    self.app.phase(),
                    self.app.link_client_id().unwrap_or(0),
                ));
                self.attach_link(&game);
            }
        }
    }
    /// The host shares its clock; the joiner takes it.
    fn send_time_sync(&mut self) {
        let is_host = self.app.link_client_id() == Some(0);
        if !self.link_session.clock.due(is_host) {
            return;
        }
        let (utc, offset_min) = self.app.clock_sync_payload();
        if self.link_session.share_clock(is_host, utc, offset_min) {
            crate::link_log::debug(format!(
                "link: shared the clock utc={utc} offset={offset_min}"
            ));
        }
    }
    /// Answer the peer's invitation with one of the refusals.
    fn refuse_follow(&mut self, reason: crate::cable::FollowRefusal) {
        self.app.clear_follow();
        self.link_session.refuse_follow(reason);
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
        let Some(registered) = linkplay::session::follow::register_core_mismatch(
            Some(&own),
            peer,
            self.link_session.core_noted_key(),
        ) else {
            return false;
        };
        let first = registered.first;
        self.link_session.remember_core_noted(registered.key);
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
        self.link_session.note_refused_cart(peer.rom);
        self.refuse_follow(crate::cable::FollowRefusal::Busy);
        self.bridge_link(|app| app.core_mismatch(own_core, peer_core));
        true
    }

    fn consider_follow(&mut self) {
        let Some(peer) = self.link_session.peer_game.clone() else {
            return;
        };
        // The host owns the core choice.  A joiner that arrives on another
        // core is offered the switch on its side; the host keeps playing and
        // attaches once that side re-announces with the host's core.  An open
        // question or a switch already in flight for this ROM is not repeated.
        let own = self.current_game();
        if linkplay::session::follow::follow_gate(
            own.as_ref(),
            &peer,
            self.app.link_client_id() == Some(0),
            self.app.follow_pending(),
            self.link_session.following,
        ) == linkplay::session::follow::FollowGate::Skip
        {
            return;
        }
        if self.note_core_mismatch(&peer) {
            return;
        }
        if self.link_session.refused_rom == Some(peer.rom) {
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
                self.link_session.note_refused_cart(peer.rom);
                self.refuse_follow(crate::cable::FollowRefusal::MissingRom);
            }
        }
    }

    /// One ping a second while no game holds the socket; five seconds of
    /// silence means the peer is gone even though no frame was ever owed.
    fn keepalive(&mut self) {
        use linkplay::session::keepalive::Keepalive;
        let now = Instant::now();
        match self.link_session.tick_keepalive(now) {
            Keepalive::Quiet => {
                crate::link_log::warn(format!(
                    "link: the peer went quiet after {} ms",
                    self.link_session.control.quiet_for(now).as_millis()
                ));
                self.app.peer_lost();
            }
            Keepalive::Ping | Keepalive::Idle | Keepalive::Wait => {}
        }
    }
    /// Tell the peer which cart this side is running.
    fn announce(&mut self, game: &crate::cable::GameStart) {
        if self.link_session.announce_game(game) {
            crate::link_log::debug(format!(
                "link: announced game {:?} platform={} core={} rom={}",
                game.name,
                game.platform,
                game.core,
                crate::rom_id::digest_hex(&game.rom)
            ));
        }
    }
    /// Both ends are on the same cart: open the cable across the session's
    /// socket and hold both sides still until the pair is armed.
    fn attach_link(&mut self, game: &crate::cable::GameStart) {
        // The joiner may have started its clock from a sleep since the session
        // opened; re-share it with every attach while the socket is still here.
        self.send_time_sync();
        let Some(wire) = self.link_session.take_link_wire() else {
            return;
        };
        let Some(emu) = &self.emu else {
            self.link_session.restore_link_wire(wire);
            return;
        };
        // Frames the peer sent while we were still in the session window (its
        // hello, its ready, the first masks) go in front of the live socket.
        let (wire, replayed) = self.link_session.take_replay_wire(wire);
        if replayed > 0 {
            crate::link_log::debug(format!(
                "link: replaying {replayed} cable frames that arrived before the attach"
            ));
        }
        let client_id = self.app.link_client_id().unwrap_or(0);
        let cable = self.cable_link();
        let progress = if cable {
            let pairing = self.link_pairing();
            emu.begin_cable(client_id as u8, wire, pairing);
            // The hand-over's progress clock starts here. A transfer that is
            // still moving keeps the pause; one that never moves is dropped by
            // `poll_handshake` after a short grace.
            emu.link_state_progress()
        } else {
            // netpacket: gpSP's own handshake owns the timing, and each side
            // keeps its own save — the session only keeps the socket.
            emu.begin_link(client_id, wire);
            0
        };
        let restarted = self.link_session.begin_attach(
            Instant::now(),
            cable,
            progress,
            client_id as u16,
            game.rom,
        );
        self.app.clear_follow();
        self.app.set_link_game(Some(game.name.clone()));
        self.app.link_paired_now(true);
        // The host stopped this very cart a moment ago: this attach is its
        // restart, and the joiner's screen is about to jump back to the start.
        if restarted {
            crate::link_log::debug("link: the host restarted the cart; telling the player");
        }
        if cable {
            // Both ends stay paused until the host's state has reached the
            // joiner and READY came back. Keep telling the player why.
            self.app.link_wait_syncing(restarted);
        } else {
            // gpSP's netpacket link has no state hand-over: attached is ready.
            self.app.link_wait_ready();
        }
        crate::link_log::debug(format!(
            "link: attached to {:?} ({} player={client_id} rom={})",
            game.name,
            if cable {
                "cable"
            } else {
                "netpacket"
            },
            crate::rom_id::digest_hex(&game.rom)
        ));
        if !cable {
            self.net_stats_at = None;
            // The host logs this line when its pause lifts; gpSP's joiner
            // attaches while its own menu pause is still held, so record the
            // same attached state explicitly for log comparisons.
            crate::link_log::debug("link: core running attached=true paired=true handshake=false");
        }
    }

    /// Close the cable, keep the session.
    fn detach_link(&mut self, tell_peer: bool) {
        self.app.clear_link_waiting();
        self.finish_cross();
        self.net_stats_at = None;
        if self.link_session.link_attached {
            if let Some(emu) = &self.emu {
                use linkplay::session::wire_ops::DetachWire;
                let released = emu.release_transport();
                match self.link_session.release_detach_wire(released) {
                    DetachWire::Kept | DetachWire::RoomOwns => {}
                    DetachWire::Lost => {
                        // The worker never handed the socket back: it is gone
                        // with the transport, and a session whose persistent
                        // link died must not sit with a stopped keepalive.
                        crate::link_log::warn(
                            "link: the transport did not come back on detach; the session is gone",
                        );
                        self.app.peer_lost();
                    }
                }
            }
            self.link_session.mark_detached();
            crate::link_log::debug("link: detached from the game, session kept");
        }
        self.link_session.reset_after_detach(Instant::now());
        self.app.set_link_game(None);
        self.app.set_peer_game(None);
        self.app.link_paired_now(false);
        self.link_session.say_goodbye(tell_peer);
    }

    /// Read whatever the peer sent while no game held the socket.
    fn pump_link(&mut self) {
        use linkplay::session::wire_ops::SessionInbound;
        let batch = self.link_session.drain_link_wire(Instant::now());
        for frame in &batch.frames {
            match linkplay::session::wire_ops::classify_inbound(frame) {
                SessionInbound::Control => self.link_control(frame),
                SessionInbound::StaleResync => {
                    // A re-arm request from the cable we just dropped: the attach
                    // that follows already starts from a fresh state, so replaying
                    // it would only make the new cable detach again.
                    crate::link_log::debug("link: dropped a stale re-arm request");
                }
                SessionInbound::StaleSignature => {
                    // A live cable compares signatures itself; one that arrives
                    // between games describes a cable that no longer exists.
                    crate::link_log::debug("link: dropped a stale state signature");
                }
                SessionInbound::Cable => {
                    // A cable frame that beat the attach: keep it so the hand-over
                    // can replay it. Losing a one-shot hello used to freeze a
                    // Famicom/SFC/MD pair until the stall made it disconnect.
                    self.link_session.spool_cable_frame(frame);
                }
            }
        }
        if batch.closed && self.link_session.drop_closed_wire() {
            self.app.peer_lost();
        }
    }
    fn link_control(&mut self, frame: &[u8]) {
        let inbound = self
            .link_session
            .handle_control_frame(frame, Instant::now());
        if inbound.first_from_session_peer {
            crate::link_log::debug(format!(
                "link: the peer is a session too (first frame {} bytes)",
                frame.len()
            ));
        }
        // Session-layer control frames are classified by LinkPlay
        // (`linkplay::session::control`); the UI/policy reactions stay here.
        use linkplay::session::ControlFrame;
        let Some(classified) = inbound.frame else {
            return;
        };
        match classified {
            ControlFrame::GameStart(start) => {
                // A refusal sticks to that cart only: a new game reopens the
                // question, the same one does not nag on every announce.
                let own = self.current_game();
                let agrees = self.link_session.peer_announced_game(&start, own.as_ref());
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
            ControlFrame::Ping => {}
            ControlFrame::Pong => {}
            ControlFrame::Refused(reason) => {
                crate::link_log::debug(format!("link: peer refused a follow ({reason:?})"));
                self.app.link_refused(reason);
            }
            ControlFrame::TimeSync { utc, offset_min } => {
                if self.app.link_client_id() != Some(0) {
                    crate::link_log::debug(format!(
                        "link: clock taken from the host utc={utc} offset={offset_min}"
                    ));
                    self.app.apply_clock_sync(utc, offset_min);
                }
            }
            ControlFrame::PeerEnded => {
                crate::link_log::debug("link: peer ended its game");
                self.link_session.note_peer_ended(Instant::now());
                self.app.set_peer_game(None);
                if self.link_session.link_attached {
                    self.detach_link(false);
                }
            }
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
        let missing = self
            .emu
            .as_ref()
            .is_some_and(|emu| emu.peer_hello().is_none());
        self.link_session.peer_hello_overdue(
            Instant::now(),
            self.app.single_machine_link() || self.app.arcade_link(),
            self.app.four_pad_capable(),
            missing,
        )
    }

    fn poll_handshake(&mut self) {
        let Some(emu) = &self.emu else {
            self.link_session.cancel_handshake();
            return;
        };
        let now = Instant::now();
        let progress = emu.link_state_progress();
        use linkplay::session::wire_ops::HandshakeOutcome;
        match self.link_session.poll_handshake(
            now,
            emu.link_armed(),
            self.app.four_pad_capable(),
            progress,
        ) {
            HandshakeOutcome::Idle
            | HandshakeOutcome::Waiting { .. }
            | HandshakeOutcome::RoomWaiting { .. } => {}
            HandshakeOutcome::Armed { elapsed } => {
                crate::link_log::debug(format!(
                    "link: pair armed after {} ms",
                    elapsed.as_millis()
                ));
                self.app.link_wait_ready();
            }
            HandshakeOutcome::RoomExpired { elapsed } => {
                crate::link_log::warn(format!(
                    "link: the room never armed after {} ms, back to solo",
                    elapsed.as_millis()
                ));
                self.end_room();
            }
            HandshakeOutcome::PairExpired { total, stalled } => {
                crate::link_log::warn(format!(
                    "link: the pair never armed after {} ms ({} ms without state progress, {} bytes / {} frames moved), back to solo",
                    total.as_millis(),
                    stalled.as_millis(),
                    progress,
                    emu.link_frames_in()
                ));
                self.detach_link(true);
                self.app.link_sync_failed();
            }
        }
    }
    fn reload_for_link(&mut self, stem: &str, serial: &'static str) {
        eprintln!(
            "slot: link: loading {stem} again with serial={serial} arqgba={:?}",
            self.app.arqgba_link()
        );
        if self.emu.is_some() {
            self.app.flush_resume();
        }
        self.drop_core();
        self.spawn_core(stem, serial);
        self.emu_stem = Some(stem.to_string());
        self.link_session.begin_reload();
    }

    fn sync_reload(&mut self) {
        use linkplay::session::reload::{ReloadProbe, ReloadStep};
        let probe = match self.emu.as_ref().map(EmuHandle::state) {
            Some(CoreState::Loading) => ReloadProbe::Loading,
            Some(CoreState::Ready) => ReloadProbe::Ready,
            Some(CoreState::Failed) | None => ReloadProbe::Failed,
        };
        match self.link_session.poll_reload(probe) {
            ReloadStep::Idle | ReloadStep::Loading => {}
            ReloadStep::Done => self.app.link_reload_done(),
            ReloadStep::Failed => {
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

/// Physical buttons the shortcut-mapping popup can record. MENU finishes the
/// capture; volume/power/lid remain system controls.
fn is_capture_button(button: Btn) -> bool {
    matches!(
        button,
        Btn::Up
            | Btn::Down
            | Btn::Left
            | Btn::Right
            | Btn::A
            | Btn::B
            | Btn::X
            | Btn::Y
            | Btn::L1
            | Btn::R1
            | Btn::L2
            | Btn::R2
            | Btn::Start
            | Btn::Select
    )
}

/// Map a backend source onto the stable controller identity stored in profiles.
fn controller_id(source: &SourceId) -> ControllerId {
    match source {
        SourceId::Builtin => ControllerId::builtin(),
        SourceId::External(key) => ControllerId::external(key.clone()),
    }
}

/// Split the effective shortcut table into gesture-layer overrides.
///
/// A table that equals the factory defaults leaves everything to the gesture
/// layer. Otherwise untouched factory entries stay there too, preserving their
/// native hold/repeat/latch behavior, while every remapped or disabled entry
/// is owned solely by [`custom_shortcut_entry`]. Its old factory SELECT chord
/// or plain L2/R2 behavior is suppressed so the previous binding cannot fire
/// alongside the new one.
fn shortcut_gesture_overrides(keys: Option<&ShortcutKeys>) -> (Vec<Btn>, bool, bool) {
    let Some(keys) = keys else {
        return (Vec::new(), true, true);
    };
    let factory = ShortcutKeys::default();
    let mut suppressed_chords = Vec::new();
    for shortcut in Shortcut::ALL {
        let factory_binding = factory.get(shortcut);
        if keys.get(shortcut) == factory_binding {
            continue;
        }
        if let Some(binding) = factory_binding {
            if binding.modifier == Some(Modifier::Select) {
                suppressed_chords.push(device_btn(binding.button));
            }
        }
    }
    let plain_rewind = keys.get(Shortcut::Rewind) == factory.get(Shortcut::Rewind);
    let plain_fast_forward = keys.get(Shortcut::FastForward) == factory.get(Shortcut::FastForward);
    (suppressed_chords, plain_rewind, plain_fast_forward)
}

/// Match a custom shortcut binding for a freshly pressed physical button.  The
/// caller suppresses MENU's quick menu when the binding owns that press.
///
/// Only entries that differ from their factory binding are handled here:
/// untouched shortcuts keep using the gesture layer, including its native
/// brightness repeat and fast-forward double-tap latch.
fn custom_shortcut_entry(
    keys: &ShortcutKeys,
    physical: Btn,
    select: bool,
    menu: bool,
    pressed: &[Btn],
) -> Option<(Action, Option<Modifier>)> {
    let factory = ShortcutKeys::default();
    Shortcut::ALL.into_iter().find_map(|shortcut| {
        let binding = keys.get(shortcut)?;
        if Some(binding) == factory.get(shortcut) {
            return None;
        }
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
            None => !select && !menu,
        };
        matches.then(|| {
            let action = match shortcut {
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
            };
            (action, binding.modifier)
        })
    })
}

#[cfg(test)]
fn custom_shortcut(
    keys: &ShortcutKeys,
    physical: Btn,
    select: bool,
    menu: bool,
    pressed: &[Btn],
) -> Option<Action> {
    custom_shortcut_entry(keys, physical, select, menu, pressed).map(|(action, _)| action)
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
        assert!(!linkplay::session::timing::pair_arm_expired(
            Duration::from_secs(17),
            Duration::from_millis(80)
        ));
        // The peer stopped moving state three seconds ago.
        assert!(linkplay::session::timing::pair_arm_expired(
            Duration::from_secs(4),
            Duration::from_secs(3)
        ));
        // A corrupt transfer that keeps being resent forever still has a cap.
        assert!(linkplay::session::timing::pair_arm_expired(linkplay::session::timing::PAIR_ARM_CAP, Duration::from_millis(50)));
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
        // SELECT+X is the untouched factory screenshot chord; the gesture layer
        // keeps that binding, so the custom layer does not also claim it.
        assert_eq!(custom_shortcut(&keys, Btn::X, true, false, &[]), None);
    }

    #[test]
    fn remapping_a_state_shortcut_suppresses_its_old_factory_chord() {
        let mut keys = ShortcutKeys::default();
        keys.set(
            Shortcut::SaveState,
            Binding::with(Modifier::Select, Device::L2),
        );
        // The new chord is served by the custom layer.
        assert_eq!(
            custom_shortcut(&keys, Btn::L2, true, false, &[]),
            Some(Action::SaveState)
        );
        // The old chord is neither a custom binding nor a surviving factory one.
        assert_eq!(custom_shortcut(&keys, Btn::R1, true, false, &[]), None);
        let (suppressed, plain_rewind, plain_fast_forward) =
            shortcut_gesture_overrides(Some(&keys));
        assert_eq!(suppressed, vec![Btn::R1]);
        assert!(plain_rewind);
        assert!(plain_fast_forward);
        // Untouched factory shortcuts stay with the gesture layer.
        assert_eq!(custom_shortcut(&keys, Btn::L1, true, false, &[]), None);
        assert_eq!(custom_shortcut(&keys, Btn::X, true, false, &[]), None);
    }

    #[test]
    fn disabling_or_moving_plain_rewind_and_fast_forward_turns_off_the_factory_keys() {
        let mut keys = ShortcutKeys::default();
        keys.set(Shortcut::Rewind, None);
        keys.set(Shortcut::FastForward, Binding::plain(Device::X));
        let (suppressed, plain_rewind, plain_fast_forward) =
            shortcut_gesture_overrides(Some(&keys));
        assert!(suppressed.is_empty());
        assert!(!plain_rewind);
        assert!(!plain_fast_forward);
        assert_eq!(
            custom_shortcut(&keys, Btn::X, false, false, &[]),
            Some(Action::FfStart)
        );
        assert_eq!(custom_shortcut(&keys, Btn::R2, false, false, &[]), None);
        assert_eq!(custom_shortcut(&keys, Btn::L2, false, false, &[]), None);
        // The factory table keeps everything on the gesture layer.
        let (suppressed, plain_rewind, plain_fast_forward) = shortcut_gesture_overrides(None);
        assert!(suppressed.is_empty());
        assert!(plain_rewind);
        assert!(plain_fast_forward);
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
