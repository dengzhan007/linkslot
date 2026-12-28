use std::path::PathBuf;
use std::time::{Duration, Instant};

use slot::boot_boost::{
    boot_boost_state, full_face_spawn_allowed, BootBoostState, BOOT_BOOST_CAP, DEFER_FRAMES,
};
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

/// CPU-only boot splash pixels prepared off the main thread. The RGBA buffer is
/// exactly what the old synchronous `draw_boot_splash` uploaded, so moving the
/// decode/scale work does not change the image or its filtering.
struct BootSplashFace {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

/// One-shot accounting for the interval between entering the device loop and
/// the first successful UI swap. The timestamps stay in boot_time's memory
/// buffer until that swap, so this does not add an SD write to startup.
struct FirstFrameProbe {
    started: Instant,
    loops: u32,
    step_calls: u32,
    stepped_true: u32,
    hold_skips: u32,
    pacer_wait_us: u64,
    advance_us: u64,
    post_advance_us: u64,
    step_emulator_us: u64,
    hold_wait_us: u64,
    render_us: u64,
    post_render_pre_swap_us: u64,
    swap_us: u64,
}

impl FirstFrameProbe {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            loops: 0,
            step_calls: 0,
            stepped_true: 0,
            hold_skips: 0,
            pacer_wait_us: 0,
            advance_us: 0,
            post_advance_us: 0,
            step_emulator_us: 0,
            hold_wait_us: 0,
            render_us: 0,
            post_render_pre_swap_us: 0,
            swap_us: 0,
        }
    }

    fn add_us(slot: &mut u64, elapsed: Duration) {
        *slot = slot.saturating_add(elapsed.as_micros().min(u64::MAX as u128) as u64);
    }

    fn report(&self, end: Instant) -> String {
        let total_us = end
            .saturating_duration_since(self.started)
            .as_micros()
            .min(u64::MAX as u128) as u64;
        let accounted = self
            .pacer_wait_us
            .saturating_add(self.advance_us)
            .saturating_add(self.post_advance_us)
            .saturating_add(self.step_emulator_us)
            .saturating_add(self.hold_wait_us)
            .saturating_add(self.render_us)
            .saturating_add(self.post_render_pre_swap_us)
            .saturating_add(self.swap_us);
        let other_us = total_us.saturating_sub(accounted);
        let ms = |us: u64| format!("{:.3}ms", us as f64 / 1000.0);
        format!(
            "total={} pacer_wait={} advance={} post_advance={} step_emulator={} hold_wait={} render={} post_render_pre_swap={} swap={} other={} loops={} step_calls={} stepped_true={} hold_skips={}",
            ms(total_us),
            ms(self.pacer_wait_us),
            ms(self.advance_us),
            ms(self.post_advance_us),
            ms(self.step_emulator_us),
            ms(self.hold_wait_us),
            ms(self.render_us),
            ms(self.post_render_pre_swap_us),
            ms(self.swap_us),
            ms(other_us),
            self.loops,
            self.step_calls,
            self.stepped_true,
            self.hold_skips,
        )
    }
}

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
    // Optional sparse Fast-Resume cache. Installed before any emulator/core can
    // load a ROM; absent or invalid files transparently fall back to raw reads.
    slot_retro::fastrom::set_cache_path(root.join(slot_card_ops::settings::FASTROM_CACHE_REL));
    let initial_fastrom_cache = slot_card_ops::settings::fastrom_cache(&root);
    slot_retro::fastrom::set_runtime_enabled(initial_fastrom_cache);
    // Let a Web-side toggle take effect without rebooting. A 1 Hz low-priority
    // watcher only reads a tiny config file and updates one atomic; an in-flight
    // builder checks the atomic between page batches and removes its temp file.
    let fastrom_watch_root = root.clone();
    let _ = std::thread::Builder::new()
        .name("slot-fastrom-setting".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 19);
            }
            loop {
                std::thread::sleep(Duration::from_secs(1));
                slot_retro::fastrom::set_runtime_enabled(
                    slot_card_ops::settings::fastrom_cache(&fastrom_watch_root),
                );
            }
        });
    // Large optional picker/swap sprites live on the card under assets/ui in
    // device builds; nothing is read here.  Each is loaded once, lazily, by
    // the post-first-frame UI-face worker or when its picker is opened.
    let _ = slot_ui::assets::install_root(&root.join("System/linkSlot/assets/ui"));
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
    let fast_rom_prefetch = slot::rom_warm::FastRomPrefetch::from_env();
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
    let (mut pre_window, pre_canvas, mut early_prebake) = if !fast_resume {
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
            Some(pre_window),
            Some(pre_canvas),
            Some(slot::frontend::EarlyBootPrebake::spawn(
                root.clone(),
                pre_canvas,
                seed,
            )),
        )
    } else {
        (None, None, None)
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
        let window = if pre_panel.0 < pre_panel.1 {
            (pre_panel.1, pre_panel.0)
        } else {
            pre_panel
        };
        pre_window = Some(window);
        let canvas = slot::screen::boot_canvas(window);
        slot_ui::set_canvas(canvas);
        canvas
    });
    let pre_window = pre_window.expect("pre_window resolved with pre_canvas");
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
    // PaperPlane plays the GBA BIOS intro through its own built-in player;
    // BaseOS relies on `baseos-boot-anim`.  Read the capability-gated config so
    // a stock BaseOS without the helper keeps its default static boot.
    let effective_intro_cfg = slot::boot_intro::effective_config(&root);
    let anim_running = slot::boot_intro::is_anim_running();
    let video_done = std::path::Path::new(slot::boot_intro::VIDEO_DONE_PATH).exists();
    let boot_intro_active = if paperplane {
        paperplane_intro.is_some()
    } else {
        anim_running
            || (effective_intro_cfg.mode == slot::boot_intro::BootIntroMode::GbaBios
                && (!effective_intro_cfg.fast_resume_only || fast_resume)
                && slot::boot_intro::cache_ready(&root))
    };
    // One buffered line explains when a gap is BaseOS's boot animation holding
    // the display, and when there is simply nothing to wait for.
    slot::boot_time::note(
        "boot-path",
        format!(
            "fast_resume={fast_resume} anim_running={anim_running} video_done={video_done} intro_mode={} intro_fast_resume_only={} intro_active={boot_intro_active}",
            effective_intro_cfg.mode.as_str(),
            effective_intro_cfg.fast_resume_only
        ),
    );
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
    if fast_resume {
        // The app/save state is now known. Start pulling the smaller encoded
        // sparse cache into memory while the core is prepared; the emulator
        // loader consumes (or waits for) this exact buffer instead of a second
        // card read. SLOT_FASTROM_PRELOAD=0 keeps an A/B/rollback path.
        slot_retro::fastrom::start_preload();
    }
    // Start in the waiting reveal state: the top shelf title shows the light
    // skeleton and generated cart labels omit their dynamic title until the
    // card's full face is ready (or the fallback timeout fires).
    frontend.begin_title_wait();
    slot::boot_time::mark("frontend");
    // Probe panel canvas read-only before EGL/fb0 so both boot paths can run
    // CPU-only work while BaseOS's framebuffer boot animation is still playing:
    // - Normal boot: pre-bake CPU boot textures (paper, HUD/shadows, backdrop,
    //   vignette, wallpaper PNG decode).
    // - Fast-Resume: enable driven mode and spawn the libretro core + ROM
    //   decompression + resume.state restore on the worker thread BEFORE
    //   opening evdev input, so `DeviceInput::open` overlaps with `slot-emu`
    //   and `slot-egl-libs` instead of delaying `emu: loading`.
    let boot_marker = std::env::var_os("SLOT_BOOT_MARKER");
    let want_boot_splash = boot_marker.is_some() && !boot_intro_active;
    // Decode, cover-scale and convert the launch picture on a low-priority
    // worker while EGL/compositor and the emulator restore run in parallel.
    // The main thread still owns the GL upload/draw; it must never read a PNG
    // and resample 720x480 pixels on the first-frame critical path.
    let boot_splash_prep = if want_boot_splash && !early_dumb_enabled {
        let root = root.clone();
        std::thread::Builder::new()
            .name("slot-boot-splash".into())
            .spawn(move || {
                lower_thread_priority();
                let prepared = prepare_boot_splash(&root, pre_window);
                slot::boot_time::mark("logo prepared");
                prepared
            })
            .ok()
            .inspect(|_| slot::boot_time::mark("logo prep spawned"))
    } else {
        None
    };
    slot_ui::set_canvas(pre_canvas);
    frontend.set_cpu_boost();
    if fast_resume {
        write_fast_resume_guard(&root);
        fast_resume_guard_armed = true;
        let prefetch_rom = frontend.app().seated_cart().map(|cart| cart.rom.clone());
        if let Some(rom) = prefetch_rom.as_deref() {
            slot::rom_warm::trigger_fast_resume_prefetch(
                fast_rom_prefetch,
                slot::rom_warm::FastRomTrigger::BeforeCore,
                rom,
            );
        }
        frontend.drive_emulator();
        frontend.prestart_fast_resume();
        if let Some(rom) = prefetch_rom.as_deref() {
            slot::rom_warm::trigger_fast_resume_prefetch(
                fast_rom_prefetch,
                slot::rom_warm::FastRomTrigger::AfterLaunch,
                rom,
            );
        }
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
        let mut drawn = false;
        if want_boot_splash {
            let prepared = match boot_splash_prep {
                Some(worker) => match worker.join() {
                    Ok(prepared) => prepared,
                    Err(_) => {
                        let prepared = prepare_boot_splash(&root, window);
                        slot::boot_time::mark("logo prepared");
                        prepared
                    }
                },
                None => {
                    // Either this is a PaperPlane early-soft boot that fell back
                    // to GL, or the worker thread could not be created: keep
                    // the synchronous preparation as the fallback path.
                    let prepared = prepare_boot_splash(&root, window);
                    slot::boot_time::mark("logo prepared");
                    prepared
                }
            };
            if let Some(face) = prepared {
                slot::boot_time::mark("logo join done");
                if draw_boot_splash(&mut compositor, &face, window) {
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
            }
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
    let mut first_probe = FirstFrameProbe::new();
    let mut frame_no = 0u32;
    let mut game_marked = false;
    let mut fastrom_cache_due: Option<Instant> = None;
    let mut fastrom_cache_scheduled = false;
    // The full face ships on the card; parse it once the first frame is up so
    // the boot path only ever pays for the embedded subset.
    let mut full_face: Option<slot::font_load::FullFace> = None;
    let mut boot_reveal = slot::font_load::BootReveal::new(slot::font_load::FULL_FACE_UI_TIMEOUT);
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
        // Only the iterations up to and including the first successful render
        // are timed. After that first_render stays false unless this iteration
        // is the one carrying the first UI swap.
        let trace_first = first_render;
        if trace_first {
            first_probe.loops += 1;
        }
        let pacer_start = trace_first.then(Instant::now);
        pacer.wait();
        if let Some(start) = pacer_start {
            FirstFrameProbe::add_us(&mut first_probe.pacer_wait_us, start.elapsed());
        }
        let began = Instant::now();
        let advance_start = trace_first.then(Instant::now);
        frontend.advance(&mut input);
        if let Some(start) = advance_start {
            FirstFrameProbe::add_us(&mut first_probe.advance_us, start.elapsed());
        }
        let post_advance_start = trace_first.then(Instant::now);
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
        if frontend.take_app_handoff() {
            // 应用卡带走 `exit 74 + /run/linkslot-app.request`：launch.sh 看到
            // 74 会拉起 `linkslot --supervise-app`，应用结束后再重启本进程。
            drop(early_dumb.take());
            eprintln!("slot: app handoff requested, exiting 74");
            use std::io::Write;
            let _ = std::io::stderr().flush();
            std::process::exit(slot_apps::handoff::EXIT_APP_REQUEST);
        }
        // Fast-Resume 纯游戏画面期间不阻塞主线程做 UI 贴图上传 / 字体重建；
        // 一旦打开游戏菜单、电源菜单、联机弹窗或退回书架，在当帧渲染前立刻补齐。
        // HUD 也算：toast（存/读档、着色器…）和音量/亮度条在游戏里就要画，
        // 它们等不到"打开菜单"那一步。
        let hud_needs_faces = frontend.app().hud_needs_faces();
        let gameplay_unobstructed = frontend.app().is_gameplay_unobstructed();
        // Fast-Resume already has our static launch image on screen while the
        // core restores state. Use that wait window to upload the boot UI/deferred
        // faces; previously this ~410 ms batch waited until the first menu press
        // and delayed the user's first in-game MENU response.
        let warming_fast_resume_frame = fast_resume && !ui_frame && !game_marked;
        if pending_fast_resume_faces
            && (warming_fast_resume_frame || !gameplay_unobstructed || hud_needs_faces)
        {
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
        let boost_state =
            boot_boost_state(boot_boost_until, Instant::now(), full_font_ready, frame_no);
        let boot_settling = boost_state.settling();
        let boost_exit = match boost_state {
            BootBoostState::ExitedReady | BootBoostState::ExitedCap => Some(boost_state),
            BootBoostState::Active | BootBoostState::Inactive => None,
        };
        if boost_exit.is_some() {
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
        if let Some(reason) = boost_exit.and_then(BootBoostState::mark) {
            slot::boot_time::mark(reason);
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
        if let Some(start) = post_advance_start {
            FirstFrameProbe::add_us(&mut first_probe.post_advance_us, start.elapsed());
        }
        let step_start = trace_first.then(Instant::now);
        let step_timeout = if fast_resume && !game_marked {
            FIRST_GAME_STEP_TIMEOUT
        } else {
            STEP_TIMEOUT
        };
        let stepped = frontend.step_emulator(pacer.period, step_timeout);
        if let Some(start) = step_start {
            FirstFrameProbe::add_us(&mut first_probe.step_emulator_us, start.elapsed());
            first_probe.step_calls += 1;
            if stepped {
                first_probe.stepped_true += 1;
            }
        }
        if stepped && !game_marked {
            game_marked = true;
            slot::boot_time::mark("first game frame");
        }
        // One-time background sparse cache build after gameplay has settled.
        // Raw loads and Fast-Resume loads both arrive here once the game is
        // actually running; the worker only writes via an atomic temp rename.
        if game_marked
            && !fastrom_cache_scheduled
            && slot_retro::fastrom::cache_enabled()
        {
            let due = *fastrom_cache_due
                .get_or_insert_with(|| Instant::now() + Duration::from_secs(8));
            if Instant::now() >= due {
                fastrom_cache_scheduled = true;
                if let (Some(cache), Some(rom)) = (
                    slot_retro::fastrom::cache_path().map(std::path::Path::to_path_buf),
                    frontend.app().seated_cart().map(|cart| cart.rom.clone()),
                ) {
                    slot::rom_warm::spawn_fast_rom_sparse_cache_build(cache, rom);
                }
            }
        }
        // On Fast-Resume keep either the final BaseOS animation frame, the
        // PaperPlane early-soft compositor's last frame, or our already-drawn
        // launch image on screen instead of swapping an empty frame while the
        // emulator finishes restoring state (capped in case the core fails).
        let hold_limit = if compositor.is_software() {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(3)
        };
        let hold_black_swap = !ui_frame
            && fast_resume
            && (boot_intro_active || compositor.is_software() || drawn)
            && !game_marked
            && (frontend.app().is_inserting() || gameplay_unobstructed)
            && fast_resume_wait_start.elapsed() < hold_limit;
        let hold_start = trace_first.then(Instant::now);
        if hold_black_swap {
            std::thread::sleep(Duration::from_millis(8));
            if let Some(start) = hold_start {
                FirstFrameProbe::add_us(&mut first_probe.hold_wait_us, start.elapsed());
                first_probe.hold_skips += 1;
            }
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
        let render_start = trace_first.then(Instant::now);
        frontend.render(&mut compositor, window);
        if let Some(start) = render_start {
            FirstFrameProbe::add_us(&mut first_probe.render_us, start.elapsed());
        }
        if first_render {
            first_render = false;
            slot::boot_time::mark("first render");
        }
        let post_render_start = trace_first.then(Instant::now);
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
            slot::boot_time::mark("first swap wait start");
            slot::boot_intro::wait_video_done(Duration::from_secs(7));
            slot::boot_time::mark("first swap wait end");
        }
        let swap = Instant::now();
        let work = swap - began;
        if let Some(start) = post_render_start {
            FirstFrameProbe::add_us(&mut first_probe.post_render_pre_swap_us, start.elapsed());
        }
        let swap_start = trace_first.then(Instant::now);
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
        if let Some(start) = swap_start {
            FirstFrameProbe::add_us(&mut first_probe.swap_us, start.elapsed());
        }
        if trace_first {
            let report = first_probe.report(Instant::now());
            slot::boot_time::note("first-frame-probe", report);
        }
        if let Some(detail) = frontend.take_pending_menu_present() {
            slot::menu_diag::log(
                "render-menu-presented",
                format!("frame={frame_no} swap_ok=true {detail}"),
            );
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
        // Start the full-face worker as soon as the first UI frame is up on
        // normal boot, even while the temporary Max boost is still active, so
        // the parse overlaps the boost window instead of waiting it out.  On
        // PaperPlane's early-soft compositor keep waiting for the GL handoff so
        // the font parse never competes with Mesa/Panfrost startup.
        if full_face.is_none()
            && !compositor.is_software()
            && full_face_spawn_allowed(
                ui_frame,
                fast_resume,
                frontend.app().is_inserting(),
                boot_boost_until.is_some(),
            )
        {
            full_face = Some(slot::font_load::FullFace::spawn(
                &root,
                frontend.app().boot_font_texts(),
            ));
            slot::boot_time::mark("full font spawn");
        }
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
        if deferred_faces {
            rom_warmer.set_focus(frontend.app().focused_shelf_rom());
        }
        match boot_reveal.poll(full_face.as_ref(), Instant::now()) {
            slot::font_load::FullFaceUpdate::Ready => {
                full_font_ready = true;
                slot::boot_time::mark("full font ready");
                if frontend.app().is_gameplay_unobstructed() {
                    pending_font_changed = true;
                } else {
                    frontend.on_font_changed(&mut compositor);
                }
            }
            slot::font_load::FullFaceUpdate::Fallback => {
                frontend.begin_title_fallback(Instant::now());
            }
            slot::font_load::FullFaceUpdate::None => {}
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
fn prepare_boot_splash(root: &std::path::Path, window: (u32, u32)) -> Option<BootSplashFace> {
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
    let logo = logo?;
    let (panel_w, panel_h) = window;
    if panel_w == 0 || panel_h == 0 {
        return None;
    }
    // Fill the whole panel with the picture: the boot screen should show the
    // image, not a centred copy with a black frame around it.
    let filled = slot::bootlogo::cover(&logo, (panel_w as usize, panel_h as usize));
    let mut rgba = Vec::with_capacity(filled.rgb.len() * 4);
    for pixel in &filled.rgb {
        rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
    }
    Some(BootSplashFace {
        w: panel_w,
        h: panel_h,
        rgba,
    })
}

fn draw_boot_splash(
    compositor: &mut Compositor,
    face: &BootSplashFace,
    window: (u32, u32),
) -> bool {
    if face.w == 0 || face.h == 0 {
        return false;
    }
    slot::boot_time::mark("logo upload start");
    let tex = compositor.create_texture(face.w, face.h, &face.rgba);
    slot::boot_time::mark("logo uploaded");
    let (panel_w, panel_h) = window;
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
    slot::boot_time::mark("logo drawn");
    true
}
