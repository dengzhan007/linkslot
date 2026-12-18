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
//!   runs the chosen GBA / FC / Arcade / NeoGeo game directly on the TV; leaving
//!   the game returns to the TV desktop without exiting or restarting;
//! * exiting host mode drops EGL/fbdev first, then restores the handheld panel.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slot::frontend::Frontend;
use slot::input::DeviceInput;
use slot_gfx::{Canvas, Class, Compositor, Draw, FbdevSurface, Surface, TexId};
use slot_host::audio::CartSfxPlayer;
use slot_host::cli::CliReporter;
use slot_host::hw::sys::SystemDevice;
use slot_host::hw::Device as _;
use slot_host::session::{self, ActiveHostSession, Debounce, DEBOUNCE_MS};
use slot_host::state::{self, Paths};
use slot_host::ui::render::RenderContext;
use slot_host::ui::{Button, HostSession};
use slot_input::{Btn, InputSource as _, RawEvent};
use slot_power::DevicePlatform;

const HOST_W: u32 = 1280;
const HOST_H: u32 = 720;

const FADE_SELECT: Duration = Duration::from_millis(120);
const FADE_VIEW: Duration = Duration::from_millis(180);
const FADE_DIALOG: Duration = Duration::from_millis(140);
const FADE_RETURN: Duration = Duration::from_millis(200);
const FADE_STARTUP: Duration = Duration::from_millis(300);

const MIN_FRAME: Duration = Duration::from_millis(12);
const STEP_TIMEOUT: Duration = Duration::from_millis(12);
const MARGIN: Duration = Duration::from_micros(1500);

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
    let paths = Paths::from_env();
    eprintln!(
        "slot: host: starting (ui={} root={} run_dir={})",
        opts.ui,
        root.display(),
        paths.run_dir.display()
    );
    install_signals();
    slot::boot_time::mark("host start");
    slot_gfx::set_program_cache(root.join("linkSlot/Metadata/glcache"));
    // Load EGL while begin_host_app performs the slow display switch/sleep.
    let egl_libs = std::thread::Builder::new()
        .name("slot-egl-libs".into())
        .spawn(slot_gfx::EglLibs::load)
        .ok();

    let mut dev = SystemDevice::new(paths.clone());
    let mut reporter = CliReporter::new(false);
    let mut host = match session::begin_host_app(&mut dev, &paths, &mut reporter) {
        Ok(host) => host,
        Err(code) => {
            eprintln!("slot: host: enter failed with code {code}");
            return code;
        }
    };
    install_panic_restore(&paths);
    slot::boot_time::mark("host display ready");

    let outcome = match open_surface(egl_libs) {
        Ok(mut surface) => {
            // Lock host-mode presentation to HDMI vblank.  Without this the
            // fbdev EGL swap can flip mid-scanout and tear during transitions
            // and gameplay; hand-held mode keeps its existing pacing.
            surface.set_vblank_sync(true);
            eprintln!("slot: host: vblank-locked presentation enabled");
            slot::boot_time::mark("host surface");
            let window = surface.window_size();
            eprintln!(
                "slot: host: EGL surface {}x{} on {} (target {})",
                window.0, window.1, paths.run_dir.display(), host.target
            );
            run_host_loop(&host, &mut dev, &paths, &mut surface, &root, &opts)
        }
        Err(err) => {
            eprintln!("slot: host: EGL/fbdev surface unavailable: {err}");
            "surface_failed".to_string()
        }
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
) -> Result<FbdevSurface, String> {
    if let Some(handle) = egl_libs {
        match handle.join() {
            Ok(Ok(libs)) => {
                return FbdevSurface::new_with_libs(libs).map_err(|e| e.to_string());
            }
            Ok(Err(e)) => eprintln!("slot: host: egl libs: {e}"),
            Err(_) => eprintln!("slot: host: egl libs worker panicked"),
        }
    }
    FbdevSurface::new().map_err(|e| e.to_string())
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

struct HostPresenter {
    comp: Compositor,
    tex: [TexId; 2],
    current: usize,
    fade: Option<Fade>,
    has_frame: bool,
}

impl HostPresenter {
    fn new(surface: &FbdevSurface) -> Result<Self, String> {
        let canvas = Canvas::new(HOST_W, HOST_H, Class::Wide);
        let mut comp = Compositor::new(surface, canvas).map_err(|e| e.to_string())?;
        let black = vec![0u8; (HOST_W * HOST_H * 4) as usize];
        let a = comp.create_texture(HOST_W, HOST_H, &black);
        let b = comp.create_texture(HOST_W, HOST_H, &black);
        Ok(HostPresenter {
            comp,
            tex: [a, b],
            current: 0,
            fade: None,
            has_frame: false,
        })
    }

    /// Upload a newly rendered 1280x720 RGBA frame and start a transition
    /// from the previous frame (or from black on the first frame).
    fn publish(&mut self, rgba: &[u8], duration: Duration) {
        let next = 1 - self.current;
        self.comp.update_texture(self.tex[next], HOST_W, HOST_H, rgba);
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

    fn draw(&mut self, surface: &mut FbdevSurface) {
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
        let full = Draw::Tex {
            x: 0.0,
            y: 0.0,
            w: HOST_W as f32,
            h: HOST_H as f32,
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
                w: HOST_W as f32,
                h: HOST_H as f32,
                tex: self.tex[old],
                alpha: 1.0 - alpha,
            };
            self.comp.draw_list(&[full, old_draw]);
        } else if alpha < 1.0 {
            let black = Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: HOST_W as f32,
                h: HOST_H as f32,
                colour: [0.0, 0.0, 0.0, 1.0],
            };
            let first = Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: HOST_W as f32,
                h: HOST_H as f32,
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

struct GameState {
    frontend: Frontend,
    compositor: Compositor,
    started: bool,
    began: Instant,
    pacer: Pacer,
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

fn boot_game(root: &Path, surface: &FbdevSurface) -> Result<GameState, String> {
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
        started: false,
        began: Instant::now(),
        pacer: Pacer::new(),
    })
}

// ---------------------------------------------------------------------------
// Host / game / test-card loop
// ---------------------------------------------------------------------------

enum Mode {
    Host,
    Game,
    Testcard,
}

fn render_host(
    session: &mut HostSession,
    presenter: &mut HostPresenter,
    host: &ActiveHostSession,
    external_power: bool,
    duration: Duration,
) {
    let ctx = RenderContext {
        now_secs: unix_secs(),
        target: host.target,
        external_power,
        output_height: host.host_output.1,
        input_connected: true,
    };
    let rgba = session.render(&ctx);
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
        Btn::X => Button::Options,
        Btn::Y => Button::ToggleView,
        Btn::L1 => Button::PrevPlatform,
        Btn::R1 => Button::NextPlatform,
        Btn::Start | Btn::Menu => Button::Exit,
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
    })
}

fn run_host_loop(
    host: &ActiveHostSession,
    dev: &mut SystemDevice,
    paths: &Paths,
    surface: &mut FbdevSurface,
    root: &Path,
    opts: &HostOptions,
) -> String {
    let window = surface.window_size();
    let mut presenter = match HostPresenter::new(surface) {
        Ok(presenter) => presenter,
        Err(err) => {
            eprintln!("slot: host: presenter unavailable: {err}");
            return "presenter_failed".into();
        }
    };
    let mut input = DeviceInput::open(root);
    let mut hdmi_debounce = Debounce::new(DEBOUNCE_MS);
    let mut power_debounce = Debounce::new(DEBOUNCE_MS);
    let mut next_sysfs = Instant::now();
    let mut external_power = dev.external_power();
    let mut cart_sfx = Some(CartSfxPlayer::load(root));
    let mut mode = if opts.ui == "testcard" {
        Mode::Testcard
    } else {
        Mode::Host
    };
    let mut session: Option<HostSession> = None;
    if matches!(mode, Mode::Host) {
        match HostSession::load(root) {
            Ok(loaded) => {
                eprintln!("slot: host: TV home UI loaded");
                session = Some(loaded);
            }
            Err(err) => {
                eprintln!("slot: host: TV home UI unavailable: {err}");
                return "ui_load_failed".into();
            }
        }
    }
    let mut game: Option<GameState> = None;
    let mut game_cpu_mode: Option<slot_store::CpuPerformanceMode> = None;
    let mut testcard_deadline: Option<Instant> = None;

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
                    return "testcard_failed".into();
                }
            };
            presenter.publish(&rgba, FADE_STARTUP);
            presenter.draw(surface);
            let _ = surface.swap();
            let hold = opts.hold.unwrap_or(15);
            testcard_deadline = Some(Instant::now() + Duration::from_secs(hold));
        }
        Mode::Game => {}
    }
    slot::boot_time::mark("host first frame");

    let app_start = Instant::now();
    let mut outcome = String::from("normal");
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
                    if launch_request.is_some() {
                        break;
                    }
                }
                if let Some(request) = launch_request {
                    // First A press: boot linkSlot's Frontend in this process.
                    if game.is_none() {
                        // Ensure the standalone cart-sfx PCM is closed before
                        // linkSlot's deferred HDMI sink opens the ALSA device.
                        cart_sfx = None;
                        std::thread::sleep(Duration::from_millis(80));
                        match boot_game(root, surface) {
                            Ok(state) => game = Some(state),
                            Err(err) => {
                                eprintln!("slot: host: cannot boot game frontend: {err}");
                                want_render = true;
                                fade = Duration::ZERO;
                            }
                        }
                    }
                    if let Some(g) = game.as_mut() {
                        g.started = false;
                        g.began = Instant::now();
                        g.pacer.reset();
                        game_cpu_mode = None;
                        if accept_host_action(&mut g.frontend, request) {
                            mode = Mode::Game;
                            sync_game_cpu(&mut g.frontend, &mut game_cpu_mode);
                            slot::boot_time::mark("host game launch");
                            continue 'outer;
                        } else {
                            eprintln!("slot: host: action rejected; staying on host desktop");
                            set_desktop_cpu(&mut g.frontend);
                            want_render = true;
                            fade = Duration::ZERO;
                        }
                    }
                }
                if let Some(gba) = session.as_mut() {
                    let now_secs = unix_secs();
                    if !want_render
                        && gba.needs_redraw(now_secs, external_power, host.host_output.1)
                    {
                        want_render = true;
                        fade = Duration::ZERO;
                    }
                    if want_render {
                        render_host(gba, &mut presenter, host, external_power, fade);
                    }
                    let mut presented = false;
                    if want_render && !presenter.animating(Instant::now()) {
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
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
            }
            Mode::Game => {
                let Some(g) = game.as_mut() else {
                    mode = Mode::Host;
                    continue;
                };
                g.pacer.wait();
                let began = Instant::now();
                g.frontend.advance(&mut input);
                sync_game_cpu(&mut g.frontend, &mut game_cpu_mode);
                let phase = g.frontend.app().phase();
                let inserting = matches!(
                    phase,
                    slot::app::Phase::Inserting { .. } | slot::app::Phase::Playing { .. }
                );
                if inserting {
                    if !g.started {
                        g.started = true;
                        eprintln!("slot: host game: started on HDMI display");
                    }
                } else if matches!(
                    phase,
                    slot::app::Phase::Shelf | slot::app::Phase::Arcade { .. }
                ) {
                    if g.started {
                        eprintln!("slot: host game: exited; returning to TV desktop");
                        set_desktop_cpu(&mut g.frontend);
                        game_cpu_mode = None;
                        // Keep the Frontend alive so the next launch is fast;
                        // only refresh the TV desktop library (recents/core)
                        // while preserving the platform and game the user left.
                        let previous = session
                            .as_ref()
                            .map(|ui| (ui.platform(), ui.current_stem().map(str::to_string)));
                        let _ = input.poll(app_start.elapsed().as_millis() as u64);
                        match HostSession::load(root) {
                            Ok(mut loaded) => {
                                if let Some((platform, Some(stem))) = previous {
                                    loaded.restore_selection(platform, &stem);
                                }
                                session = Some(loaded);
                            }
                            Err(err) => {
                                eprintln!("slot: host: refresh library failed: {err}");
                            }
                        }
                        if let Some(gba) = session.as_mut() {
                            render_host(gba, &mut presenter, host, external_power, FADE_RETURN);
                            presenter.draw(surface);
                            if let Err(err) = surface.swap() {
                                eprintln!("slot: host: swap failed: {err}");
                                outcome = "swap_failed".into();
                                break 'outer;
                            }
                        }
                        mode = Mode::Host;
                        continue 'outer;
                    } else if g.began.elapsed() > Duration::from_secs(3) {
                        eprintln!("slot: host game: did not start; returning to TV desktop");
                        set_desktop_cpu(&mut g.frontend);
                        game_cpu_mode = None;
                        // Keep the booted frontend for the next launch; drain
                        // input edges produced while it was booting.
                        let _ = input.poll(app_start.elapsed().as_millis() as u64);
                        if let Some(gba) = session.as_mut() {
                            render_host(gba, &mut presenter, host, external_power, FADE_RETURN);
                            presenter.draw(surface);
                            let _ = surface.swap();
                        }
                        mode = Mode::Host;
                        continue 'outer;
                    }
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
                g.frontend.render(&mut g.compositor, window);
                let swap_started = Instant::now();
                if let Err(err) = surface.swap() {
                    eprintln!("slot: host game: swap failed: {err}");
                    outcome = "swap_failed".into();
                    break 'outer;
                }
                g.pacer.swapped(began.elapsed(), swap_started.elapsed() > Duration::from_millis(1));
                if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
                    std::thread::sleep(left);
                }
            }
        }
    }

    // Flush saves/playtime before the EGL/fbdev objects are dropped.
    if let Some(g) = game.as_mut() {
        g.frontend.shutdown();
    }
    slot::boot_time::mark("host game shutdown");
    outcome
}