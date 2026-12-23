//! Session state machine: enter, hold, restore, rollback and leave.
//!
//! All hardware access goes through [`Device`] so the whole flow is exercised
//! by the scripted fake in `tests/`.  State under `/run/linkdock` is written
//! before the first hardware change and after every phase so a killed process
//! can always be cleaned up by `linkdock leave`.

use crate::cli::{
    Event, Reporter, EXIT_BUSY, EXIT_ENTER_FAILED, EXIT_OK, EXIT_PRECONDITION, EXIT_RESTORE_FAILED,
};
use crate::hw::{BacklightHandle, Device};
use crate::image::{self, PixelFormat};
use crate::probe::{self, reason};
use crate::profile::{self, DeviceProfile};
use crate::state::{self, BacklightSnapshot, Paths, Phase, Size, State, StateError};
use crate::ui::input::Button;
use crate::ui::{self, HostSession, UiEffect, UiMode};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;

/// Output switch polling: 60 × 50 ms = 3 s, then 150 ms driver settle.
pub const OUTPUT_WAIT_POLLS: u32 = 60;
pub const OUTPUT_POLL_MS: u64 = 50;
pub const OUTPUT_SETTLE_MS: u64 = 150;
/// Layer readback retries (mirrors `disp_layer::LAYER_ATTEMPTS` × 100 ms).
pub const LAYER_RETRIES: u32 = 20;
pub const LAYER_RETRY_MS: u64 = 100;
/// Wait after unblanking before committing the layer again.
pub const POST_UNBLANK_MS: u64 = 250;
/// Hold loop period and confirmation window for HDMI/power loss.
pub const HOLD_POLL_MS: u64 = 16;
pub const DEBOUNCE_MS: u64 = 250;
/// How long `leave` waits for an active owner to restore.
pub const LEAVE_WAIT_MS: u64 = 5_000;
pub const LEAVE_POLL_MS: u64 = 100;

// ---------------------------------------------------------------------------
// Signals / stdin lease
// ---------------------------------------------------------------------------

/// Source of external stop requests; a trait so tests can script signals.
pub trait Interrupts {
    /// Pending termination signal number, if any.
    fn signal_requested(&mut self) -> Option<i32>;
    fn clear_signal(&mut self);
    /// True once stdin reached EOF (only consulted with `--lease-stdin`).
    fn stdin_eof(&mut self) -> bool;
    /// Buttons pressed since the previous poll (GBA menu only).
    fn take_buttons(&mut self) -> Vec<Button> {
        Vec::new()
    }
    /// Whether an input device is currently attached (for the status bar icon).
    fn input_connected(&mut self) -> bool {
        false
    }
}

static PENDING_SIGNAL: AtomicI32 = AtomicI32::new(0);

#[cfg(unix)]
extern "C" fn handle_signal(signal: libc::c_int) {
    PENDING_SIGNAL.store(signal, Ordering::SeqCst);
}

/// Real process interrupts: SIGINT/SIGTERM/SIGHUP set an atomic flag and an
/// optional stdin-watcher thread sets the EOF flag.
pub struct OsInterrupts {
    stdin_closed: Arc<AtomicBool>,
    input: std::sync::Mutex<ui::input::EvdevInput>,
}

impl OsInterrupts {
    pub fn new() -> Self {
        OsInterrupts {
            stdin_closed: Arc::new(AtomicBool::new(false)),
            input: std::sync::Mutex::new(ui::input::EvdevInput::open()),
        }
    }

    /// Install signal handlers (Unix only) and optionally the stdin watcher.
    #[cfg(unix)]
    pub fn install(&self, lease_stdin: bool) {
        PENDING_SIGNAL.store(0, Ordering::SeqCst);
        // Re-open input devices after fork/exec setup so the node list is fresh.
        if let Ok(mut input) = self.input.lock() {
            *input = ui::input::EvdevInput::open();
        }
        // SAFETY: async-signal-safe handler that only stores an atomic; the
        // sigaction struct is zero-initialised and fully filled in.
        unsafe {
            for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handle_signal as *const () as usize;
                libc::sigaction(sig, &action, std::ptr::null_mut());
            }
        }
        if lease_stdin {
            let flag = self.stdin_closed.clone();
            std::thread::spawn(move || {
                use std::io::Read;
                let mut stdin = std::io::stdin();
                let mut buf = [0u8; 256];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) => break,
                        Ok(_) => continue,
                        Err(_) => break,
                    }
                }
                flag.store(true, Ordering::SeqCst);
            });
        }
    }

    #[cfg(not(unix))]
    pub fn install(&self, _lease_stdin: bool) {
        PENDING_SIGNAL.store(0, Ordering::SeqCst);
    }
}

impl Default for OsInterrupts {
    fn default() -> Self {
        OsInterrupts::new()
    }
}

impl Interrupts for OsInterrupts {
    fn signal_requested(&mut self) -> Option<i32> {
        let sig = PENDING_SIGNAL.load(Ordering::SeqCst);
        (sig != 0).then_some(sig)
    }

    fn clear_signal(&mut self) {
        PENDING_SIGNAL.store(0, Ordering::SeqCst);
    }

    fn stdin_eof(&mut self) -> bool {
        self.stdin_closed.load(Ordering::SeqCst)
    }

    fn take_buttons(&mut self) -> Vec<Button> {
        match self.input.lock() {
            Ok(mut input) => input.take_buttons(),
            Err(_) => Vec::new(),
        }
    }

    fn input_connected(&mut self) -> bool {
        match self.input.lock() {
            Ok(input) => input.is_connected(),
            Err(_) => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Debounce
// ---------------------------------------------------------------------------

/// Time-based debounce: an assertion must stay continuously true for
/// `window_ms` before it is confirmed.  A single false sample resets it.
/// This keeps the confirmation delay independent of the loop poll period.
#[derive(Debug, Clone)]
pub struct Debounce {
    window_ms: u64,
    asserted_since_ms: Option<u64>,
}

impl Debounce {
    pub fn new(window_ms: u64) -> Self {
        Debounce {
            window_ms,
            asserted_since_ms: None,
        }
    }

    pub fn reset(&mut self) {
        self.asserted_since_ms = None;
    }

    /// Feed one sample; returns true once the assertion has been confirmed.
    pub fn sample(&mut self, asserted: bool, now_ms: u64) -> bool {
        if !asserted {
            self.asserted_since_ms = None;
            return false;
        }
        let since = *self.asserted_since_ms.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= self.window_ms
    }
}

// ---------------------------------------------------------------------------
// Image loading
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct LoadedImage {
    pub rgba: Vec<u8>,
    /// `"builtin"` or the `--image` path, echoed in the `ready` event.
    pub label: String,
}

/// Decode the built-in card or `--image PATH` (must be 1280×720 RGB/RGBA).
pub fn load_image(path: Option<&str>) -> Result<LoadedImage, String> {
    match path {
        None => {
            let decoded = image::decode(image::BUILTIN_PNG)
                .map_err(|err| format!("built-in test card: {err}"))?;
            Ok(LoadedImage {
                rgba: decoded.rgba,
                label: "builtin".into(),
            })
        }
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|err| format!("{path}: {err}"))?;
            let decoded = image::decode(&bytes).map_err(|err| format!("{path}: {err}"))?;
            Ok(LoadedImage {
                rgba: decoded.rgba,
                label: path.to_string(),
            })
        }
    }
}

#[derive(Debug, Clone)]
pub struct EnterOptions {
    /// Seconds to stay in host mode; `0` means until signal/peripheral loss.
    pub hold_seconds: u64,
    pub lease_stdin: bool,
    pub allow_battery: bool,
    pub image: Option<String>,
    /// linkSlot root (`--root`); `None` uses `SLOT_ROOT` or `/mnt/sdcard`.
    pub root: Option<String>,
    /// Scene selection (`--ui`): `auto`, `gba` or `testcard`.
    pub ui: UiMode,
    /// True when `--hold` was given explicitly on the command line.
    pub hold_explicit: bool,
}

impl Default for EnterOptions {
    fn default() -> Self {
        EnterOptions {
            hold_seconds: crate::cli::DEFAULT_HOLD_SECONDS,
            lease_stdin: false,
            allow_battery: false,
            image: None,
            root: None,
            ui: UiMode::Auto,
            hold_explicit: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Scene (static test card or interactive GBA home menu)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct FbTarget {
    format: PixelFormat,
    line_length: u32,
    /// Currently visible page offset (in rows).
    yoffset: u32,
    page_height: u32,
    virtual_height: u32,
}

impl FbTarget {
    fn back_yoffset(&self) -> Option<u32> {
        crate::hw::back_page_yoffset(self.page_height, self.virtual_height, self.yoffset)
    }
}

enum SceneKind {
    Image(LoadedImage),
    Gba(Box<HostSession>),
}

struct Scene {
    kind: SceneKind,
    display: Option<FbTarget>,
}

#[derive(Debug)]
enum SceneError {
    Image(String),
    Ui(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonReaction {
    Unchanged,
    Redraw,
    Leave(&'static str),
}

impl Scene {
    fn image(image: LoadedImage) -> Self {
        Scene {
            kind: SceneKind::Image(image),
            display: None,
        }
    }

    fn gba(session: HostSession) -> Self {
        Scene {
            kind: SceneKind::Gba(Box::new(session)),
            display: None,
        }
    }

    fn resolve(options: &EnterOptions) -> Result<Self, SceneError> {
        let root = ui::library::resolve_root(options.root.as_deref());
        let use_gba = options.ui == UiMode::Gba
            || (options.ui == UiMode::Auto
                && options.image.is_none()
                && ui::library::database_exists(&root));
        if use_gba {
            HostSession::load(&root)
                .map(Scene::gba)
                .map_err(SceneError::Ui)
        } else {
            load_image(options.image.as_deref())
                .map(Scene::image)
                .map_err(SceneError::Image)
        }
    }

    fn is_interactive(&self) -> bool {
        matches!(self.kind, SceneKind::Gba(_))
    }

    fn label(&self) -> String {
        match &self.kind {
            SceneKind::Image(image) => image.label.clone(),
            SceneKind::Gba(_) => "ui:gba".to_string(),
        }
    }

    fn root(&self) -> Option<&Path> {
        match &self.kind {
            SceneKind::Image(_) => None,
            SceneKind::Gba(session) => Some(session.root()),
        }
    }

    fn take_cart_sfx(&mut self) -> bool {
        match &mut self.kind {
            SceneKind::Image(_) => false,
            SceneKind::Gba(session) => session.take_cart_sfx(),
        }
    }

    fn summary(&self) -> String {
        match &self.kind {
            SceneKind::Image(image) => format!("static card ({})", image.label),
            SceneKind::Gba(session) => format!(
                "Host home UI ({} games, sort={}, view={}, root {})",
                session.library.games().len(),
                session.sort_mode().label(),
                session.view_mode().label(),
                session.root().display()
            ),
        }
    }

    fn init_display(&mut self, info: &crate::hw::FbScreenInfo) -> Result<(), String> {
        let format = PixelFormat::from_var(&info.var)
            .map_err(|err| format!("unsupported fb pixel format: {err}"))?;
        let line_length = crate::hw::effective_line_length(&info.var, info.line_length);
        self.display = Some(FbTarget {
            format,
            line_length,
            yoffset: info.var.yoffset,
            page_height: info.var.yres,
            virtual_height: info.var.yres_virtual,
        });
        Ok(())
    }

    fn render_rgba(
        &mut self,
        now_secs: u64,
        profile: &DeviceProfile,
        external_power: bool,
        input_connected: bool,
    ) -> Vec<u8> {
        match &mut self.kind {
            SceneKind::Image(image) => image.rgba.clone(),
            SceneKind::Gba(session) => {
                let ctx = ui::render::RenderContext {
                    now_secs,
                    target: profile.target,
                    external_power,
                    output_height: profile.host_output.1,
                    input_connected,
                };
                session.render(&ctx)
            }
        }
    }

    fn draw_label(&self) -> &'static str {
        match &self.kind {
            SceneKind::Image(_) => "test card",
            SceneKind::Gba(_) => "Host home UI",
        }
    }

    /// Draw a frame into the hidden fb0 page and flip it onto the screen.
    ///
    /// Writing a full 1280x720 frame into the currently visible page races
    /// with display scanout and shows up as horizontal tear bands whenever the
    /// UI changes.  Host mode allocates `yres_virtual = yres * 2`, so compose
    /// into the back page and pan atomically after the write.  If the driver
    /// rejects panning, fall back to repainting the visible page in place.
    fn present_rgba(
        &mut self,
        dev: &mut dyn Device,
        rgba: &[u8],
        reporter: &mut dyn Reporter,
    ) -> Result<(u64, usize), String> {
        let target = self
            .display
            .ok_or_else(|| "display target not initialized".to_string())?;
        if let Some(back) = target.back_yoffset() {
            let packed = image::pack_frame(
                rgba,
                image::WIDTH,
                image::HEIGHT,
                target.format,
                target.line_length,
                back,
            )
            .map_err(|err| err.to_string())?;
            dev.write_fb(packed.offset, &packed.bytes)
                .map_err(|err| err.to_string())?;
            match dev.pan_fb(back) {
                Ok(()) => {
                    if let Some(display) = self.display.as_mut() {
                        display.yoffset = back;
                    }
                    return Ok((packed.offset, packed.bytes.len()));
                }
                Err(err) => {
                    reporter.log(&format!(
                        "fb: page flip to yoffset {back} failed: {err}; falling back to single-page draw"
                    ));
                    if let Some(display) = self.display.as_mut() {
                        display.virtual_height = display.page_height;
                    }
                }
            }
        }
        let target = self
            .display
            .ok_or_else(|| "display target not initialized".to_string())?;
        let packed = image::pack_frame(
            rgba,
            image::WIDTH,
            image::HEIGHT,
            target.format,
            target.line_length,
            target.yoffset,
        )
        .map_err(|err| err.to_string())?;
        dev.write_fb(packed.offset, &packed.bytes)
            .map_err(|err| err.to_string())?;
        Ok((packed.offset, packed.bytes.len()))
    }

    fn draw_first(
        &mut self,
        dev: &mut dyn Device,
        profile: &DeviceProfile,
        external_power: bool,
        input_connected: bool,
        stage: &str,
        reporter: &mut dyn Reporter,
    ) -> Result<(), String> {
        let rgba = self.render_rgba(
            dev.now_ms() / 1000,
            profile,
            external_power,
            input_connected,
        );
        let label = self.draw_label();
        let (offset, len) = self.present_rgba(dev, &rgba, reporter)?;
        reporter.log(&format!(
            "{stage}: drawing {label} ({len} bytes at offset {offset})"
        ));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn redraw(
        &mut self,
        dev: &mut dyn Device,
        profile: &DeviceProfile,
        now_secs: u64,
        external_power: bool,
        input_connected: bool,
        reporter: &mut dyn Reporter,
    ) -> Result<(), String> {
        if !self.is_interactive() {
            return Ok(());
        }
        let rgba = self.render_rgba(now_secs, profile, external_power, input_connected);
        self.present_rgba(dev, &rgba, reporter)?;
        reporter.log("ui: frame redrawn");
        Ok(())
    }

    fn needs_redraw(&self, now_secs: u64, external_power: bool, output_height: u32) -> bool {
        match &self.kind {
            SceneKind::Image(_) => false,
            SceneKind::Gba(session) => {
                session.needs_redraw(now_secs, external_power, output_height)
            }
        }
    }

    fn handle_button(
        &mut self,
        button: Button,
        paths: &Paths,
        reporter: &mut dyn Reporter,
    ) -> Result<ButtonReaction, String> {
        let effect = match &mut self.kind {
            SceneKind::Image(_) => return Ok(ButtonReaction::Unchanged),
            SceneKind::Gba(session) => session.handle_button(button),
        };
        match effect {
            UiEffect::None => Ok(ButtonReaction::Unchanged),
            UiEffect::SwitchResolution(_) => {
                // The standalone --ui launcher has no in-process host display
                // loop to rebuild fb0/EGL; linkSlot's host mode handles it.
                reporter.log("ui: resolution switch requested outside linkSlot host loop");
                Ok(ButtonReaction::Unchanged)
            }
            UiEffect::OpenSettings(_) => {
                // The standalone --ui launcher has no linkSlot Frontend to host
                // the Bluetooth / controller pages; keep the M menu open.
                if let SceneKind::Gba(session) = &mut self.kind {
                    session.open_menu();
                }
                Ok(ButtonReaction::Unchanged)
            }
            UiEffect::Redraw => {
                if let SceneKind::Gba(session) = &self.kind {
                    reporter.log(&format!(
                        "ui: selection {}/{} sort={} view={} dialog={}",
                        session.selected_index() + 1,
                        session.library.games().len(),
                        session.sort_mode().label(),
                        session.view_mode().label(),
                        session.dialog_open()
                    ));
                }
                Ok(ButtonReaction::Redraw)
            }
            UiEffect::Leave(reason) => {
                if let SceneKind::Gba(session) = &mut self.kind {
                    if let Some(action) = session.take_action() {
                        ui::write_action_atomic(&paths.action, &action).map_err(|err| {
                            format!("cannot write {}: {err}", paths.action.display())
                        })?;
                        reporter.log(&format!(
                            "ui: action {} {} {} -> {}",
                            action.action, action.platform, action.stem, action.rom
                        ));
                    }
                }
                reporter.log(&format!("ui: leaving host mode ({reason})"));
                Ok(ButtonReaction::Leave(reason))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn poll_output(dev: &mut dyn Device, want_hdmi: bool) -> Result<(), String> {
    let mut matched = false;
    for _ in 0..OUTPUT_WAIT_POLLS {
        if dev.output_is_hdmi() == Some(want_hdmi) {
            matched = true;
            break;
        }
        dev.sleep_ms(OUTPUT_POLL_MS);
    }
    if !matched {
        return Err(format!(
            "timed out waiting for {} output",
            if want_hdmi { "HDMI" } else { "LCD" }
        ));
    }
    dev.sleep_ms(OUTPUT_SETTLE_MS);
    Ok(())
}

fn write_phase_strict(paths: &Paths, state: &mut State, phase: Phase) -> Result<(), String> {
    state.phase = phase;
    state::save_state_atomic(&paths.state, state)
        .map_err(|err| format!("cannot write state ({}): {err}", phase.as_str()))
}

fn write_phase_soft(paths: &Paths, state: &mut State, phase: Phase, reporter: &mut dyn Reporter) {
    state.phase = phase;
    if let Err(err) = state::save_state_atomic(&paths.state, state) {
        reporter.log(&format!(
            "warning: cannot write state ({}): {err}",
            phase.as_str()
        ));
    }
}

fn handle_from_snapshot(snapshot: &BacklightSnapshot) -> BacklightHandle {
    let label = match snapshot.kind.as_str() {
        "dispdbg" => "dispdbg:lcd0".to_string(),
        _ => match snapshot.path.as_deref() {
            Some(path) => match Path::new(path).parent() {
                Some(dir) => format!("class:{}", dir.to_string_lossy().replace('\\', "/")),
                None => format!("class:{path}"),
            },
            None => "class:".to_string(),
        },
    };
    BacklightHandle {
        kind: snapshot.kind.clone(),
        path: snapshot.path.clone(),
        label,
        raw: snapshot.raw.clone(),
    }
}

fn current_panel(dev: &mut dyn Device) -> Option<(u32, u32)> {
    let listed = dev.target().as_deref().and_then(profile::panel_size);
    let reported = dev.reported_panel_size();
    match (listed, reported) {
        (Some(listed), reported) => Some(profile::panel_to_restore(reported, listed)),
        (None, Some(reported)) => Some(reported),
        (None, None) => dev.fb_geometry(),
    }
}

fn synthetic_state(dev: &mut dyn Device, panel: (u32, u32)) -> State {
    State {
        schema: crate::PROTOCOL_SCHEMA,
        phase: Phase::LeavingBlank,
        target: dev.target().unwrap_or_else(|| "unknown".into()),
        owner_pid: dev.pid(),
        started_at: dev.now_ms() / 1000,
        panel: Size::new(panel.0, panel.1),
        host_fb: Size::new(profile::HOST_FB.0, profile::HOST_FB.1),
        host_output: Size::new(profile::HOST_OUTPUT.0, profile::HOST_OUTPUT.1),
        backlight: None,
        last_error: None,
    }
}

// ---------------------------------------------------------------------------
// Restore sequence (shared by enter rollback, leave, stale recovery)
// ---------------------------------------------------------------------------

/// Put the CPU into the host-desktop Performance tier and persist the
/// previous policy beside state.json so leave/rollback (even from another
/// process) can always restore it.  Failure is logged but never blocks host
/// mode.  Games follow linkSlot's configured CPU tier through its Frontend
/// (and the in-game menu can adjust it); host mode does not force Max.
fn boost_cpu(dev: &mut dyn Device, paths: &Paths, reporter: &mut dyn Reporter) {
    match dev.cpu_boost() {
        Ok(Some(boost)) => {
            let path = state::cpu_snapshot_path(paths);
            match state::save_cpu_snapshot(&path, &boost.snapshot) {
                Ok(()) => reporter.log(&format!(
                    "enter: CPU desktop performance set to {}..{} kHz, governor {} (saved governor {}, min {}, max {})",
                    boost.min_khz,
                    boost.max_khz,
                    boost.governor,
                    boost.snapshot.governor,
                    boost.snapshot.min_freq,
                    boost.snapshot.max_freq
                )),
                Err(err) => {
                    reporter.log(&format!(
                        "enter: warning: cannot save CPU snapshot ({err}); reverting boost"
                    ));
                    if let Err(restore_err) = dev.cpu_restore(&boost.snapshot) {
                        reporter.log(&format!(
                            "enter: warning: CPU boost revert failed: {restore_err}"
                        ));
                    }
                }
            }
        }
        Ok(None) => {
            reporter.log("enter: CPU performance policy unavailable; continuing");
        }
        Err(err) => {
            reporter.log(&format!(
                "enter: warning: CPU performance boost failed: {err}"
            ));
        }
    }
}

/// Restore the original CPU policy if a snapshot was saved for this session.
fn restore_cpu(dev: &mut dyn Device, paths: &Paths, reporter: &mut dyn Reporter) {
    let path = state::cpu_snapshot_path(paths);
    let Some(snapshot) = state::load_cpu_snapshot(&path) else {
        return;
    };
    match dev.cpu_restore(&snapshot) {
        Ok(()) => {
            reporter.log(&format!(
                "restore: CPU performance restored (governor {}, min {}, max {})",
                snapshot.governor, snapshot.min_freq, snapshot.max_freq
            ));
            state::remove_cpu_snapshot(&path);
        }
        Err(err) => {
            reporter.log(&format!(
                "restore: warning: CPU performance restore failed: {err}"
            ));
        }
    }
}

/// Run the full 7.8 restore sequence using `state`'s panel and backlight
/// snapshot, writing each phase to `state.json`.  Returns `Err(message)` on
/// the first hard failure (fb geometry, layer commit, backlight restore) or
/// when the final LCD/geometry/blank/backlight verification does not pass.
pub fn restore_hardware(
    dev: &mut dyn Device,
    paths: &Paths,
    state: &mut State,
    reporter: &mut dyn Reporter,
) -> Result<(), String> {
    let listed_panel = (state.panel.w, state.panel.h);
    restore_cpu(dev, paths, reporter);

    // Step 0: blank fb0 and clear the visible area (best effort).
    write_phase_soft(paths, state, Phase::LeavingBlank, reporter);
    reporter.log("restore: blanking fb0");
    if let Err(err) = dev.set_fb_blank(profile::FB_BLANK_POWERDOWN) {
        reporter.log(&format!("restore: warning: blank fb0 failed: {err}"));
    }
    if let Err(err) = dev.clear_framebuffer() {
        reporter.log(&format!("restore: warning: clear fb0 failed: {err}"));
    }

    // Step 1: switch output back to LCD.
    write_phase_soft(paths, state, Phase::LeavingOutput, reporter);
    reporter.log(&format!(
        "restore: switching disp0 to LCD ({})",
        profile::DISP_SWITCH_LCD
    ));
    let mut early_errors: Vec<String> = Vec::new();
    if let Err(err) = dev.switch_disp0(profile::DISP_SWITCH_LCD) {
        reporter.log(&format!("restore: warning: switch to LCD failed: {err}"));
        early_errors.push(format!("switch: {err}"));
    }
    if let Err(err) = poll_output(dev, false) {
        reporter.log(&format!("restore: warning: {err}"));
        early_errors.push(err);
    }

    // Prefer the panel timing reported by the driver for the restore geometry,
    // keeping the listed orientation (portrait panels stay portrait).  This
    // mirrors the reference slotPlus implementation (`lcd_size` +
    // `panel_to_restore`).
    let reported_panel = dev.reported_panel_size();
    let panel = profile::panel_to_restore(reported_panel, listed_panel);
    if panel != listed_panel {
        reporter.log(&format!(
            "restore: driver reports panel {}x{} (listed {}x{}); restoring to {}x{}",
            reported_panel.map(|p| p.0).unwrap_or(0),
            reported_panel.map(|p| p.1).unwrap_or(0),
            listed_panel.0,
            listed_panel.1,
            panel.0,
            panel.1
        ));
        state.panel = Size::new(panel.0, panel.1);
    }

    // Step 2: restore fb0 geometry to the panel size and verify readback.
    write_phase_soft(paths, state, Phase::LeavingFb, reporter);
    reporter.log(&format!("restore: resizing fb0 to {}x{}", panel.0, panel.1));
    dev.set_fb_geometry(panel.0, panel.1).map_err(|err| {
        let msg = format!("set_fb_geometry {}x{} failed: {err}", panel.0, panel.1);
        reporter.log(&format!("restore: error: {msg}"));
        msg
    })?;
    match dev.fb_geometry() {
        Some(geometry) if geometry == panel => {}
        Some(geometry) => {
            let msg = format!("fb0 geometry readback {geometry:?} does not match panel {panel:?}");
            reporter.log(&format!("restore: error: {msg}"));
            return Err(msg);
        }
        None => {
            let msg = "fb0 geometry readback unavailable".to_string();
            reporter.log(&format!("restore: error: {msg}"));
            return Err(msg);
        }
    }

    // Step 3: commit layer geometry for the panel, unblank, wait, recommit.
    write_phase_soft(paths, state, Phase::LeavingLayer, reporter);
    reporter.log(&format!(
        "restore: committing panel layer geometry {}x{}",
        panel.0, panel.1
    ));
    dev.commit_layer(panel.0, panel.1, panel.0, panel.1)
        .map_err(|err| {
            let msg = format!("commit panel layer failed: {err}");
            reporter.log(&format!("restore: error: {msg}"));
            msg
        })?;
    dev.set_fb_blank(profile::FB_BLANK_UNBLANK).map_err(|err| {
        let msg = format!("unblank fb0 failed: {err}");
        reporter.log(&format!("restore: error: {msg}"));
        msg
    })?;
    dev.sleep_ms(POST_UNBLANK_MS);
    dev.commit_layer(panel.0, panel.1, panel.0, panel.1)
        .map_err(|err| {
            let msg = format!("commit panel layer after unblank failed: {err}");
            reporter.log(&format!("restore: error: {msg}"));
            msg
        })?;

    // Step 4: restore the saved backlight value.
    write_phase_soft(paths, state, Phase::RestoringBacklight, reporter);
    match state.backlight.clone() {
        Some(snapshot) => {
            let handle = handle_from_snapshot(&snapshot);
            reporter.log(&format!(
                "restore: writing backlight {} ({})",
                snapshot.raw, snapshot.kind
            ));
            dev.set_backlight(&snapshot.raw).map_err(|err| {
                let msg = format!("restore backlight failed: {err}");
                reporter.log(&format!("restore: error: {msg}"));
                msg
            })?;
            if let Some(current) = dev.backlight_value(&handle) {
                if current.trim() != snapshot.raw.trim() {
                    let msg = format!(
                        "backlight readback {:?} != saved {:?}",
                        current.trim(),
                        snapshot.raw.trim()
                    );
                    reporter.log(&format!("restore: error: {msg}"));
                    return Err(msg);
                }
            }
        }
        None => {
            reporter.log("restore: warning: no backlight snapshot; keeping current backlight");
        }
    }

    // Step 5: verification before the caller deletes state and emits restored.
    if dev.output_is_hdmi() != Some(false) {
        let mut msg = "display output is not confirmed as LCD after restore".to_string();
        if !early_errors.is_empty() {
            msg.push_str(&format!(" ({})", early_errors.join("; ")));
        }
        reporter.log(&format!("restore: error: {msg}"));
        return Err(msg);
    }
    if let Some(blank) = dev.fb_blank() {
        if blank != 0 {
            let msg = format!("fb0 is still blanked ({blank}) after restore");
            reporter.log(&format!("restore: error: {msg}"));
            return Err(msg);
        }
    }
    if let Some(geometry) = dev.fb_geometry() {
        if geometry != panel {
            let msg = format!("fb0 geometry {geometry:?} != panel {panel:?} after restore");
            reporter.log(&format!("restore: error: {msg}"));
            return Err(msg);
        }
    }
    reporter.log(&format!(
        "restore: verified LCD output, fb0 {}x{}, backlight restored",
        panel.0, panel.1
    ));
    Ok(())
}

/// Restore hardware, then remove state/active markers on success or persist
/// `restore_failed` + `last_error` on failure.  `/run/linkdock.active` is
/// always removed.
fn complete_restore(
    dev: &mut dyn Device,
    paths: &Paths,
    state: &mut State,
    reporter: &mut dyn Reporter,
) -> Result<(), String> {
    match restore_hardware(dev, paths, state, reporter) {
        Ok(()) => {
            let removed = state::remove_state(&paths.state)
                .map_err(|err| format!("cannot remove state file: {err}"));
            state::remove_active(&paths.active);
            state::remove_leave_marker(&paths.leave_request);
            removed
        }
        Err(msg) => {
            state.phase = Phase::RestoreFailed;
            state.last_error = Some(msg.clone());
            if let Err(err) = state::save_state_atomic(&paths.state, state) {
                reporter.log(&format!(
                    "error: cannot persist restore_failed state: {err}"
                ));
            }
            state::remove_active(&paths.active);
            state::remove_leave_marker(&paths.leave_request);
            Err(msg)
        }
    }
}

/// Recover from a concrete snapshot (from disk or synthesised) under the lock.
fn recover_with_state(
    dev: &mut dyn Device,
    paths: &Paths,
    mut state: State,
    reporter: &mut dyn Reporter,
) -> Result<(u32, u32), String> {
    let panel = (state.panel.w, state.panel.h);
    reporter.log(&format!(
        "cleanup: restoring from state (phase {}, panel {}x{}, backlight {})",
        state.phase.as_str(),
        panel.0,
        panel.1,
        if state.backlight.is_some() {
            "snapshot"
        } else {
            "none"
        }
    ));
    match restore_hardware(dev, paths, &mut state, reporter) {
        Ok(()) => {
            let removed = state::remove_state(&paths.state)
                .map_err(|err| format!("cannot remove state file: {err}"));
            state::remove_active(&paths.active);
            state::remove_leave_marker(&paths.leave_request);
            removed?;
            reporter.log("cleanup: handheld mode restored");
            Ok((state.panel.w, state.panel.h))
        }
        Err(msg) => {
            state.phase = Phase::RestoreFailed;
            state.last_error = Some(msg.clone());
            if let Err(err) = state::save_state_atomic(&paths.state, &state) {
                reporter.log(&format!(
                    "error: cannot persist restore_failed state: {err}"
                ));
            }
            state::remove_active(&paths.active);
            state::remove_leave_marker(&paths.leave_request);
            Err(msg)
        }
    }
}

/// Restore to handheld mode assuming the caller holds the session lock.
/// Handles a valid snapshot, a corrupt snapshot and a stateless HDMI residue
/// (using the current profile's panel size).  On success the state file,
/// active marker and leave marker are gone and the restored panel size is
/// returned.
fn cleanup_locked(
    dev: &mut dyn Device,
    paths: &Paths,
    reporter: &mut dyn Reporter,
) -> Result<(u32, u32), String> {
    match state::load_state(&paths.state) {
        Ok(Some(state)) => recover_with_state(dev, paths, state, reporter),
        Ok(None) => match dev.output_is_hdmi() {
            Some(false) => {
                restore_cpu(dev, paths, reporter);
                state::remove_active(&paths.active);
                state::remove_leave_marker(&paths.leave_request);
                let panel = current_panel(dev).unwrap_or((0, 0));
                reporter.log("cleanup: no state and output is already LCD");
                Ok(panel)
            }
            Some(true) => {
                reporter
                    .log("cleanup: no state but output is still HDMI; using current profile panel");
                let panel = match dev.target().as_deref().and_then(profile::panel_size) {
                    Some(panel) => panel,
                    None => {
                        state::remove_active(&paths.active);
                        state::remove_leave_marker(&paths.leave_request);
                        return Err(
                            "no state and target has no known panel size; cannot restore".into(),
                        );
                    }
                };
                let state = synthetic_state(dev, panel);
                recover_with_state(dev, paths, state, reporter)
            }
            None => {
                state::remove_active(&paths.active);
                state::remove_leave_marker(&paths.leave_request);
                let msg =
                    "cannot read display output state; handheld mode not confirmed".to_string();
                reporter.log(&format!("cleanup: error: {msg}"));
                if let Some(panel) = dev.target().as_deref().and_then(profile::panel_size) {
                    let mut state = synthetic_state(dev, panel);
                    state.phase = Phase::RestoreFailed;
                    state.last_error = Some(msg.clone());
                    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
                        reporter.log(&format!(
                            "error: cannot persist restore_failed state: {err}"
                        ));
                    }
                }
                Err(msg)
            }
        },
        Err(StateError::Corrupt(detail)) => {
            reporter.log(&format!(
                "cleanup: state.json is corrupt ({detail}); falling back to profile recovery"
            ));
            match dev.output_is_hdmi() {
                Some(true) => {
                    let panel = match dev.target().as_deref().and_then(profile::panel_size) {
                        Some(panel) => panel,
                        None => {
                            state::remove_active(&paths.active);
                            state::remove_leave_marker(&paths.leave_request);
                            return Err(
                                "state.json is corrupt and target has no known panel size".into()
                            );
                        }
                    };
                    let state = synthetic_state(dev, panel);
                    recover_with_state(dev, paths, state, reporter)
                }
                Some(false) => {
                    restore_cpu(dev, paths, reporter);
                    state::remove_state(&paths.state)
                        .map_err(|err| format!("cannot remove corrupt state file: {err}"))?;
                    state::remove_active(&paths.active);
                    state::remove_leave_marker(&paths.leave_request);
                    let panel = current_panel(dev).unwrap_or((0, 0));
                    reporter.log(
                        "cleanup: corrupt state removed (output is LCD); backlight cannot be checked",
                    );
                    Ok(panel)
                }
                None => {
                    state::remove_active(&paths.active);
                    Err("state.json is corrupt and display output is unknown".into())
                }
            }
        }
        Err(StateError::Io(detail)) => Err(format!("cannot read state file: {detail}")),
    }
}

// ---------------------------------------------------------------------------
// Hold loop
// ---------------------------------------------------------------------------

fn hold_loop(
    dev: &mut dyn Device,
    paths: &Paths,
    interrupts: &mut dyn Interrupts,
    options: &EnterOptions,
    profile: &DeviceProfile,
    scene: &mut Scene,
    reporter: &mut dyn Reporter,
) -> String {
    let started = dev.now_ms();
    let deadline = if options.hold_seconds > 0 {
        Some(started.saturating_add(options.hold_seconds.saturating_mul(1000)))
    } else {
        None
    };
    let mut hdmi_debounce = Debounce::new(DEBOUNCE_MS);
    let mut power_debounce = Debounce::new(DEBOUNCE_MS);
    let mut tick: u64 = 0;
    let interactive = scene.is_interactive();
    let cart_sfx = if interactive {
        scene.root().map(crate::audio::CartSfxPlayer::load)
    } else {
        None
    };

    loop {
        tick += 1;
        if let Some(signal) = interrupts.signal_requested() {
            interrupts.clear_signal();
            if state::leave_marker_exists(&paths.leave_request) {
                reporter.log("hold: leave requested by linkdock leave");
                return "external_leave".into();
            }
            reporter.log(&format!("hold: received signal {signal}"));
            return "signal".into();
        }
        if options.lease_stdin && interrupts.stdin_eof() {
            reporter.log("hold: stdin reached EOF");
            return "stdin_eof".into();
        }

        let hdmi = dev.hdmi_connected();
        let now_ms = dev.now_ms();
        if hdmi_debounce.sample(hdmi == Some(false), now_ms) {
            reporter.log("hold: HDMI disconnected (debounced)");
            return "hdmi_lost".into();
        }
        let external_power = if !options.allow_battery || interactive {
            Some(dev.external_power())
        } else {
            None
        };
        if !options.allow_battery {
            let unplugged = !external_power.unwrap_or(true);
            if power_debounce.sample(unplugged, now_ms) {
                reporter.log("hold: external power lost (debounced)");
                return "power_lost".into();
            }
        }

        match state::load_state(&paths.state) {
            Ok(Some(current)) if current.phase == Phase::Host => {}
            Ok(Some(current)) => {
                reporter.log(&format!(
                    "hold: state phase changed unexpectedly to {}",
                    current.phase.as_str()
                ));
                return "error".into();
            }
            Ok(None) => {
                reporter.log("hold: state file disappeared");
                return "error".into();
            }
            Err(err) => {
                reporter.log(&format!("hold: state file unreadable: {err}"));
                return "error".into();
            }
        }
        // Periodic self-check: the state file must remain writable for the
        // duration of the host session.
        if let Err(err) = std::fs::OpenOptions::new().write(true).open(&paths.state) {
            reporter.log(&format!("hold: state file not writable: {err}"));
            return "error".into();
        }

        // Interactive UI: consume buttons, persist any handoff action, and
        // repaint when the selection, dialog, clock minute or power state
        // changes.  Static cards skip this entirely.
        if interactive {
            let now_secs = dev.now_ms() / 1000;
            let input_connected = interrupts.input_connected();
            let power = external_power.unwrap_or(true);
            let buttons = interrupts.take_buttons();
            let mut wants_redraw = false;
            for button in buttons {
                let reaction = scene.handle_button(button, paths, reporter);
                if scene.take_cart_sfx() {
                    if let Some(player) = cart_sfx.as_ref().filter(|player| player.is_audible()) {
                        player.play();
                        reporter.log(&format!(
                            "audio: cart switch {} (gain {:.2})",
                            player.kind_name().unwrap_or("unknown"),
                            player.gain()
                        ));
                    }
                }
                match reaction {
                    Ok(ButtonReaction::Unchanged) => {}
                    Ok(ButtonReaction::Redraw) => wants_redraw = true,
                    Ok(ButtonReaction::Leave(reason)) => return reason.into(),
                    Err(err) => {
                        reporter.log(&format!("hold: ui error: {err}"));
                        return "error".into();
                    }
                }
            }
            if !wants_redraw && scene.needs_redraw(now_secs, power, profile.host_output.1) {
                wants_redraw = true;
            }
            if wants_redraw {
                if let Err(err) =
                    scene.redraw(dev, profile, now_secs, power, input_connected, reporter)
                {
                    reporter.log(&format!("hold: redraw failed: {err}"));
                    return "error".into();
                }
            }
        }

        if let Some(deadline) = deadline {
            if dev.now_ms() >= deadline {
                reporter.log("hold: hold period elapsed");
                return "timeout".into();
            }
        }
        if tick == 1 {
            reporter.log(&format!(
                "hold: staying in host mode (hold={}s, lease_stdin={})",
                options.hold_seconds, options.lease_stdin
            ));
        }
        dev.sleep_ms(HOLD_POLL_MS);
    }
}

// ---------------------------------------------------------------------------
// Enter phases (steps 2..9 of design 7.6)
// ---------------------------------------------------------------------------

type StepError = (String, String); // (stable code, message)

fn step_err(code: &str, message: impl Into<String>) -> StepError {
    (code.to_string(), message.into())
}

#[allow(clippy::too_many_arguments)]
fn enter_phases(
    dev: &mut dyn Device,
    paths: &Paths,
    interrupts: &mut dyn Interrupts,
    state: &mut State,
    profile: &DeviceProfile,
    scene: &mut Scene,
    handle: &BacklightHandle,
    options: &EnterOptions,
    reporter: &mut dyn Reporter,
) -> Result<String, StepError> {
    let host_fb = profile.host_fb;
    let host_output = profile.host_output;
    boost_cpu(dev, paths, reporter);

    // Step 2: switching_output — blank fb0 and clear it.
    write_phase_strict(paths, state, Phase::SwitchingOutput)
        .map_err(|err| step_err("state_write_failed", err))?;
    reporter.log("enter: blanking fb0 (FB_BLANK_POWERDOWN)");
    dev.set_fb_blank(profile::FB_BLANK_POWERDOWN)
        .map_err(|err| step_err("blank_failed", err.to_string()))?;
    reporter.log("enter: clearing fb0");
    dev.clear_framebuffer()
        .map_err(|err| step_err("clear_failed", err.to_string()))?;

    // Step 3: switch disp0 to HDMI and wait for the sysfs output state.
    reporter.log(&format!(
        "enter: switching disp0 to HDMI ({})",
        profile.hdmi_param
    ));
    dev.switch_disp0(profile.hdmi_param)
        .map_err(|err| step_err("switch_hdmi_failed", err.to_string()))?;
    poll_output(dev, true).map_err(|err| step_err("switch_hdmi_failed", err))?;
    reporter.log("enter: HDMI output active");

    // Step 4: resizing_fb — set and verify 1280x720 fb0 geometry.
    write_phase_strict(paths, state, Phase::ResizingFb)
        .map_err(|err| step_err("state_write_failed", err))?;
    reporter.log(&format!(
        "enter: setting fb0 geometry {}x{}",
        host_fb.0, host_fb.1
    ));
    dev.set_fb_geometry(host_fb.0, host_fb.1)
        .map_err(|err| step_err("fb_geometry_failed", err.to_string()))?;
    match dev.fb_geometry() {
        Some(geometry) if geometry == host_fb => {}
        Some(geometry) => {
            return Err(step_err(
                "fb_geometry_failed",
                format!("fb0 readback {geometry:?} != requested {host_fb:?}"),
            ));
        }
        None => {
            return Err(step_err("fb_geometry_failed", "fb0 readback unavailable"));
        }
    }

    // Step 5: committing_layer — commit layer geometry for the host mode.
    write_phase_strict(paths, state, Phase::CommittingLayer)
        .map_err(|err| step_err("state_write_failed", err))?;
    reporter.log(&format!(
        "enter: committing layer geometry {}x{} -> {}x{}",
        host_fb.0, host_fb.1, host_output.0, host_output.1
    ));
    dev.commit_layer(host_fb.0, host_fb.1, host_output.0, host_output.1)
        .map_err(|err| step_err("layer_commit_failed", err.to_string()))?;

    // Step 6: unblanking — unblank, wait 250 ms, commit layer again.
    write_phase_strict(paths, state, Phase::Unblanking)
        .map_err(|err| step_err("state_write_failed", err))?;
    reporter.log("enter: unblanking fb0");
    dev.set_fb_blank(profile::FB_BLANK_UNBLANK)
        .map_err(|err| step_err("unblank_failed", err.to_string()))?;
    dev.sleep_ms(POST_UNBLANK_MS);
    reporter.log("enter: re-committing layer geometry after unblank");
    dev.commit_layer(host_fb.0, host_fb.1, host_output.0, host_output.1)
        .map_err(|err| step_err("layer_commit_failed", err.to_string()))?;

    // Step 7: drawing — pack and write the first scene frame using the real
    // fb format.
    write_phase_strict(paths, state, Phase::Drawing)
        .map_err(|err| step_err("state_write_failed", err))?;
    reporter.log("enter: reading fb0 pixel format and stride");
    let info = dev
        .fb_screen_info()
        .ok_or_else(|| step_err("draw_failed", "fb0 screen info unavailable"))?;
    let effective_stride = crate::hw::effective_line_length(&info.var, info.line_length);
    reporter.log(&format!(
        "enter: fb0 {}x{} virtual {}x{} bpp {} fix line_length {} effective stride {}{}",
        info.var.xres,
        info.var.yres,
        info.var.xres_virtual,
        info.var.yres_virtual,
        info.var.bits_per_pixel,
        info.line_length,
        effective_stride,
        if effective_stride != info.line_length {
            " (stale fix line_length corrected)"
        } else {
            ""
        }
    ));
    scene
        .init_display(&info)
        .map_err(|err| step_err("draw_failed", err))?;
    let input_connected = interrupts.input_connected();
    let external_power = dev.external_power();
    scene
        .draw_first(
            dev,
            profile,
            external_power,
            input_connected,
            "enter",
            reporter,
        )
        .map_err(|err| step_err("draw_failed", err))?;

    // Step 8: blanking_lcd — switch the panel backlight off and verify.
    write_phase_strict(paths, state, Phase::BlankingLcd)
        .map_err(|err| step_err("state_write_failed", err))?;
    reporter.log("enter: turning panel backlight off");
    dev.set_backlight("0")
        .map_err(|err| step_err("backlight_off_failed", err.to_string()))?;
    if let Some(value) = dev.backlight_value(handle) {
        if value.trim() != "0" {
            return Err(step_err(
                "backlight_off_failed",
                format!("backlight reads {value:?} after writing 0"),
            ));
        }
    }

    // Step 9: host — persist phase, create the active marker, announce ready.
    write_phase_strict(paths, state, Phase::Host)
        .map_err(|err| step_err("state_write_failed", err))?;
    state::touch_active(&paths.active)
        .map_err(|err| step_err("active_marker_failed", err.to_string()))?;
    reporter.log(&format!(
        "enter: host mode active (target {}, fb {}x{}, output {}x{}, hold={}s)",
        profile.target, host_fb.0, host_fb.1, host_output.0, host_output.1, options.hold_seconds
    ));
    reporter.event(&Event::ready(
        profile.target,
        host_fb,
        host_output,
        scene.label(),
        Some(options.hold_seconds),
    ));

    Ok(hold_loop(
        dev, paths, interrupts, options, profile, scene, reporter,
    ))
}

// ---------------------------------------------------------------------------
// enter
// ---------------------------------------------------------------------------

/// Run a complete host session: lock, stale cleanup, self-check, decode,
/// hardware phases, hold, restore.  Returns the process exit code and emits
/// events via `reporter`.
pub fn enter(
    dev: &mut dyn Device,
    paths: &Paths,
    interrupts: &mut dyn Interrupts,
    options: &EnterOptions,
    reporter: &mut dyn Reporter,
) -> i32 {
    reporter.log("enter: starting");
    if let Err(err) = paths.ensure_run_dir() {
        let message = format!(
            "cannot create run directory {}: {err}",
            paths.run_dir.display()
        );
        reporter.log(&format!("enter: error: {message}"));
        reporter.event(&Event::error("lock_failed", true).with_message(message));
        return EXIT_BUSY;
    }
    let lock = match state::LockFile::acquire(&paths.lock) {
        Ok(lock) => lock,
        Err(state::LockError::Busy) => {
            let message = "another linkdock session is active".to_string();
            reporter.log(&format!("enter: {message}"));
            reporter.event(&Event::error("busy", true).with_message(message));
            return EXIT_BUSY;
        }
        Err(state::LockError::Io(err)) => {
            let message = format!("cannot acquire session lock: {err}");
            reporter.log(&format!("enter: error: {message}"));
            reporter.event(&Event::error("lock_failed", true).with_message(message));
            return EXIT_BUSY;
        }
    };

    // A fresh session invalidates any handoff request left by an earlier one.
    ui::remove_action(&paths.action);

    // Stale snapshot or marker: recover before the fresh self-check.
    let state_file_present = paths.state.exists();
    let marker_present = state::active_exists(&paths.active);
    let output_hdmi = dev.output_is_hdmi();
    if state_file_present || (marker_present && output_hdmi != Some(true)) {
        reporter.log("enter: stale runtime state found; recovering first");
        if let Err(message) = cleanup_locked(dev, paths, reporter) {
            reporter.log(&format!("enter: stale recovery failed: {message}"));
            drop(lock);
            reporter.event(&Event::error("restore_failed", false).with_message(message));
            return EXIT_RESTORE_FAILED;
        }
        reporter.log("enter: stale runtime state cleared");
    }

    // Step 0: full self-check, hardware untouched.
    let report = probe::evaluate(dev, paths, true, options.allow_battery);
    if !report.ready {
        let reasons = report.reasons.clone();
        let state_absent = !paths.state.exists();
        let code = if state_absent && reasons.iter().any(|r| r == reason::OUTPUT_ALREADY_HDMI) {
            reason::OUTPUT_ALREADY_HDMI.to_string()
        } else {
            reasons
                .first()
                .cloned()
                .unwrap_or_else(|| "not_ready".to_string())
        };
        let message = report
            .message
            .clone()
            .unwrap_or_else(|| probe::describe_reasons(&reasons));
        reporter.log(&format!("enter: self-check failed: {code}: {message}"));
        for reason_code in &reasons {
            reporter.log(&format!("enter:   reason: {reason_code}"));
        }
        drop(lock);
        reporter.event(
            &Event::error(code, true)
                .with_message(message)
                .with_reasons(reasons),
        );
        return EXIT_PRECONDITION;
    }

    let profile = match report
        .target
        .as_deref()
        .and_then(|target| profile::lookup(target))
    {
        Some(profile) => profile,
        None => {
            let message = "target profile missing after self-check".to_string();
            reporter.log(&format!("enter: error: {message}"));
            drop(lock);
            reporter.event(&Event::error(reason::UNSUPPORTED_TARGET, true).with_message(message));
            return EXIT_PRECONDITION;
        }
    };

    // Resolve and prepare the scene (static card or GBA menu) before touching
    // any hardware.  A missing linkSlot database falls back to the static
    // test card in auto mode; `--ui gba` shows the menu's empty state.
    let mut scene = match Scene::resolve(options) {
        Ok(scene) => scene,
        Err(SceneError::Image(message)) => {
            reporter.log(&format!("enter: image rejected: {message}"));
            drop(lock);
            reporter.event(&Event::error("image_invalid", true).with_message(message));
            return EXIT_PRECONDITION;
        }
        Err(SceneError::Ui(message)) => {
            reporter.log(&format!("enter: UI rejected: {message}"));
            drop(lock);
            reporter.event(&Event::error("ui_invalid", true).with_message(message));
            return EXIT_PRECONDITION;
        }
    };
    reporter.log(&format!("enter: scene: {}", scene.summary()));

    let mut effective_options = options.clone();
    if scene.is_interactive()
        && !options.hold_explicit
        && options.hold_seconds == crate::cli::DEFAULT_HOLD_SECONDS
    {
        effective_options.hold_seconds = 0;
    }

    let handle = match dev.detect_backlight() {
        Some(handle) => handle,
        None => {
            let message = "backlight control disappeared after self-check".to_string();
            reporter.log(&format!("enter: error: {message}"));
            drop(lock);
            reporter.event(&Event::error(reason::BACKLIGHT_MISSING, true).with_message(message));
            return EXIT_PRECONDITION;
        }
    };
    let raw = dev
        .backlight_value(&handle)
        .unwrap_or_else(|| handle.raw.clone());

    // Step 1: snapshot and write state.json before any hardware change.
    let mut state = State {
        schema: crate::PROTOCOL_SCHEMA,
        phase: Phase::Preparing,
        target: profile.target.to_string(),
        owner_pid: dev.pid(),
        started_at: dev.now_ms() / 1000,
        panel: Size::new(profile.panel.0, profile.panel.1),
        host_fb: Size::new(profile.host_fb.0, profile.host_fb.1),
        host_output: Size::new(profile.host_output.0, profile.host_output.1),
        backlight: Some(BacklightSnapshot {
            kind: handle.kind.clone(),
            path: handle.path.clone(),
            raw,
        }),
        last_error: None,
    };
    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
        let message = format!("cannot write initial state: {err}");
        reporter.log(&format!("enter: error: {message}"));
        drop(lock);
        reporter.event(&Event::error("state_write_failed", true).with_message(message));
        return EXIT_PRECONDITION;
    }
    reporter.log(&format!(
        "enter: state written (target {}, panel {}x{}, backlight {:?})",
        profile.target,
        profile.panel.0,
        profile.panel.1,
        state
            .backlight
            .as_ref()
            .map(|b| b.raw.as_str())
            .unwrap_or("none")
    ));

    match enter_phases(
        dev,
        paths,
        interrupts,
        &mut state,
        profile,
        &mut scene,
        &handle,
        &effective_options,
        reporter,
    ) {
        Ok(leaving_reason) => {
            // Pressing A in the GBA menu writes launch action.json.  Keep the
            // HDMI output, backlight-off panel and state/active markers intact
            // and hand the display to linkSlot instead of restoring LCD here.
            // `linkdock leave` (run after the game exits) performs the normal
            // restore from the persisted Host state and CPU snapshot.
            if leaving_reason == "launch" && paths.action.is_file() {
                reporter.log(
                    "enter: handing off HDMI host mode to linkSlot for game launch (state kept for leave)",
                );
                reporter.event(&Event::leaving(&leaving_reason));
                drop(lock);
                return crate::cli::EXIT_HOST_GAME;
            }
            reporter.log(&format!(
                "enter: leaving host mode (reason {leaving_reason})"
            ));
            reporter.event(&Event::leaving(&leaving_reason));
            match complete_restore(dev, paths, &mut state, reporter) {
                Ok(()) => {
                    let panel = (state.panel.w, state.panel.h);
                    reporter.log(&format!(
                        "enter: restored handheld mode (reason {leaving_reason})"
                    ));
                    drop(lock);
                    reporter.event(&Event::restored(&leaving_reason, panel));
                    EXIT_OK
                }
                Err(message) => {
                    // complete_restore already persisted restore_failed when it
                    // was a hardware failure; make sure the phase reflects it.
                    state.phase = Phase::RestoreFailed;
                    state.last_error = Some(message.clone());
                    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
                        reporter.log(&format!(
                            "error: cannot persist restore_failed state: {err}"
                        ));
                    }
                    state::remove_active(&paths.active);
                    reporter.log(&format!("enter: restore failed: {message}"));
                    drop(lock);
                    reporter.event(&Event::error("restore_failed", false).with_message(message));
                    EXIT_RESTORE_FAILED
                }
            }
        }
        Err((code, message)) => {
            reporter.log(&format!(
                "enter: failed at {}: {message}; rolling back",
                state.phase.as_str()
            ));
            match complete_restore(dev, paths, &mut state, reporter) {
                Ok(()) => {
                    reporter.log(&format!("enter: rolled back to handheld mode after {code}"));
                    drop(lock);
                    reporter.event(&Event::error(&code, true).with_message(message));
                    EXIT_ENTER_FAILED
                }
                Err(rollback_err) => {
                    state.phase = Phase::RestoreFailed;
                    state.last_error = Some(format!("{message}; rollback: {rollback_err}"));
                    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
                        reporter.log(&format!(
                            "error: cannot persist restore_failed state: {err}"
                        ));
                    }
                    state::remove_active(&paths.active);
                    reporter.log(&format!(
                        "enter: rollback failed after {code}: {rollback_err}"
                    ));
                    drop(lock);
                    reporter.event(
                        &Event::error(&code, false)
                            .with_message(format!("{message}; rollback failed: {rollback_err}")),
                    );
                    EXIT_RESTORE_FAILED
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// resume
// ---------------------------------------------------------------------------

/// Re-show the host-mode menu on the HDMI output that is still active after a
/// host-mode game exits.  Unlike `enter`, this keeps the existing host state
/// (backlight snapshot, panel geometry, active marker and CPU snapshot) and
/// redraws immediately without switching through the handheld LCD.
pub fn resume(
    dev: &mut dyn Device,
    paths: &Paths,
    interrupts: &mut dyn Interrupts,
    options: &EnterOptions,
    reporter: &mut dyn Reporter,
) -> i32 {
    reporter.log("resume: starting");
    if let Err(err) = paths.ensure_run_dir() {
        let message = format!(
            "cannot create run directory {}: {err}",
            paths.run_dir.display()
        );
        reporter.log(&format!("resume: error: {message}"));
        reporter.event(&Event::error("lock_failed", true).with_message(message));
        return EXIT_BUSY;
    }
    let lock = match state::LockFile::acquire(&paths.lock) {
        Ok(lock) => lock,
        Err(state::LockError::Busy) => {
            let message = "another linkdock session is active".to_string();
            reporter.log(&format!("resume: {message}"));
            reporter.event(&Event::error("busy", true).with_message(message));
            return EXIT_BUSY;
        }
        Err(state::LockError::Io(err)) => {
            let message = format!("cannot acquire session lock: {err}");
            reporter.log(&format!("resume: error: {message}"));
            reporter.event(&Event::error("lock_failed", true).with_message(message));
            return EXIT_BUSY;
        }
    };

    // The launch action was consumed by linkSlot when the host game started;
    // clear any leftover so it cannot trigger a second unintended launch.
    ui::remove_action(&paths.action);

    let mut state = match state::load_state(&paths.state) {
        Ok(Some(state)) if state.phase == Phase::Host => state,
        Ok(Some(state)) => {
            let message = format!(
                "host state is in phase {}; cannot resume the host menu",
                state.phase.as_str()
            );
            reporter.log(&format!("resume: {message}"));
            drop(lock);
            reporter.event(&Event::error("no_host_state", true).with_message(message));
            return EXIT_PRECONDITION;
        }
        Ok(None) => {
            let message = "no host-mode state to resume".to_string();
            reporter.log(&format!("resume: {message}"));
            drop(lock);
            reporter.event(&Event::error("no_host_state", true).with_message(message));
            return EXIT_PRECONDITION;
        }
        Err(err) => {
            let message = format!("cannot read host-mode state: {err}");
            reporter.log(&format!("resume: error: {message}"));
            drop(lock);
            reporter.event(&Event::error("no_host_state", true).with_message(message));
            return EXIT_PRECONDITION;
        }
    };

    macro_rules! precondition_fail {
        ($code:expr, $message:expr) => {{
            let code = $code;
            let message: String = $message;
            reporter.log(&format!("resume: cannot resume: {code}: {message}"));
            drop(lock);
            reporter.event(&Event::error(code, true).with_message(message));
            return EXIT_PRECONDITION;
        }};
    }

    match dev.output_is_hdmi() {
        Some(true) => {}
        Some(false) => precondition_fail!(
            "output_not_hdmi",
            "display output is LCD; host menu cannot resume".to_string()
        ),
        None => precondition_fail!(
            reason::OUTPUT_UNKNOWN,
            probe::reason_text(reason::OUTPUT_UNKNOWN).to_string()
        ),
    }
    match dev.hdmi_connected() {
        Some(true) => {}
        Some(false) => precondition_fail!(
            reason::HDMI_DISCONNECTED,
            probe::reason_text(reason::HDMI_DISCONNECTED).to_string()
        ),
        None => precondition_fail!(
            reason::HDMI_UNKNOWN,
            probe::reason_text(reason::HDMI_UNKNOWN).to_string()
        ),
    }
    if !options.allow_battery && !dev.external_power() {
        precondition_fail!(
            reason::EXTERNAL_POWER_MISSING,
            probe::reason_text(reason::EXTERNAL_POWER_MISSING).to_string()
        );
    }
    let profile = match profile::lookup(&state.target) {
        Some(profile) => profile,
        None => precondition_fail!(
            reason::UNSUPPORTED_TARGET,
            format!("unsupported host target '{}'", state.target)
        ),
    };

    let mut scene = match Scene::resolve(options) {
        Ok(scene) => scene,
        Err(SceneError::Image(message)) => precondition_fail!("image_invalid", message),
        Err(SceneError::Ui(message)) => precondition_fail!("ui_invalid", message),
    };
    reporter.log(&format!("resume: scene: {}", scene.summary()));

    let mut effective_options = options.clone();
    if scene.is_interactive()
        && !options.hold_explicit
        && options.hold_seconds == crate::cli::DEFAULT_HOLD_SECONDS
    {
        effective_options.hold_seconds = 0;
    }

    state.phase = Phase::Host;
    state.owner_pid = dev.pid();
    state.started_at = dev.now_ms() / 1000;
    state.last_error = None;
    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
        let message = format!("cannot update host state: {err}");
        reporter.log(&format!("resume: error: {message}"));
        drop(lock);
        reporter.event(&Event::error("state_write_failed", true).with_message(message));
        return EXIT_PRECONDITION;
    }

    if let Err(err) = state::touch_active(&paths.active) {
        let message = format!("cannot update active marker: {err}");
        let code = resume_rollback(
            dev,
            paths,
            &mut state,
            reporter,
            "active_marker_failed",
            message,
        );
        drop(lock);
        return code;
    }

    // The panel backlight should already be off; re-assert it in case the
    // host-game linkSlot process touched backlight control.
    if let Some(handle) = dev.detect_backlight() {
        let is_off = dev
            .backlight_value(&handle)
            .map(|value| value.trim() == "0")
            .unwrap_or(false);
        if !is_off {
            reporter.log("resume: turning panel backlight off");
            if let Err(err) = dev.set_backlight("0") {
                reporter.log(&format!(
                    "resume: warning: turning panel backlight off failed: {err}"
                ));
            }
        }
    }

    reporter.log("resume: reading fb0 pixel format and stride");
    let Some(info) = dev.fb_screen_info() else {
        let code = resume_rollback(
            dev,
            paths,
            &mut state,
            reporter,
            "draw_failed",
            "fb0 screen info unavailable".to_string(),
        );
        drop(lock);
        return code;
    };
    let effective_stride = crate::hw::effective_line_length(&info.var, info.line_length);
    reporter.log(&format!(
        "resume: fb0 {}x{} virtual {}x{} bpp {} fix line_length {} effective stride {}{}",
        info.var.xres,
        info.var.yres,
        info.var.xres_virtual,
        info.var.yres_virtual,
        info.var.bits_per_pixel,
        info.line_length,
        effective_stride,
        if effective_stride != info.line_length {
            " (stale fix line_length corrected)"
        } else {
            ""
        }
    ));
    if let Err(err) = scene.init_display(&info) {
        let code = resume_rollback(dev, paths, &mut state, reporter, "draw_failed", err);
        drop(lock);
        return code;
    }
    let input_connected = interrupts.input_connected();
    let external_power = dev.external_power();
    if let Err(err) = scene.draw_first(
        dev,
        profile,
        external_power,
        input_connected,
        "resume",
        reporter,
    ) {
        let code = resume_rollback(dev, paths, &mut state, reporter, "draw_failed", err);
        drop(lock);
        return code;
    }

    reporter.log(&format!(
        "resume: host mode active (target {}, fb {}x{}, output {}x{}, hold={}s)",
        profile.target,
        profile.host_fb.0,
        profile.host_fb.1,
        profile.host_output.0,
        profile.host_output.1,
        effective_options.hold_seconds
    ));
    reporter.event(&Event::ready(
        profile.target,
        profile.host_fb,
        profile.host_output,
        scene.label(),
        Some(effective_options.hold_seconds),
    ));

    let leaving_reason = hold_loop(
        dev,
        paths,
        interrupts,
        &effective_options,
        profile,
        &mut scene,
        reporter,
    );
    if leaving_reason == "launch" && paths.action.is_file() {
        reporter.log(
            "resume: handing off HDMI host mode to linkSlot for game launch (state kept for leave)",
        );
        reporter.event(&Event::leaving(&leaving_reason));
        drop(lock);
        return crate::cli::EXIT_HOST_GAME;
    }
    reporter.log(&format!(
        "resume: leaving host mode (reason {leaving_reason})"
    ));
    reporter.event(&Event::leaving(&leaving_reason));
    match complete_restore(dev, paths, &mut state, reporter) {
        Ok(()) => {
            let panel = (state.panel.w, state.panel.h);
            reporter.log(&format!(
                "resume: restored handheld mode (reason {leaving_reason})"
            ));
            drop(lock);
            reporter.event(&Event::restored(&leaving_reason, panel));
            EXIT_OK
        }
        Err(message) => {
            state.phase = Phase::RestoreFailed;
            state.last_error = Some(message.clone());
            if let Err(err) = state::save_state_atomic(&paths.state, &state) {
                reporter.log(&format!(
                    "error: cannot persist restore_failed state: {err}"
                ));
            }
            state::remove_active(&paths.active);
            reporter.log(&format!("resume: restore failed: {message}"));
            drop(lock);
            reporter.event(&Event::error("restore_failed", false).with_message(message));
            EXIT_RESTORE_FAILED
        }
    }
}

fn resume_rollback(
    dev: &mut dyn Device,
    paths: &Paths,
    state: &mut State,
    reporter: &mut dyn Reporter,
    code: &str,
    message: String,
) -> i32 {
    reporter.log(&format!(
        "resume: failed at {}: {message}; rolling back",
        state.phase.as_str()
    ));
    match complete_restore(dev, paths, state, reporter) {
        Ok(()) => {
            reporter.log(&format!(
                "resume: rolled back to handheld mode after {code}"
            ));
            reporter.event(&Event::error(code, true).with_message(message));
            EXIT_ENTER_FAILED
        }
        Err(rollback_err) => {
            state.phase = Phase::RestoreFailed;
            state.last_error = Some(format!("{message}; rollback: {rollback_err}"));
            if let Err(err) = state::save_state_atomic(&paths.state, state) {
                reporter.log(&format!(
                    "error: cannot persist restore_failed state: {err}"
                ));
            }
            state::remove_active(&paths.active);
            reporter.log(&format!(
                "resume: rollback failed after {code}: {rollback_err}"
            ));
            reporter.event(
                &Event::error(code, false)
                    .with_message(format!("{message}; rollback failed: {rollback_err}")),
            );
            EXIT_RESTORE_FAILED
        }
    }
}

// ---------------------------------------------------------------------------
// leave
// ---------------------------------------------------------------------------

/// Idempotent return to handheld mode.  Returns the process exit code.
pub fn leave(dev: &mut dyn Device, paths: &Paths, reporter: &mut dyn Reporter) -> i32 {
    reporter.log("leave: requested");
    let loaded = state::load_state(&paths.state);

    // Phase A: a live owner holds the lock — ask it to restore gracefully.
    if let Ok(Some(owner_state)) = &loaded {
        let owner_pid = owner_state.owner_pid;
        if state::probe_lock_busy(&paths.lock) && dev.process_alive(owner_pid) {
            reporter.log(&format!(
                "leave: active owner pid {owner_pid} found; sending SIGTERM"
            ));
            if let Err(err) = state::write_leave_marker(&paths.leave_request) {
                reporter.log(&format!("leave: warning: cannot write leave marker: {err}"));
            }
            let panel = (owner_state.panel.w, owner_state.panel.h);
            dev.terminate(owner_pid);
            let deadline = dev.now_ms().saturating_add(LEAVE_WAIT_MS);
            loop {
                let state_gone = !paths.state.exists();
                let output_lcd = dev.output_is_hdmi() == Some(false);
                if state_gone && output_lcd {
                    state::remove_active(&paths.active);
                    state::remove_leave_marker(&paths.leave_request);
                    reporter.log("leave: owner restored handheld mode");
                    reporter.event(&Event::restored("external_leave", panel));
                    return EXIT_OK;
                }
                if dev.now_ms() >= deadline {
                    break;
                }
                dev.sleep_ms(LEAVE_POLL_MS);
            }
            state::remove_leave_marker(&paths.leave_request);
            reporter.log("leave: owner did not restore within 5s");
            if state::probe_lock_busy(&paths.lock) {
                state::remove_active(&paths.active);
                let message = format!(
                    "owner pid {owner_pid} still holds the lock after 5s; handheld mode not confirmed"
                );
                reporter.log(&format!("leave: error: {message}"));
                reporter.event(&Event::error("restore_failed", false).with_message(message));
                return EXIT_RESTORE_FAILED;
            }
            reporter.log("leave: lock released; continuing with direct recovery");
        }
    }

    // Fast idempotent path: no state, no marker, already LCD.
    let no_state = !paths.state.exists();
    let no_marker = !state::active_exists(&paths.active);
    if no_state && no_marker && dev.output_is_hdmi() == Some(false) {
        let panel = current_panel(dev).unwrap_or((0, 0));
        reporter.log("leave: no state and output is already LCD (nothing to do)");
        reporter.event(&Event::restored("external_leave", panel));
        return EXIT_OK;
    }

    if let Err(err) = paths.ensure_run_dir() {
        let message = format!(
            "cannot access run directory {}: {err}",
            paths.run_dir.display()
        );
        state::remove_active(&paths.active);
        reporter.log(&format!("leave: error: {message}"));
        reporter.event(&Event::error("restore_failed", false).with_message(message));
        return EXIT_RESTORE_FAILED;
    }
    let lock = match state::LockFile::acquire(&paths.lock) {
        Ok(lock) => lock,
        Err(state::LockError::Busy) => {
            let message = "another linkdock operation currently holds the lock".to_string();
            state::remove_active(&paths.active);
            reporter.log(&format!("leave: error: {message}"));
            reporter.event(&Event::error("busy", false).with_message(message));
            return EXIT_BUSY;
        }
        Err(state::LockError::Io(err)) => {
            let message = format!("cannot acquire session lock: {err}");
            state::remove_active(&paths.active);
            reporter.log(&format!("leave: error: {message}"));
            reporter.event(&Event::error("restore_failed", false).with_message(message));
            return EXIT_RESTORE_FAILED;
        }
    };

    let result = cleanup_locked(dev, paths, reporter);
    drop(lock);
    match result {
        Ok(panel) => {
            reporter.log(&format!(
                "leave: restored handheld mode (panel {}x{})",
                panel.0, panel.1
            ));
            reporter.event(&Event::restored("external_leave", panel));
            EXIT_OK
        }
        Err(message) => {
            state::remove_active(&paths.active);
            reporter.log(&format!("leave: restore failed: {message}"));
            reporter.event(&Event::error("restore_failed", false).with_message(message));
            EXIT_RESTORE_FAILED
        }
    }
}

// ---------------------------------------------------------------------------
// Panic-hook helper
// ---------------------------------------------------------------------------

/// Best-effort restore used by the panic hook installed in `main` around
/// `enter`.  Builds its own `SystemDevice` because the normal one may be in
/// an inconsistent state while unwinding.  Does not take the session lock.
pub fn emergency_restore_state(paths: &Paths) -> i32 {
    let mut dev = crate::hw::sys::SystemDevice::new(paths.clone());
    let mut reporter = crate::cli::CliReporter::new(false);
    let _ = paths.ensure_run_dir();
    match state::load_state(&paths.state) {
        Ok(Some(mut st)) => match restore_hardware(&mut dev, paths, &mut st, &mut reporter) {
            Ok(()) => {
                let _ = state::remove_state(&paths.state);
                state::remove_active(&paths.active);
                state::remove_leave_marker(&paths.leave_request);
                0
            }
            Err(message) => {
                st.phase = Phase::RestoreFailed;
                st.last_error = Some(message.clone());
                let _ = state::save_state_atomic(&paths.state, &st);
                state::remove_active(&paths.active);
                reporter.log(&format!("emergency restore failed: {message}"));
                EXIT_RESTORE_FAILED
            }
        },
        _ => {
            state::remove_active(&paths.active);
            0
        }
    }
}

// ---------------------------------------------------------------------------
// In-process host mode used by `linkslot --host`
// ---------------------------------------------------------------------------

/// Hardware lease for an in-process host-mode session.
///
/// It owns the `/run/linkdock` lock and snapshot while linkSlot renders the TV
/// UI and runs games on the HDMI output.  Call [`ActiveHostSession::restore`]
/// after dropping all EGL/fbdev objects so the handheld panel, fb0 geometry,
/// DE layer and backlight are restored cleanly.
pub struct ActiveHostSession {
    lock: Option<state::LockFile>,
    state: State,
    pub target: &'static str,
    pub panel: (u32, u32),
    pub host_fb: (u32, u32),
    pub host_output: (u32, u32),
    /// True when the session was started by [`begin_host_drm`]: DRM/KMS owns
    /// the output switch, so restore only clears the session files.
    drm: bool,
}

impl ActiveHostSession {
    pub fn restore(
        &mut self,
        dev: &mut dyn Device,
        paths: &Paths,
        reporter: &mut dyn Reporter,
    ) -> Result<(), String> {
        if self.lock.is_none() {
            return Ok(());
        }
        if self.drm {
            reporter.log("host: restoring handheld display (DRM)");
            self.state.phase = Phase::Done;
            let removed = state::remove_state(&paths.state)
                .map_err(|err| format!("cannot remove state file: {err}"));
            state::remove_active(&paths.active);
            state::remove_leave_marker(&paths.leave_request);
            self.lock.take();
            match &removed {
                Ok(()) => reporter.log(&format!(
                    "host: restored handheld mode (panel {}x{})",
                    self.panel.0, self.panel.1
                )),
                Err(message) => reporter.log(&format!("host: restore failed: {message}")),
            }
            return removed;
        }
        reporter.log("host: restoring handheld display");
        let result = complete_restore(dev, paths, &mut self.state, reporter);
        self.lock.take();
        match &result {
            Ok(()) => reporter.log(&format!(
                "host: restored handheld mode (panel {}x{})",
                self.panel.0, self.panel.1
            )),
            Err(message) => reporter.log(&format!("host: restore failed: {message}")),
        }
        result
    }

    /// Resize fb0 while host mode is already active (720p <-> 1080p) and
    /// re-commit the video layer.  The caller must have dropped its EGL
    /// surface/GL resources first, then reopens them at the new geometry.
    pub fn set_host_fb(
        &mut self,
        dev: &mut dyn Device,
        paths: &Paths,
        reporter: &mut dyn Reporter,
        fb: (u32, u32),
    ) -> Result<(), String> {
        if fb == self.host_fb {
            return Ok(());
        }
        if self.drm {
            return Err("DRM host mode keeps the HDMI mode chosen at start".into());
        }
        let old = self.host_fb;
        let output = self.host_output;
        reporter.log(&format!(
            "host: switching fb0 geometry {}x{} -> {}x{}",
            old.0, old.1, fb.0, fb.1
        ));

        let apply = |dev: &mut dyn Device, size: (u32, u32)| -> Result<(), String> {
            dev.set_fb_blank(profile::FB_BLANK_POWERDOWN)
                .map_err(|err| format!("blank failed: {err}"))?;
            dev.clear_framebuffer()
                .map_err(|err| format!("clear failed: {err}"))?;
            dev.set_fb_geometry(size.0, size.1)
                .map_err(|err| format!("fb geometry failed: {err}"))?;
            match dev.fb_geometry() {
                Some(geometry) if geometry == size => {}
                Some(geometry) => {
                    return Err(format!(
                        "fb0 readback {geometry:?} != requested {size:?}"
                    ));
                }
                None => return Err("fb0 readback unavailable".into()),
            }
            dev.commit_layer(size.0, size.1, output.0, output.1)
                .map_err(|err| format!("layer commit failed: {err}"))?;
            dev.set_fb_blank(profile::FB_BLANK_UNBLANK)
                .map_err(|err| format!("unblank failed: {err}"))?;
            dev.sleep_ms(POST_UNBLANK_MS);
            dev.commit_layer(size.0, size.1, output.0, output.1)
                .map_err(|err| format!("layer commit failed: {err}"))?;
            Ok(())
        };

        if let Err(err) = apply(dev, fb) {
            reporter.log(&format!(
                "host: fb geometry switch failed ({err}); reverting to {}x{}",
                old.0, old.1
            ));
            if let Err(revert_err) = apply(dev, old) {
                return Err(format!("{err}; revert failed: {revert_err}"));
            }
            return Err(err);
        }

        self.host_fb = fb;
        self.state.host_fb = state::Size::new(fb.0, fb.1);
        if let Err(err) = state::save_state_atomic(&paths.state, &self.state) {
            reporter.log(&format!(
                "host: warning: could not persist fb geometry state: {err}"
            ));
        }
        reporter.log(&format!("host: fb0 geometry now {}x{}", fb.0, fb.1));
        Ok(())
    }
}

/// Enter HDMI host mode without drawing a frame.  linkSlot opens its EGL
/// surface (1280x720) right after this returns and draws the TV desktop/game
/// through the shared compositor.
pub fn begin_host_app(
    dev: &mut dyn Device,
    paths: &Paths,
    reporter: &mut dyn Reporter,
) -> Result<ActiveHostSession, i32> {
    reporter.log("host: starting in-process host mode");
    if let Err(err) = paths.ensure_run_dir() {
        let message = format!("cannot create run directory {}: {err}", paths.run_dir.display());
        reporter.log(&format!("host: error: {message}"));
        return Err(EXIT_BUSY);
    }
    let lock = match state::LockFile::acquire(&paths.lock) {
        Ok(lock) => lock,
        Err(state::LockError::Busy) => {
            reporter.log("host: another host-mode session is active");
            return Err(EXIT_BUSY);
        }
        Err(state::LockError::Io(err)) => {
            reporter.log(&format!("host: cannot acquire session lock: {err}"));
            return Err(EXIT_BUSY);
        }
    };
    ui::remove_action(&paths.action);

    let state_file_present = paths.state.exists();
    let marker_present = state::active_exists(&paths.active);
    let output_hdmi = dev.output_is_hdmi();
    if state_file_present || (marker_present && output_hdmi != Some(true)) {
        reporter.log("host: stale runtime state found; recovering first");
        if let Err(message) = cleanup_locked(dev, paths, reporter) {
            reporter.log(&format!("host: stale recovery failed: {message}"));
            drop(lock);
            return Err(EXIT_RESTORE_FAILED);
        }
    }

    let report = probe::evaluate(dev, paths, true, false);
    if !report.ready {
        let reasons = report.reasons.clone();
        reporter.log(&format!(
            "host: self-check failed: {}",
            probe::describe_reasons(&reasons)
        ));
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    let profile = match report
        .target
        .as_deref()
        .and_then(|target| profile::lookup(target))
    {
        Some(profile) => profile,
        None => {
            reporter.log("host: target profile missing after self-check");
            drop(lock);
            return Err(EXIT_PRECONDITION);
        }
    };
    let handle = match dev.detect_backlight() {
        Some(handle) => handle,
        None => {
            reporter.log("host: backlight control disappeared after self-check");
            drop(lock);
            return Err(EXIT_PRECONDITION);
        }
    };
    let raw = dev
        .backlight_value(&handle)
        .unwrap_or_else(|| handle.raw.clone());

    let mut state = State {
        schema: crate::PROTOCOL_SCHEMA,
        phase: Phase::Preparing,
        target: profile.target.to_string(),
        owner_pid: dev.pid(),
        started_at: dev.now_ms() / 1000,
        panel: Size::new(profile.panel.0, profile.panel.1),
        host_fb: Size::new(profile.host_fb.0, profile.host_fb.1),
        host_output: Size::new(profile.host_output.0, profile.host_output.1),
        backlight: Some(BacklightSnapshot {
            kind: handle.kind.clone(),
            path: handle.path.clone(),
            raw,
        }),
        last_error: None,
    };
    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
        reporter.log(&format!("host: cannot write initial state: {err}"));
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }

    let result: Result<(), (String, String)> = (|| {
        boost_cpu(dev, paths, reporter);

        write_phase_strict(paths, &mut state, Phase::SwitchingOutput)
            .map_err(|err| ("state_write_failed".to_string(), err))?;
        dev.set_fb_blank(profile::FB_BLANK_POWERDOWN)
            .map_err(|err| ("blank_failed".to_string(), err.to_string()))?;
        dev.clear_framebuffer()
            .map_err(|err| ("clear_failed".to_string(), err.to_string()))?;

        dev.switch_disp0(profile.hdmi_param)
            .map_err(|err| ("switch_hdmi_failed".to_string(), err.to_string()))?;
        poll_output(dev, true).map_err(|err| ("switch_hdmi_failed".to_string(), err))?;
        reporter.log("host: HDMI output active");

        write_phase_strict(paths, &mut state, Phase::ResizingFb)
            .map_err(|err| ("state_write_failed".to_string(), err))?;
        dev.set_fb_geometry(profile.host_fb.0, profile.host_fb.1)
            .map_err(|err| ("fb_geometry_failed".to_string(), err.to_string()))?;
        match dev.fb_geometry() {
            Some(geometry) if geometry == profile.host_fb => {}
            Some(geometry) => {
                return Err((
                    "fb_geometry_failed".to_string(),
                    format!(
                        "fb0 readback {geometry:?} != requested {:?}",
                        profile.host_fb
                    ),
                ));
            }
            None => {
                return Err((
                    "fb_geometry_failed".to_string(),
                    "fb0 readback unavailable".to_string(),
                ));
            }
        }
        // Keep the unblank harmless: clear the newly sized fb before showing it.
        let _ = dev.clear_framebuffer();

        write_phase_strict(paths, &mut state, Phase::CommittingLayer)
            .map_err(|err| ("state_write_failed".to_string(), err))?;
        dev.commit_layer(
            profile.host_fb.0,
            profile.host_fb.1,
            profile.host_output.0,
            profile.host_output.1,
        )
        .map_err(|err| ("layer_commit_failed".to_string(), err.to_string()))?;

        write_phase_strict(paths, &mut state, Phase::Unblanking)
            .map_err(|err| ("state_write_failed".to_string(), err))?;
        dev.set_fb_blank(profile::FB_BLANK_UNBLANK)
            .map_err(|err| ("unblank_failed".to_string(), err.to_string()))?;
        dev.sleep_ms(POST_UNBLANK_MS);
        dev.commit_layer(
            profile.host_fb.0,
            profile.host_fb.1,
            profile.host_output.0,
            profile.host_output.1,
        )
        .map_err(|err| ("layer_commit_failed".to_string(), err.to_string()))?;

        write_phase_strict(paths, &mut state, Phase::BlankingLcd)
            .map_err(|err| ("state_write_failed".to_string(), err))?;
        dev.set_backlight("0")
            .map_err(|err| ("backlight_off_failed".to_string(), err.to_string()))?;
        if let Some(value) = dev.backlight_value(&handle) {
            if value.trim() != "0" {
                return Err((
                    "backlight_off_failed".to_string(),
                    format!("backlight reads {value:?} after writing 0"),
                ));
            }
        }

        write_phase_strict(paths, &mut state, Phase::Host)
            .map_err(|err| ("state_write_failed".to_string(), err))?;
        state::touch_active(&paths.active)
            .map_err(|err| ("active_marker_failed".to_string(), err.to_string()))?;
        Ok(())
    })();

    match result {
        Ok(()) => {
            reporter.log(&format!(
                "host: ready ({} fb {}x{} -> output {}x{})",
                profile.target,
                profile.host_fb.0,
                profile.host_fb.1,
                profile.host_output.0,
                profile.host_output.1
            ));
            let _ = &lock;
            Ok(ActiveHostSession {
                lock: Some(lock),
                state,
                target: profile.target,
                panel: profile.panel,
                host_fb: profile.host_fb,
                host_output: profile.host_output,
                drm: false,
            })
        }
        Err((code, message)) => {
            reporter.log(&format!(
                "host: failed at {} ({code}): {message}; rolling back",
                state.phase.as_str()
            ));
            match complete_restore(dev, paths, &mut state, reporter) {
                Ok(()) => {
                    reporter.log("host: rolled back to handheld mode");
                    drop(lock);
                    Err(EXIT_ENTER_FAILED)
                }
                Err(rollback_err) => {
                    reporter.log(&format!("host: rollback failed: {rollback_err}"));
                    drop(lock);
                    Err(EXIT_RESTORE_FAILED)
                }
            }
        }
    }
}

/// Enter host mode on PaperPlane, where the mainline kernel has no vendor
/// `disp0`/fb0 layer stack: DRM/KMS switches the output instead.  The caller
/// opens a KMS surface on the HDMI connector (1280x720, or 1920x1080 when the
/// TV has no 720p mode) and draws the TV desktop through the shared
/// compositor.  The session lock, state file and active marker follow the
/// same protocol as the BaseOS path; only cleanup differs (no vendor display
/// state to restore).
pub fn begin_host_drm(
    dev: &mut dyn Device,
    paths: &Paths,
    reporter: &mut dyn Reporter,
    target: &str,
) -> Result<ActiveHostSession, i32> {
    reporter.log("host: starting DRM host mode (PaperPlane)");
    if let Err(err) = paths.ensure_run_dir() {
        reporter.log(&format!(
            "host: error: cannot create run directory {}: {err}",
            paths.run_dir.display()
        ));
        return Err(EXIT_BUSY);
    }
    let lock = match state::LockFile::acquire(&paths.lock) {
        Ok(lock) => lock,
        Err(state::LockError::Busy) => {
            reporter.log("host: another host-mode session is active");
            return Err(EXIT_BUSY);
        }
        Err(state::LockError::Io(err)) => {
            reporter.log(&format!("host: cannot acquire session lock: {err}"));
            return Err(EXIT_BUSY);
        }
    };
    ui::remove_action(&paths.action);
    // A crashed DRM host session leaves no vendor display state behind:
    // drop stale files before starting fresh.
    let _ = state::remove_state(&paths.state);
    state::remove_active(&paths.active);
    state::remove_leave_marker(&paths.leave_request);

    let Some(profile) = profile::lookup(target) else {
        reporter.log(&format!("host: target profile {target:?} not found"));
        drop(lock);
        return Err(EXIT_PRECONDITION);
    };
    if crate::hw::drm::hdmi_connected() != Some(true) {
        reporter.log("host: no HDMI output connected (DRM)");
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    if !dev.external_power() {
        reporter.log("host: external power is required for host mode");
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    if let Some(mode) = crate::hw::drm::hdmi_host_mode() {
        reporter.log(&format!("host: HDMI mode {}x{}", mode.0, mode.1));
    }
    let state = State {
        schema: crate::PROTOCOL_SCHEMA,
        phase: Phase::Host,
        target: profile.target.to_string(),
        owner_pid: dev.pid(),
        started_at: dev.now_ms() / 1000,
        panel: Size::new(profile.panel.0, profile.panel.1),
        host_fb: Size::new(profile.host_fb.0, profile.host_fb.1),
        host_output: Size::new(profile.host_output.0, profile.host_output.1),
        backlight: None,
        last_error: None,
    };
    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
        reporter.log(&format!("host: cannot write initial state: {err}"));
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    if let Err(err) = state::touch_active(&paths.active) {
        reporter.log(&format!("host: cannot write active marker: {err}"));
        let _ = state::remove_state(&paths.state);
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    reporter.log(&format!(
        "host: ready ({}, DRM fb {}x{} -> output {}x{})",
        profile.target,
        profile.host_fb.0,
        profile.host_fb.1,
        profile.host_output.0,
        profile.host_output.1
    ));
    Ok(ActiveHostSession {
        lock: Some(lock),
        state,
        target: profile.target,
        panel: profile.panel,
        host_fb: profile.host_fb,
        host_output: profile.host_output,
        drm: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_needs_the_full_time_window() {
        let mut debounce = Debounce::new(DEBOUNCE_MS);
        assert!(!debounce.sample(true, 1_000)); // first asserted sample
        assert!(debounce.sample(true, 1_000 + DEBOUNCE_MS)); // window elapsed
        assert!(debounce.sample(true, 1_500)); // stays confirmed
        assert!(!debounce.sample(false, 1_600)); // resets
        assert!(!debounce.sample(true, 1_700)); // new window starts
        assert!(!debounce.sample(true, 1_700 + DEBOUNCE_MS - 1));
        assert!(debounce.sample(true, 1_700 + DEBOUNCE_MS));
    }

    #[test]
    fn zero_debounce_window_confirms_immediately() {
        let mut debounce = Debounce::new(0);
        assert!(debounce.sample(true, 5));
        assert!(!debounce.sample(false, 6));
    }

    #[test]
    fn builtin_image_loads_with_builtin_label() {
        let image = load_image(None).unwrap();
        assert_eq!(image.label, "builtin");
        assert_eq!(
            image.rgba.len(),
            (image::WIDTH as usize) * (image::HEIGHT as usize) * 4
        );
    }

    #[test]
    fn missing_or_bad_image_path_is_an_error() {
        assert!(load_image(Some("/definitely/not/here.png")).is_err());
        let mut dir = std::env::temp_dir();
        dir.push(format!("linkdock-bad-image-{}.png", std::process::id()));
        std::fs::write(&dir, b"not a png").unwrap();
        let err = load_image(Some(dir.to_str().unwrap())).unwrap_err();
        assert!(err.contains("invalid PNG"), "{err}");
        let _ = std::fs::remove_file(dir);
    }

    #[test]
    fn snapshot_handle_keeps_kind_path_and_raw() {
        let snap = BacklightSnapshot {
            kind: "class".into(),
            path: Some("/sys/class/backlight/backlight-lcd0/brightness".into()),
            raw: "180".into(),
        };
        let handle = handle_from_snapshot(&snap);
        assert_eq!(handle.kind, "class");
        assert_eq!(handle.path, snap.path);
        assert_eq!(handle.raw, "180");
        assert_eq!(handle.label, "class:/sys/class/backlight/backlight-lcd0");

        let snap = BacklightSnapshot {
            kind: "dispdbg".into(),
            path: None,
            raw: "255".into(),
        };
        let handle = handle_from_snapshot(&snap);
        assert_eq!(handle.kind, "dispdbg");
        assert_eq!(handle.label, "dispdbg:lcd0");
        assert_eq!(handle.path, None);
    }

    #[test]
    fn timing_constants_match_the_design_table() {
        assert_eq!(OUTPUT_WAIT_POLLS * OUTPUT_POLL_MS as u32, 3_000);
        assert_eq!(OUTPUT_SETTLE_MS, 150);
        assert_eq!(LAYER_RETRIES * LAYER_RETRY_MS as u32, 2_000);
        assert_eq!(POST_UNBLANK_MS, 250);
        assert_eq!(HOLD_POLL_MS, 16);
        assert_eq!(DEBOUNCE_MS, 250);
        assert_eq!(LEAVE_WAIT_MS, 5_000);
    }
}
