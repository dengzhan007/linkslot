use std::path::PathBuf;
use std::time::{Duration, Instant};

use slot::frontend::Frontend;
use slot::input::DeviceInput;
use slot_gfx::{Compositor, Draw, NativeSurface, Surface};
use slot_power::{trace_first_frame, DevicePlatform};

const MIN_FRAME: Duration = Duration::from_millis(12);

const STEP_TIMEOUT: Duration = Duration::from_millis(12);

/// Give Fast-Resume's first emulated frame extra headroom so cold dynarec
/// translation on Frame 1 does not miss the first vblank and slip by 16.7 ms.
const FIRST_GAME_STEP_TIMEOUT: Duration = Duration::from_millis(30);

const MARGIN: Duration = Duration::from_micros(1500);

const LOG_SYNC: Duration = Duration::from_secs(5);

/// Fast-Resume delays non-essential background work (fonts / boot-logo /
/// log-sync / menu faces) until after the first game frames are on screen.
const DEFER_FRAMES: u32 = 8;

/// Hold CPU at Max during initial post-boot settling (font parse, deferred
/// textures, bootlogo/Wi-Fi warmup) so neither Fast-Resume's opening seconds
/// nor first shelf input gets starved by an immediate Frame-2 Eco drop.
const BOOT_BOOST_CAP: Duration = Duration::from_secs(3);

const FAST_RESUME_GUARD: &str = "linkSlot/Metadata/fast_resume.guard";

fn fast_resume_guard_path(root: &std::path::Path) -> PathBuf {
    root.join(FAST_RESUME_GUARD)
}

fn write_fast_resume_guard(root: &std::path::Path) {
    let path = fast_resume_guard_path(root);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, b"1\n");
}

fn clear_fast_resume_guard(root: &std::path::Path) {
    let _ = std::fs::remove_file(fast_resume_guard_path(root));
}

/// If the previous Fast-Resume boot crashed or hung before the game settled,
/// remove the guard file, clear the saved active cartridge from `slot.state`,
/// and boot cleanly to the shelf instead of entering a crash loop.
fn consume_fast_resume_crash_guard(root: &std::path::Path) -> bool {
    let path = fast_resume_guard_path(root);
    if !path.is_file() {
        return false;
    }
    let _ = std::fs::remove_file(&path);
    let mut state = slot_store::read_slot_state(root);
    state.cart = None;
    state.cart_platform = None;
    if let Err(err) = slot_store::write_slot_state(root, &state) {
        eprintln!("slot: fast-resume guard: failed to clear slot.state: {err}");
    }
    eprintln!(
        "slot: fast-resume: previous boot crashed before game settled; booting cleanly to shelf"
    );
    true
}

/// PaperPlane H700 in-game CPU tier calibrated on RG34XX real hardware with
/// GPU locked at 420 MHz (`Eco`/`Balanced`/`Performance`) or 696 MHz (`Max`).
/// - GB / GBC, GBA `gpsp` / `arqgba`: `Eco` (480–1008 MHz)
/// - GBA `mgba`, FC, MD, ONS: `Balanced` (1008–1104 MHz)
/// - SFC, Arcade, NeoGeo: `Performance` (1200 MHz locked)
/// When the user manually overrides above the calibrated default (e.g. `Max`),
/// honor the higher override.
fn paperplane_game_mode(
    mode: slot_store::CpuPerformanceMode,
    platform: slot_model::Platform,
    core_id: &str,
) -> slot_store::CpuPerformanceMode {
    use slot_model::Platform;
    use slot_store::CpuPerformanceMode;
    let rank = |m: CpuPerformanceMode| -> u8 {
        match m {
            CpuPerformanceMode::Eco => 0,
            CpuPerformanceMode::Balanced => 1,
            CpuPerformanceMode::Performance => 2,
            CpuPerformanceMode::Max => 3,
        }
    };
    let pp_default = match platform {
        Platform::Gb | Platform::Gbc => CpuPerformanceMode::Eco,
        Platform::Gba
            if core_id.eq_ignore_ascii_case("gpsp") || core_id.eq_ignore_ascii_case("arqgba") =>
        {
            CpuPerformanceMode::Eco
        }
        Platform::Gba | Platform::Fc | Platform::Md | Platform::Ons => CpuPerformanceMode::Balanced,
        Platform::Sfc | Platform::Arcade | Platform::Neogeo => CpuPerformanceMode::Performance,
    };
    let builtin = slot_model::default_performance_for(platform, core_id);
    if mode == builtin {
        pp_default
    } else if rank(mode) >= rank(pp_default) {
        mode
    } else {
        pp_default
    }
}

struct Pacer {
    /// Late-start pacing sleeps until `work + MARGIN` before the next vblank.
    /// `work` only measures CPU command submission, which works on BaseOS's
    /// triple-buffered Mali fbdev driver but starves PaperPlane's KMS/GBM +
    /// Panfrost pipeline (where `drmModePageFlip` waits for the GPU fence
    /// before latching vblank), causing frames to miss 60 Hz and drop to
    /// 30 fps. On PaperPlane, let `KmsSurface::swap()` pace directly on vblank.
    enabled: bool,
    last_return: Option<Instant>,
    period: Duration,
    work: Duration,
    works: [Duration; WORK_WINDOW],
    next: usize,
}

const WORK_WINDOW: usize = 32;

impl Pacer {
    fn new() -> Self {
        Pacer {
            enabled: !slot_device::paperplane::is_paperplane(),
            last_return: None,
            period: Duration::from_micros(16_760),
            work: Duration::from_millis(4),
            works: [Duration::from_millis(4); WORK_WINDOW],
            next: 0,
        }
    }

    fn wait(&self) {
        if !self.enabled {
            return;
        }
        let Some(last) = self.last_return else {
            return;
        };
        let delay = self.period.saturating_sub(self.work + MARGIN);
        if let Some(left) = (last + delay).checked_duration_since(Instant::now()) {
            std::thread::sleep(left);
        }
    }

    fn swapped(&mut self, work: Duration, blocked: bool) -> bool {
        let now = Instant::now();
        let mut missed = false;
        if let Some(last) = self.last_return {
            let seen = now - last;
            missed = seen > self.period.mul_f64(1.5);
            if blocked && seen > Duration::from_millis(12) && seen < Duration::from_millis(22) {
                self.period = self.period.mul_f64(0.95) + seen.mul_f64(0.05);
            }
        }
        self.works[self.next] = work;
        self.next = (self.next + 1) % WORK_WINDOW;
        self.work = self.works.iter().copied().max().unwrap_or(work);
        self.last_return = Some(now);
        missed
    }
}

/// A failure the app cannot recover from.  On PaperPlane a plain `return`
/// from `run()` exits the process with status 0, which PaperPlane counts as a
/// failed start without any reason ("failed 3 times, last rc=0"); write the
/// cause to `$PAPERPLANE_RUN/frontend_reason` and exit 78 so the failure
/// screen names it and does not retry a broken display setup.
fn fatal(reason: &str) -> ! {
    // Let the display-only startup layer release fb0 before PaperPlane paints
    // its text failure screen.  A missing helper is a no-op.
    slot::quickboot::notify_failed(reason);
    eprintln!("slot: fatal: {reason}");
    {
        use std::io::Write;
        let _ = std::io::stderr().flush();
    }
    #[cfg(target_os = "linux")]
    unsafe {
        libc::fsync(2);
    }
    if slot_device::paperplane::is_paperplane() {
        slot_device::paperplane::cannot_start(reason)
    }
    std::process::exit(1)
}

/// The first successful swap changed the scanout to linkSlot.  Publish that
/// only after the present returned success; diagnostic output stays after the
/// buffered `first ui frame` mark and never delays the frame itself.
fn note_first_present(
    quickboot: Option<&slot::quickboot::QuickBoot>,
    published: &mut bool,
    ui: bool,
) {
    if *published {
        return;
    }
    *published = true;
    let Some(qb) = quickboot else {
        return;
    };
    match qb.commit_first_present(ui) {
        Ok(note) => eprintln!("slot: quickboot: {note}"),
        Err(error) => eprintln!("slot: quickboot: commit report failed: {error}"),
    }
}

/// Open the display surface, reusing the GPU libraries the worker loaded.
/// A failed worker falls back to loading on the main thread so a dlopen hiccup
/// never costs the boot.  On PaperPlane the display gets a few short retries:
/// the first attempt can run while Panfrost's render node or a DRM master
/// release is still settling.
fn open_surface(
    preload: Option<std::thread::JoinHandle<Result<slot_gfx::NativePreload, slot_gfx::GfxError>>>,
) -> Result<NativeSurface, slot_gfx::GfxError> {
    let mut last: Option<slot_gfx::GfxError> = None;
    if let Some(handle) = preload {
        match handle.join() {
            Ok(Ok(preloaded)) => match NativeSurface::new_with_preload(preloaded) {
                Ok(surface) => return Ok(surface),
                Err(e) => {
                    eprintln!("slot: {e}");
                    last = Some(e);
                }
            },
            Ok(Err(e)) => eprintln!("slot: egl libs: {e}"),
            Err(_) => eprintln!("slot: egl libs: worker panicked"),
        }
    }
    let attempts = if slot_device::paperplane::is_paperplane() {
        3
    } else {
        1
    };
    for attempt in 0..attempts {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(400 * attempt as u64));
        }
        match NativeSurface::new() {
            Ok(surface) => return Ok(surface),
            Err(e) => {
                eprintln!("slot: {e}");
                last = Some(e);
            }
        }
    }
    Err(last.unwrap_or_else(|| slot_gfx::GfxError::Context("no display backend".into())))
}

fn spawn_egl_preload(
) -> Option<std::thread::JoinHandle<Result<slot_gfx::NativePreload, slot_gfx::GfxError>>> {
    std::thread::Builder::new()
        .name("slot-egl-libs".into())
        .spawn(NativeSurface::preload)
        .ok()
}

/// Snapshot H700 cpufreq policy0 into the buffered boot trace so fast vs slow
/// boots can be compared without adding SD card writes during startup.
fn log_cpu_state(tag: &str) {
    #[cfg(target_os = "linux")]
    {
        let read = |name: &str| -> String {
            std::fs::read_to_string(format!(
                "/sys/devices/system/cpu/cpufreq/policy0/{name}"
            ))
            .map(|v| v.trim().to_string())
            .unwrap_or_else(|_| "?".into())
        };
        let cur = read("scaling_cur_freq");
        let min = read("scaling_min_freq");
        let max = read("scaling_max_freq");
        let gov = read("scaling_governor");
        slot::boot_time::mark(&format!(
            "cpu {tag} cur={cur} min={min} max={max} gov={gov}"
        ));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = tag;
}

pub fn run() {
    slot_gfx::set_boot_hook(slot::boot_time::mark);
    slot::boot_time::mark("start");
    log_cpu_state("init");
    let paperplane = slot_device::paperplane::is_paperplane();
    if paperplane {
        eprintln!(
            "slot: platform paperplane (build {})",
            slot_device::paperplane::build_id().unwrap_or_else(|| "unknown".into())
        );
    }
    // Fast-Resume（检测到有正在运行的卡带）把字体、bootlogo、日志同步和菜单
    // 贴图推迟到游戏首帧之后；普通启动仍走完整的开机优化流程。
    let root = slot_model::resolve_root(None, std::env::var_os("SLOT_ROOT").map(PathBuf::from));
    if paperplane {
        slot_power::apply_backlight_step(slot_store::read_slot_state(&root).brightness);
    }
    let fast_resume_aborted = consume_fast_resume_crash_guard(&root);
    let fast_resume_target = if fast_resume_aborted {
        None
    } else {
        slot::boot_intro::fast_resume_target(&root)
    };
    let fast_resume = fast_resume_target.is_some();
    let mut fast_resume_guard_armed = false;
    let early_dumb_enabled = paperplane
        && !std::env::var("SLOT_EARLY_DUMB")
            .is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"));
    let quickboot = slot::quickboot::QuickBoot::from_env();
    let mut quickboot_published = false;
    let mut deferred: Option<PathBuf> = None;
    slot::boot_time::mark("root resolved");
    // On Fast-Resume, kick off ALSA pre-open immediately after `root resolved`
    // so `dlopen("libasound.so.2")` (~37 ms) overlaps with config/cache checks
    // and `prefetch_scan_fast_resume_async` before `slot-egl-libs` starts.
    let fast_resume_sink = if fast_resume {
        Some(slot::audio::deferred_opened_sink_preopen())
    } else {
        None
    };
    let intro_cfg = slot::boot_intro::read_config(&root);
    let intro_wanted = intro_cfg.mode == slot::boot_intro::BootIntroMode::GbaBios
        && (!intro_cfg.fast_resume_only || fast_resume)
        && slot::boot_intro::cache_ready(&root);
    let paperplane_intro_active = paperplane && intro_wanted;
    // 扫描是最长的一条卡 I/O，必须在 `slot-egl-libs` 的 `dlopen` 之前拉起并跑起来，
    // 否则 glibc 的 `_dl_load_lock` 会把新线程的启动一直卡到 `egl libs` 装载完成（~400 ms）。
    // Fast-Resume 时跳过全盘目录签名与 400+ 游戏元数据刷新，直接校验目标 ROM 存在后复用缓存，
    // 把 ~1 s 的扫描时间让给核心加载与 ROM 解压；若目标 ROM 缺失或损坏则自动回退完整扫描 / 货架。
    if let Some((stem, platform)) = fast_resume_target {
        slot::app::App::prefetch_scan_fast_resume_async(root.clone(), stem, platform);
    } else {
        slot::app::App::prefetch_scan_async(root.clone());
    }
    slot::boot_time::mark("scan prefetch");
    if fast_resume {
        deferred = Some(root.clone());
    } else {
        // Normal shelf boot needs fonts before `prebake_boot_faces`, so run at
        // normal priority rather than `nice(10)` (Fast-Resume still defers and
        // lowers priority after the first game frames). Load the dynamic boot
        // subset in parallel with `symbols_font()` to eliminate the font stall.
        let font_root = root.clone();
        let _ = std::thread::Builder::new()
            .name("slot-fonts".into())
            .spawn(move || {
                std::thread::scope(|s| {
                    let h_boot = s.spawn(|| {
                        slot::font_load::install_cached_boot_font(&font_root);
                        let _ = slot_ui::text::label_font();
                    });
                    slot_ui::warm_symbols_font();
                    let _ = h_boot.join();
                });
                slot::boot_time::mark("fonts ready");
            });
    }
    // On PaperPlane early-soft shelf boots, defer Mesa/Panfrost `dlopen` until
    // right after Frame 1 is on screen: otherwise `libgallium` holds glibc's
    // `_dl_load_lock` and saturates SD I/O + CPU during App::boot / prebake.
    // Probe panel canvas read-only right after `slot-fonts` so normal boots can
    // overlap pure-canvas/root boot-face baking on 2 idle cores with
    // `DevicePlatform::new`, `Frontend::boot_with`, and `DeviceInput::open`.
    let (pre_canvas, mut early_prebake) = if !fast_resume {
        let pre_panel = NativeSurface::probe_panel_size();
        let pre_window = if pre_panel.0 < pre_panel.1 {
            (pre_panel.1, pre_panel.0)
        } else {
            pre_panel
        };
        let pre_canvas = slot::screen::boot_canvas(pre_window);
        slot_ui::set_canvas(pre_canvas);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        (
            Some(pre_canvas),
            Some(slot::frontend::EarlyBootPrebake::spawn(
                root.clone(),
                pre_canvas,
                seed,
            )),
        )
    } else {
        (None, None)
    };
    // 音频设备在后台打开：立刻拿到 ring，ALSA 的装载不再卡在启动链上。
    // PaperPlane 直进书架且未开启开机 BIOS 动画时，把 ALSA 打开推迟到首帧上屏后，
    // 避免与首帧抢占 CPU/IO；开启 GBA BIOS 开机动画（含 PaperPlane 前端内置动画
    // 与 BaseOS）或 Fast-Resume 时立刻后台打开，确保开机动画与游戏首帧正常出声。
    let (sink, mut audio_gate) = if let Some(sink) = fast_resume_sink {
        (sink, None)
    } else if early_dumb_enabled && !paperplane_intro_active {
        let (s, g) = slot::audio::deferred_opened_sink_gated();
        (s, Some(g))
    } else {
        (slot::audio::deferred_opened_sink(), None)
    };
    slot::boot_time::mark("audio sink");
    // Open KmsDumbDisplay and claim DRM master BEFORE spawning `slot-egl-libs`
    // so `KmsPrepared::prepare` never races `/dev/dri/card0` master acquisition.
    let (mut paperplane_intro, mut preopened_dumb) = if paperplane_intro_active {
        match slot_gfx::KmsDumbDisplay::open_panel() {
            Ok(dumb) => match slot::boot_intro::PaperPlaneIntroPlayer::spawn(
                root.clone(),
                intro_cfg.clone(),
                dumb,
                sink.ring(),
                fast_resume,
            ) {
                Ok(player) => (Some(player), None),
                Err(dumb) => (None, Some(dumb)),
            },
            Err(err) => {
                eprintln!("slot: boot intro dumb display skipped: {err}");
                (None, None)
            }
        }
    } else {
        (None, None)
    };
    let egl_libs = if early_dumb_enabled {
        None
    } else {
        if paperplane_intro_active || (paperplane && fast_resume) {
            // Let `slot-audio-open` finish `dlopen("libasound.so.2")` (~22 ms)
            // before `slot-egl-libs` grabs glibc's `_dl_load_lock` for Mesa so
            // Fast-Resume's emulator thread sees the real ALSA sample rate and
            // draining consumer immediately instead of dropping startup audio.
            let wait_start = Instant::now();
            while sink.ring().sample_rate() == 0
                && wait_start.elapsed() < Duration::from_millis(150)
            {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        spawn_egl_preload()
    };
    // 着色器二进制缓存：首启编译并写卡，之后的启动直接加载（Mali 支持时）。
    // On Fast-Resume, defer DRM panel probing until `slot-egl-libs` is already
    // running in parallel so `kms prepare` starts ~100 ms earlier.
    let pre_canvas = pre_canvas.unwrap_or_else(|| {
        let pre_panel = NativeSurface::probe_panel_size();
        let pre_window = if pre_panel.0 < pre_panel.1 {
            (pre_panel.1, pre_panel.0)
        } else {
            pre_panel
        };
        let canvas = slot::screen::boot_canvas(pre_window);
        slot_ui::set_canvas(canvas);
        canvas
    });
    slot_gfx::set_program_cache(root.join("linkSlot/Metadata/glcache"));
    let warm_card = root.join(slot_store::cart_meta::DB_FILE).is_file();
    if !fast_resume {
        if !warm_card {
            slot::boot_time::mark("warm start");
            slot::root::warm(&root);
            slot::boot_time::mark("warm done");
        }
        if !(paperplane && warm_card) {
            slot::app::App::prefetch_boot_io(&root);
            slot::boot_time::mark("boot io done");
        }
    }
    // Remember whether BaseOS played the GBA BIOS boot animation BEFORE waiting
    // for the lock to disappear, so we never flash the old static bootlogo.bmp
    // between the final white BIOS frame and the shelf UI.
    // PaperPlane has no BaseOS boot-animation player (`baseos-boot-anim`);
    // the GBA BIOS intro is a BaseOS-only feature until a PaperPlane player
    // exists, so never wait for it or hold frames for it here.
    let boot_intro_active = if paperplane {
        paperplane_intro.is_some()
    } else {
        slot::boot_intro::is_anim_running() || intro_wanted
    };
    // Platform, Session/App, and input do not touch /dev/fb0 or OpenGL, so
    // build them while EGL dlopen and BaseOS's framebuffer boot animation are
    // still running; only surface/compositor/texture upload wait for fb0.
    let mut platform = DevicePlatform::new(root.clone());
    {
        use slot_power::Platform as _;
        platform.set_cpu_boost();
    }
    log_cpu_state("boost");
    eprintln!("slot: {}", platform.report());
    platform.trace_boot();
    slot::boot_time::mark("platform");
    if warm_card {
        slot::root::set_defer_warm(true);
        slot_store::cart_meta::set_defer_ensure_all(true);
    }
    let mut frontend = Frontend::boot_with_options(Box::new(platform), sink, fast_resume);
    slot_store::cart_meta::set_defer_ensure_all(false);
    slot::root::set_defer_warm(false);
    slot::boot_time::mark("frontend");
    // Probe panel canvas read-only before EGL/fb0 so both boot paths can run
    // CPU-only work while BaseOS's framebuffer boot animation is still playing:
    // - Normal boot: pre-bake CPU boot textures (paper, HUD/shadows, backdrop,
    //   vignette, wallpaper PNG decode).
    // - Fast-Resume: enable driven mode and spawn the libretro core + ROM
    //   decompression + resume.state restore on the worker thread BEFORE
    //   opening evdev input, so `DeviceInput::open` overlaps with `slot-emu`
    //   and `slot-egl-libs` instead of delaying `emu: loading`.
    slot_ui::set_canvas(pre_canvas);
    frontend.set_cpu_boost();
    if fast_resume {
        write_fast_resume_guard(&root);
        fast_resume_guard_armed = true;
        frontend.drive_emulator();
        frontend.prestart_fast_resume();
    } else {
        frontend.prefetch_cart_faces();
    }
    let mut input = DeviceInput::open(&root);
    slot::boot_time::mark("input");
    if !fast_resume {
        frontend.prebake_boot_faces_with(early_prebake.take());
    }
    // PaperPlane early software shelf UI: render the real, pixel-identical
    // shelf directly to a DRM dumb buffer while Mesa/Panfrost finishes loading
    // on `slot-egl-libs`, then seamlessly promote `Compositor` to OpenGL with
    // atomic CRTC handoff.  Disable via `SLOT_EARLY_DUMB=0` if needed.
    let mut menu_first_draw_marked = false;
    let intro_finished_dumb = paperplane_intro.take().and_then(|p| p.finish());
    let mut egl_pending = egl_libs;
    let mut egl_spawned = egl_pending.is_some();
    // Always route normal PaperPlane shelf boots through the software
    // compositor first (even after the BIOS intro): Frame 1 paints the shelf
    // immediately onto `early_dumb`, and Frame 2 promotes to OpenGL using the
    // proven `promote_to_gl` -> `release_master` -> `claim_master` handoff.
    let use_soft_compositor = early_dumb_enabled;
    let mut early_dumb = if let Some(dumb) = intro_finished_dumb.or_else(|| preopened_dumb.take()) {
        Some(dumb)
    } else if use_soft_compositor {
        match slot_gfx::KmsDumbDisplay::open_panel() {
            Ok(dumb) => Some(dumb),
            Err(err) => {
                eprintln!("slot: early dumb display skipped: {err}");
                None
            }
        }
    } else {
        None
    };
    let mut surface: Option<NativeSurface> = None;
    let (window, mut compositor, mut drawn) = if let Some(dumb) =
        early_dumb.as_ref().filter(|_| use_soft_compositor)
    {
        let window = dumb.size();
        let canvas = slot::screen::boot_canvas(window);
        slot_ui::set_canvas(canvas);
        let compositor = Compositor::new_software(canvas);
        eprintln!(
            "slot: display backend kms-dumb (early soft), panel {}x{}, canvas {}",
            window.0,
            window.1,
            slot::screen::describe(canvas)
        );
        slot::boot_time::mark("compositor (soft)");
        (window, compositor, false)
    } else {
        // Wait for BaseOS's framebuffer boot animation to finish before Mali EGL
        // claims /dev/fb0; scan, fonts, dlopen, SD warm-up, app boot, and CPU
        // texture pre-baking already ran in parallel.
        slot::boot_intro::wait_video_done(Duration::from_secs(7));
        let mut surf = match open_surface(egl_pending.take()) {
            Ok(surface) => surface,
            Err(e) => {
                drop(early_dumb.take());
                fatal(&format!("display: {e}"));
            }
        };
        eprintln!("slot: display backend {}", surf.backend_name());
        slot::boot_time::mark("surface");
        let panel = surf.window_size();
        // 转屏面板（fb 报竖着）要先摆正再选画布：一块 640×480 的面板会报 480×640，
        // 拿原始尺寸去判比例会把 4:3 认成未知，白白掉进缩放路径。
        let turned = panel.0 < panel.1;
        let window = if turned { (panel.1, panel.0) } else { panel };
        let canvas = slot::screen::boot_canvas(window);
        slot_ui::set_canvas(canvas);
        let mut compositor = match Compositor::new(&surf, canvas) {
            Ok(c) => c,
            Err(e) => {
                drop(early_dumb.take());
                fatal(&format!("compositor: {e}"));
            }
        };
        slot::boot_time::mark("compositor");
        let ccw = std::env::var("SLOT_ROTATE")
            .map(|v| v.trim().eq_ignore_ascii_case("ccw"))
            .unwrap_or(false);
        eprintln!(
            "slot: panel {}x{}, window {}x{}, canvas {}, turned {turned}, ccw {ccw}",
            panel.0,
            panel.1,
            window.0,
            window.1,
            slot::screen::describe(canvas)
        );
        if turned {
            if let Err(e) = compositor.set_panel_turn(panel, ccw) {
                drop(early_dumb.take());
                fatal(&format!("panel turn: {e}"));
            }
        }
        // 主菜单 / 未运行游戏保持省电；进游戏与快进由主循环按状态热切换。
        // The launcher is still showing its own boot splash.  Put our copy of that
        // logo on screen as soon as the compositor exists (~1 s instead of ~2.2 s)
        // and drop the first-frame marker, so the launcher stops waiting early.
        let boot_marker = std::env::var_os("SLOT_BOOT_MARKER");
        let mut drawn = false;
        if boot_marker.is_some()
            && !boot_intro_active
            && draw_boot_splash(&mut compositor, &root, window)
        {
            let splash_presented = surf.swap().is_ok();
            drawn = true;
            slot::boot_time::mark("first frame");
            if splash_presented {
                note_first_present(quickboot.as_ref(), &mut quickboot_published, false);
            }
            if let Some(path) = &boot_marker {
                let _ = std::fs::write(path, b"zh-lcd4-r2 first frame\n");
            }
            trace_first_frame();
        }
        surface = Some(surf);
        (window, compositor, drawn)
    };
    if !fast_resume {
        frontend.upload_boot_faces(&mut compositor);
        slot::boot_time::mark("faces");
    }
    // Always upload bezel up front so frames 1..DEFER_FRAMES render cleanly.
    frontend.upload_bezel(&mut compositor, window);
    slot::boot_time::mark("bezel");
    slot::boot_time::mark("drive emulator");
    frontend.drive_emulator();
    slot::boot_time::mark("drive emulator done");
    let mut pacer = Pacer::new();
    let mut ui_frame = false;
    let mut deferred_faces = false;
    let mut boot_wifi_done = false;
    let mut first_advance = true;
    let mut first_render = true;
    let mut frame_no = 0u32;
    let mut game_marked = false;
    // The full face ships on the card; parse it once the first frame is up so
    // the boot path only ever pays for the embedded subset.
    let mut full_face: Option<slot::font_load::FullFace> = None;
    let mut rom_warmer = slot::rom_warm::RomWarmer::spawn();
    let (mut frames, mut missed, mut early) = (0u32, 0u32, 0u32);
    // CPU 性能联动：主菜单 Eco；进游戏用生效档；快进临时 Max。
    // 首帧上屏后短暂保持 Max（最多 3 s，待完整字体与开机后台收尾完成再切回目标档），
    // 避免开机第 2 帧立刻降到 Eco 拖慢字体解析、贴图上传、书架首键响应与 Fast-Resume 初期帧率。
    let mut game_mode: Option<slot_store::CpuPerformanceMode> = None;
    let mut ff_active = false;
    let mut boot_boost_until: Option<Instant> = None;
    let mut full_font_ready = false;
    let mut pending_fast_resume_faces = fast_resume;
    let mut pending_font_changed = false;
    let fast_resume_wait_start = Instant::now();
    loop {
        pacer.wait();
        let began = Instant::now();
        frontend.advance(&mut input);
        if first_advance {
            first_advance = false;
            slot::boot_time::mark("first advance");
        }
        if frontend.take_hostmode_request() {
            let root = frontend.app().root().map(|p| p.to_path_buf());
            let ready = match root.as_deref() {
                Some(root) => match slot::linkdock::probe(root) {
                    slot::linkdock::HostModeProbe::Ready => true,
                    slot::linkdock::HostModeProbe::NotReady { code }
                    | slot::linkdock::HostModeProbe::Unavailable { code } => {
                        frontend.refuse_hostmode(&code);
                        false
                    }
                },
                None => {
                    frontend.refuse_hostmode("unavailable");
                    false
                }
            };
            if ready {
                match slot::linkdock::write_request_tmp("auto") {
                    Ok(draft) => {
                        frontend.prepare_hostmode_handoff();
                        match draft.commit() {
                            Ok(()) => {
                                drop(early_dumb.take());
                                eprintln!("slot: linkdock handoff requested, exiting 75");
                                use std::io::Write;
                                let _ = std::io::stderr().flush();
                                std::process::exit(slot::linkdock::EXIT_HOSTMODE_REQUEST);
                            }
                            Err(err) => {
                                eprintln!("slot: linkdock request commit failed: {err}");
                                frontend.refuse_hostmode("failed");
                            }
                        }
                    }
                    Err(err) => {
                        eprintln!("slot: linkdock request write failed: {err}");
                        frontend.refuse_hostmode("failed");
                    }
                }
            }
        }
        // Fast-Resume 纯游戏画面期间不阻塞主线程做 UI 贴图上传 / 字体重建；
        // 一旦打开游戏菜单、电源菜单、联机弹窗或退回书架，在当帧渲染前立刻补齐。
        // HUD 也算：toast（存/读档、着色器…）和音量/亮度条在游戏里就要画，
        // 它们等不到"打开菜单"那一步。
        let hud_needs_faces = frontend.app().hud_needs_faces();
        let gameplay_unobstructed = frontend.app().is_gameplay_unobstructed();
        if pending_fast_resume_faces && (!gameplay_unobstructed || hud_needs_faces) {
            pending_fast_resume_faces = false;
            frontend.start_label_check();
            frontend.upload_boot_faces(&mut compositor);
            frontend.upload_deferred_faces(&mut compositor);
            slot::boot_time::mark("faces (fast-resume lazy)");
        }
        if pending_font_changed && !gameplay_unobstructed {
            pending_font_changed = false;
            frontend.on_font_changed(&mut compositor);
        }
        // 游戏态 / 单游戏覆盖 / 平台默认 / 核心切换都会改变生效档位，
        // 每帧重新解析（cpufreq 层去重，未变则不写 sysfs）。
        let now_game = frontend.app().performance_mode();
        if now_game != game_mode {
            game_mode = now_game;
        }
        let now_ff = frontend.fast_forwarding();
        let boot_settling = boot_boost_until.is_some_and(|until| {
            Instant::now() < until && !(full_font_ready && frame_no >= DEFER_FRAMES)
        });
        if boot_boost_until.is_some() && !boot_settling {
            boot_boost_until = None;
        }
        enum WantedCpu {
            Mode(slot_store::CpuPerformanceMode),
            Boost,
            Shelf,
        }
        let wanted = if now_ff {
            WantedCpu::Mode(slot_store::CpuPerformanceMode::Max)
        } else if boot_settling || compositor.is_software() || frontend.app().is_inserting() {
            WantedCpu::Boost
        } else if let Some(mode) = game_mode {
            WantedCpu::Mode(if paperplane {
                paperplane_game_mode(mode, frontend.app().platform(), frontend.app().core().id())
            } else {
                mode
            })
        } else if frontend.app().in_arcade_ui() {
            WantedCpu::Mode(slot_store::CpuPerformanceMode::Balanced)
        } else {
            WantedCpu::Shelf
        };
        if now_ff != ff_active {
            ff_active = now_ff;
        }
        if ui_frame {
            match wanted {
                WantedCpu::Mode(mode) => frontend.set_cpu_performance(mode),
                WantedCpu::Boost => frontend.set_cpu_boost(),
                WantedCpu::Shelf => frontend.set_cpu_shelf(),
            }
        }
        if frontend.restarting() {
            if fast_resume_guard_armed {
                fast_resume_guard_armed = false;
                clear_fast_resume_guard(&root);
            }
            drop(early_dumb.take());
            frontend.restart();
        }
        if frontend.repairing() {
            if fast_resume_guard_armed {
                fast_resume_guard_armed = false;
                clear_fast_resume_guard(&root);
            }
            drop(early_dumb.take());
            frontend.repair();
        }
        if frontend.powering_off() {
            if fast_resume_guard_armed {
                fast_resume_guard_armed = false;
                clear_fast_resume_guard(&root);
            }
            drop(early_dumb.take());
            frontend.poweroff();
            frontend.shutdown();
            return;
        }
        // Suspend-to-RAM requested from the Web UI (POST /api/suspend): flush
        // saves, run PaperPlane's ppwifi/ppbt suspend hooks, write `mem`
        // (blocks until wake), then resume hooks and re-acquire the display.
        if frame_no % 15 == 0 && slot::suspend::take_request(&slot::suspend::run_dir()) {
            frontend.prepare_suspend();
            let env = slot::suspend::SuspendEnv::current();
            slot::boot_time::mark("suspend");
            match slot::suspend::enter(&env) {
                Ok(()) => {
                    if let Some(surf) = surface.as_mut() {
                        let _ = surf.make_current();
                    }
                    slot::boot_time::mark("resumed");
                }
                Err(err) => eprintln!("slot: suspend: {err}"),
            }
        }
        let step_timeout = if fast_resume && !game_marked {
            FIRST_GAME_STEP_TIMEOUT
        } else {
            STEP_TIMEOUT
        };
        let stepped = frontend.step_emulator(pacer.period, step_timeout);
        if stepped && !game_marked {
            game_marked = true;
            slot::boot_time::mark("first game frame");
        }
        // On Fast-Resume after a boot animation or on the early software dumb
        // path, avoid swapping an empty black frame while the emulator
        // finishes ROM/state loading (capped in case the core fails).
        let hold_limit = if compositor.is_software() {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(3)
        };
        let hold_black_swap = !ui_frame
            && fast_resume
            && (boot_intro_active || compositor.is_software())
            && !game_marked
            && (frontend.app().is_inserting() || gameplay_unobstructed)
            && fast_resume_wait_start.elapsed() < hold_limit;
        if hold_black_swap {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }
        // Promote software compositor to OpenGL as soon as background EGL/Mesa
        // preload finishes (or immediately if the user launches a game/arcade).
        let egl_ready = egl_spawned && egl_pending.as_ref().is_none_or(|h| h.is_finished());
        let need_gl_now =
            (!fast_resume && frontend.app().is_inserting()) || frontend.app().in_arcade_ui();
        if compositor.is_software() && ui_frame && (egl_ready || need_gl_now) {
            let surf = match open_surface(egl_pending.take()) {
                Ok(s) => s,
                Err(e) => {
                    drop(early_dumb.take());
                    frontend.shutdown();
                    fatal(&format!("display: {e}"));
                }
            };
            eprintln!("slot: display backend {}", surf.backend_name());
            slot::boot_time::mark("surface");
            if let Err(e) = compositor.promote_to_gl(&surf) {
                drop(early_dumb.take());
                frontend.shutdown();
                fatal(&format!("compositor promote: {e}"));
            }
            slot::boot_time::mark("gl promoted");
            surface = Some(surf);
        }
        frontend.render(&mut compositor, window);
        if first_render {
            first_render = false;
            slot::boot_time::mark("first render");
        }
        frame_no += 1;
        // On Fast-Resume, wait until the first real game frame is rendered
        // before spawning deferred font/bootlogo/logsync work so they never
        // compete with ROM decompression or state restore.
        if frame_no >= DEFER_FRAMES && (!fast_resume || (game_marked && !compositor.is_software())) {
            if let Some(card) = deferred.take() {
                frontend.start_label_check();
                spawn_fonts(card.clone());
                let logo = card;
                let _ = std::thread::Builder::new()
                    .name("slot-bootlogo".into())
                    .spawn(move || {
                        lower_thread_priority();
                        slot::app::App::finish_deferred_boot_io(&logo);
                        if paperplane {
                            slot_power::configure_short_press_power_on(Some(&logo));
                        }
                        if let Err(error) = slot_store::cart_meta::flush_deferred_ensure_all() {
                            eprintln!("slot: deferred cart metadata: {error}");
                        }
                        if warm_card {
                            slot::root::ensure(&logo);
                            let purged = slot::root::purge_legacy_carts(&logo);
                            if purged > 0 {
                                eprintln!(
                                    "slot: carts: removed {purged} legacy stock nameplate(s)"
                                );
                            }
                        }
                        slot::boot_time::mark("bootlogo start");
                        slot::bootlogo::refresh(&logo);
                        slot::boot_intro::sync_follow_mask_on_boot(&logo, window);
                        slot::boot_time::mark("bootlogo done");
                    });
                let _ = std::thread::Builder::new()
                    .name("slot-logsync".into())
                    .spawn(sync_log_writes);
            }
        }
        if fast_resume_guard_armed && game_marked && frame_no >= DEFER_FRAMES + 30 {
            fast_resume_guard_armed = false;
            clear_fast_resume_guard(&root);
        }
        // 普通启动（进书架）时按 Web 设置里的「开机自动连接」把 WiFi 拉起来；
        // Fast-Resume 直接进游戏的那次不连。
        if frame_no >= DEFER_FRAMES && !boot_wifi_done && !compositor.is_software() {
            boot_wifi_done = true;
            if !fast_resume && slot::linkcfg::read(&root).wifi.auto_connect_on_boot {
                let _ = slot::sync_job::WifiWarmup::start(&root);
            }
        }
        if !ui_frame && !compositor.is_software() {
            slot::boot_intro::wait_video_done(Duration::from_secs(7));
        }
        let swap = Instant::now();
        let work = swap - began;
        if compositor.is_software() {
            if compositor.take_software_dirty() {
                if let (Some(dumb), Some((w, h, rgba))) =
                    (early_dumb.as_mut(), compositor.software_frame())
                {
                    if let Err(e) = dumb.present_rgba(w, h, rgba) {
                        eprintln!("slot: early dumb present failed: {e}");
                    }
                }
            }
        } else if let Some(surf) = surface.as_mut() {
            if let Some(dumb) = early_dumb.as_mut() {
                dumb.release_master();
                surf.claim_master();
            }
            if let Err(e) = surf.swap() {
                drop(early_dumb.take());
                eprintln!("slot: {e}");
                frontend.shutdown();
                fatal(&format!("swap: {e}"));
            }
            if let Some(dumb) = early_dumb.take() {
                dumb.handoff();
                slot::boot_time::mark("gl handoff");
            }
        }
        if !ui_frame {
            ui_frame = true;
            boot_boost_until = Some(Instant::now() + BOOT_BOOST_CAP);
            slot::boot_time::mark("first ui frame");
            if let Some(mut gate) = audio_gate.take() {
                gate.release();
            }
            if !menu_first_draw_marked {
                menu_first_draw_marked = true;
                slot_device::paperplane::mark_menu_first_draw();
            }
            note_first_present(
                quickboot.as_ref(),
                &mut quickboot_published,
                !fast_resume,
            );
            if compositor.is_software() && !egl_spawned {
                egl_pending = spawn_egl_preload();
                egl_spawned = true;
            }
        }
        // M2 cache-first reconciliation: starts only after the first frame and
        // only consumes a changed list while the normal lazy shelf is idle.
        // This path is never armed for cache miss/full-scan boots.
        frontend.poll_background_library_update();
        // 菜单/联机/收藏页才用得到的贴图留到首帧之后补齐：它们的光栅化
        // 和上传以前卡在书架首帧前面（~250 ms）。
        if !deferred_faces && !compositor.is_software() {
            deferred_faces = true;
            // Fast-Resume 把 deferred 的一批推迟到游戏首帧之后（见上面的
            // `frame_no >= DEFER_FRAMES` 分支），这里不能在开机首帧后提前做，
            // 否则会拖住正在恢复的那一帧。
            if !fast_resume {
                frontend.upload_deferred_faces(&mut compositor);
                let card = root.clone();
                let warm_core =
                    slot_store::Core::parse(frontend.app().platform().machine().default_core)
                        .unwrap_or_default();
                let _ = std::thread::Builder::new()
                    .name("slot-bootlogo".into())
                    .spawn(move || {
                        lower_thread_priority();
                        slot::app::App::finish_deferred_boot_io(&card);
                        if paperplane {
                            slot_power::configure_short_press_power_on(Some(&card));
                        }
                        if let Err(error) = slot_store::cart_meta::flush_deferred_ensure_all() {
                            eprintln!("slot: deferred cart metadata: {error}");
                        }
                        if warm_card {
                            slot::root::ensure(&card);
                            let purged = slot::root::purge_legacy_carts(&card);
                            if purged > 0 {
                                eprintln!(
                                    "slot: carts: removed {purged} legacy stock nameplate(s)"
                                );
                            }
                        }
                        slot::core::warm_core_cache(&card, warm_core);
                        slot::boot_time::mark("bootlogo start");
                        slot::bootlogo::refresh(&card);
                        slot::boot_intro::sync_follow_mask_on_boot(&card, window);
                        slot::boot_time::mark("bootlogo done");
                    });
                let _ = std::thread::Builder::new()
                    .name("slot-logsync".into())
                    .spawn(sync_log_writes);
            }
        }
        if full_face.is_none()
            && ui_frame
            && !compositor.is_software()
            && !frontend.app().is_inserting()
            && boot_boost_until.is_none()
        {
            full_face = Some(slot::font_load::FullFace::spawn(
                &root,
                frontend.app().boot_font_texts(),
            ));
        }
        if deferred_faces {
            rom_warmer.set_focus(frontend.app().focused_shelf_rom());
        }
        if full_face.as_ref().is_some_and(|face| face.take_done()) {
            full_font_ready = true;
            if frontend.app().is_gameplay_unobstructed() {
                pending_font_changed = true;
            } else {
                frontend.on_font_changed(&mut compositor);
            }
        }
        let swap_took = swap.elapsed();
        slot::latency::swapped(swap_took.as_secs_f64() * 1000.0);
        let dropped = pacer.swapped(work, swap_took > Duration::from_millis(1));
        if slot::latency::tracing() {
            frames += 1;
            missed += u32::from(dropped);
            early += u32::from(swap_took > pacer.period / 2);
            if frames == 600 {
                eprintln!(
                    "slot: pace: 600 frames, {missed} missed a latch, {early} drawn early, work {:.1} ms, period {:.2} ms",
                    pacer.work.as_secs_f64() * 1e3,
                    pacer.period.as_secs_f64() * 1e3
                );
                (frames, missed, early) = (0, 0, 0);
            }
        }
        if !drawn {
            drawn = true;
            slot::boot_time::mark("first frame");
            if let Some(path) = std::env::var_os("SLOT_BOOT_MARKER") {
                if let Err(err) = std::fs::write(path, b"zh-lcd4-r2 first frame\n") {
                    eprintln!("slot: boot marker: {err}");
                }
            }
            trace_first_frame();
        }
        let min_frame = if compositor.is_software() && game_marked {
            pacer.period
        } else {
            MIN_FRAME
        };
        if let Some(left) = min_frame.checked_sub(began.elapsed()) {
            std::thread::sleep(left);
        }
    }
}

fn lower_thread_priority() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::nice(10);
    }
}

fn spawn_fonts(root: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("slot-fonts".into())
        .spawn(move || {
            lower_thread_priority();
            std::thread::scope(|s| {
                let h_boot = s.spawn(|| {
                    slot::font_load::install_cached_boot_font(&root);
                    let _ = slot_ui::text::label_font();
                });
                slot_ui::warm_symbols_font();
                let _ = h_boot.join();
            });
            slot::boot_time::mark("fonts ready");
        });
}

fn sync_log_writes() {
    lower_thread_priority();
    let mut synced = 0;
    loop {
        std::thread::sleep(LOG_SYNC);
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(2, &mut st) } != 0 {
            return;
        }
        if st.st_size != synced {
            #[cfg(target_os = "linux")]
            unsafe {
                libc::fsync(2);
            }
            synced = st.st_size;
        }
    }
}

/// Paint the boot logo (the same bitmap the firmware shows) over the whole
/// panel.  Returns false when no decodable logo exists: in that case the
/// bootloader's own splash is a better picture than a black frame.
fn draw_boot_splash(
    compositor: &mut Compositor,
    root: &std::path::Path,
    window: (u32, u32),
) -> bool {
    let mut logo = None;
    for name in [slot::bootlogo::USER_LOGO, slot::bootlogo::CARD_LOGO] {
        let Ok(bytes) = std::fs::read(root.join(name)) else {
            continue;
        };
        if let Some(decoded) = slot::bootlogo::decode(&bytes) {
            logo = Some(decoded);
            break;
        }
    }
    let Some(logo) = logo else {
        return false;
    };
    let (panel_w, panel_h) = window;
    if panel_w == 0 || panel_h == 0 {
        return false;
    }
    // Fill the whole panel with the picture: the boot screen should show the
    // image, not a centred copy with a black frame around it.
    let filled = slot::bootlogo::cover(&logo, (panel_w as usize, panel_h as usize));
    let mut rgba = Vec::with_capacity(filled.rgb.len() * 4);
    for pixel in &filled.rgb {
        rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
    }
    let tex = compositor.create_texture(panel_w, panel_h, &rgba);
    compositor.fit(window);
    compositor.begin_frame();
    compositor.draw_list(&[Draw::Tex {
        x: 0.0,
        y: 0.0,
        w: panel_w as f32,
        h: panel_h as f32,
        tex,
        alpha: 1.0,
    }]);
    compositor.end_frame(window);
    compositor.delete_texture(tex);
    true
}
