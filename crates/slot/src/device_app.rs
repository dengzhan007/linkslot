use std::path::PathBuf;
use std::time::{Duration, Instant};

use slot::boot_boost::{
    boot_boost_state, full_face_spawn_allowed, BootBoostState, BOOT_BOOST_CAP, DEFER_FRAMES,
};
use slot::frontend::Frontend;
use slot::input::DeviceInput;
use slot_gfx::{Compositor, Draw, FbdevSurface, Surface};
use slot_power::{trace_first_frame, DevicePlatform};

const MIN_FRAME: Duration = Duration::from_millis(12);

const STEP_TIMEOUT: Duration = Duration::from_millis(12);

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

struct Pacer {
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
            last_return: None,
            period: Duration::from_micros(16_760),
            work: Duration::from_millis(4),
            works: [Duration::from_millis(4); WORK_WINDOW],
            next: 0,
        }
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

/// Open the framebuffer surface, reusing the GPU libraries the worker loaded.
/// A failed worker falls back to loading on the main thread so a dlopen hiccup
/// never costs the boot.
fn open_surface(
    egl_libs: Option<std::thread::JoinHandle<Result<slot_gfx::EglLibs, slot_gfx::GfxError>>>,
) -> Option<FbdevSurface> {
    if let Some(handle) = egl_libs {
        match handle.join() {
            Ok(Ok(libs)) => match FbdevSurface::new_with_libs(libs) {
                Ok(surface) => return Some(surface),
                Err(e) => {
                    eprintln!("slot: {e}");
                    return None;
                }
            },
            Ok(Err(e)) => eprintln!("slot: egl libs: {e}"),
            Err(_) => eprintln!("slot: egl libs: worker panicked"),
        }
    }
    match FbdevSurface::new() {
        Ok(surface) => Some(surface),
        Err(e) => {
            eprintln!("slot: {e}");
            None
        }
    }
}

pub fn run() {
    slot_gfx::set_boot_hook(slot::boot_time::mark);
    slot::boot_time::mark("start");
    // Fast-Resume（检测到有正在运行的卡带）把字体、bootlogo、日志同步和菜单
    // 贴图推迟到游戏首帧之后；普通启动仍走完整的开机优化流程。
    let root = slot_model::resolve_root(None, std::env::var_os("SLOT_ROOT").map(PathBuf::from));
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
    let fast_resume_target = slot::boot_intro::fast_resume_target(&root);
    let fast_resume = fast_resume_target.is_some();
    let fast_rom_prefetch = slot::rom_warm::FastRomPrefetch::from_env();
    let mut deferred: Option<PathBuf> = None;
    slot::boot_time::mark("root resolved");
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
        spawn_fonts();
    }
    // GPU 用户态库的装载（dlopen，H700 上约 0.4 s）放后台；主线程先用这段
    // 时间把卡上的目录/配置/主题读进 OS 缓存，稍后 App::boot 再读就是内存。
    let egl_libs = std::thread::Builder::new()
        .name("slot-egl-libs".into())
        .spawn(slot_gfx::EglLibs::load)
        .ok();
    // 音频设备在后台打开：立刻拿到 ring，ALSA 的 ~1.4 s 装载不再卡在启动链上。
    let sink = slot::audio::deferred_opened_sink();
    slot::boot_time::mark("audio sink");
    // 着色器二进制缓存：首启编译并写卡，之后的启动直接加载（Mali 支持时）。
    slot_gfx::set_program_cache(root.join("linkSlot/Metadata/glcache"));
    if !fast_resume {
        slot::boot_time::mark("warm start");
        slot::root::warm(&root);
        slot::boot_time::mark("warm done");
        slot::app::App::prefetch_boot_io(&root);
        slot::boot_time::mark("boot io done");
    }
    // Remember whether BaseOS played the GBA BIOS boot animation BEFORE waiting
    // for the lock to disappear, so we never flash the old static bootlogo.bmp
    // between the final white BIOS frame and the shelf UI.
    let intro_cfg = slot::boot_intro::effective_config(&root);
    let anim_running = slot::boot_intro::is_anim_running();
    let video_done = std::path::Path::new(slot::boot_intro::VIDEO_DONE_PATH).exists();
    let boot_intro_active = anim_running
        || (intro_cfg.mode == slot::boot_intro::BootIntroMode::GbaBios
            && (!intro_cfg.fast_resume_only || fast_resume)
            && slot::boot_intro::cache_ready(&root));
    // One buffered line explains when a gap is BaseOS's boot animation holding
    // the display, and when there is simply nothing to wait for.
    slot::boot_time::note(
        "boot-path",
        format!(
            "fast_resume={fast_resume} anim_running={anim_running} video_done={video_done} intro_mode={} intro_fast_resume_only={} intro_active={boot_intro_active}",
            intro_cfg.mode.as_str(),
            intro_cfg.fast_resume_only
        ),
    );
    // Platform, Session/App, and input do not touch /dev/fb0 or OpenGL, so
    // build them while EGL dlopen and BaseOS's framebuffer boot animation are
    // still running; only surface/compositor/texture upload wait for fb0.
    let platform = DevicePlatform::new(root.clone());
    eprintln!("slot: {}", platform.report());
    platform.trace_boot();
    slot::boot_time::mark("platform");
    let mut frontend = Frontend::boot_with(Box::new(platform), sink);
    if fast_resume {
        // Reserve the one-shot cache handoff before the core worker spawns.
        // Reading starts just after prestart, so resume-state/save/core-open
        // reads finish without competing bulk I/O. SLOT_FASTROM_PRELOAD=0
        // keeps an A/B/rollback path.
        slot_retro::fastrom::arm_preload();
    }
    // Start in the waiting reveal state: the top shelf title shows the light
    // skeleton and generated cart labels omit their dynamic title until the
    // card's full face is ready (or the fallback timeout fires).
    frontend.begin_title_wait();
    slot::boot_time::mark("frontend");
    let mut input = DeviceInput::open(&root);
    slot::boot_time::mark("input");
    // Probe panel canvas read-only before EGL/fb0 so both boot paths can run
    // CPU-only work while BaseOS's framebuffer boot animation is still playing:
    // - Normal boot: pre-bake CPU boot textures (paper, HUD/shadows, backdrop,
    //   vignette, wallpaper PNG decode).
    // - Fast-Resume: enable driven mode and spawn the libretro core + ROM
    //   decompression + resume.state restore on the worker thread (pausing at
    //   frame 0 until the main loop calls step_emulator()).
    let pre_panel = FbdevSurface::probe_panel_size();
    let pre_window = if pre_panel.0 < pre_panel.1 {
        (pre_panel.1, pre_panel.0)
    } else {
        pre_panel
    };
    let boot_marker = std::env::var_os("SLOT_BOOT_MARKER");
    let want_boot_splash = boot_marker.is_some() && !boot_intro_active;
    // Decode, cover-scale and convert the launch picture on a low-priority
    // worker while EGL/compositor and the emulator restore run in parallel.
    // The main thread still owns the GL upload/draw; it must never read a PNG
    // and resample 720x480 pixels on the first-frame critical path.
    let boot_splash_prep = if want_boot_splash {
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
    slot_ui::set_canvas(slot::screen::boot_canvas(pre_window));
    if fast_resume {
        let prefetch_rom = frontend.app().seated_cart().map(|cart| cart.rom.clone());
        if let Some(rom) = prefetch_rom.as_deref() {
            slot::rom_warm::trigger_fast_resume_prefetch(
                fast_rom_prefetch,
                slot::rom_warm::FastRomTrigger::BeforeCore,
                rom,
            );
        }
        frontend.set_cpu_performance(slot_store::CpuPerformanceMode::Max);
        frontend.drive_emulator();
        frontend.prestart_fast_resume();
        slot_retro::fastrom::launch_armed_preload();
        if let Some(rom) = prefetch_rom.as_deref() {
            slot::rom_warm::trigger_fast_resume_prefetch(
                fast_rom_prefetch,
                slot::rom_warm::FastRomTrigger::AfterLaunch,
                rom,
            );
        }
    } else {
        // Pure-CPU boot textures overlap the main thread's EGL/compositor
        // setup below; upload_boot_faces joins before the first GL use.
        frontend.spawn_boot_face_prebake();
    }
    // Wait for BaseOS's framebuffer boot animation to finish before Mali EGL
    // claims /dev/fb0; scan, fonts, dlopen, SD warm-up, app boot, and CPU
    // texture pre-baking already ran in parallel.
    slot::boot_time::mark("egl wait start");
    slot::boot_intro::wait_video_done(Duration::from_secs(7));
    slot::boot_time::mark("egl wait end");
    let Some(mut surface) = open_surface(egl_libs) else {
        return;
    };
    slot::boot_time::mark("surface");
    let panel = surface.window_size();
    // 转屏面板（fb 报竖着）要先摆正再选画布：一块 640×480 的面板会报 480×640，
    // 拿原始尺寸去判比例会把 4:3 认成未知，白白掉进缩放路径。
    let turned = panel.0 < panel.1;
    let window = if turned { (panel.1, panel.0) } else { panel };
    let canvas = slot::screen::boot_canvas(window);
    slot_ui::set_canvas(canvas);
    let mut compositor = match Compositor::new(&surface, canvas) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("slot: {e}");
            return;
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
            eprintln!("slot: {e}");
            return;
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
                // Thread creation failed: retain the old synchronous fallback.
                let prepared = prepare_boot_splash(&root, window);
                slot::boot_time::mark("logo prepared");
                prepared
            }
        };
        if let Some(face) = prepared {
            slot::boot_time::mark("logo join done");
            if draw_boot_splash(&mut compositor, &face, window) {
                let _ = surface.swap();
                drawn = true;
                slot::boot_time::mark("first frame");
                if let Some(path) = &boot_marker {
                    let _ = std::fs::write(path, b"zh-lcd4-r2 first frame\n");
                }
                trace_first_frame();
            }
        }
    }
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
        // Fast-Resume already has our static launch image on screen while the
        // core restores state. Use that wait window to upload the boot UI/deferred
        // faces; previously this ~410 ms batch waited until the first menu press
        // and delayed the user's first in-game MENU response.
        let warming_fast_resume_frame = fast_resume && !ui_frame && !game_marked;
        if pending_fast_resume_faces
            && (warming_fast_resume_frame || !gameplay_unobstructed || hud_needs_faces)
        {
            pending_fast_resume_faces = false;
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
        let wanted = if now_ff || boot_settling || frontend.app().is_inserting() {
            slot_store::CpuPerformanceMode::Max
        } else if let Some(mode) = game_mode {
            mode
        } else if frontend.app().in_arcade_ui() {
            slot_store::CpuPerformanceMode::Balanced
        } else {
            slot_store::CpuPerformanceMode::Eco
        };
        if now_ff != ff_active {
            ff_active = now_ff;
        }
        if ui_frame {
            frontend.set_cpu_performance(wanted);
        }
        if let Some(reason) = boost_exit.and_then(BootBoostState::mark) {
            slot::boot_time::mark(reason);
        }
        if frontend.restarting() {
            frontend.restart();
        }
        if frontend.repairing() {
            frontend.repair();
        }
        if frontend.powering_off() {
            frontend.poweroff();
            frontend.shutdown();
            return;
        }
        if let Some(start) = post_advance_start {
            FirstFrameProbe::add_us(&mut first_probe.post_advance_us, start.elapsed());
        }
        let step_start = trace_first.then(Instant::now);
        let stepped = frontend.step_emulator(pacer.period, STEP_TIMEOUT);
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
        // On Fast-Resume keep either the final BaseOS animation frame or our
        // already-drawn launch image on /dev/fb0 instead of swapping an empty
        // frame while the emulator finishes restoring state. Without `drawn`
        // here, deferring shelf work only moved the first UI swap ~760 ms
        // earlier than the real game frame and showed a blank interval.
        let hold_black_swap = !ui_frame
            && fast_resume
            && (boot_intro_active || drawn)
            && !game_marked
            && (frontend.app().is_inserting() || gameplay_unobstructed)
            && fast_resume_wait_start.elapsed() < Duration::from_secs(3);
        let hold_start = trace_first.then(Instant::now);
        if hold_black_swap {
            std::thread::sleep(Duration::from_millis(8));
            if let Some(start) = hold_start {
                FirstFrameProbe::add_us(&mut first_probe.hold_wait_us, start.elapsed());
                first_probe.hold_skips += 1;
            }
            continue;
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
        if frame_no >= DEFER_FRAMES && (!fast_resume || game_marked) {
            if let Some(card) = deferred.take() {
                spawn_fonts();
                let logo = card;
                let _ = std::thread::Builder::new()
                    .name("slot-bootlogo".into())
                    .spawn(move || {
                        lower_thread_priority();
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
        // 普通启动（进书架）时按 Web 设置里的「开机自动连接」把 WiFi 拉起来；
        // Fast-Resume 直接进游戏的那次不连。
        if frame_no >= DEFER_FRAMES && !boot_wifi_done {
            boot_wifi_done = true;
            if !fast_resume && slot::linkcfg::read(&root).wifi.auto_connect_on_boot {
                let _ = slot::sync_job::WifiWarmup::start(&root);
            }
        }
        if !ui_frame {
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
        if let Err(e) = surface.swap() {
            eprintln!("slot: {e}");
            frontend.shutdown();
            return;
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
        }
        // Start the full-face worker as soon as the first UI frame is up on
        // normal boot, even while the temporary Max boost is still active, so
        // the parse overlaps the boost window instead of waiting it out.
        if full_face.is_none()
            && full_face_spawn_allowed(
                ui_frame,
                fast_resume,
                frontend.app().is_inserting(),
                boot_boost_until.is_some(),
            )
        {
            full_face = Some(slot::font_load::FullFace::spawn(&root));
            slot::boot_time::mark("full font spawn");
        }
        // 菜单/联机/收藏页才用得到的贴图留到首帧之后补齐：它们的光栅化
        // 和上传以前卡在书架首帧前面（~250 ms）。
        if !deferred_faces {
            deferred_faces = true;
            // Fast-Resume 把 deferred 的一批推迟到游戏首帧之后（见上面的
            // `frame_no >= DEFER_FRAMES` 分支），这里不能在开机首帧后提前做，
            // 否则会拖住正在恢复的那一帧。
            if !fast_resume {
                frontend.upload_deferred_faces(&mut compositor);
                let card = root.clone();
                let warm_core = slot_store::Core::parse(
                    frontend.app().platform().machine().default_core,
                )
                .unwrap_or_default();
                let _ = std::thread::Builder::new()
                    .name("slot-bootlogo".into())
                    .spawn(move || {
                        lower_thread_priority();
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
        if let Some(left) = MIN_FRAME.checked_sub(began.elapsed()) {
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

fn spawn_fonts() {
    let _ = std::thread::Builder::new()
        .name("slot-fonts".into())
        .spawn(|| {
            lower_thread_priority();
            slot_ui::warm_fonts();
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
