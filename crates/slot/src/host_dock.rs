//! In-process HDMI host mode (`linkslot --host`).
//!
//! The old architecture shipped a separate `linkdock` binary that owned the
//! display/audio/input and handed games back to linkSlot with an action file.
//! Host mode now lives in the same executable:
//!
//! * `begin_host_app` switches disp0/fb0/backlight to the TV and holds the
//!   `/run/linkdock` session lock;
//! * `HostPresenter` renders the 1280x720 TV desktop through the shared
//!   EGL/Compositor path (GPU cross-fades instead of CPU page writes);
//! * the first `A` press boots linkSlot's normal `Frontend` in this process and
//!   runs the chosen GBA / GB / GBC / FC / SFC / MD / Arcade / NeoGeo game
//!   directly on the TV; leaving the game returns to the TV desktop without
//!   exiting or restarting;
//! * exiting host mode drops EGL/fbdev first, then restores the handheld panel.

#![cfg(unix)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slot::frontend::Frontend;
use slot::host_fps::HostFpsMeter;
use slot::intro_video;
use slot::input::DeviceInput;
use slot_gfx::{canvas_size, Canvas, Class, Compositor, Draw, NativeSurface, Surface, TexId};
use slot_host::audio::CartSfxPlayer;
use slot_host::cli::CliReporter;
use slot_host::hw::sys::SystemDevice;
use slot_host::hw::Device as _;
use slot_host::session::{self, ActiveHostSession, Debounce, DEBOUNCE_MS};
use slot_host::state::{self, Paths};
use slot_host::ui::render::{GridTileLayer, RenderContext};
use slot_host::ui::shelf_anim;
use slot_host::ui::transition::{
    enter_frame_time, enter_progress, enter_reveal_ready, HostTransitionAssets, Layer, BAND_H,
    COVER_PAD, COVER_SIZE, ENTER_CARD_S, LAUNCH_RECT, PROGRESS_W, PULSE_PAD, PULSE_SIZE,
    SHEEN_H, SHEEN_W, SPINNER_SIZE,
};
use slot_host::ui::library::{HostPlatform, ViewMode};
use slot_host::ui::{Button, HostResolution, HostSession, SettingsPage};
use slot_input::{Btn, InputSource, RawEvent, SourceEvent, SourceId, SourceInfo};
use slot_power::DevicePlatform;

const HOST_W: u32 = 1280;
const HOST_H: u32 = 720;

const FADE_SELECT: Duration = Duration::from_millis(120);
const FADE_VIEW: Duration = Duration::from_millis(180);
const FADE_DIALOG: Duration = Duration::from_millis(140);
const FADE_STARTUP: Duration = Duration::from_millis(300);

const MIN_FRAME: Duration = Duration::from_millis(12);
const STEP_TIMEOUT: Duration = Duration::from_millis(12);
const MARGIN: Duration = Duration::from_micros(1500);

// Host-style game enter/exit animation beats (seconds).
const ENTER_LIFT_S: f32 = 0.12;
const REVEAL_S: f32 = 0.22;
const EXIT_RETURN_S: f32 = 0.52;
const EXIT_CANCEL_S: f32 = 0.26;
const EXIT_FLIGHT_START_S: f32 = 0.11;
const EXIT_LAND_S: f32 = 0.26;

#[cfg(unix)]
static PENDING_SIGNAL: AtomicI32 = AtomicI32::new(0);

#[cfg(unix)]
extern "C" fn handle_signal(signal: libc::c_int) {
    PENDING_SIGNAL.store(signal, Ordering::SeqCst);
}

fn install_signals() {
    PENDING_SIGNAL.store(0, Ordering::SeqCst);
    #[cfg(unix)]
    unsafe {
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle_signal as *const () as usize;
            libc::sigaction(sig, &action, std::ptr::null_mut());
        }
    }
}

fn take_signal() -> Option<i32> {
    let sig = PENDING_SIGNAL.load(Ordering::SeqCst);
    if sig != 0 {
        PENDING_SIGNAL.store(0, Ordering::SeqCst);
        Some(sig)
    } else {
        None
    }
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn ease_out_cubic(t: f32) -> f32 {
    let p = 1.0 - t.clamp(0.0, 1.0);
    1.0 - p * p * p
}

// ---------------------------------------------------------------------------
// Argument parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct HostOptions {
    ui: String,
    root: Option<PathBuf>,
    hold: Option<u64>,
}

fn parse_host_args(args: &[String]) -> Result<HostOptions, String> {
    let mut opts = HostOptions {
        ui: "auto".into(),
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ui" => {
                i += 1;
                let value = args.get(i).ok_or("--ui requires auto, gba or testcard")?;
                match value.as_str() {
                    "auto" | "gba" | "testcard" => opts.ui = value.clone(),
                    other => return Err(format!("invalid --ui value '{other}'")),
                }
            }
            "--root" => {
                i += 1;
                let value = args.get(i).ok_or("--root requires a directory")?;
                opts.root = Some(PathBuf::from(value));
            }
            "--hold" => {
                i += 1;
                let value = args.get(i).ok_or("--hold requires seconds")?;
                let secs = value
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --hold value '{value}'"))?;
                opts.hold = Some(secs);
            }
            "--json" => {}
            other => return Err(format!("unknown host-mode option '{other}'")),
        }
        i += 1;
    }
    Ok(opts)
}

fn prepare_env(opts: &HostOptions) {
    if let Some(root) = &opts.root {
        std::env::set_var("SLOT_ROOT", root);
    }
    if std::env::var_os("LINKDOCK_RUN_DIR").is_none() {
        std::env::set_var("LINKDOCK_RUN_DIR", slot::linkdock::linkdock_run_dir());
    }
}

fn resolve_root(opts: &HostOptions) -> PathBuf {
    match &opts.root {
        Some(root) => root.clone(),
        None => slot_model::resolve_root(None, std::env::var_os("SLOT_ROOT").map(PathBuf::from)),
    }
}

fn saved_resolution_path(root: &Path) -> PathBuf {
    root.join("linkSlot/Metadata/host_resolution")
}

/// Read the persisted host output preference (`720p` by default).
fn load_saved_resolution(root: &Path) -> HostResolution {
    fs::read_to_string(saved_resolution_path(root))
        .ok()
        .and_then(|text| HostResolution::parse(&text))
        .unwrap_or(HostResolution::P720)
}

/// Persist the selected host output resolution for the next `--host` launch.
fn save_saved_resolution(root: &Path, resolution: HostResolution) -> Result<(), String> {
    let path = saved_resolution_path(root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, format!("{}\n", resolution.as_str())).map_err(|err| err.to_string())?;
    fs::rename(&tmp, &path).map_err(|err| err.to_string())
}

fn install_panic_restore(paths: &Paths) {
    let prev = std::panic::take_hook();
    let panic_paths = paths.clone();
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("slot: host: panic: {info}");
        let _ = session::emergency_restore_state(&panic_paths);
        prev(info);
    }));
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// `linkslot --host [--ui auto|gba|testcard] [--root DIR] [--hold SECS]`
pub fn run_host(args: &[String]) -> i32 {
    let opts = match parse_host_args(args) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("slot: host: {err}");
            return 64;
        }
    };
    prepare_env(&opts);
    let root = resolve_root(&opts);
    // Host UI font lives on the card now (wide SlotHost-UI.ttf): preflight and
    // parse it before begin_host_app touches display/audio/backlight.  A
    // missing or broken file returns the existing precondition code with a
    // clear path-bearing log and never leaves hardware switched to HDMI.
    let mut preloaded_text = if opts.ui == "testcard" {
        None
    } else {
        let font_path = root.join(slot_host::ui::text::HOST_UI_FONT_REL);
        match slot_host::ui::text::TextRenderer::from_file(&font_path) {
            Ok(text) => Some(text),
            Err(err) => {
                eprintln!(
                    "slot: host: host UI font unavailable at {}: {err}",
                    font_path.display()
                );
                return slot_host::cli::EXIT_PRECONDITION;
            }
        }
    };
    let paths = Paths::from_env();
    eprintln!(
        "slot: host: starting (ui={} root={} run_dir={})",
        opts.ui,
        root.display(),
        paths.run_dir.display()
    );
    install_signals();
    let paperplane = slot_device::paperplane::is_paperplane();
    slot::boot_time::mark("host start");
    slot_gfx::set_program_cache(root.join("linkSlot/Metadata/glcache"));
    // Load EGL while begin_host_app performs the slow display switch/sleep.
    let egl_libs = std::thread::Builder::new()
        .name("slot-egl-libs".into())
        .spawn(slot_gfx::EglLibs::load)
        .ok();

    let mut dev = SystemDevice::new(paths.clone());
    let mut reporter = CliReporter::new(false);
    let entered = if paperplane {
        // PaperPlane has no vendor disp0/fb0 layer stack: the session only
        // checks the TV/power preconditions and the KMS surface below drives
        // the HDMI connector directly.
        let target = slot_device::DeviceInfo::current().target().to_string();
        session::begin_host_drm(&mut dev, &paths, &mut reporter, &target)
    } else {
        session::begin_host_app(&mut dev, &paths, &mut reporter)
    };
    let mut host = match entered {
        Ok(host) => host,
        Err(code) => {
            eprintln!("slot: host: enter failed with code {code}");
            // The EGL preload thread may still be inside dlopen. Returning
            // from main now would let process teardown run concurrently with
            // the loader and crashed with SIGSEGV in `slot-egl-libs` on the
            // H700 when the HDMI self-check rejected the entry. Wait for the
            // preload to finish before returning the precondition code.
            if let Some(handle) = egl_libs {
                match handle.join() {
                    Ok(Ok(_libs)) => {}
                    Ok(Err(err)) => eprintln!("slot: host: egl libs: {err}"),
                    Err(_) => eprintln!("slot: host: egl libs worker panicked"),
                }
            }
            return code;
        }
    };
    install_panic_restore(&paths);
    // Host mode is often launched with Bluetooth off. Power it on once in
    // the background so wireless pads are ready without delaying first frame.
    let bt_root = root.clone();
    let _ = std::thread::Builder::new()
        .name("slot-host-bt".into())
        .spawn(move || match slot::bt_job::ensure_on_once(&bt_root) {
            Ok(true) => eprintln!("slot: host: Bluetooth was off; powered on"),
            Ok(false) => {}
            Err(err) => eprintln!("slot: host: Bluetooth auto power-on failed: {err}"),
        });
    slot::boot_time::mark("host display ready");

    // 720p is the safe default. Native 1080p needs fb0 to hold two 32 bpp
    // 1920x1080 pages; on H700 the framebuffer reserves only ~7.4 MB (enough
    // for 720P), so FBIOPUT_VSCREENINFO may accept 1080p but EGL and fb writes
    // fail afterwards (EGL_BAD_ALLOC / ENOSPC). Check the reservation first
    // and keep the resolution choice out of the menu when it cannot work.
    let native_1080p_supported = !paperplane
        && dev
        .fb_screen_info()
        .map(|info| {
            let (w, h) = HostResolution::P1080.fb_size();
            slot_host::hw::geometry_fits_smem(w, h, info.smem_len)
        })
        .unwrap_or(false);
    let mut persisted_resolution = load_saved_resolution(&root);
    let mut resolution = if opts.ui == "testcard" || paperplane {
        HostResolution::P720
    } else {
        persisted_resolution
    };
    if resolution != HostResolution::P720 && !native_1080p_supported {
        eprintln!(
            "slot: host: native {} output exceeds fb0 memory; using 720P",
            resolution.label()
        );
        resolution = HostResolution::P720;
    }
    if !paperplane && resolution != HostResolution::P720 {
        let target = resolution.fb_size();
        if let Err(err) = host.set_host_fb(&mut dev, &paths, &mut reporter, target) {
            eprintln!(
                "slot: host: saved {} output unavailable ({err}); using 720P",
                resolution.label()
            );
            resolution = HostResolution::P720;
        }
    }

    let mut resume: Option<(HostPlatform, String)> = None;
    let mut pending_egl = egl_libs;
    let outcome = loop {
        let mut surface = match open_surface(pending_egl.take(), resolution.fb_size(), paperplane) {
            Ok(surface) => surface,
            Err(err) => {
                // Never lose host mode because a higher resolution failed to
                // create an EGL surface: roll fb0 back and keep host mode at
                // the safe 720P layout instead of dropping to handheld.
                if resolution != HostResolution::P720 {
                    eprintln!(
                        "slot: host: {} surface unavailable ({err}); falling back to 720P",
                        resolution.label()
                    );
                    if host
                        .set_host_fb(
                            &mut dev,
                            &paths,
                            &mut reporter,
                            HostResolution::P720.fb_size(),
                        )
                        .is_ok()
                    {
                        resolution = HostResolution::P720;
                        pending_egl = std::thread::Builder::new()
                            .name("slot-egl-libs".into())
                            .spawn(slot_gfx::EglLibs::load)
                            .ok();
                        continue;
                    }
                }
                eprintln!("slot: host: EGL/fbdev surface unavailable: {err}");
                break "surface_failed".to_string();
            }
        };
        // Persist the preference only after the matching EGL surface exists;
        // a geometry that cannot be allocated must never become the next
        // launch's saved default.
        if resolution != persisted_resolution {
            match save_saved_resolution(&root, resolution) {
                Ok(()) => persisted_resolution = resolution,
                Err(err) => eprintln!(
                    "slot: host: could not persist {} preference: {err}",
                    resolution.label()
                ),
            }
        }
        // Lock host-mode presentation to HDMI vblank.  Without this the
        // fbdev EGL swap can flip mid-scanout and tear during transitions
        // and gameplay; hand-held mode keeps its existing pacing.
        surface.set_vblank_sync(true);
        eprintln!("slot: host: vblank-locked presentation enabled");
        slot::boot_time::mark("host surface");
        let window = surface.window_size();
        eprintln!(
            "slot: host: EGL surface {}x{} on {} (target {} resolution {})",
            window.0,
            window.1,
            paths.run_dir.display(),
            host.target,
            resolution.label()
        );
        let exit = run_host_loop(
            &host,
            &mut dev,
            &paths,
            &mut surface,
            &root,
            &opts,
            resolution,
            native_1080p_supported,
            resume.take(),
            &mut preloaded_text,
        );
        drop(surface);

        if let Some(target) = exit.switch_to {
            // Start loading EGL again while fb0 is resized and re-committed.
            let spawned = std::thread::Builder::new()
                .name("slot-egl-libs".into())
                .spawn(slot_gfx::EglLibs::load)
                .ok();
            match host.set_host_fb(&mut dev, &paths, &mut reporter, target.fb_size()) {
                Ok(()) => {
                    resolution = target;
                    eprintln!(
                        "slot: host: switched output to {} ({}x{})",
                        resolution.label(),
                        resolution.fb_size().0,
                        resolution.fb_size().1
                    );
                }
                Err(err) => {
                    eprintln!(
                        "slot: host: switch to {} failed ({err}); staying on {}",
                        target.label(),
                        resolution.label()
                    );
                }
            }
            resume = exit.resume;
            pending_egl = spawned;
            continue;
        }
        break exit.outcome;
    };
    slot::boot_time::mark("host loop done");
    eprintln!("slot: host: leaving host mode ({outcome})");

    let restore = host.restore(&mut dev, &paths, &mut reporter);
    match restore {
        Ok(()) => {
            eprintln!("slot: host: handheld display restored");
            0
        }
        Err(err) => {
            eprintln!("slot: host: restore failed: {err}");
            slot_host::cli::EXIT_RESTORE_FAILED
        }
    }
}

fn open_surface(
    egl_libs: Option<std::thread::JoinHandle<Result<slot_gfx::EglLibs, slot_gfx::GfxError>>>,
    size: (u32, u32),
    paperplane: bool,
) -> Result<NativeSurface, String> {
    if let Some(handle) = egl_libs {
        match handle.join() {
            Ok(Ok(libs)) => {
                let surface = if paperplane {
                    // PaperPlane: mainline DRM/KMS on the HDMI connector.
                    NativeSurface::new_kms_hdmi(libs, size)
                } else {
                    NativeSurface::new_with_libs(libs)
                };
                return surface.map_err(|e| e.to_string());
            }
            Ok(Err(e)) => eprintln!("slot: host: egl libs: {e}"),
            Err(_) => eprintln!("slot: host: egl libs worker panicked"),
        }
    }
    if paperplane {
        NativeSurface::new_kms_hdmi(slot_gfx::EglLibs::load().map_err(|e| e.to_string())?, size)
            .map_err(|e| e.to_string())
    } else {
        NativeSurface::new().map_err(|e| e.to_string())
    }
}

/// `linkslot --host-restore` — clean stale state and bring the LCD back.
pub fn restore_host(args: &[String]) -> i32 {
    if let Some(pos) = args.iter().position(|a| a == "--root") {
        if let Some(root) = args.get(pos + 1) {
            std::env::set_var("SLOT_ROOT", root);
        }
    }
    if std::env::var_os("LINKDOCK_RUN_DIR").is_none() {
        std::env::set_var("LINKDOCK_RUN_DIR", slot::linkdock::linkdock_run_dir());
    }
    let paths = Paths::from_env();
    let mut dev = SystemDevice::new(paths.clone());
    let mut reporter = CliReporter::new(false);
    let code = session::leave(&mut dev, &paths, &mut reporter);
    eprintln!("slot: host-restore: leave exit={code}");
    code
}

// ---------------------------------------------------------------------------
// GPU presenter: two 1280x720 textures with cross-fade transitions
// ---------------------------------------------------------------------------

struct Fade {
    start: Instant,
    duration: Duration,
    from: Option<usize>,
}

/// Map a logical 1280x720 draw command into the physical presenter canvas.
fn scale_draw(draw: &Draw, s: f32) -> Draw {
    match *draw {
        Draw::Rect {
            x,
            y,
            w,
            h,
            colour,
        } => Draw::Rect {
            x: x * s,
            y: y * s,
            w: w * s,
            h: h * s,
            colour,
        },
        Draw::Tex {
            x,
            y,
            w,
            h,
            tex,
            alpha,
        } => Draw::Tex {
            x: x * s,
            y: y * s,
            w: w * s,
            h: h * s,
            tex,
            alpha,
        },
        Draw::Turned {
            x,
            y,
            w,
            h,
            tex,
            alpha,
            turn,
        } => Draw::Turned {
            x: x * s,
            y: y * s,
            w: w * s,
            h: h * s,
            tex,
            alpha,
            turn,
        },
        // Host scenes never emit the frontend-only Game/Glow/Shot variants;
        // keep them pass-through so future variants don't break the build.
        other => other,
    }
}

struct HostPresenter {
    comp: Compositor,
    tex: [TexId; 2],
    current: usize,
    fade: Option<Fade>,
    has_frame: bool,
    /// Physical/logical scale: 1.0 at 720p, 1.5 at 1080p.
    scale: f32,
    physical_w: u32,
    physical_h: u32,
}

impl HostPresenter {
    fn new(surface: &NativeSurface) -> Result<Self, String> {
        let window = surface.window_size();
        let scale = window.0 as f32 / HOST_W as f32;
        // The presenter's compositor canvas matches the physical fb0 so the
        // final blit is 1:1; logical 1280x720 draw lists are scaled below.
        let canvas = Canvas::new(window.0, window.1, Class::Wide);
        let mut comp = Compositor::new(surface, canvas).map_err(|e| e.to_string())?;
        let black = vec![0u8; (window.0 * window.1 * 4) as usize];
        let a = comp.create_texture(window.0, window.1, &black);
        let b = comp.create_texture(window.0, window.1, &black);
        Ok(HostPresenter {
            comp,
            tex: [a, b],
            current: 0,
            fade: None,
            has_frame: false,
            scale,
            physical_w: window.0,
            physical_h: window.1,
        })
    }

    fn scale(&self) -> f32 {
        self.scale
    }

    /// Upload a newly rendered RGBA frame (1280x720 @ 720p, 1920x1080 @
    /// 1080p) and start a transition from the previous frame.
    fn publish(&mut self, rgba: &[u8], duration: Duration) {
        let next = 1 - self.current;
        self.comp
            .update_texture(self.tex[next], self.physical_w, self.physical_h, rgba);
        let now = Instant::now();
        if !self.has_frame {
            self.has_frame = true;
            self.current = next;
            self.fade = Some(Fade {
                start: now,
                duration,
                from: None,
            });
            return;
        }
        let from = self.current;
        self.current = next;
        self.fade = if duration.is_zero() {
            None
        } else {
            Some(Fade {
                start: now,
                duration,
                from: Some(from),
            })
        };
    }

    fn animating(&self, now: Instant) -> bool {
        self.fade
            .as_ref()
            .is_some_and(|f| now.duration_since(f.start) < f.duration)
    }

    /// Upload an arbitrary RGBA layer into the presenter's GL texture table.
    fn upload_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> TexId {
        self.comp.create_texture(width, height, rgba)
    }

    fn update_rgba(&mut self, id: TexId, width: u32, height: u32, rgba: &[u8]) {
        self.comp.update_texture(id, width, height, rgba);
    }

    fn delete_rgba(&mut self, id: TexId) {
        self.comp.delete_texture(id);
    }

    fn current_tex(&self) -> TexId {
        self.tex[self.current]
    }

    fn cancel_fade(&mut self) {
        self.fade = None;
    }

    /// Draw a caller-composed layer list (used by the enter/exit transition
    /// scenes) through the presenter's own compositor.
    fn draw_scene(&mut self, surface: &mut NativeSurface, draws: &[Draw]) {
        let window = surface.window_size();
        let mapped: Vec<Draw> = draws
            .iter()
            .map(|draw| scale_draw(draw, self.scale))
            .collect();
        self.comp.begin_frame();
        self.comp.draw_list(&mapped);
        self.comp.end_frame(window);
    }

    fn draw(&mut self, surface: &mut NativeSurface) {
        let window = surface.window_size();
        let now = Instant::now();
        let (from, alpha) = match &self.fade {
            Some(f) => {
                let progress = if f.duration.is_zero() {
                    1.0
                } else {
                    (now.duration_since(f.start).as_secs_f32() / f.duration.as_secs_f32())
                        .clamp(0.0, 1.0)
                };
                (f.from, ease_out_cubic(progress))
            }
            None => (None, 1.0),
        };
        let pw = self.physical_w as f32;
        let ph = self.physical_h as f32;
        let full = Draw::Tex {
            x: 0.0,
            y: 0.0,
            w: pw,
            h: ph,
            tex: self.tex[self.current],
            alpha: 1.0,
        };
        self.comp.begin_frame();
        if let Some(old) = from {
            // New frame opaque underneath, old frame fading out on top gives
            // an exact (1-t)*old + t*new cross-fade over the whole screen.
            let old_draw = Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: pw,
                h: ph,
                tex: self.tex[old],
                alpha: 1.0 - alpha,
            };
            self.comp.draw_list(&[full, old_draw]);
        } else if alpha < 1.0 {
            let black = Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: pw,
                h: ph,
                colour: [0.0, 0.0, 0.0, 1.0],
            };
            let first = Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: pw,
                h: ph,
                tex: self.tex[self.current],
                alpha,
            };
            self.comp.draw_list(&[black, first]);
        } else {
            self.comp.draw_list(&[full]);
        }
        self.comp.end_frame(window);
        let done = self
            .fade
            .as_ref()
            .is_some_and(|f| now.duration_since(f.start) >= f.duration);
        if done {
            self.fade = None;
        }
    }
}

// ---------------------------------------------------------------------------
// GPU shelf-switch compositor layers (Focus Glide)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct ShelfCommonTex {
    shadow: TexId,
    glow: TexId,
    ring: TexId,
    dim: TexId,
    grad: TexId,
    fade: TexId,
    pill: TexId,
}

const SHELF_COVER_CACHE: usize = 16;
const SHELF_TITLE_CACHE: usize = 8;

#[derive(Default)]
struct ShelfFx {
    common: Option<ShelfCommonTex>,
    base: Option<(TexId, String)>,
    /// GPU cover/title caches with LRU eviction; a full 450 px cover is about
    /// 0.8 MB of VRAM, so an unbounded cache would exhaust H700 memory after
    /// flipping through a few platforms.
    covers: HashMap<String, (TexId, u64)>,
    titles: HashMap<String, (TexId, u32, u32, u64)>,
    dots: HashMap<usize, (TexId, u32, u32)>,
    tick: u64,
    warm_sig: String,
}

impl ShelfFx {
    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn evict_oldest_cover(&mut self, presenter: &mut HostPresenter) {
        if self.covers.len() < SHELF_COVER_CACHE {
            return;
        }
        if let Some(key) = self
            .covers
            .iter()
            .min_by_key(|(_, (_, tick))| *tick)
            .map(|(k, _)| k.clone())
        {
            if let Some((id, _)) = self.covers.remove(&key) {
                presenter.delete_rgba(id);
            }
        }
    }

    fn evict_oldest_title(&mut self, presenter: &mut HostPresenter) {
        if self.titles.len() < SHELF_TITLE_CACHE {
            return;
        }
        if let Some(key) = self
            .titles
            .iter()
            .min_by_key(|(_, (_, _, _, tick))| *tick)
            .map(|(k, _)| k.clone())
        {
            if let Some((id, _, _, _)) = self.titles.remove(&key) {
                presenter.delete_rgba(id);
            }
        }
    }
}

fn upload_layer(presenter: &mut HostPresenter, layer: &Layer) -> (TexId, u32, u32) {
    let id = presenter.upload_rgba(layer.pixel_width, layer.pixel_height, &layer.rgba);
    (id, layer.width, layer.height)
}

// ---------------------------------------------------------------------------
// GPU-composed M menu overlay (cached desktop base + small panel texture)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MenuFx {
    base: Option<TexId>,
    panel: Option<(TexId, u32, u32)>,
}

impl MenuFx {
    fn clear(&mut self, presenter: &mut HostPresenter) {
        if let Some(tex) = self.base.take() {
            presenter.delete_rgba(tex);
        }
        if let Some((tex, _, _)) = self.panel.take() {
            presenter.delete_rgba(tex);
        }
    }

    fn upload_base(&mut self, presenter: &mut HostPresenter, rgba: &[u8]) {
        let id = presenter.upload_rgba(presenter.physical_w, presenter.physical_h, rgba);
        if let Some(old) = self.base.replace(id) {
            presenter.delete_rgba(old);
        }
    }

    fn upload_panel(
        &mut self,
        presenter: &mut HostPresenter,
        layer: &slot_host::ui::render::MenuLayer,
    ) {
        if let Some((id, w, h)) = self.panel {
            if w == layer.pixel_w && h == layer.pixel_h {
                presenter.update_rgba(id, layer.pixel_w, layer.pixel_h, &layer.rgba);
                return;
            }
            presenter.delete_rgba(id);
            self.panel = None;
        }
        let id = presenter.upload_rgba(layer.pixel_w, layer.pixel_h, &layer.rgba);
        self.panel = Some((id, layer.pixel_w, layer.pixel_h));
    }
}

// ---------------------------------------------------------------------------
// GPU-composed detail page (cached base + small video-card layer)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct DetailFx {
    base: Option<(TexId, String)>,
    card: Option<(TexId, u32, u32)>,
}

impl DetailFx {
    fn clear(&mut self, presenter: &mut HostPresenter) {
        if let Some((tex, _)) = self.base.take() {
            presenter.delete_rgba(tex);
        }
        if let Some((tex, _, _)) = self.card.take() {
            presenter.delete_rgba(tex);
        }
    }

    fn upload_base(&mut self, presenter: &mut HostPresenter, rgba: &[u8], key: String) {
        let id = presenter.upload_rgba(presenter.physical_w, presenter.physical_h, rgba);
        if let Some((old, _)) = self.base.replace((id, key)) {
            presenter.delete_rgba(old);
        }
    }

    fn upload_card(
        &mut self,
        presenter: &mut HostPresenter,
        layer: &slot_host::ui::detail::DetailVideoLayer,
    ) {
        if let Some((id, w, h)) = self.card {
            if w == layer.pixel_w && h == layer.pixel_h {
                presenter.update_rgba(id, layer.pixel_w, layer.pixel_h, &layer.rgba);
                return;
            }
            presenter.delete_rgba(id);
            self.card = None;
        }
        let id = presenter.upload_rgba(layer.pixel_w, layer.pixel_h, &layer.rgba);
        self.card = Some((id, layer.pixel_w, layer.pixel_h));
    }
}

// ---------------------------------------------------------------------------
// GPU-composed compact grid (cached base + per-tile layers + footer strip)
// ---------------------------------------------------------------------------

struct GridTileTex {
    key: String,
    tex: TexId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pixel_w: u32,
    pixel_h: u32,
}

struct GridFooterTex {
    key: String,
    tex: TexId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pixel_w: u32,
    pixel_h: u32,
}

const GRID_XFER_MIN: Duration = Duration::from_millis(220);
const GRID_XFER_TAIL: Duration = Duration::from_millis(80);
const GRID_XFER_BUDGET: Duration = Duration::from_millis(9);

struct GridTransitionPanel {
    key: String,
    tex: TexId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pixel_w: u32,
    pixel_h: u32,
    bar_x: f32,
    bar_y: f32,
    bar_w: f32,
    bar_h: f32,
}

struct GridTransition {
    target_page: (usize, usize),
    pending: Vec<Option<GridTileTex>>,
    built: usize,
    started: Instant,
    ready_at: Option<Instant>,
    ready_from: f32,
    panel: Option<GridTransitionPanel>,
}

impl GridTransition {
    fn live_progress(&self, now: Instant) -> f32 {
        let total = self.pending.len().max(1) as f32;
        let actual = (self.built as f32 / total) * 0.95;
        let timed = (now.saturating_duration_since(self.started).as_secs_f32()
            / GRID_XFER_MIN.as_secs_f32())
        .clamp(0.0, 1.0)
            * 0.95;
        actual.max(timed).min(0.95)
    }

    fn progress(&self, now: Instant) -> f32 {
        let Some(ready_at) = self.ready_at else {
            return self.live_progress(now);
        };
        let finish = (ready_at + GRID_XFER_TAIL).max(self.started + GRID_XFER_MIN);
        let span = finish.saturating_duration_since(ready_at).as_secs_f32();
        let t = if span <= 0.0001 {
            1.0
        } else {
            (now.saturating_duration_since(ready_at).as_secs_f32() / span).clamp(0.0, 1.0)
        };
        let eased = 1.0 - (1.0 - t).powi(3);
        (self.ready_from + (1.0 - self.ready_from) * eased).clamp(0.0, 1.0)
    }
}

#[derive(Default)]
struct GridFx {
    base: Option<(TexId, String, u32, u32)>,
    page: Option<(usize, usize)>,
    tiles: Vec<GridTileTex>,
    footer: Option<GridFooterTex>,
    context_key: String,
    transition: Option<GridTransition>,
}

fn upload_tile(presenter: &mut HostPresenter, key: String, layer: GridTileLayer) -> GridTileTex {
    let tex = presenter.upload_rgba(layer.pixel_w, layer.pixel_h, &layer.rgba);
    GridTileTex {
        key,
        tex,
        x: layer.x,
        y: layer.y,
        w: layer.w,
        h: layer.h,
        pixel_w: layer.pixel_w,
        pixel_h: layer.pixel_h,
    }
}

fn refresh_tile_slot(
    slot: &mut Option<GridTileTex>,
    presenter: &mut HostPresenter,
    key: String,
    layer: GridTileLayer,
) {
    match slot {
        Some(old) if old.pixel_w == layer.pixel_w && old.pixel_h == layer.pixel_h => {
            presenter.update_rgba(old.tex, layer.pixel_w, layer.pixel_h, &layer.rgba);
            old.key = key;
            old.x = layer.x;
            old.y = layer.y;
            old.w = layer.w;
            old.h = layer.h;
        }
        Some(old) => {
            presenter.delete_rgba(old.tex);
            *slot = Some(upload_tile(presenter, key, layer));
        }
        None => {
            *slot = Some(upload_tile(presenter, key, layer));
        }
    }
}

impl GridFx {
    fn cancel_transition(&mut self, presenter: &mut HostPresenter) {
        let Some(mut tr) = self.transition.take() else {
            return;
        };
        for tile in tr.pending.drain(..).flatten() {
            presenter.delete_rgba(tile.tex);
        }
        if let Some(panel) = tr.panel.take() {
            presenter.delete_rgba(panel.tex);
        }
    }

    fn clear(&mut self, presenter: &mut HostPresenter) {
        self.cancel_transition(presenter);
        if let Some((tex, _, _, _)) = self.base.take() {
            presenter.delete_rgba(tex);
        }
        for tile in self.tiles.drain(..) {
            presenter.delete_rgba(tile.tex);
        }
        if let Some(footer) = self.footer.take() {
            presenter.delete_rgba(footer.tex);
        }
        self.page = None;
        self.context_key.clear();
    }

    fn is_transitioning(&self) -> bool {
        self.transition.is_some()
    }

    fn ensure_base(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        ctx: &RenderContext<'_>,
        base_key: &str,
    ) {
        let base_ok = self
            .base
            .as_ref()
            .is_some_and(|(_, key, pw, ph)| key == base_key && *pw == presenter.physical_w && *ph == presenter.physical_h);
        if base_ok {
            return;
        }
        let rgba = session.render_grid_base(ctx);
        let (pw, ph) = (presenter.physical_w, presenter.physical_h);
        let id = match self.base.take() {
            Some((old, _, old_w, old_h)) if old_w == pw && old_h == ph => {
                presenter.update_rgba(old, pw, ph, &rgba);
                old
            }
            Some((old, _, _, _)) => {
                presenter.delete_rgba(old);
                presenter.upload_rgba(pw, ph, &rgba)
            }
            None => presenter.upload_rgba(pw, ph, &rgba),
        };
        self.base = Some((id, base_key.to_string(), pw, ph));
    }

    fn ensure_footer(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        footer_key: &str,
    ) {
        let footer_ok = self
            .footer
            .as_ref()
            .is_some_and(|footer| footer.key == footer_key);
        if footer_ok {
            return;
        }
        let Some(layer) = session.render_grid_footer_layer() else {
            return;
        };
        let key = footer_key.to_string();
        match self.footer.take() {
            Some(mut old) if old.pixel_w == layer.pixel_w && old.pixel_h == layer.pixel_h => {
                presenter.update_rgba(old.tex, layer.pixel_w, layer.pixel_h, &layer.rgba);
                old.key = key;
                old.x = layer.x;
                old.y = layer.y;
                old.w = layer.w;
                old.h = layer.h;
                self.footer = Some(old);
            }
            Some(old) => {
                presenter.delete_rgba(old.tex);
                let tex = presenter.upload_rgba(layer.pixel_w, layer.pixel_h, &layer.rgba);
                self.footer = Some(GridFooterTex {
                    key,
                    tex,
                    x: layer.x,
                    y: layer.y,
                    w: layer.w,
                    h: layer.h,
                    pixel_w: layer.pixel_w,
                    pixel_h: layer.pixel_h,
                });
            }
            None => {
                let tex = presenter.upload_rgba(layer.pixel_w, layer.pixel_h, &layer.rgba);
                self.footer = Some(GridFooterTex {
                    key,
                    tex,
                    x: layer.x,
                    y: layer.y,
                    w: layer.w,
                    h: layer.h,
                    pixel_w: layer.pixel_w,
                    pixel_h: layer.pixel_h,
                });
            }
        }
    }

    fn sync_tiles(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        target_page: (usize, usize),
        count: usize,
    ) {
        if self.page != Some(target_page) || self.tiles.len() != count {
            for tile in self.tiles.drain(..) {
                presenter.delete_rgba(tile.tex);
            }
            self.page = Some(target_page);
        }
        for slot in 0..count {
            let idx = target_page.0 + slot;
            let Some(key) = session.grid_tile_key(idx) else {
                continue;
            };
            if slot < self.tiles.len() && self.tiles[slot].key == key {
                continue;
            }
            let Some(layer) = session.render_grid_tile_layer(idx) else {
                continue;
            };
            if slot < self.tiles.len() {
                let old = &mut self.tiles[slot];
                if old.pixel_w == layer.pixel_w && old.pixel_h == layer.pixel_h {
                    presenter.update_rgba(old.tex, layer.pixel_w, layer.pixel_h, &layer.rgba);
                    old.key = key;
                    old.x = layer.x;
                    old.y = layer.y;
                    old.w = layer.w;
                    old.h = layer.h;
                } else {
                    presenter.delete_rgba(old.tex);
                    *old = upload_tile(presenter, key, layer);
                }
            } else {
                self.tiles.push(upload_tile(presenter, key, layer));
            }
        }
    }

    fn start_transition(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        target_page: (usize, usize),
        count: usize,
    ) {
        self.cancel_transition(presenter);
        self.transition = Some(GridTransition {
            target_page,
            pending: (0..count).map(|_| None).collect(),
            built: 0,
            started: Instant::now(),
            ready_at: None,
            ready_from: 0.0,
            panel: None,
        });
        self.ensure_panel(presenter, session);
    }

    fn ensure_panel(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
    ) {
        if self.transition.is_none() {
            return;
        }
        let (page_no, pages) = session.grid_page_info();
        let key = format!("{page_no}/{pages}");
        let need = self
            .transition
            .as_ref()
            .and_then(|tr| tr.panel.as_ref())
            .is_none_or(|panel| panel.key != key);
        if !need {
            return;
        }
        let Some(layer) = session.render_grid_transition_layer(page_no, pages) else {
            return;
        };
        let Some(tr) = self.transition.as_mut() else {
            return;
        };
        let panel = match tr.panel.take() {
            Some(mut old) if old.pixel_w == layer.pixel_w && old.pixel_h == layer.pixel_h => {
                presenter.update_rgba(old.tex, layer.pixel_w, layer.pixel_h, &layer.rgba);
                old.key = key;
                old.x = layer.x;
                old.y = layer.y;
                old.w = layer.w;
                old.h = layer.h;
                old.bar_x = layer.bar_x;
                old.bar_y = layer.bar_y;
                old.bar_w = layer.bar_w;
                old.bar_h = layer.bar_h;
                old
            }
            Some(old) => {
                presenter.delete_rgba(old.tex);
                GridTransitionPanel {
                    key,
                    tex: presenter.upload_rgba(layer.pixel_w, layer.pixel_h, &layer.rgba),
                    x: layer.x,
                    y: layer.y,
                    w: layer.w,
                    h: layer.h,
                    pixel_w: layer.pixel_w,
                    pixel_h: layer.pixel_h,
                    bar_x: layer.bar_x,
                    bar_y: layer.bar_y,
                    bar_w: layer.bar_w,
                    bar_h: layer.bar_h,
                }
            }
            None => GridTransitionPanel {
                key,
                tex: presenter.upload_rgba(layer.pixel_w, layer.pixel_h, &layer.rgba),
                x: layer.x,
                y: layer.y,
                w: layer.w,
                h: layer.h,
                pixel_w: layer.pixel_w,
                pixel_h: layer.pixel_h,
                bar_x: layer.bar_x,
                bar_y: layer.bar_y,
                bar_w: layer.bar_w,
                bar_h: layer.bar_h,
            },
        };
        tr.panel = Some(panel);
    }

    fn step_transition(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        target_page: (usize, usize),
        count: usize,
        footer_key: &str,
        context_key: &str,
    ) {
        let now = Instant::now();
        let budget_start = Instant::now();
        loop {
            let next = {
                let Some(tr) = self.transition.as_ref() else {
                    return;
                };
                let mut found = None;
                for slot in 0..count {
                    let idx = target_page.0 + slot;
                    let Some(key) = session.grid_tile_key(idx) else {
                        continue;
                    };
                    let ok = tr
                        .pending
                        .get(slot)
                        .and_then(|tile| tile.as_ref())
                        .is_some_and(|tile| tile.key == key);
                    if !ok {
                        found = Some((slot, idx, key));
                        break;
                    }
                }
                found
            };
            let Some((slot, idx, key)) = next else {
                break;
            };
            let Some(layer) = session.render_grid_tile_layer(idx) else {
                break;
            };
            if let Some(tr) = self.transition.as_mut() {
                refresh_tile_slot(&mut tr.pending[slot], presenter, key, layer);
            }
            if budget_start.elapsed() >= GRID_XFER_BUDGET {
                break;
            }
        }

        let mut built = 0usize;
        if let Some(tr) = self.transition.as_ref() {
            for slot in 0..count {
                let idx = target_page.0 + slot;
                let Some(key) = session.grid_tile_key(idx) else {
                    continue;
                };
                if tr
                    .pending
                    .get(slot)
                    .and_then(|tile| tile.as_ref())
                    .is_some_and(|tile| tile.key == key)
                {
                    built += 1;
                }
            }
        } else {
            return;
        }
        let Some(tr) = self.transition.as_mut() else {
            return;
        };
        tr.built = built;
        if built >= count {
            let elapsed = now.saturating_duration_since(tr.started);
            if tr.ready_at.is_none() {
                let from = if elapsed < Duration::from_millis(45) {
                    (elapsed.as_secs_f32() / GRID_XFER_MIN.as_secs_f32()).clamp(0.0, 1.0) * 0.95
                } else {
                    tr.live_progress(now)
                };
                tr.ready_from = from.min(0.95);
                tr.ready_at = Some(now);
            }
            let ready_at = tr.ready_at.unwrap_or(now);
            let finish = (ready_at + GRID_XFER_TAIL).max(tr.started + GRID_XFER_MIN);
            if now >= finish {
                self.finish_transition(presenter, session, footer_key, context_key);
            }
        } else {
            tr.ready_at = None;
            tr.ready_from = 0.0;
        }
    }

    fn finish_transition(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        footer_key: &str,
        context_key: &str,
    ) {
        let Some(mut tr) = self.transition.take() else {
            return;
        };
        for tile in self.tiles.drain(..) {
            presenter.delete_rgba(tile.tex);
        }
        self.tiles = tr.pending.drain(..).flatten().collect();
        if let Some(panel) = tr.panel.take() {
            presenter.delete_rgba(panel.tex);
        }
        self.page = Some(tr.target_page);
        self.context_key = context_key.to_string();
        self.ensure_footer(presenter, session, footer_key);
    }

    /// Refresh only the layers whose key changed. Same-page moves stay fully
    /// incremental (old/new selected tile + footer strip). A page or context
    /// change enters a short host-style transition: the old page stays dimmed
    /// behind a progress card while the next page's tiles are built a few at a
    /// time within a small per-frame budget (never blocking on all 18 at once).
    fn update(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        ctx: &RenderContext<'_>,
        base_key: &str,
        footer_key: &str,
    ) -> bool {
        let target_page = session.grid_page_range();
        let count = target_page.1.saturating_sub(target_page.0);
        if count == 0 {
            self.cancel_transition(presenter);
            return false;
        }
        let context_key = format!(
            "{}|{}|{}",
            session.platform().action_name(),
            session.sort_mode().label(),
            session.shelf_game_count()
        );
        self.ensure_base(presenter, session, ctx, base_key);

        if let Some(tr) = self.transition.as_ref() {
            if tr.target_page != target_page || tr.pending.len() != count {
                self.cancel_transition(presenter);
            }
        }
        let page_changed = self.page != Some(target_page) || self.tiles.len() != count;
        let context_changed = self.context_key != context_key;
        if self.transition.is_none() {
            if page_changed || context_changed || self.tiles.is_empty() {
                self.start_transition(presenter, session, target_page, count);
            } else {
                self.sync_tiles(presenter, session, target_page, count);
                self.ensure_footer(presenter, session, footer_key);
                self.context_key = context_key;
                return self.base.is_some() && self.tiles.len() == count && self.footer.is_some();
            }
        }
        self.ensure_panel(presenter, session);
        self.step_transition(presenter, session, target_page, count, footer_key, &context_key);
        self.base.is_some()
    }

    fn draws(&self) -> Vec<Draw> {
        let mut out = Vec::with_capacity(6 + self.tiles.len());
        if let Some((tex, _, _, _)) = self.base {
            out.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: HOST_W as f32,
                h: HOST_H as f32,
                tex,
                alpha: 1.0,
            });
        }
        for tile in &self.tiles {
            out.push(Draw::Tex {
                x: tile.x,
                y: tile.y,
                w: tile.w,
                h: tile.h,
                tex: tile.tex,
                alpha: 1.0,
            });
        }
        if let Some(footer) = self.footer.as_ref() {
            out.push(Draw::Tex {
                x: footer.x,
                y: footer.y,
                w: footer.w,
                h: footer.h,
                tex: footer.tex,
                alpha: 1.0,
            });
        }
        if let Some(tr) = self.transition.as_ref() {
            let has_old = !self.tiles.is_empty();
            out.push(Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: HOST_W as f32,
                h: HOST_H as f32,
                colour: [
                    4.0 / 255.0,
                    7.0 / 255.0,
                    12.0 / 255.0,
                    if has_old { 0.62 } else { 0.48 },
                ],
            });
            if let Some(panel) = tr.panel.as_ref() {
                out.push(Draw::Tex {
                    x: panel.x,
                    y: panel.y,
                    w: panel.w,
                    h: panel.h,
                    tex: panel.tex,
                    alpha: 1.0,
                });
                let p = tr.progress(Instant::now());
                if p > 0.001 {
                    let inset = 1.0f32;
                    let inner_x = panel.bar_x + inset;
                    let inner_y = panel.bar_y + inset;
                    let inner_w = (panel.bar_w - inset * 2.0).max(0.0);
                    let inner_h = (panel.bar_h - inset * 2.0).max(1.0);
                    let fw = (inner_w * p).clamp(0.0, inner_w);
                    out.push(Draw::Rect {
                        x: inner_x,
                        y: inner_y,
                        w: fw,
                        h: inner_h,
                        colour: [53.0 / 255.0, 208.0 / 255.0, 224.0 / 255.0, 1.0],
                    });
                    if p < 0.999 {
                        let hx = (inner_x + fw).clamp(inner_x + 1.5, inner_x + inner_w - 1.5);
                        out.push(Draw::Rect {
                            x: hx - 6.0,
                            y: inner_y - 4.0,
                            w: 12.0,
                            h: inner_h + 8.0,
                            colour: [53.0 / 255.0, 208.0 / 255.0, 224.0 / 255.0, 0.24],
                        });
                        out.push(Draw::Rect {
                            x: hx - 1.5,
                            y: inner_y - 2.0,
                            w: 3.0,
                            h: inner_h + 4.0,
                            colour: [156.0 / 255.0, 234.0 / 255.0, 242.0 / 255.0, 0.98],
                        });
                    }
                }
            }
        }
        out
    }
}

impl ShelfFx {
    fn ensure_common(&mut self, presenter: &mut HostPresenter) -> ShelfCommonTex {
        if let Some(common) = self.common {
            return common;
        }
        let assets = shelf_anim::build_common_assets(presenter.scale());
        let upload = |presenter: &mut HostPresenter, layer: &Layer| {
            presenter.upload_rgba(layer.pixel_width, layer.pixel_height, &layer.rgba)
        };
        let common = ShelfCommonTex {
            shadow: upload(presenter, &assets.shadow),
            glow: upload(presenter, &assets.glow),
            ring: upload(presenter, &assets.ring),
            dim: upload(presenter, &assets.dim),
            grad: upload(presenter, &assets.grad),
            fade: upload(presenter, &assets.fade),
            pill: upload(presenter, &assets.pill),
        };
        self.common = Some(common);
        common
    }

    fn cover_tex(&mut self, presenter: &mut HostPresenter, session: &mut HostSession, idx: usize) -> Option<TexId> {
        let key = session.shelf_game_key(idx)?;
        let tick = self.next_tick();
        if let Some((id, stamp)) = self.covers.get_mut(&key) {
            *stamp = tick;
            return Some(*id);
        }
        self.evict_oldest_cover(presenter);
        let layer = session.shelf_cover_layer(idx)?;
        let id = presenter.upload_rgba(layer.pixel_width, layer.pixel_height, &layer.rgba);
        self.covers.insert(key, (id, tick));
        Some(id)
    }

    fn title_tex(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        idx: usize,
        now_secs: u64,
    ) -> Option<(TexId, u32, u32)> {
        let key = session.shelf_title_key(idx, now_secs)?;
        let tick = self.next_tick();
        if let Some((id, w, h, stamp)) = self.titles.get_mut(&key) {
            *stamp = tick;
            return Some((*id, *w, *h));
        }
        self.evict_oldest_title(presenter);
        let layer = session.shelf_title_layer(idx, now_secs)?;
        let id = presenter.upload_rgba(
            layer.layer.pixel_width,
            layer.layer.pixel_height,
            &layer.layer.rgba,
        );
        let hit = (id, layer.layer.width, layer.layer.height);
        self.titles.insert(key, (id, hit.1, hit.2, tick));
        Some(hit)
    }

    fn dots_tex(&mut self, presenter: &mut HostPresenter, count: usize) -> (TexId, u32, u32) {
        if let Some(hit) = self.dots.get(&count) {
            return *hit;
        }
        let layer = shelf_anim::build_pager_dots_layer(count, presenter.scale());
        let hit = upload_layer(presenter, &layer);
        self.dots.insert(count, hit);
        hit
    }

    fn ensure_base(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        host: &ActiveHostSession,
        external_power: bool,
        now_secs: u64,
    ) -> TexId {
        let key = format!(
            "{}|{}|{}|{}|{}|{}",
            host.target,
            session.platform().action_name(),
            now_secs / 60,
            external_power,
            host.host_output.1,
            session.shelf_game_count()
        );
        if let Some((id, current)) = self.base.as_ref() {
            if *current == key {
                return *id;
            }
        }
        let ctx = RenderContext {
            now_secs,
            target: host.target,
            external_power,
            output_height: host.host_output.1,
            input_connected: true,
        };
        let rgba = session.render_shelf_base(&ctx);
        let pw = presenter.physical_w;
        let ph = presenter.physical_h;
        let id = if let Some((id, _)) = self.base.as_ref() {
            let id = *id;
            presenter.update_rgba(id, pw, ph, &rgba);
            id
        } else {
            presenter.upload_rgba(pw, ph, &rgba)
        };
        self.base = Some((id, key));
        id
    }

    /// Warm shared layers and nearby cover textures while the desktop is idle
    /// so the first right/left press does not have to decode or copy 450 px
    /// cover buffers inside the animation frame.
    fn warm_covers(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        now_secs: u64,
    ) {
        let total = session.shelf_game_count();
        if total == 0 {
            return;
        }
        // Skip the hash probes/string formatting on every 8 ms idle tick; only
        // re-warm when selection, tab, clock minute or library size changes.
        let sig = format!(
            "{}|{}|{}|{}",
            session.selected_index(),
            session.platform().action_name(),
            now_secs / 60,
            total
        );
        if self.warm_sig == sig {
            return;
        }
        self.ensure_common(presenter);
        let selected = session.selected_index().min(total - 1);
        let lo = selected.saturating_sub(1);
        let hi = (selected + 6).min(total - 1);
        for idx in lo..=hi {
            let _ = self.cover_tex(presenter, session, idx);
        }
        let _ = self.title_tex(presenter, session, selected, now_secs);
        for idx in [selected.saturating_sub(1), (selected + 1).min(total - 1)] {
            let _ = self.title_tex(presenter, session, idx, now_secs);
        }
        self.warm_sig = sig;
    }

    fn compose(
        &mut self,
        presenter: &mut HostPresenter,
        session: &mut HostSession,
        frame: &shelf_anim::ShelfAnimFrame,
        host: &ActiveHostSession,
        external_power: bool,
        now_secs: u64,
    ) -> Vec<Draw> {
        let common = self.ensure_common(presenter);
        let base_tex = self.ensure_base(presenter, session, host, external_power, now_secs);
        let mut cover_ids = Vec::with_capacity(frame.tiles.len());
        for tile in &frame.tiles {
            cover_ids.push(self.cover_tex(presenter, session, tile.idx));
        }
        let info_tex = frame.info.as_ref().map(|info| {
            (
                self.title_tex(presenter, session, info.old_sel, now_secs),
                self.title_tex(presenter, session, info.new_sel, now_secs),
            )
        });
        let dots = frame
            .pager
            .as_ref()
            .map(|pager| self.dots_tex(presenter, pager.count));

        let mut draws = Vec::with_capacity(frame.tiles.len() * 6 + 8);
        draws.push(Draw::Tex {
            x: 0.0,
            y: 0.0,
            w: HOST_W as f32,
            h: HOST_H as f32,
            tex: base_tex,
            alpha: 1.0,
        });

        let ga = frame.alpha.clamp(0.0, 1.0);
        for (tile, cover) in frame.tiles.iter().zip(cover_ids.into_iter()) {
            let s = tile.size / 304.0;
            let x = tile.x + frame.shift_x;
            let y = tile.y;
            let focus = tile.focus.clamp(0.0, 1.0);
            let px = x - shelf_anim::CARD_FX_PAD * s;
            let py = y - shelf_anim::CARD_FX_PAD * s;
            let pw = shelf_anim::CARD_FX_SIZE * s;
            // Soft shadow (neighbour + selected share one baked texture).
            let shadow_a = ((0.5 + 0.5 * focus) * ga).clamp(0.0, 1.0);
            if shadow_a > 0.002 {
                draws.push(Draw::Tex {
                    x: px,
                    y: py,
                    w: pw,
                    h: pw,
                    tex: common.shadow,
                    alpha: shadow_a,
                });
            }
            // Cyan glow: baked at max pulse 44, scaled 26→44 on landing.
            let glow_a = (focus * (26.0 / 44.0 + (18.0 / 44.0) * tile.pulse) * ga).clamp(0.0, 1.0);
            if glow_a > 0.002 {
                draws.push(Draw::Tex {
                    x: px,
                    y: py,
                    w: pw,
                    h: pw,
                    tex: common.glow,
                    alpha: glow_a,
                });
            }
            if let Some(tex) = cover {
                draws.push(Draw::Tex {
                    x,
                    y,
                    w: tile.size,
                    h: tile.size,
                    tex,
                    alpha: ga,
                });
            }
            draws.push(Draw::Tex {
                x,
                y,
                w: tile.size,
                h: tile.size,
                tex: common.grad,
                alpha: ga,
            });
            let dim_a = ((1.0 - focus) * ga).clamp(0.0, 1.0);
            if dim_a > 0.002 {
                draws.push(Draw::Tex {
                    x,
                    y,
                    w: tile.size,
                    h: tile.size,
                    tex: common.dim,
                    alpha: dim_a,
                });
            }
            let ring_a = (tile.ring * ga).clamp(0.0, 1.0);
            if ring_a > 0.002 {
                draws.push(Draw::Tex {
                    x: x - 3.0 * s,
                    y: y - 3.0 * s,
                    w: 310.0 * s,
                    h: 310.0 * s,
                    tex: common.ring,
                    alpha: ring_a,
                });
            }
        }

        // Right-edge shelf fade above the cards, below title/pager (matches CPU).
        draws.push(Draw::Tex {
            x: 1130.0,
            y: 170.0,
            w: 150.0,
            h: 362.0,
            tex: common.fade,
            alpha: 1.0,
        });

        if let (Some(info), Some((old_tex, new_tex))) = (frame.info.as_ref(), info_tex) {
            if let Some((tex, tw, th)) = old_tex {
                let alpha = (info.old_alpha * ga).clamp(0.0, 1.0);
                if alpha > 0.002 {
                    draws.push(Draw::Tex {
                        x: shelf_anim::TITLE_ORIGIN_X + info.old_dx + frame.shift_x,
                        y: shelf_anim::TITLE_ORIGIN_Y,
                        w: tw as f32,
                        h: th as f32,
                        tex,
                        alpha,
                    });
                }
            }
            if let Some((tex, tw, th)) = new_tex {
                let alpha = (info.new_alpha * ga).clamp(0.0, 1.0);
                if alpha > 0.002 {
                    draws.push(Draw::Tex {
                        x: shelf_anim::TITLE_ORIGIN_X + info.new_dx + frame.shift_x,
                        y: shelf_anim::TITLE_ORIGIN_Y,
                        w: tw as f32,
                        h: th as f32,
                        tex,
                        alpha,
                    });
                }
            }
        }

        if let (Some(pager), Some((dots_tex, dw, dh))) = (frame.pager.as_ref(), dots) {
            let alpha = (pager.alpha * ga).clamp(0.0, 1.0);
            if alpha > 0.002 {
                draws.push(Draw::Tex {
                    x: pager.origin_x + frame.shift_x,
                    y: pager.y - 3.5,
                    w: dw as f32,
                    h: dh as f32,
                    tex: dots_tex,
                    alpha,
                });
            }
            draws.push(Draw::Tex {
                x: pager.active_x - pager.active_w / 2.0 + frame.shift_x,
                y: pager.y - 3.5,
                w: pager.active_w,
                h: 7.0,
                tex: common.pill,
                alpha,
            });
        }

        draws
    }
}

// ---------------------------------------------------------------------------
// Pacer for the in-process game loop
// ---------------------------------------------------------------------------

struct Pacer {
    last_return: Option<Instant>,
    period: Duration,
    work: Duration,
    works: [Duration; 32],
    next: usize,
}

impl Pacer {
    fn new() -> Self {
        Pacer {
            last_return: None,
            period: Duration::from_micros(16_760),
            work: Duration::from_millis(4),
            works: [Duration::from_millis(4); 32],
            next: 0,
        }
    }

    fn reset(&mut self) {
        self.last_return = None;
        self.work = Duration::from_millis(4);
        self.works = [Duration::from_millis(4); 32];
        self.next = 0;
    }

    fn wait(&self) {
        let Some(last) = self.last_return else {
            return;
        };
        let delay = self.period.saturating_sub(self.work + MARGIN);
        if let Some(left) = (last + delay).checked_duration_since(Instant::now()) {
            std::thread::sleep(left);
        }
    }

    fn swapped(&mut self, work: Duration, blocked: bool) {
        let now = Instant::now();
        if let Some(last) = self.last_return {
            let seen = now - last;
            if blocked && seen > Duration::from_millis(12) && seen < Duration::from_millis(22) {
                self.period = self.period.mul_f64(0.95) + seen.mul_f64(0.05);
            }
        }
        self.works[self.next] = work;
        self.next = (self.next + 1) % self.works.len();
        self.work = self.works.iter().copied().max().unwrap_or(work);
        self.last_return = Some(now);
    }
}

/// Optional host-mode FPS badge, drawn after the frontend frame on the default
/// framebuffer so it stays out of the compositor FBO, screenshots, and the
/// exit-transition snapshot.
struct HostFpsOverlay {
    show: bool,
    visible: bool,
    shown: Option<String>,
    meter: HostFpsMeter,
    pill_tex: Option<TexId>,
    pill_size: (u32, u32),
    text_tex: Option<TexId>,
    text_size: (u32, u32),
}

impl HostFpsOverlay {
    fn new(show: bool) -> Self {
        HostFpsOverlay {
            show,
            visible: false,
            shown: None,
            meter: HostFpsMeter::default(),
            pill_tex: None,
            pill_size: (0, 0),
            text_tex: None,
            text_size: (0, 0),
        }
    }

    /// Hide the badge and forget the frame-rate baseline (pause, quick menu,
    /// new launch).  The cached textures stay wrapped in the compositor for the
    /// next measurement instead of being recreated every time a game pauses.
    fn reset(&mut self) {
        self.meter.reset();
        self.visible = false;
        self.shown = None;
    }

    fn update(&mut self, compositor: &mut Compositor, now: Instant, published: u64, playing: bool) {
        if !self.show {
            return;
        }
        if !playing {
            self.reset();
            return;
        }
        let Some(fps) = self.meter.sample(now, published) else {
            return;
        };
        let text = slot::host_fps::label(fps);
        if self.shown.as_deref() == Some(text.as_str()) {
            self.visible = true;
            return;
        }
        self.set_text(compositor, &text);
    }

    fn set_text(&mut self, compositor: &mut Compositor, text: &str) {
        let ink = slot_ui::sync_overlay::line_face_coloured(text, 140.0, 15.0, [242, 247, 252]);
        if ink.w == 0 || ink.h == 0 {
            self.visible = false;
            self.shown = None;
            return;
        }
        let w = ink.w + 22;
        let h = 28;
        let pill =
            slot_ui::switch_style::rounded_face(w, h, 10.0, [8, 12, 18, 190], Some([255, 255, 255, 36]));
        match self.pill_tex {
            Some(id) => compositor.update_texture(id, pill.w, pill.h, &pill.rgba),
            None => {
                self.pill_tex = Some(compositor.create_texture(pill.w, pill.h, &pill.rgba));
            }
        }
        self.pill_size = (pill.w, pill.h);
        match self.text_tex {
            Some(id) => compositor.update_texture(id, ink.w, ink.h, &ink.rgba),
            None => {
                self.text_tex = Some(compositor.create_texture(ink.w, ink.h, &ink.rgba));
            }
        }
        self.text_size = (ink.w, ink.h);
        self.shown = Some(text.to_string());
        self.visible = true;
    }

    fn draw(&self, compositor: &mut Compositor, window: (u32, u32)) {
        if !self.show || !self.visible {
            return;
        }
        let (Some(pill), Some(text)) = (self.pill_tex, self.text_tex) else {
            return;
        };
        let (pw, ph) = (self.pill_size.0 as f32, self.pill_size.1 as f32);
        let (tw, th) = (self.text_size.0 as f32, self.text_size.1 as f32);
        let x = slot_ui::out_w() as f32 - pw - 12.0;
        let y = 12.0;
        let draws = [
            Draw::Tex {
                x,
                y,
                w: pw,
                h: ph,
                tex: pill,
                alpha: 1.0,
            },
            Draw::Tex {
                x: x + (pw - tw) / 2.0,
                y: y + (ph - th) / 2.0,
                w: tw,
                h: th,
                tex: text,
                alpha: 1.0,
            },
        ];
        compositor.draw_overlay(window, &draws);
    }
}

struct GameState {
    frontend: Frontend,
    compositor: Compositor,
    fps_overlay: HostFpsOverlay,
    started: bool,
    began: Instant,
    pacer: Pacer,
    anim: GameAnim,
    /// GPU layers for the launch/exit transitions (uploaded on each launch).
    tex: Option<TransitionTex>,
    /// Desktop texture captured before entering the launch card.
    shelf_tex: Option<TexId>,
    /// Cover rect of the game on the desktop before launch (for the lift).
    shelf_rect: [f32; 4],
    /// Last clean playing frame (720x480 RGBA) kept for the exit freeze.
    last_clean_frame: Option<Vec<u8>>,
    /// Desktop cover rect the exit cover flies back to.
    exit_target: [f32; 4],
}

#[derive(Debug, Clone, Copy)]
enum GameAnim {
    /// 主机启动过渡。`primed` 为假表示还没画出第一帧：这一帧只画已经
    /// 就位的启动卡/进度条，不推进核心，避免打开核心阻塞首帧。
    Entering { started: Instant, primed: bool },
    Revealing { started: Instant },
    Playing,
    Exiting { started: Instant, cancel: bool },
}

struct TransitionTex {
    card: TexId,
    cover: TexId,
    progress_tip: (TexId, f32, f32),
    sheen: TexId,
    spinner: TexId,
    band: TexId,
    vignette: TexId,
    pulse: TexId,
    pill_return: (TexId, f32, f32),
    pill_home: (TexId, f32, f32),
    pill_cancel: (TexId, f32, f32),
    reveal_title: (TexId, f32, f32),
    reveal_sub: (TexId, f32, f32),
    percent: Vec<(TexId, f32, f32)>,
    game: Option<TexId>,
    game_size: (u32, u32),
}

impl TransitionTex {
    fn upload(
        presenter: &mut HostPresenter,
        assets: HostTransitionAssets,
        game_size: (u32, u32),
    ) -> Self {
        let upload = |presenter: &mut HostPresenter, layer: &Layer| {
            let id = presenter.upload_rgba(layer.pixel_width, layer.pixel_height, &layer.rgba);
            (id, layer.width as f32, layer.height as f32)
        };
        let upload_tex = |presenter: &mut HostPresenter, layer: &Layer| {
            presenter.upload_rgba(layer.pixel_width, layer.pixel_height, &layer.rgba)
        };
        let card = presenter.upload_rgba(presenter.physical_w, presenter.physical_h, &assets.card);
        let cover = upload_tex(presenter, &assets.cover);
        let progress_tip = upload(presenter, &assets.progress_tip);
        let sheen = upload_tex(presenter, &assets.sheen);
        let spinner = upload_tex(presenter, &assets.spinner);
        let band = upload_tex(presenter, &assets.band);
        let vignette = upload_tex(presenter, &assets.vignette);
        let pulse = upload_tex(presenter, &assets.pulse);
        let pill_return = upload(presenter, &assets.pill_return);
        let pill_home = upload(presenter, &assets.pill_home);
        let pill_cancel = upload(presenter, &assets.pill_cancel);
        let reveal_title = upload(presenter, &assets.reveal_title);
        let reveal_sub = upload(presenter, &assets.reveal_sub);
        let percent = assets
            .percent
            .iter()
            .map(|layer| upload(presenter, layer))
            .collect();
        TransitionTex {
            card,
            cover,
            progress_tip,
            sheen,
            spinner,
            band,
            vignette,
            pulse,
            pill_return,
            pill_home,
            pill_cancel,
            reveal_title,
            reveal_sub,
            percent,
            game: None,
            game_size,
        }
    }

    fn release(self, presenter: &mut HostPresenter) {
        presenter.delete_rgba(self.card);
        presenter.delete_rgba(self.cover);
        presenter.delete_rgba(self.progress_tip.0);
        presenter.delete_rgba(self.sheen);
        presenter.delete_rgba(self.spinner);
        presenter.delete_rgba(self.band);
        presenter.delete_rgba(self.vignette);
        presenter.delete_rgba(self.pulse);
        presenter.delete_rgba(self.pill_return.0);
        presenter.delete_rgba(self.pill_home.0);
        presenter.delete_rgba(self.pill_cancel.0);
        presenter.delete_rgba(self.reveal_title.0);
        presenter.delete_rgba(self.reveal_sub.0);
        for (id, _, _) in &self.percent {
            presenter.delete_rgba(*id);
        }
        if let Some(game) = self.game {
            presenter.delete_rgba(game);
        }
    }
}

struct EmptyInput;

impl InputSource for EmptyInput {
    fn poll(&mut self, _now: u64) -> Vec<RawEvent> {
        Vec::new()
    }
}

/// Wraps the controller input while the launch card is up so linkDock can
/// see a B press (cancel) without stealing events from linkSlot.
struct HostInput<'a> {
    inner: &'a mut DeviceInput,
    cancel_b: bool,
}

impl InputSource for HostInput<'_> {
    fn poll(&mut self, now: u64) -> Vec<RawEvent> {
        let events = self.inner.poll_events(now);
        let mut out = Vec::with_capacity(events.len());
        for event in events {
            if let SourceEvent::Event(e) = event {
                if matches!(e.event, RawEvent::Down(Btn::B)) {
                    self.cancel_b = true;
                }
                out.push(e.event);
            }
        }
        out
    }

    fn poll_events(&mut self, now: u64) -> Vec<SourceEvent> {
        let events = self.inner.poll_events(now);
        for event in &events {
            if let SourceEvent::Event(e) = event {
                if matches!(e.event, RawEvent::Down(Btn::B)) {
                    self.cancel_b = true;
                }
            }
        }
        events
    }

    fn source_info(&self, source: &SourceId) -> Option<SourceInfo> {
        self.inner.source_info(source)
    }

    fn known_sources(&self) -> Vec<SourceInfo> {
        self.inner.known_sources()
    }
}

fn set_desktop_cpu(frontend: &mut Frontend) {
    // TV desktop only renders on input/animations, so stay in the Performance
    // tier (1008-1200 MHz, ondemand/schedutil) instead of pinning the top
    // 1512 MHz OPP.  The initial desktop policy is installed by slot-host's
    // snapshotting CPU boost before this Frontend exists.
    frontend.set_cpu_performance(slot_store::CpuPerformanceMode::Performance);
    eprintln!("slot: host: CPU performance -> Performance (desktop)");
}

fn sync_game_cpu(frontend: &mut Frontend, last: &mut Option<slot_store::CpuPerformanceMode>) {
    // Follow linkSlot's resolved setting (game override > platform default >
    // core default) instead of forcing Max.  The in-game menu updates
    // App's CPU tier hot, so re-sync each frame to catch overrides and core
    // switches while the host loop owns the CPU policy.
    let Some(mode) = frontend.app().performance_mode() else {
        return;
    };
    if *last == Some(mode) {
        return;
    }
    *last = Some(mode);
    frontend.set_cpu_performance(mode);
    eprintln!(
        "slot: host game: CPU performance -> {} (configured)",
        mode.as_str()
    );
}

fn boot_game(root: &Path, surface: &NativeSurface, show_fps: bool) -> Result<GameState, String> {
    // Route linkSlot's audio sink to the H700 HDMI card and draw its UI in the
    // normal 720x480 wide canvas, stretched to fill the 1280x720 TV window.
    std::env::set_var(slot::audio::HDMI_ENV, "1");
    slot_ui::set_canvas(Canvas::WIDE);
    let platform = DevicePlatform::new(root.to_path_buf());
    eprintln!("slot: host game: {}", platform.report());
    slot::boot_time::mark("host game platform");
    let sink = slot::audio::deferred_opened_sink();
    let mut frontend = Frontend::boot_with(Box::new(platform), sink);
    slot::boot_time::mark("host game frontend");
    frontend.prebake_boot_faces();
    let window = surface.window_size();
    let mut compositor = Compositor::new(surface, Canvas::WIDE).map_err(|e| e.to_string())?;
    compositor.set_fill_window(true);
    frontend.upload_boot_faces(&mut compositor);
    frontend.upload_bezel(&mut compositor, window);
    frontend.drive_emulator();
    slot::boot_time::mark("host game ready");
    Ok(GameState {
        frontend,
        compositor,
        fps_overlay: HostFpsOverlay::new(show_fps),
        started: false,
        began: Instant::now(),
        pacer: Pacer::new(),
        anim: GameAnim::Playing,
        tex: None,
        shelf_tex: None,
        shelf_rect: [64.0, 199.0, 304.0, 304.0],
        last_clean_frame: None,
        exit_target: [64.0, 199.0, 304.0, 304.0],
    })
}

// ---------------------------------------------------------------------------
// Host-style launch / exit transition scenes (GPU layers, 60 Hz)
// ---------------------------------------------------------------------------

fn smooth01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rect(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ]
}

fn push_full(draws: &mut Vec<Draw>, tex: TexId, alpha: f32) {
    if alpha <= 0.001 {
        return;
    }
    draws.push(Draw::Tex {
        x: 0.0,
        y: 0.0,
        w: HOST_W as f32,
        h: HOST_H as f32,
        tex,
        alpha,
    });
}

fn push_dim(draws: &mut Vec<Draw>, colour: [f32; 4]) {
    draws.push(Draw::Rect {
        x: 0.0,
        y: 0.0,
        w: HOST_W as f32,
        h: HOST_H as f32,
        colour,
    });
}

fn push_cover(draws: &mut Vec<Draw>, tex: TexId, rect: [f32; 4], alpha: f32) {
    if alpha <= 0.001 || rect[2] <= 0.0 {
        return;
    }
    let scale = rect[2] / COVER_SIZE;
    let pad = COVER_PAD * scale;
    draws.push(Draw::Tex {
        x: rect[0] - pad,
        y: rect[1] - pad,
        w: rect[2] + pad * 2.0,
        h: rect[3] + pad * 2.0,
        tex,
        alpha,
    });
}

fn push_pill(draws: &mut Vec<Draw>, pill: (TexId, f32, f32), y: f32, alpha: f32) {
    let (tex, w, h) = pill;
    if alpha <= 0.001 {
        return;
    }
    draws.push(Draw::Tex {
        x: (HOST_W as f32 - w) * 0.5,
        y,
        w,
        h,
        tex,
        alpha,
    });
}

fn push_pulse(draws: &mut Vec<Draw>, tex: TexId, target: [f32; 4], alpha: f32) {
    if alpha <= 0.001 || target[2] <= 0.0 {
        return;
    }
    let scale = target[2] / COVER_SIZE;
    let pad = PULSE_PAD * scale;
    draws.push(Draw::Tex {
        x: target[0] - pad,
        y: target[1] - pad,
        w: PULSE_SIZE as f32 * scale,
        h: PULSE_SIZE as f32 * scale,
        tex,
        alpha,
    });
}

fn push_game_picture(draws: &mut Vec<Draw>, tex: TexId, game_size: (u32, u32), alpha: f32) {
    if alpha <= 0.001 || game_size.0 == 0 || game_size.1 == 0 {
        return;
    }
    let height = HOST_H as f32;
    let width = height * game_size.0 as f32 / game_size.1 as f32;
    draws.push(Draw::Tex {
        x: (HOST_W as f32 - width) * 0.5,
        y: 0.0,
        w: width,
        h: height,
        tex,
        alpha,
    });
}

fn push_cover_flight(
    draws: &mut Vec<Draw>,
    tex: &TransitionTex,
    from: [f32; 4],
    to: [f32; 4],
    t: f32,
    flight_start: f32,
    land: f32,
) {
    // Two ghost copies trailing the flying cover.
    if t >= flight_start && t < land {
        let fp = ((t - flight_start) / (land - flight_start)).clamp(0.0, 1.0);
        let eased = ease_out_cubic(fp);
        for (lag, alpha) in [(0.11, 0.16), (0.22, 0.08)] {
            if eased > lag * 0.5 {
                let ghost = lerp_rect(from, to, (eased - lag).max(0.0));
                push_cover(draws, tex.cover, ghost, alpha);
            }
        }
        push_cover(draws, tex.cover, lerp_rect(from, to, eased), 1.0);
    } else if t >= land {
        // Landing rebound: slight pop then settle.
        let bt = ((t - land) / 0.14).clamp(0.0, 1.0);
        let grow = 1.0 + 0.045 * (std::f32::consts::PI * bt).sin();
        let cx = to[0] + to[2] * 0.5;
        let cy = to[1] + to[3] * 0.5;
        let size = to[2] * grow;
        push_cover(
            draws,
            tex.cover,
            [cx - size * 0.5, cy - size * 0.5, size, size],
            1.0,
        );
    }
}

fn build_enter_draws(
    tex: &TransitionTex,
    shelf_tex: TexId,
    shelf_rect: [f32; 4],
    t: f32,
    ready: bool,
) -> Vec<Draw> {
    let mut d = Vec::with_capacity(16);
    push_full(&mut d, shelf_tex, 1.0);

    let lift = smooth01(t / ENTER_LIFT_S);
    let card = smooth01((t - 0.10) / (ENTER_CARD_S - 0.10));
    let dim = 0.42 * lift * (1.0 - card);
    if dim > 0.001 {
        push_dim(&mut d, [4.0 / 255.0, 7.0 / 255.0, 12.0 / 255.0, dim]);
    }
    if card > 0.001 {
        push_full(&mut d, tex.card, ease_out_cubic(card));
    }

    let lifted = [
        shelf_rect[0] - 10.0,
        shelf_rect[1] - 14.0,
        shelf_rect[2] + 30.0,
        shelf_rect[3] + 30.0,
    ];
    let flight = smooth01((t - ENTER_LIFT_S) / (ENTER_CARD_S - ENTER_LIFT_S));
    let launch = lerp_rect(lifted, LAUNCH_RECT, ease_out_cubic(flight));
    let cover_rect = lerp_rect(shelf_rect, launch, lift);
    push_cover(&mut d, tex.cover, cover_rect, 1.0);

    if card > 0.35 {
        let detail = smooth01((card - 0.35) / 0.65);
        let p = enter_progress(t, ready);
        if p > 0.004 {
            let fill_w = (PROGRESS_W as f32 * p).max(4.0);
            d.push(Draw::Rect {
                x: 644.0,
                y: 554.0,
                w: fill_w,
                h: 8.0,
                colour: [53.0 / 255.0, 208.0 / 255.0, 224.0 / 255.0, detail * 0.16],
            });
            d.push(Draw::Rect {
                x: 644.0,
                y: 556.0,
                w: fill_w,
                h: 4.0,
                colour: [53.0 / 255.0, 208.0 / 255.0, 224.0 / 255.0, detail],
            });
            if p > 0.35 {
                d.push(Draw::Rect {
                    x: 644.0 + fill_w * 0.68,
                    y: 556.0,
                    w: fill_w * 0.32,
                    h: 4.0,
                    colour: [156.0 / 255.0, 234.0 / 255.0, 242.0 / 255.0, detail],
                });
            }
            let (tip_tex, tw, th) = tex.progress_tip;
            d.push(Draw::Tex {
                x: 644.0 + PROGRESS_W as f32 * p - tw * 0.5,
                y: 558.0 - th * 0.5,
                w: tw,
                h: th,
                tex: tip_tex,
                alpha: detail,
            });
        }
        let pct_idx = ((p * 10.0).round() as usize).min(tex.percent.len().saturating_sub(1));
        if let Some(&(pct_tex, pw, ph)) = tex.percent.get(pct_idx) {
            d.push(Draw::Tex {
                x: 1184.0 - pw,
                y: 574.0,
                w: pw,
                h: ph,
                tex: pct_tex,
                alpha: detail,
            });
        }
        if t > ENTER_CARD_S && !ready {
            let phase = ((t - ENTER_CARD_S) % 1.75) / 0.85;
            if phase < 1.0 {
                let env = (std::f32::consts::PI * phase).sin().clamp(0.0, 1.0);
                let x = LAUNCH_RECT[0] + phase * (COVER_SIZE - SHEEN_W as f32);
                d.push(Draw::Tex {
                    x,
                    y: LAUNCH_RECT[1],
                    w: SHEEN_W as f32,
                    h: SHEEN_H as f32,
                    tex: tex.sheen,
                    alpha: env * 0.85 * detail,
                });
            }
        }
        if !ready {
            let half = SPINNER_SIZE as f32 * 0.5;
            d.push(Draw::Turned {
                x: 653.0 - half,
                y: 434.0 - half,
                w: SPINNER_SIZE as f32,
                h: SPINNER_SIZE as f32,
                tex: tex.spinner,
                alpha: detail,
                turn: t * 3.4,
            });
        }
    }
    d
}

fn build_reveal_draws(tex: &TransitionTex, t: f32) -> Vec<Draw> {
    let mut d = Vec::with_capacity(12);
    push_full(&mut d, tex.card, 1.0);
    push_cover(&mut d, tex.cover, LAUNCH_RECT, 1.0);
    d.push(Draw::Rect {
        x: 644.0,
        y: 554.0,
        w: PROGRESS_W as f32,
        h: 8.0,
        colour: [53.0 / 255.0, 208.0 / 255.0, 224.0 / 255.0, 0.16],
    });
    d.push(Draw::Rect {
        x: 644.0,
        y: 556.0,
        w: PROGRESS_W as f32,
        h: 4.0,
        colour: [53.0 / 255.0, 208.0 / 255.0, 224.0 / 255.0, 1.0],
    });
    d.push(Draw::Rect {
        x: 644.0 + PROGRESS_W as f32 * 0.68,
        y: 556.0,
        w: PROGRESS_W as f32 * 0.32,
        h: 4.0,
        colour: [156.0 / 255.0, 234.0 / 255.0, 242.0 / 255.0, 1.0],
    });
    let (tip_tex, tw, th) = tex.progress_tip;
    d.push(Draw::Tex {
        x: 644.0 + PROGRESS_W as f32 - tw * 0.5,
        y: 558.0 - th * 0.5,
        w: tw,
        h: th,
        tex: tip_tex,
        alpha: 1.0,
    });
    if let Some(&(pct_tex, pw, ph)) = tex.percent.last() {
        d.push(Draw::Tex {
            x: 1184.0 - pw,
            y: 574.0,
            w: pw,
            h: ph,
            tex: pct_tex,
            alpha: 1.0,
        });
    }

    let p = (t / REVEAL_S).clamp(0.0, 1.0);
    let dim = 0.32 * smooth01(p / 0.38);
    if dim > 0.001 {
        push_dim(&mut d, [2.0 / 255.0, 4.0 / 255.0, 8.0 / 255.0, dim]);
    }

    let copy_in = smooth01((p - 0.12) / 0.25) * (1.0 - smooth01((p - 0.80) / 0.20));
    if copy_in > 0.001 {
        let (tt, tw, th) = tex.reveal_title;
        d.push(Draw::Tex {
            x: (HOST_W as f32 - tw) * 0.5,
            y: 300.0,
            w: tw,
            h: th,
            tex: tt,
            alpha: copy_in,
        });
        let (st, sw, sh) = tex.reveal_sub;
        d.push(Draw::Tex {
            x: (HOST_W as f32 - sw) * 0.5,
            y: 402.0,
            w: sw,
            h: sh,
            tex: st,
            alpha: copy_in * 0.9,
        });
    }

    let game_alpha = ease_out_cubic(((p - 0.16) / 0.84).clamp(0.0, 1.0));
    if let Some(game) = tex.game {
        if game_alpha > 0.001 {
            push_dim(&mut d, [0.0, 0.0, 0.0, game_alpha]);
            push_game_picture(&mut d, game, tex.game_size, game_alpha);
        }
    }

    let band_alpha = (1.0 - p).powf(1.2);
    if band_alpha > 0.01 {
        let expand = ease_out_cubic((p / 0.34).clamp(0.0, 1.0));
        let band_w = (HOST_W as f32 * expand).max(2.0);
        d.push(Draw::Tex {
            x: (HOST_W as f32 - band_w) * 0.5,
            y: 360.0 - BAND_H as f32 * 0.5,
            w: band_w,
            h: BAND_H as f32,
            tex: tex.band,
            alpha: band_alpha,
        });
    }
    d
}

fn build_exit_draws(
    tex: &TransitionTex,
    desktop_tex: TexId,
    cover_to: [f32; 4],
    t: f32,
    cancel: bool,
) -> Vec<Draw> {
    let total = if cancel { EXIT_CANCEL_S } else { EXIT_RETURN_S };
    let t = t.min(total);
    let mut d = Vec::with_capacity(20);

    if cancel {
        // Start from the launch card, dim it, then hand back to the desktop.
        push_full(&mut d, tex.card, 1.0);
        let card_dim = 0.42 * smooth01(t / 0.06);
        if card_dim > 0.001 {
            push_dim(&mut d, [4.0 / 255.0, 7.0 / 255.0, 12.0 / 255.0, card_dim]);
        }
        let da = ease_out_cubic(((t - 0.02) / 0.14).clamp(0.0, 1.0));
        if da > 0.001 {
            push_full(&mut d, desktop_tex, da);
        }
        let flight_start = 0.02_f32;
        let land = 0.18_f32;
        if t >= land {
            let rp = ((t - land) / (total - land)).clamp(0.0, 1.0);
            let ring = 0.55 + 0.45 * (std::f32::consts::PI * rp).sin();
            push_pulse(&mut d, tex.pulse, cover_to, ring * 0.75);
        }
        push_cover_flight(&mut d, tex, LAUNCH_RECT, cover_to, t, flight_start, land);
        let pill_alpha = 1.0 - smooth01((t - 0.10) / 0.11);
        push_pill(&mut d, tex.pill_cancel, 640.0, pill_alpha);
        return d;
    }

    // Phase 1: freeze the last game frame, dim + vignette + signal line.
    push_dim(&mut d, [0.0, 0.0, 0.0, 1.0]);
    if let Some(game) = tex.game {
        push_game_picture(&mut d, game, tex.game_size, 1.0);
    } else {
        push_full(&mut d, tex.card, 1.0);
        push_cover(&mut d, tex.cover, LAUNCH_RECT, 1.0);
    }
    let dim = 0.48 + 0.10 * smooth01(t / EXIT_FLIGHT_START_S);
    push_dim(&mut d, [4.0 / 255.0, 7.0 / 255.0, 12.0 / 255.0, dim]);
    push_full(&mut d, tex.vignette, 0.88);

    let line_alpha =
        smooth01((t - 0.015) / 0.05) * (1.0 - smooth01((t - EXIT_FLIGHT_START_S) / 0.10));
    if line_alpha > 0.01 {
        d.push(Draw::Tex {
            x: 0.0,
            y: 360.0 - BAND_H as f32 * 0.5,
            w: HOST_W as f32,
            h: BAND_H as f32,
            tex: tex.band,
            alpha: line_alpha,
        });
    }

    // Phase 2: desktop fades in under the signal line while the cover flies home.
    let da = ease_out_cubic(
        ((t - EXIT_FLIGHT_START_S) / (EXIT_LAND_S - EXIT_FLIGHT_START_S)).clamp(0.0, 1.0),
    );
    if da > 0.001 {
        push_full(&mut d, desktop_tex, da);
    }

    // Phase 3/4: slot focus rings around the landed cover.
    if t >= EXIT_LAND_S {
        let ring_in = smooth01((t - EXIT_LAND_S) / 0.05);
        let ring_out = 0.22 + 0.78 * (1.0 - smooth01((t - 0.40) / 0.12));
        push_pulse(&mut d, tex.pulse, cover_to, ring_in * ring_out);
    }

    push_cover_flight(
        &mut d,
        tex,
        LAUNCH_RECT,
        cover_to,
        t,
        EXIT_FLIGHT_START_S,
        EXIT_LAND_S,
    );

    // Bottom capsule hint: "returning" → "returned" and fade out.
    if t < 0.40 {
        push_pill(&mut d, tex.pill_return, 640.0, smooth01(t / 0.06));
    } else {
        let alpha = 1.0 - smooth01((t - 0.43) / 0.09);
        push_pill(&mut d, tex.pill_home, 640.0, alpha);
    }
    d
}

fn build_exit_hold_draws(
    tex: &TransitionTex,
    desktop_tex: TexId,
    cover_to: [f32; 4],
) -> Vec<Draw> {
    let mut d = Vec::with_capacity(3);
    push_full(&mut d, desktop_tex, 1.0);
    push_pulse(&mut d, tex.pulse, cover_to, 0.22);
    d
}

#[allow(clippy::too_many_arguments)]
fn begin_exit(
    g: &mut GameState,
    presenter: &mut HostPresenter,
    session: &mut Option<HostSession>,
    host: &ActiveHostSession,
    external_power: bool,
    root: &Path,
    window: (u32, u32),
    cancel: bool,
    snapshot: Option<Vec<u8>>,
) {
    if !cancel {
        let previous = session
            .as_ref()
            .map(|ui| (ui.platform(), ui.current_stem().map(str::to_string)));
        let resolution = session
            .as_ref()
            .map(|ui| ui.resolution())
            .unwrap_or(HostResolution::P720);
        let native_1080p = session
            .as_ref()
            .map(|ui| ui.native_1080p_supported())
            .unwrap_or(false);
        match HostSession::load_with_card_font(root, resolution) {
            Ok(mut loaded) => {
                loaded.set_native_1080p_supported(native_1080p);
                if let Some((platform, Some(stem))) = previous {
                    loaded.restore_selection(platform, &stem);
                }
                *session = Some(loaded);
            }
            Err(err) => eprintln!("slot: host: refresh library failed: {err}"),
        }
    }

    let desktop = match session.as_mut() {
        Some(ui) => render_desktop_rgba(ui, host, external_power),
        None => vec![0u8; (window.0 * window.1 * 4) as usize],
    };
    presenter.publish(&desktop, Duration::ZERO);

    if !cancel {
        if let (Some(rgba), Some(tex)) = (snapshot, g.tex.as_mut()) {
            let size = canvas_size(Canvas::WIDE, window);
            if rgba.len() >= (size.0 * size.1 * 4) as usize {
                tex.game_size = size;
                match tex.game {
                    Some(id) => presenter.update_rgba(id, size.0, size.1, &rgba),
                    None => tex.game = Some(presenter.upload_rgba(size.0, size.1, &rgba)),
                }
            }
        }
    }

    g.exit_target = session
        .as_ref()
        .map(|ui| ui.selected_cover_rect())
        .unwrap_or([64.0, 199.0, 304.0, 304.0]);
    g.anim = GameAnim::Exiting {
        started: Instant::now(),
        cancel,
    };
}

// ---------------------------------------------------------------------------
// Host / game / test-card loop
// ---------------------------------------------------------------------------

enum Mode {
    Host,
    Settings(SettingsPage),
    Game,
    Testcard,
}

fn render_desktop_rgba(
    session: &mut HostSession,
    host: &ActiveHostSession,
    external_power: bool,
) -> Vec<u8> {
    let ctx = RenderContext {
        now_secs: unix_secs(),
        target: host.target,
        external_power,
        output_height: host.host_output.1,
        input_connected: true,
    };
    session.render(&ctx)
}

fn render_host(
    session: &mut HostSession,
    presenter: &mut HostPresenter,
    host: &ActiveHostSession,
    external_power: bool,
    duration: Duration,
) {
    let rgba = render_desktop_rgba(session, host, external_power);
    presenter.publish(&rgba, duration);
}

fn map_button(btn: Btn) -> Option<Button> {
    Some(match btn {
        Btn::Left => Button::Left,
        Btn::Right => Button::Right,
        Btn::Up => Button::Up,
        Btn::Down => Button::Down,
        Btn::A => Button::Confirm,
        Btn::B => Button::Back,
        Btn::X => Button::Search,
        Btn::Y => Button::ToggleView,
        Btn::L1 => Button::PrevPlatform,
        Btn::R1 => Button::NextPlatform,
        Btn::Start => Button::SwitchCore,
        Btn::Menu => Button::Exit,
        _ => return None,
    })
}

fn accept_host_action(
    frontend: &mut Frontend,
    request: slot_host::ui::ActionRequest,
) -> bool {
    use slot::linkdock::{HostAction, HostActionKind};
    let kind = match request.action.as_str() {
        "launch" => HostActionKind::Launch,
        "options" => HostActionKind::Options,
        other => {
            eprintln!("slot: host: unknown action '{other}' ignored");
            return false;
        }
    };
    let Some(platform) = slot::linkdock::parse_action_platform(&request.platform) else {
        eprintln!(
            "slot: host: unsupported action platform '{}'",
            request.platform
        );
        return false;
    };
    frontend.apply_host_action(HostAction {
        kind,
        platform,
        stem: request.stem,
        rom: request.rom,
        clean: request.clean,
    })
}

/// Streaming playback worker for the TV game-detail page's demo clip.
///
/// Decoding runs on a helper thread (`intro_video::decode_stream_timed`) and
/// feeds a two-frame channel so memory stays flat regardless of clip length.
/// The UI thread pulls the first frame as the poster while idle, then advances
/// at the source's 30 fps cadence using its timestamps.
enum HostVideoEvent {
    Frame {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        pts_ms: u64,
        duration_ms: u32,
    },
    Done,
}

struct HostDetailVideo {
    path: PathBuf,
    rx: Receiver<HostVideoEvent>,
    total_ms: u64,
    elapsed_ms: u64,
    origin_pts_ms: Option<u64>,
    delivered: bool,
    done: bool,
    failed: bool,
    due: Option<Instant>,
}

impl HostDetailVideo {
    fn start(path: PathBuf) -> Self {
        let (tx, rx) = sync_channel::<HostVideoEvent>(2);
        let thread_path = path.clone();
        let total_ms = intro_video::duration_ms(&path).unwrap_or(0);
        let _ = std::thread::Builder::new()
            .name("host-detail-video".into())
            .spawn(move || {
                intro_video::decode_stream_timed(
                    &thread_path,
                    slot_host::ui::detail::VIDEO_MAX_W,
                    slot_host::ui::detail::VIDEO_MAX_H,
                    |rgba, width, height, pts_ms, duration_ms| {
                        tx.send(HostVideoEvent::Frame {
                            rgba,
                            width,
                            height,
                            pts_ms,
                            duration_ms: duration_ms.min(u64::from(u32::MAX)) as u32,
                        })
                        .is_ok()
                    },
                );
                let _ = tx.send(HostVideoEvent::Done);
            });
        Self {
            path,
            rx,
            total_ms,
            elapsed_ms: 0,
            origin_pts_ms: None,
            delivered: false,
            done: false,
            failed: false,
            due: None,
        }
    }

    /// Pull the first available frame as the paused poster.
    fn poll_poster(&mut self, ui: &mut HostSession) -> bool {
        if self.delivered || self.done || self.failed {
            return false;
        }
        match self.rx.try_recv() {
            Ok(HostVideoEvent::Frame {
                rgba,
                width,
                height,
                pts_ms,
                duration_ms,
            }) => {
                self.delivered = true;
                self.origin_pts_ms = Some(pts_ms);
                self.elapsed_ms = 0;
                ui.set_detail_video_frame(rgba, width, height);
                ui.set_detail_video_progress(0, self.total_ms);
                // When this start is a replay (playing is already true), keep
                // the poster on screen for its own display duration before the
                // next frame replaces it.
                self.due = Some(
                    Instant::now() + Duration::from_millis(u64::from(duration_ms.max(16))),
                );
                true
            }
            Ok(HostVideoEvent::Done) => {
                self.done = true;
                self.failed = true;
                ui.fail_detail_video();
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.done = true;
                self.failed = true;
                ui.fail_detail_video();
                true
            }
        }
    }

    /// Advance playback while X says the clip is playing. Returns true when a
    /// new frame or the end-of-clip state changed the picture.
    fn advance(&mut self, now: Instant, ui: &mut HostSession) -> bool {
        if self.done || self.failed {
            self.due = None;
            return false;
        }
        let due = *self.due.get_or_insert(now);
        if now < due {
            return false;
        }
        match self.rx.try_recv() {
            Ok(HostVideoEvent::Frame {
                rgba,
                width,
                height,
                pts_ms,
                duration_ms,
            }) => {
                self.delivered = true;
                let origin = *self.origin_pts_ms.get_or_insert(pts_ms);
                self.elapsed_ms = pts_ms.saturating_sub(origin);
                ui.set_detail_video_frame(rgba, width, height);
                ui.set_detail_video_progress(self.elapsed_ms, self.total_ms);
                let frame_ms = u64::from(duration_ms).max(16);
                let frame_due = due + Duration::from_millis(frame_ms);
                // Keep the source cadence when only the 8 ms poll loop jitters;
                // if the UI fell further behind than one frame, re-anchor so
                // rendering does not burst frames to catch up.
                self.due = Some(if frame_due < now {
                    now + Duration::from_millis(frame_ms)
                } else {
                    frame_due
                });
                true
            }
            Ok(HostVideoEvent::Done) => {
                self.done = true;
                self.due = None;
                let total = self.total_ms.max(self.elapsed_ms);
                ui.finish_detail_video(self.elapsed_ms, total);
                true
            }
            Err(TryRecvError::Empty) => {
                // Decoder is still filling its two-frame window; poll again
                // shortly without marking the playback loop busy.
                self.due = Some(now + Duration::from_millis(8));
                false
            }
            Err(TryRecvError::Disconnected) => {
                self.done = true;
                self.due = None;
                if self.delivered {
                    let total = self.total_ms.max(self.elapsed_ms);
                    ui.finish_detail_video(self.elapsed_ms, total);
                } else {
                    self.failed = true;
                    ui.fail_detail_video();
                }
                true
            }
        }
    }
}

/// Reconcile the detail page's video worker with the session state each frame.
fn pump_detail_video(
    slot: &mut Option<HostDetailVideo>,
    ui: &mut HostSession,
) -> bool {
    let Some(req) = ui.detail_video_request() else {
        *slot = None;
        return false;
    };
    let need_new = match slot.as_ref() {
        None => true,
        Some(player) => {
            player.path != req.path
                || (player.done && req.playing && !req.has_frame)
                || (player.failed)
        }
    };
    if need_new {
        *slot = Some(HostDetailVideo::start(req.path.clone()));
    }
    let Some(player) = slot.as_mut() else {
        return false;
    };
    let mut changed = false;
    if !req.has_frame && !player.done && !player.failed {
        changed |= player.poll_poster(ui);
    }
    if req.playing && !player.done && !player.failed {
        changed |= player.advance(Instant::now(), ui);
    } else if !req.playing {
        player.due = None;
    }
    changed
}

struct LoopExit {
    outcome: String,
    switch_to: Option<HostResolution>,
    resume: Option<(HostPlatform, String)>,
}

impl LoopExit {
    fn done(outcome: impl Into<String>) -> Self {
        LoopExit {
            outcome: outcome.into(),
            switch_to: None,
            resume: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_host_loop(
    host: &ActiveHostSession,
    dev: &mut SystemDevice,
    paths: &Paths,
    surface: &mut NativeSurface,
    root: &Path,
    opts: &HostOptions,
    resolution: HostResolution,
    native_1080p_supported: bool,
    resume: Option<(HostPlatform, String)>,
    preloaded_text: &mut Option<slot_host::ui::text::TextRenderer>,
) -> LoopExit {
    let window = surface.window_size();
    let host_show_fps = slot::host_settings::show_fps(root);
    if host_show_fps {
        eprintln!("slot: host: FPS overlay enabled");
    }
    let mut presenter = match HostPresenter::new(surface) {
        Ok(presenter) => presenter,
        Err(err) => {
            eprintln!("slot: host: presenter unavailable: {err}");
            return LoopExit::done("presenter_failed");
        }
    };
    let mut input = DeviceInput::open(root);
    let mut hdmi_debounce = Debounce::new(DEBOUNCE_MS);
    let mut power_debounce = Debounce::new(DEBOUNCE_MS);
    let mut next_sysfs = Instant::now();
    let mut external_power = dev.external_power();
    let mut cart_sfx = Some(CartSfxPlayer::load(root));
    let mut detail_video: Option<HostDetailVideo> = None;
let mut mode = if opts.ui == "testcard" {
        Mode::Testcard
    } else {
        Mode::Host
    };
    let mut session: Option<HostSession> = None;
    if matches!(mode, Mode::Host) {
        let loaded = match preloaded_text.take() {
            Some(text) => HostSession::load_with_resolution_and_text(root, resolution, text),
            None => HostSession::load_with_card_font(root, resolution),
        };
        match loaded {
            Ok(mut loaded) => {
                loaded.set_native_1080p_supported(native_1080p_supported);
                if let Some((platform, stem)) = resume.as_ref() {
                    loaded.restore_selection(*platform, stem);
                }
                eprintln!("slot: host: TV home UI loaded ({})", resolution.label());
                session = Some(loaded);
            }
            Err(err) => {
                eprintln!("slot: host: TV home UI unavailable: {err}");
                return LoopExit::done("ui_load_failed");
            }
        }
    }
    let mut game: Option<GameState> = None;
    let mut game_cpu_mode: Option<slot_store::CpuPerformanceMode> = None;
    let mut testcard_deadline: Option<Instant> = None;
    let mut shelf_fx = ShelfFx::default();
    let mut menu_fx = MenuFx::default();
    let mut grid_fx = GridFx::default();
    let mut detail_fx = DetailFx::default();
    // True while the front buffer shows a GPU-composited shelf frame, so the
    // presenter's 1280x720 desktop texture does not yet match the screen.
    let mut desktop_from_gpu = false;

    // First frame as early as possible.
    match mode {
        Mode::Host => {
            if let Some(session) = session.as_mut() {
                render_host(session, &mut presenter, host, external_power, FADE_STARTUP);
                presenter.draw(surface);
                let _ = surface.swap();
            }
        }
        Mode::Testcard => {
            let rgba = match slot_host::image::decode(slot_host::image::BUILTIN_PNG) {
                Ok(image) => image.rgba,
                Err(err) => {
                    eprintln!("slot: host: test card decode failed: {err}");
                    return LoopExit::done("testcard_failed");
                }
            };
            presenter.publish(&rgba, FADE_STARTUP);
            presenter.draw(surface);
            let _ = surface.swap();
            let hold = opts.hold.unwrap_or(15);
            testcard_deadline = Some(Instant::now() + Duration::from_secs(hold));
        }
        Mode::Game | Mode::Settings(_) => {}
    }
    slot::boot_time::mark("host first frame");

    let app_start = Instant::now();
    let mut outcome = String::from("normal");
    let mut switch_to: Option<HostResolution> = None;
    let mut resume_out: Option<(HostPlatform, String)> = None;
    'outer: loop {
        let now = Instant::now();

        // Signals, leave marker, HDMI and external power are checked at 10 Hz.
        if now >= next_sysfs {
            next_sysfs = now + Duration::from_millis(90);
            let now_ms = dev.now_ms();
            let hdmi = dev.hdmi_connected();
            if hdmi_debounce.sample(hdmi == Some(false), now_ms) {
                outcome = "hdmi_lost".into();
                break 'outer;
            }
            external_power = dev.external_power();
            if power_debounce.sample(!external_power, now_ms) {
                outcome = "power_lost".into();
                break 'outer;
            }
            if state::leave_marker_exists(&paths.leave_request) {
                outcome = "external_leave".into();
                break 'outer;
            }
            if let Some(sig) = take_signal() {
                eprintln!("slot: host: received signal {sig}");
                outcome = "signal".into();
                break 'outer;
            }
        }

        match mode {
            Mode::Testcard => {
                if let Some(deadline) = testcard_deadline {
                    if Instant::now() >= deadline {
                        outcome = "timeout".into();
                        break 'outer;
                    }
                }
                // Allow B / Start to dismiss the diagnostic card.
                let mono = app_start.elapsed().as_millis() as u64;
                for event in input.poll(mono) {
                    if let RawEvent::Down(btn) = event {
                        if matches!(map_button(btn), Some(Button::Back) | Some(Button::Exit)) {
                            outcome = "testcard_exit".into();
                            break 'outer;
                        }
                    }
                }
                if presenter.animating(Instant::now()) {
                    let began = Instant::now();
                    presenter.draw(surface);
                    if let Err(err) = surface.swap() {
                        eprintln!("slot: host: swap failed: {err}");
                        outcome = "swap_failed".into();
                        break 'outer;
                    }
                    if let Some(left) = Duration::from_millis(16).checked_sub(began.elapsed()) {
                        std::thread::sleep(left);
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            Mode::Host => {
                let mut want_render = false;
                let mut fade = FADE_SELECT;
                let mut launch_request: Option<slot_host::ui::ActionRequest> = None;
                let mut settings_request: Option<SettingsPage> = None;
                let mut switch_request: Option<HostResolution> = None;
                let mono = app_start.elapsed().as_millis() as u64;
                let raw_events = input.poll(mono);
                for event in raw_events {
                    let RawEvent::Down(btn) = event else {
                        continue;
                    };
                    let Some(button) = map_button(btn) else {
                        continue;
                    };
                    let Some(gba) = session.as_mut() else {
                        continue;
                    };
                    let effect = gba.handle_button(button);
                    if gba.take_cart_sfx() {
                        if let Some(g) = game.as_mut() {
                            g.frontend.play_host_cart_sfx();
                        } else if let Some(player) = cart_sfx.as_ref() {
                            player.play();
                        }
                    }
                    match effect {
                        slot_host::ui::UiEffect::None => {}
                        slot_host::ui::UiEffect::OpenSettings(page) => {
                            settings_request = Some(page);
                        }
                        slot_host::ui::UiEffect::SwitchResolution(target) => {
                            switch_request = Some(target);
                            resume_out = Some((
                                gba.platform(),
                                gba.current_stem().map(str::to_string).unwrap_or_default(),
                            ));
                        }
                        slot_host::ui::UiEffect::Redraw => {
                            want_render = true;
                            fade = match button {
                                Button::ToggleView | Button::PrevPlatform | Button::NextPlatform => FADE_VIEW,
                                Button::Exit | Button::Back | Button::Confirm => FADE_DIALOG,
                                _ => FADE_SELECT,
                            };
                        }
                        slot_host::ui::UiEffect::Leave("launch") => {
                            launch_request = gba.take_action();
                        }
                        slot_host::ui::UiEffect::Leave("ui_exit") => {
                            outcome = "ui_exit".into();
                            break 'outer;
                        }
                        slot_host::ui::UiEffect::Leave(other) => {
                            eprintln!("slot: host: UI requested leave ({other})");
                            outcome = other.into();
                            break 'outer;
                        }
                    }
                    if launch_request.is_some() || settings_request.is_some() || switch_request.is_some() {
                        break;
                    }
                }
                if let Some(target) = switch_request {
                    switch_to = Some(target);
                    outcome = "switch_resolution".into();
                    break 'outer;
                }
                if let Some(request) = launch_request {
                    detail_video = None;
                    grid_fx.clear(&mut presenter);
                    detail_fx.clear(&mut presenter);
                    // A GPU-composited shelf frame leaves the presenter's full
                    // desktop texture stale; sync it to the settled selection
                    // before the launch transition captures it as its backdrop.
                    let was_gpu_anim = session
                        .as_ref()
                        .is_some_and(|ui| ui.shelf_anim_active());
                    if let Some(ui) = session.as_mut() {
                        if ui.shelf_anim_active() {
                            ui.finish_shelf_anim();
                        }
                    }
                    if desktop_from_gpu || was_gpu_anim {
                        if let Some(ui) = session.as_mut() {
                            let rgba = render_desktop_rgba(ui, host, external_power);
                            presenter.publish(&rgba, Duration::ZERO);
                        }
                        desktop_from_gpu = false;
                    }
                    // First A press: boot linkSlot's Frontend in this process.
                    if game.is_none() {
                        // Ensure the standalone cart-sfx PCM is closed before
                        // linkSlot's deferred HDMI sink opens the ALSA device.
                        cart_sfx = None;
                        std::thread::sleep(Duration::from_millis(80));
                        match boot_game(root, surface, host_show_fps) {
                            Ok(state) => game = Some(state),
                            Err(err) => {
                                eprintln!("slot: host: cannot boot game frontend: {err}");
                                want_render = true;
                                fade = Duration::ZERO;
                            }
                        }
                    }
                    if let Some(g) = game.as_mut() {
                        g.frontend.discover_known_sources(&input);
                        // Pre-render the launch-card layers from the current TV
                        // selection before linkSlot starts loading the core.
                        let assets = session.as_mut().map(|ui| {
                            let ctx = RenderContext {
                                now_secs: unix_secs(),
                                target: host.target,
                                external_power,
                                output_height: host.host_output.1,
                                input_connected: true,
                            };
                            ui.transition_assets(&ctx)
                        });
                        let shelf_rect = session
                            .as_ref()
                            .map(|ui| ui.selected_cover_rect())
                            .unwrap_or([64.0, 199.0, 304.0, 304.0]);
                        let shelf_tex = presenter.current_tex();
                        g.started = false;
                        g.anim = GameAnim::Playing;
                        g.last_clean_frame = None;
                        g.shelf_rect = shelf_rect;
                        g.shelf_tex = Some(shelf_tex);
                        if let Some(old) = g.tex.take() {
                            old.release(&mut presenter);
                        }
                        game_cpu_mode = None;
                        if accept_host_action(&mut g.frontend, request) {
                            g.fps_overlay.reset();
                            if let Some(assets) = assets {
                                let game_size = canvas_size(Canvas::WIDE, window);
                                g.tex = Some(TransitionTex::upload(
                                    &mut presenter,
                                    assets,
                                    game_size,
                                ));
                                // The launch transition clock starts only after all
                                // blocking preparation (arcade cabinet setup, DAT/
                                // action work, texture upload) has finished, so the
                                // first presented frame is always t = 0 of the card.
                                let now = Instant::now();
                                g.began = now;
                                g.pacer.reset();
                                g.anim = GameAnim::Entering {
                                    started: now,
                                    primed: false,
                                };
                            }
                            mode = Mode::Game;
                            sync_game_cpu(&mut g.frontend, &mut game_cpu_mode);
                            slot::boot_time::mark("host game launch");
                            continue 'outer;
                        } else {
                            eprintln!("slot: host: action rejected; staying on host desktop");
                            g.anim = GameAnim::Playing;
                            g.shelf_tex = None;
                            set_desktop_cpu(&mut g.frontend);
                            want_render = true;
                            fade = Duration::ZERO;
                        }
                    }
                }
                if let Some(page) = settings_request {
                    grid_fx.clear(&mut presenter);
                    detail_fx.clear(&mut presenter);
                    // Bluetooth / Controllers reuse linkSlot's existing full
                    // screen pages; boot the Frontend on demand the same way a
                    // launch does (and release the standalone cart-sfx PCM first).
                    if game.is_none() {
                        cart_sfx = None;
                        std::thread::sleep(Duration::from_millis(80));
                        match boot_game(root, surface, host_show_fps) {
                            Ok(state) => game = Some(state),
                            Err(err) => eprintln!("slot: host: cannot boot settings frontend: {err}"),
                        }
                    }
                    let mut opened = false;
                    if let Some(g) = game.as_mut() {
                        set_desktop_cpu(&mut g.frontend);
                        g.frontend.discover_known_sources(&input);
                        g.started = false;
                        g.pacer.reset();
                        g.anim = GameAnim::Playing;
                        g.shelf_tex = None;
                        g.frontend.open_host_settings(page);
                        opened = g.frontend.host_settings_open();
                    }
                    if opened {
                        menu_fx.clear(&mut presenter);
                        eprintln!("slot: host: M menu -> settings page ({page:?})");
                        mode = Mode::Settings(page);
                        continue 'outer;
                    }
                    eprintln!("slot: host: settings page unavailable; returning to M menu");
                    if let Some(ui) = session.as_mut() {
                        ui.open_menu();
                    }
                    want_render = true;
                    fade = Duration::ZERO;
                    desktop_from_gpu = false;
                }

                // Detail-page video worker: pull poster / playback frames and wake the
                // CPU render path only when the picture actually changed.
                if let Some(gba) = session.as_mut() {
                    if pump_detail_video(&mut detail_video, gba) {
                        want_render = true;
                        fade = Duration::ZERO;
                    }
                } else {
                    detail_video = None;
                }

                // GPU Focus Glide shelf switch: 60 Hz layer compositing while
                // the float track position tweens and retargets on new input.
                if let Some(gba) = session.as_mut() {
                    if gba.shelf_anim_active() {
                        let now = Instant::now();
                        let now_secs = unix_secs();
                        gba.shelf_anim_step(now);
                        if let Some(frame) = gba.shelf_anim_frame() {
                            let began = Instant::now();
                            let draws = shelf_fx.compose(
                                &mut presenter,
                                gba,
                                &frame,
                                host,
                                external_power,
                                now_secs,
                            );
                            presenter.draw_scene(surface, &draws);
                            if let Err(err) = surface.swap() {
                                eprintln!("slot: host: swap failed: {err}");
                                outcome = "swap_failed".into();
                                break 'outer;
                            }
                            desktop_from_gpu = true;
                            let done = gba.shelf_anim_done();
                            if done {
                                gba.finish_shelf_anim();
                            }
                            if let Some(left) =
                                Duration::from_millis(16).checked_sub(began.elapsed())
                            {
                                std::thread::sleep(left);
                            }
                            continue 'outer;
                        } else {
                            gba.finish_shelf_anim();
                        }
                    }
                }

                if let Some(gba) = session.as_mut() {
                    let now_secs = unix_secs();
                    let mut timed_redraw = false;
                    if !want_render
                        && gba.needs_redraw(now_secs, external_power, host.host_output.1)
                    {
                        want_render = true;
                        fade = Duration::ZERO;
                        timed_redraw = true;
                    }
                    let grid_view = gba.view_mode() == ViewMode::Grid
                        && !gba.menu_open()
                        && !gba.dialog_open()
                        && !gba.detail_open()
                        && !gba.options_open()
                        && !gba.search_open()
                        && gba.shelf_game_count() > 0;
                    let detail_view = gba.detail_open()
                        && !gba.menu_open()
                        && !gba.dialog_open()
                        && !gba.options_open()
                        && !gba.search_open();
                    if !gba.detail_open() {
                        detail_fx.clear(&mut presenter);
                    }
                    if !want_render && grid_view && grid_fx.is_transitioning() {
                        // Keep the page-transition progress card animating and
                        // building the next page's tiles a few at a time.
                        want_render = true;
                        fade = Duration::ZERO;
                    }
                    let mut presented = false;
                    if want_render {
                        if grid_view {
                            // Smooth compact-grid navigation: cache the opaque
                            // grid base + each visible tile + footer strip, and
                            // only refresh the two tiles whose selection state
                            // changed (plus the small footer strip) per move.
                            // Crossing pages builds the new page incrementally
                            // behind a progress card instead of stalling on all
                            // 18 tiles in one frame.
                            let began = Instant::now();
                            let ctx = RenderContext {
                                now_secs,
                                target: host.target,
                                external_power,
                                output_height: host.host_output.1,
                                input_connected: true,
                            };
                            let base_key = format!(
                                "{}|{}|{}|{}|{}|{}|{}|{}",
                                gba.platform().action_name(),
                                gba.sort_mode().label(),
                                gba.shelf_game_count(),
                                now_secs / 60,
                                external_power,
                                host.host_output.1,
                                gba.resolution().label(),
                                host.target,
                            );
                            let footer_key = gba.grid_footer_key().unwrap_or_default();
                            if grid_fx.update(
                                &mut presenter,
                                gba,
                                &ctx,
                                &base_key,
                                &footer_key,
                            ) {
                                let draws = grid_fx.draws();
                                menu_fx.clear(&mut presenter);
                                presenter.cancel_fade();
                                presenter.draw_scene(surface, &draws);
                                if let Err(err) = surface.swap() {
                                    eprintln!("slot: host: swap failed: {err}");
                                    outcome = "swap_failed".into();
                                    break 'outer;
                                }
                                if let Some(left) =
                                    Duration::from_millis(16).checked_sub(began.elapsed())
                                {
                                    std::thread::sleep(left);
                                }
                                desktop_from_gpu = true;
                                presented = true;
                            }
                        }
                        let plain_menu = gba.menu_open()
                            && !gba.dialog_open()
                            && !gba.detail_open();
                        if plain_menu {
                            // Smooth M-menu navigation: cache the desktop base
                            // texture once, render only the small panel layer
                            // per cursor step, and compose them on the GPU.
                            // This avoids a full 1280x720 CPU redraw + whole
                            // screen texture upload + cross-fade per key press.
                            let began = Instant::now();
                            if menu_fx.base.is_none() || timed_redraw {
                                let ctx = RenderContext {
                                    now_secs,
                                    target: host.target,
                                    external_power,
                                    output_height: host.host_output.1,
                                    input_connected: true,
                                };
                                let base = gba.render_base(&ctx);
                                menu_fx.upload_base(&mut presenter, &base);
                            }
                            if let Some(layer) = gba.render_menu_layer() {
                                menu_fx.upload_panel(&mut presenter, &layer);
                                if let (Some(base), Some((panel, _, _))) =
                                    (menu_fx.base, menu_fx.panel)
                                {
                                    let draws = [
                                        Draw::Tex {
                                            x: 0.0,
                                            y: 0.0,
                                            w: HOST_W as f32,
                                            h: HOST_H as f32,
                                            tex: base,
                                            alpha: 1.0,
                                        },
                                        Draw::Rect {
                                            x: 0.0,
                                            y: 0.0,
                                            w: HOST_W as f32,
                                            h: HOST_H as f32,
                                            colour: [
                                                8.0 / 255.0,
                                                10.0 / 255.0,
                                                14.0 / 255.0,
                                                176.0 / 255.0,
                                            ],
                                        },
                                        Draw::Tex {
                                            x: layer.x,
                                            y: layer.y,
                                            w: layer.w,
                                            h: layer.h,
                                            tex: panel,
                                            alpha: 1.0,
                                        },
                                    ];
                                    presenter.cancel_fade();
                                    presenter.draw_scene(surface, &draws);
                                    if let Err(err) = surface.swap() {
                                        eprintln!("slot: host: swap failed: {err}");
                                        outcome = "swap_failed".into();
                                        break 'outer;
                                    }
                                    if let Some(left) =
                                        Duration::from_millis(16).checked_sub(began.elapsed())
                                    {
                                        std::thread::sleep(left);
                                    }
                                    desktop_from_gpu = true;
                                    presented = true;
                                }
                            }
                        }
                        if !presented && detail_view {
                            // Detail-page playback: cache the static page
                            // (everything except the video card) once, render
                            // only the ~515x304 logical video card per frame,
                            // and let the GPU composite the two textures. This
                            // avoids a full 1080p CPU redraw + whole-screen
                            // upload on every 30 fps video frame.
                            let began = Instant::now();
                            let ctx = RenderContext {
                                now_secs,
                                target: host.target,
                                external_power,
                                output_height: host.host_output.1,
                                input_connected: true,
                            };
                            let base_key = gba
                                .detail_base_key(
                                    now_secs,
                                    external_power,
                                    host.host_output.1,
                                    host.target,
                                )
                                .unwrap_or_default();
                            let base_changed = match detail_fx.base.as_ref() {
                                Some((_, key)) => key != &base_key,
                                None => true,
                            };
                            if base_changed {
                                let base = gba.render_detail_base(&ctx);
                                detail_fx.upload_base(&mut presenter, &base, base_key);
                            }
                            if let Some(layer) = gba.render_detail_video_layer() {
                                detail_fx.upload_card(&mut presenter, &layer);
                                if let (Some((base, _)), Some((card, _, _))) =
                                    (detail_fx.base.as_ref(), detail_fx.card.as_ref())
                                {
                                    let draws = [
                                        Draw::Tex {
                                            x: 0.0,
                                            y: 0.0,
                                            w: HOST_W as f32,
                                            h: HOST_H as f32,
                                            tex: *base,
                                            alpha: 1.0,
                                        },
                                        Draw::Tex {
                                            x: layer.x,
                                            y: layer.y,
                                            w: layer.w,
                                            h: layer.h,
                                            tex: *card,
                                            alpha: 1.0,
                                        },
                                    ];
                                    menu_fx.clear(&mut presenter);
                                    presenter.cancel_fade();
                                    presenter.draw_scene(surface, &draws);
                                    if let Err(err) = surface.swap() {
                                        eprintln!("slot: host: swap failed: {err}");
                                        outcome = "swap_failed".into();
                                        break 'outer;
                                    }
                                    if let Some(left) =
                                        Duration::from_millis(16).checked_sub(began.elapsed())
                                    {
                                        std::thread::sleep(left);
                                    }
                                    desktop_from_gpu = true;
                                    presented = true;
                                }
                            }
                        }
                        if !presented {
                            menu_fx.clear(&mut presenter);
                            // A cross-fade would blend from the presenter's stale
                            // pre-GPU desktop texture; skip straight to the new frame.
                            let duration = if desktop_from_gpu { Duration::ZERO } else { fade };
                            render_host(gba, &mut presenter, host, external_power, duration);
                            desktop_from_gpu = false;
                        }
                    }
                    if !presented && want_render && !presenter.animating(Instant::now()) {
                        // Zero-duration updates (clock/power/error redraws) have
                        // no fade to drive the animation loop, so present once
                        // immediately instead of leaving the new frame queued.
                        let began = Instant::now();
                        presenter.draw(surface);
                        if let Err(err) = surface.swap() {
                            eprintln!("slot: host: swap failed: {err}");
                            outcome = "swap_failed".into();
                            break 'outer;
                        }
                        if let Some(left) = Duration::from_millis(16).checked_sub(began.elapsed())
                        {
                            std::thread::sleep(left);
                        }
                        presented = true;
                    }
                    if !presented && presenter.animating(Instant::now()) {
                        let began = Instant::now();
                        presenter.draw(surface);
                        if let Err(err) = surface.swap() {
                            eprintln!("slot: host: swap failed: {err}");
                            outcome = "swap_failed".into();
                            break 'outer;
                        }
                        let _ = window;
                        if let Some(left) = Duration::from_millis(16).checked_sub(began.elapsed())
                        {
                            std::thread::sleep(left);
                        }
                    } else if !presented {
                        if gba.view_mode() == slot_host::ui::library::ViewMode::Shelf
                            && !gba.menu_open()
                            && !gba.dialog_open()
                            && !gba.detail_open()
                            && gba.shelf_game_count() > 0
                        {
                            let now_secs = unix_secs();
                            // Keep the cached base/cover/title textures warm so
                            // the first switch frame does not pay decode/upload.
                            shelf_fx.ensure_base(
                                &mut presenter,
                                gba,
                                host,
                                external_power,
                                now_secs,
                            );
                            shelf_fx.warm_covers(&mut presenter, gba, now_secs);
                        }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
            }
            Mode::Settings(_page) => {
                let Some(g) = game.as_mut() else {
                    mode = Mode::Host;
                    if let Some(ui) = session.as_mut() {
                        ui.open_menu();
                        render_host(ui, &mut presenter, host, external_power, Duration::ZERO);
                        presenter.draw(surface);
                        let _ = surface.swap();
                    }
                    desktop_from_gpu = false;
                    continue 'outer;
                };
                g.pacer.wait();
                let began = Instant::now();
                g.frontend.advance(&mut input);
                if !g.frontend.host_settings_open() {
                    eprintln!("slot: host: settings page closed; returning to M menu");
                    g.anim = GameAnim::Playing;
                    g.started = false;
                    mode = Mode::Host;
                    if let Some(ui) = session.as_mut() {
                        ui.open_menu();
                        render_host(ui, &mut presenter, host, external_power, Duration::ZERO);
                    }
                    desktop_from_gpu = false;
                    presenter.draw(surface);
                    if let Err(err) = surface.swap() {
                        eprintln!("slot: host: swap failed: {err}");
                        outcome = "swap_failed".into();
                        break 'outer;
                    }
                    if let Some(left) = Duration::from_millis(16).checked_sub(began.elapsed()) {
                        std::thread::sleep(left);
                    }
                    continue 'outer;
                }
                g.frontend.render(&mut g.compositor, window);
                let swap_started = Instant::now();
                if let Err(err) = surface.swap() {
                    eprintln!("slot: host: settings swap failed: {err}");
                    outcome = "swap_failed".into();
                    break 'outer;
                }
                g.pacer.swapped(
                    began.elapsed(),
                    swap_started.elapsed() > Duration::from_millis(1),
                );
                if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
                    std::thread::sleep(left);
                }
            }
            Mode::Game => {
                let Some(g) = game.as_mut() else {
                    mode = Mode::Host;
                    continue;
                };
                match g.anim {
                    GameAnim::Entering { started, primed } => {
                        if g.tex.is_none() {
                            g.anim = GameAnim::Playing;
                            continue 'outer;
                        }
                        // First presented frame: draw the already-settled launch
                        // card + loading bar immediately, and defer advance() (which
                        // synchronously opens the core) to the next frame so a slow
                        // dlopen/resume read can never block the first paint.
                        let first_frame = !primed;
                        if !first_frame && g.frontend.app().ons_install_view().is_some() {
                            // ONS first launch: the Frontend owns the install
                            // progress modal (with long-press B cancel), so show
                            // its frame instead of the generic launch card until
                            // extraction commits and insertion starts.
                            g.pacer.wait();
                            let began = Instant::now();
                            g.frontend.advance(&mut input);
                            sync_game_cpu(&mut g.frontend, &mut game_cpu_mode);
                            if g.frontend.app().ons_install_view().is_some() {
                                g.frontend.render(&mut g.compositor, window);
                                let swap_started = Instant::now();
                                if let Err(err) = surface.swap() {
                                    eprintln!("slot: host game: ons install swap failed: {err}");
                                    outcome = "swap_failed".into();
                                    break 'outer;
                                }
                                g.pacer.swapped(
                                    began.elapsed(),
                                    swap_started.elapsed() > Duration::from_millis(1),
                                );
                                if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
                                    std::thread::sleep(left);
                                }
                                continue 'outer;
                            }
                            continue 'outer;
                        }
                        let started = if first_frame {
                            let now = Instant::now();
                            g.anim = GameAnim::Entering {
                                started: now,
                                primed: true,
                            };
                            now
                        } else {
                            started
                        };
                        g.pacer.wait();
                        let began = Instant::now();
                        enum EnterStep {
                            Draw { elapsed: f32, ready: bool },
                            BeginExit,
                            Reveal,
                        }
                        let step = if first_frame {
                            EnterStep::Draw {
                                elapsed: enter_frame_time(0.0),
                                ready: false,
                            }
                        } else {
                            let inserting_now = matches!(
                                g.frontend.app().phase(),
                                slot::app::Phase::Inserting { .. }
                            );
                            let mut cancel_pressed = false;
                            if inserting_now {
                                let mut wrap = HostInput {
                                    inner: &mut input,
                                    cancel_b: false,
                                };
                                g.frontend.advance(&mut wrap);
                                cancel_pressed = wrap.cancel_b;
                            } else {
                                g.frontend.advance(&mut EmptyInput);
                            }
                            sync_game_cpu(&mut g.frontend, &mut game_cpu_mode);

                            match g.frontend.app().phase() {
                                slot::app::Phase::Inserting { .. } => {
                                    if cancel_pressed && g.frontend.cancel_host_launch() {
                                        eprintln!("slot: host game: launch cancelled by B");
                                        EnterStep::BeginExit
                                    } else {
                                        let _ =
                                            g.frontend.step_emulator(g.pacer.period, STEP_TIMEOUT);
                                        EnterStep::Draw {
                                            elapsed: enter_frame_time(
                                                started.elapsed().as_secs_f32(),
                                            ),
                                            ready: false,
                                        }
                                    }
                                }
                                slot::app::Phase::Playing { .. } => {
                                    if !g.started {
                                        g.started = true;
                                        eprintln!("slot: host game: started on HDMI display");
                                    }
                                    let need_frame =
                                        g.tex.as_ref().is_some_and(|tex| tex.game.is_none());
                                    if need_frame {
                                        // Compose one playable frame off-screen and keep it as
                                        // the reveal snapshot; do not blit to the TV yet.
                                        g.compositor.fit(window);
                                        g.frontend.compose(&mut g.compositor);
                                        let frame = g.compositor.read_frame();
                                        let size = canvas_size(Canvas::WIDE, window);
                                        if let Some(tex) = g.tex.as_mut() {
                                            if frame.len() >= (size.0 * size.1 * 4) as usize {
                                                tex.game_size = size;
                                                tex.game = Some(presenter.upload_rgba(
                                                    size.0, size.1, &frame,
                                                ));
                                            }
                                        }
                                    }
                                    let elapsed = started.elapsed().as_secs_f32();
                                    if enter_reveal_ready(elapsed) {
                                        EnterStep::Reveal
                                    } else {
                                        let _ =
                                            g.frontend.step_emulator(g.pacer.period, STEP_TIMEOUT);
                                        EnterStep::Draw {
                                            elapsed: enter_frame_time(elapsed),
                                            ready: true,
                                        }
                                    }
                                }
                                _ => EnterStep::BeginExit,
                            }
                        };
                        match step {
                            EnterStep::Reveal => {
                                g.anim = GameAnim::Revealing {
                                    started: Instant::now(),
                                };
                                continue 'outer;
                            }
                            EnterStep::BeginExit => {
                                begin_exit(
                                    g,
                                    &mut presenter,
                                    &mut session,
                                    host,
                                    external_power,
                                    root,
                                    window,
                                    true,
                                    None,
                                );
                                let _ = input.poll(app_start.elapsed().as_millis() as u64);
                                continue 'outer;
                            }
                            EnterStep::Draw { elapsed, ready } => {
                                let Some(tex) = g.tex.as_ref() else {
                                    continue 'outer;
                                };
                                let shelf_tex =
                                    g.shelf_tex.unwrap_or_else(|| presenter.current_tex());
                                let draws =
                                    build_enter_draws(tex, shelf_tex, g.shelf_rect, elapsed, ready);
                                presenter.draw_scene(surface, &draws);
                                let swap_started = Instant::now();
                                if let Err(err) = surface.swap() {
                                    eprintln!("slot: host game: swap failed: {err}");
                                    outcome = "swap_failed".into();
                                    break 'outer;
                                }
                                g.pacer.swapped(
                                    began.elapsed(),
                                    swap_started.elapsed() > Duration::from_millis(1),
                                );
                                if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
                                    std::thread::sleep(left);
                                }
                            }
                        }
                    }
                    GameAnim::Revealing { started } => {
                        g.pacer.wait();
                        let began = Instant::now();
                        let _ = input.poll(app_start.elapsed().as_millis() as u64);
                        let _ = g.frontend.advance(&mut EmptyInput);
                        sync_game_cpu(&mut g.frontend, &mut game_cpu_mode);
                        if g.frontend.powering_off() {
                            g.frontend.poweroff();
                            outcome = "poweroff".into();
                            break 'outer;
                        }
                        let _ = g.frontend.step_emulator(g.pacer.period, STEP_TIMEOUT);
                        let t = started.elapsed().as_secs_f32();
                        if t >= REVEAL_S {
                            g.anim = GameAnim::Playing;
                            continue 'outer;
                        }
                        let Some(tex) = g.tex.as_ref() else {
                            g.anim = GameAnim::Playing;
                            continue 'outer;
                        };
                        let draws = build_reveal_draws(tex, t);
                        presenter.draw_scene(surface, &draws);
                        let swap_started = Instant::now();
                        if let Err(err) = surface.swap() {
                            eprintln!("slot: host game: swap failed: {err}");
                            outcome = "swap_failed".into();
                            break 'outer;
                        }
                        g.pacer.swapped(
                            began.elapsed(),
                            swap_started.elapsed() > Duration::from_millis(1),
                        );
                        if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
                            std::thread::sleep(left);
                        }
                    }
                    GameAnim::Playing => {
                        let was_playing = matches!(
                            g.frontend.app().phase(),
                            slot::app::Phase::Playing { .. }
                        );
                        g.pacer.wait();
                        let began = Instant::now();
                        g.frontend.advance(&mut input);
                        sync_game_cpu(&mut g.frontend, &mut game_cpu_mode);
                        let (ejecting, on_desktop_phase, still_playing) = {
                            let phase = g.frontend.app().phase();
                            (
                                matches!(phase, slot::app::Phase::Ejecting { .. }),
                                matches!(
                                    phase,
                                    slot::app::Phase::Shelf | slot::app::Phase::Arcade { .. }
                                ),
                                matches!(phase, slot::app::Phase::Playing { .. }),
                            )
                        };
                        // Leaving Playing (quick menu, eject, ...) keeps the last
                        // clean frame from the compositor FBO for the exit freeze.
                        if still_playing {
                            g.last_clean_frame = None;
                        } else if was_playing && !ejecting && !on_desktop_phase {
                            g.last_clean_frame = Some(g.compositor.read_frame());
                        }
                        if ejecting || (on_desktop_phase && g.started) {
                            let snapshot = g
                                .last_clean_frame
                                .take()
                                .or_else(|| Some(g.compositor.read_frame()));
                            eprintln!("slot: host game: exited; returning to TV desktop");
                            begin_exit(
                                g,
                                &mut presenter,
                                &mut session,
                                host,
                                external_power,
                                root,
                                window,
                                false,
                                snapshot,
                            );
                            continue 'outer;
                        }
                        if on_desktop_phase && !g.started {
                            eprintln!("slot: host game: did not start; returning to TV desktop");
                            g.last_clean_frame = None;
                            begin_exit(
                                g,
                                &mut presenter,
                                &mut session,
                                host,
                                external_power,
                                root,
                                window,
                                true,
                                None,
                            );
                            continue 'outer;
                        }
                        if g.frontend.powering_off() {
                            g.frontend.poweroff();
                            outcome = "poweroff".into();
                            break 'outer;
                        }
                        if g.frontend.restarting() {
                            g.frontend.restart();
                        }
                        if g.frontend.repairing() {
                            g.frontend.repair();
                        }
                        let _ = g.frontend.step_emulator(g.pacer.period, STEP_TIMEOUT);
                        g.fps_overlay.update(
                            &mut g.compositor,
                            Instant::now(),
                            g.frontend.frame_counters().0,
                            still_playing,
                        );
                        // In-game menus (including the M game menu) use the same
                        // handheld renderer as device mode; no host-side redraw or
                        // extra menu textures are allocated while a game runs.
                        g.frontend.render(&mut g.compositor, window);
                        g.fps_overlay.draw(&mut g.compositor, window);
                        let swap_started = Instant::now();
                        if let Err(err) = surface.swap() {
                            eprintln!("slot: host game: swap failed: {err}");
                            outcome = "swap_failed".into();
                            break 'outer;
                        }
                        g.pacer.swapped(
                            began.elapsed(),
                            swap_started.elapsed() > Duration::from_millis(1),
                        );
                        if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
                            std::thread::sleep(left);
                        }
                    }
                    GameAnim::Exiting { started, cancel } => {
                        g.pacer.wait();
                        let began = Instant::now();
                        let _ = input.poll(app_start.elapsed().as_millis() as u64);
                        let _ = g.frontend.advance(&mut EmptyInput);
                        let total = if cancel { EXIT_CANCEL_S } else { EXIT_RETURN_S };
                        let t = started.elapsed().as_secs_f32();
                        let settled = matches!(
                            g.frontend.app().phase(),
                            slot::app::Phase::Shelf | slot::app::Phase::Arcade { .. }
                        );
                        let force_done = t >= total + 1.2;
                        if t >= total && (settled || force_done) {
                            if let Some(tex) = g.tex.take() {
                                tex.release(&mut presenter);
                            }
                            g.shelf_tex = None;
                            g.last_clean_frame = None;
                            g.anim = GameAnim::Playing;
                            g.started = false;
                            set_desktop_cpu(&mut g.frontend);
                            game_cpu_mode = None;
                            eprintln!("slot: host game: returned to TV desktop");
                            let _ = input.poll(app_start.elapsed().as_millis() as u64);
                            if force_done && !settled {
                                presenter.draw(surface);
                                let _ = surface.swap();
                            }
                            mode = Mode::Host;
                            continue 'outer;
                        }
                        let Some(tex) = g.tex.as_ref() else {
                            g.anim = GameAnim::Playing;
                            set_desktop_cpu(&mut g.frontend);
                            game_cpu_mode = None;
                            mode = Mode::Host;
                            continue 'outer;
                        };
                        let desktop_tex = presenter.current_tex();
                        let draws = if t >= total {
                            build_exit_hold_draws(tex, desktop_tex, g.exit_target)
                        } else {
                            build_exit_draws(tex, desktop_tex, g.exit_target, t, cancel)
                        };
                        presenter.draw_scene(surface, &draws);
                        let swap_started = Instant::now();
                        if let Err(err) = surface.swap() {
                            eprintln!("slot: host game: swap failed: {err}");
                            outcome = "swap_failed".into();
                            break 'outer;
                        }
                        g.pacer.swapped(
                            began.elapsed(),
                            swap_started.elapsed() > Duration::from_millis(1),
                        );
                        if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
                            std::thread::sleep(left);
                        }
                    }
                }
            }
        }
    }

    // Flush saves/playtime before the EGL/fbdev objects are dropped.
    if let Some(g) = game.as_mut() {
        g.frontend.shutdown();
    }
    slot::boot_time::mark("host game shutdown");
    LoopExit {
        outcome,
        switch_to,
        resume: resume_out,
    }
}
