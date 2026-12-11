use std::path::PathBuf;
use std::time::{Duration, Instant};

use slot::frontend::Frontend;
use slot::input::DeviceInput;
use slot_gfx::{Compositor, Draw, FbdevSurface, Surface};
use slot_power::{trace_first_frame, DevicePlatform};

const MIN_FRAME: Duration = Duration::from_millis(12);

const STEP_TIMEOUT: Duration = Duration::from_millis(12);

const MARGIN: Duration = Duration::from_micros(1500);

const LOG_SYNC: Duration = Duration::from_secs(1);

/// Fast-Resume delays non-essential background work (fonts / boot-logo /
/// log-sync / menu faces) until after the first game frames are on screen.
const DEFER_FRAMES: u32 = 8;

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

pub fn run() {
    slot_gfx::set_boot_hook(slot::boot_time::mark);
    slot::boot_time::mark("start");
    let root = slot_model::resolve_root(None, std::env::var_os("SLOT_ROOT").map(PathBuf::from));
    let fast_resume = fast_resume_wanted(&root);
    let mut deferred: Option<PathBuf> = None;
    if fast_resume {
        deferred = Some(root.clone());
    } else {
        spawn_fonts();
    }
    // Always prefetch the library cache asynchronously so App::new does not
    // block synchronously on scan_cached even during Fast-Resume.
    slot::app::App::prefetch_scan_async(root.clone());
    let audio = std::thread::Builder::new()
        .name("slot-audio-open".into())
        .spawn(slot::audio::opened_sink);
    let mut surface = match FbdevSurface::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("slot: {e}");
            return;
        }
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
    let platform = DevicePlatform::new(root.clone());
    eprintln!("slot: {}", platform.report());
    platform.trace_boot();
    slot::boot_time::mark("platform");
    // 主菜单 / 未运行游戏保持省电；进游戏与快进由主循环按状态热切换。
    // The launcher is still showing its own boot splash.  Put our copy of that
    // logo on screen as soon as the compositor exists (~1 s instead of ~2.2 s)
    // and drop the first-frame marker, so the launcher stops waiting early.
    let boot_marker = std::env::var_os("SLOT_BOOT_MARKER");
    let mut drawn = false;
    if boot_marker.is_some() && draw_boot_splash(&mut compositor, &root, window) {
        let _ = surface.swap();
        drawn = true;
        slot::boot_time::mark("first frame");
        if let Some(path) = &boot_marker {
            let _ = std::fs::write(path, b"zh-lcd4-r2 first frame\n");
        }
        trace_first_frame();
    }
    let sink = match audio.map(|h| h.join()) {
        Ok(Ok(sink)) => sink,
        _ => slot::audio::opened_sink(),
    };
    slot::boot_time::mark("audio");
    let mut frontend = Frontend::boot_with(Box::new(platform), sink);
    slot::boot_time::mark("frontend");
    if !fast_resume {
        frontend.upload_boot_faces(&mut compositor);
        slot::boot_time::mark("faces");
    }
    // Always upload bezel up front so frames 1..DEFER_FRAMES render cleanly.
    frontend.upload_bezel(&mut compositor, window);
    slot::boot_time::mark("bezel");
    let mut input = DeviceInput::open(&root);
    slot::boot_time::mark("input");
    if !fast_resume {
        let card = root.clone();
        let _ = std::thread::Builder::new()
            .name("slot-bootlogo".into())
            .spawn(move || {
                slot::boot_time::mark("bootlogo start");
                slot::bootlogo::refresh(&card);
                slot::boot_time::mark("bootlogo done");
            });
        let _ = std::thread::Builder::new()
            .name("slot-logsync".into())
            .spawn(sync_log_writes);
    }
    slot::boot_time::mark("drive emulator");
    frontend.drive_emulator();
    slot::boot_time::mark("drive emulator done");
    let mut pacer = Pacer::new();
    let mut ui_frame = false;
    let mut frame_no = 0u32;
    let mut game_marked = false;
    let (mut frames, mut missed, mut early) = (0u32, 0u32, 0u32);
    // CPU 性能联动：主菜单 Eco；进游戏用生效档；快进临时 Max。
    let mut game_mode: Option<slot_store::CpuPerformanceMode> = None;
    let mut ff_active = false;
    frontend.set_cpu_performance(slot_store::CpuPerformanceMode::Eco);
    loop {
        pacer.wait();
        let began = Instant::now();
        frontend.advance(&mut input);
        // 游戏态 / 单游戏覆盖 / 平台默认 / 核心切换都会改变生效档位，
        // 每帧重新解析（cpufreq 层去重，未变则不写 sysfs）。
        let now_game = frontend.app().performance_mode();
        if now_game != game_mode {
            game_mode = now_game;
        }
        let now_ff = frontend.fast_forwarding();
        let wanted = if now_ff {
            slot_store::CpuPerformanceMode::Max
        } else {
            game_mode.unwrap_or(slot_store::CpuPerformanceMode::Eco)
        };
        if now_ff != ff_active {
            ff_active = now_ff;
        }
        frontend.set_cpu_performance(wanted);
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
        let stepped = frontend.step_emulator(pacer.period, STEP_TIMEOUT);
        if stepped && !game_marked {
            game_marked = true;
            slot::boot_time::mark("first game frame");
        }
        frontend.render(&mut compositor, window);
        frame_no += 1;
        if frame_no >= DEFER_FRAMES {
            if let Some(card) = deferred.take() {
                spawn_fonts();
                let logo = card;
                let _ = std::thread::Builder::new()
                    .name("slot-bootlogo".into())
                    .spawn(move || {
                        slot::boot_time::mark("bootlogo start");
                        slot::bootlogo::refresh(&logo);
                        slot::boot_time::mark("bootlogo done");
                    });
                let _ = std::thread::Builder::new()
                    .name("slot-logsync".into())
                    .spawn(sync_log_writes);
                frontend.upload_boot_faces(&mut compositor);
                slot::boot_time::mark("faces (fast-resume lazy)");
            }
        }
        let swap = Instant::now();
        let work = swap - began;
        if let Err(e) = surface.swap() {
            eprintln!("slot: {e}");
            frontend.shutdown();
            return;
        }
        if !ui_frame {
            ui_frame = true;
            slot::boot_time::mark("first ui frame");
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

fn spawn_fonts() {
    let _ = std::thread::Builder::new()
        .name("slot-fonts".into())
        .spawn(|| {
            slot_ui::warm_fonts();
            slot::boot_time::mark("fonts ready");
        });
}

fn fast_resume_wanted(root: &std::path::Path) -> bool {
    let state = slot_store::read_slot_state(root);
    if state.cart.is_none() {
        return false;
    }
    let Some(platform) = state.cart_platform else {
        return false;
    };
    state.resume(platform, slot_store::ResumeKind::Load)
}

fn sync_log_writes() {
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
                libc::syncfs(2);
            }
            synced = st.st_size;
        }
    }
}

/// Paint the boot logo (the same bitmap the firmware shows) over the whole
/// panel.  Returns false when no decodable logo exists: in that case the
/// bootloader's own splash is a better picture than a black frame.
fn draw_boot_splash(compositor: &mut Compositor, root: &std::path::Path, window: (u32, u32)) -> bool {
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
