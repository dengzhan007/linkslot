use std::time::{Duration, Instant};

use slot::frontend::Frontend;
use slot::input::HostInput;
use slot_gfx::{Canvas, Compositor, HostSurface, Surface};
use slot_input::{Btn, RawEvent};
use slot_power::SimPlatform;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

/// Temporary input probe: writes the events the window actually receives, so a
/// "cannot operate" report can be split into "the desktop never delivered it"
/// and "the app dropped it".
fn probe_input(event: &WindowEvent) {
    use std::io::Write;
    if std::env::var_os("SLOT_INPUT_PROBE").is_none() {
        return;
    }
    let line = match event {
        WindowEvent::KeyboardInput { event, .. } => {
            format!("key {:?} {:?}", event.physical_key, event.state)
        }
        WindowEvent::MouseInput { state, button, .. } => {
            format!("mouse {button:?} {state:?}")
        }
        WindowEvent::Focused(focused) => format!("focus {focused}"),
        _ => return,
    };
    let Some(root) = std::env::var_os("SLOT_ROOT") else {
        return;
    };
    if let Some(mut file) = open_card_log(&std::path::PathBuf::from(root), "input-probe.log") {
        let _ = writeln!(file, "{line}");
    }
}

/// Open (creating) one log file under `<root>/linkSlot/Logs/`, the single log
/// directory shared by the launcher, the app and these host-mode probes.
fn open_card_log(root: &std::path::Path, name: &str) -> Option<std::fs::File> {
    let dir = root.join("linkSlot/Logs");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(name))
        .ok()
}

const FRAME: Duration = Duration::from_micros(16_667);

/// Whether the presented window is a stalled render rather than a static
/// picture.  A menu does not change, but neither does its source frame; only a
/// changing source that never reaches the window means the compositor is
/// stuck.
fn picture_stalled(output_unchanged: bool, source_changed: bool) -> bool {
    output_unchanged && source_changed
}

struct Slot {
    gfx: Option<(HostSurface, Compositor)>,
    /// 启动时定下的画布（D2：运行期不换）。
    canvas: Canvas,
    frontend: Frontend,
    /// The card's full face, parsed on a worker after the first frame.
    full_face: Option<slot::font_load::FullFace>,
    /// Shared boot reveal decisions (Ready / timeout fallback / late upgrade).
    boot_reveal: slot::font_load::BootReveal,
    input: HostInput,
    last_frame: Instant,
    room_started_was: bool,
    ticks: u64,
    /// Cheap hash of the last presented bitmap, so the trace can tell a stale
    /// window from a stale composition.
    frame_hash: u64,
    /// Hash of the last source game frame handed to the compositor.  A static
    /// menu keeps this unchanged; only a *changing* source that never reaches
    /// the window is a stalled render.
    last_source: u64,
    /// Ticks spent presenting the same bitmap while the core kept producing
    /// frames.
    frozen_ticks: u32,
    /// How many times the stalled compositor was rebuilt.
    rebuilds: u32,
    last_published: u64,
    /// Debug/QA: synthetic input from `SLOT_SCRIPT`, replayed by `tick`.
    ///
    /// Format: `tap:Menu@6000;down:Start@8000;up:Start@8120` (times in ms from the
    /// first frame). Not compiled into the device frontend.
    script: Vec<(Duration, RawEvent)>,
    script_at: Option<Instant>,
}

impl Slot {
    fn new() -> Self {
        let script = script_from_env();
        eprintln!("slot: script {} steps", script.len());
        let mut frontend = Frontend::boot(Box::new(SimPlatform::new()));
        // Desktop host shares the shelf UI and embedded narrow face: use the
        // same waiting/skeleton/fallback reveal as the device boot.
        frontend.begin_title_wait();
        Slot {
            gfx: None,
            canvas: Canvas::WIDE,
            frontend,
            full_face: None,
            boot_reveal: slot::font_load::BootReveal::new(
                slot::font_load::FULL_FACE_UI_TIMEOUT,
            ),
            input: HostInput::new(),
            last_frame: Instant::now(),
            room_started_was: false,
            ticks: 0,
            frame_hash: 0,
            last_source: 0,
            frozen_ticks: 0,
            last_published: 0,
            rebuilds: 0,
            script,
            script_at: None,
        }
    }

    /// Draw and advance one frame.  This is deliberately not tied only to
    /// `RedrawRequested`: Windows can stop delivering that event for an
    /// occluded window while the emulator keeps running and its input still
    /// reaches the link peers.  The event loop's `about_to_wait` also ticks,
    /// so the picture cannot freeze behind a still-live game.
    fn tick(&mut self, events: &ActiveEventLoop) {
        self.run_script();
        let Some((surface, compositor)) = self.gfx.as_mut() else {
            return;
        };
        // Desktop parity: parse the card's full face after the first frame, the
        // same way the device frontend does.
        if self.full_face.is_none() {
            if let Some(root) = self.frontend.app().root() {
                let extra_texts = self.frontend.app().boot_font_texts();
                self.full_face = Some(slot::font_load::FullFace::spawn(root, extra_texts));
            }
        }
        match self
            .boot_reveal
            .poll(self.full_face.as_ref(), Instant::now())
        {
            slot::font_load::FullFaceUpdate::Ready => {
                self.frontend.on_font_changed(compositor);
            }
            slot::font_load::FullFaceUpdate::Fallback => {
                self.frontend.begin_title_fallback(Instant::now());
            }
            slot::font_load::FullFaceUpdate::None => {}
        }
        if self.last_frame.elapsed() < FRAME {
            surface.request_redraw();
            return;
        }
        self.last_frame = Instant::now();
        // Apply this frame's input and room step before sampling the picture.
        // Rendering first would leave the on-screen frame one step behind; a
        // host in a room could then look frozen on a menu while its inputs
        // already reached the joiners.
        self.frontend.advance(&mut self.input);
        let window = surface.window_size();
        self.frontend.render(compositor, window);
        #[cfg(windows)]
        {
            let began = Instant::now();
            let pixels = compositor.read_default_frame(window);
            surface.present_rgba(window.0, window.1, &pixels);
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            for byte in pixels.iter().step_by(32) {
                hash ^= *byte as u64;
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
            // A static picture is normal: a game menu, a paused core, and the
            // four-player room page all keep the window unchanged while the
            // core publishes identical frames.  Only a *changing* source frame
            // that never reaches the window means the renderer is stuck on an
            // old texture.  Treating "no visible change" alone as a stall
            // rebuilt the compositor on every menu, and a rebuild drops every
            // cached overlay texture (the room page vanished ~3 s after it
            // opened, so the host never saw the join request).
            let (published, _) = self.frontend.frame_counters();
            let source = self.frontend.source_hash();
            if published != self.last_published {
                self.last_published = published;
                if picture_stalled(hash == self.frame_hash, source != self.last_source) {
                    self.frozen_ticks = self.frozen_ticks.saturating_add(1);
                } else {
                    self.frozen_ticks = 0;
                }
            }
            self.last_source = source;
            self.frame_hash = hash;
            if self.frozen_ticks >= 180 && self.frontend.room_started() {
                self.frozen_ticks = 0;
                // Last resort: a new compositor owns none of the textures the
                // frontend cached (faces, the room page), so this must stay
                // limited to a genuinely stuck renderer.
                match Compositor::new(surface, self.canvas) {
                    Ok(fresh) => {
                        *compositor = fresh;
                        self.rebuilds = self.rebuilds.saturating_add(1);
                        eprintln!("slot: picture stopped updating; compositor rebuilt");
                    }
                    Err(e) => eprintln!("slot: {e}"),
                }
            }
            slot::latency::swapped(began.elapsed().as_secs_f64() * 1000.0);
        }
        #[cfg(not(windows))]
        {
            let swap = Instant::now();
            let swapped = surface.swap();
            slot::latency::swapped(swap.elapsed().as_secs_f64() * 1000.0);
            if let Err(e) = swapped {
                eprintln!("slot: {e}");
                events.exit();
                return;
            }
        }
        surface.request_redraw();
        if self.frontend.restarting() {
            self.frontend.restart();
        }
        self.room_started_was = self.frontend.room_started();
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 120 == 0 {
            self.trace(window);
        }
        if self.frontend.powering_off() {
            self.frontend.poweroff();
            events.exit();
        }
    }

    /// Append one status line to `<root>/host_trace.log` twice a second.  A
    /// report of "the host window stopped" then carries the pause reason and
    /// the frame counters instead of a guess.
    fn trace(&self, window: (u32, u32)) {
        use std::io::Write;
        let Some(root) = std::env::var_os("SLOT_ROOT") else {
            return;
        };
        let (published, taken) = self.frontend.frame_counters();
        let app = self.frontend.app();
        let line = format!(
            "t={} published={} taken={} pause={:?} speed={:?} room={} client={:?} cap={:?} peers={} ready={} paired={} dib={:016x} src={:016x} rebuilds={} size={:?}",
            self.ticks,
            published,
            taken,
            self.frontend.pause_reason(),
            self.frontend.observed_speed(),
            self.frontend.room_started(),
            app.link_client_id(),
            app.link_capacity(),
            app.room_peers().len(),
            app.room_ready_count(),
            app.link_paired(),
            self.frame_hash,
            self.frontend.source_hash(),
            self.rebuilds,
            window
        );
        if let Some(mut file) = open_card_log(&std::path::PathBuf::from(root), "host-trace.log") {
            let _ = writeln!(file, "{line}");
        }
    }
}

/// Parse `SLOT_SCRIPT`: `tap:Menu@6000;down:A@8000;up:A@8120`.
fn script_from_env() -> Vec<(Duration, RawEvent)> {
    let Ok(text) = std::env::var("SLOT_SCRIPT") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for part in text.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((spec, at)) = part.rsplit_once('@') else {
            eprintln!("slot: script: no @time in {part:?}");
            continue;
        };
        let Ok(ms) = at.trim().parse::<u64>() else {
            eprintln!("slot: script: bad time in {part:?}");
            continue;
        };
        let (action, button) = spec.split_once(':').unwrap_or(("tap", spec));
        let Some(btn) = script_btn(button.trim()) else {
            eprintln!("slot: script: unknown button in {part:?}");
            continue;
        };
        match action.trim().to_ascii_lowercase().as_str() {
            "down" => out.push((Duration::from_millis(ms), RawEvent::Down(btn))),
            "up" => out.push((Duration::from_millis(ms), RawEvent::Up(btn))),
            _ => {
                out.push((Duration::from_millis(ms), RawEvent::Down(btn)));
                out.push((Duration::from_millis(ms + 120), RawEvent::Up(btn)));
            }
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out
}

fn script_btn(name: &str) -> Option<Btn> {
    Some(match name.to_ascii_lowercase().as_str() {
        "up" => Btn::Up,
        "down" => Btn::Down,
        "left" => Btn::Left,
        "right" => Btn::Right,
        "a" => Btn::A,
        "b" => Btn::B,
        "x" => Btn::X,
        "y" => Btn::Y,
        "l1" => Btn::L1,
        "r1" => Btn::R1,
        "l2" => Btn::L2,
        "r2" => Btn::R2,
        "start" => Btn::Start,
        "select" => Btn::Select,
        "menu" => Btn::Menu,
        "volup" => Btn::VolUp,
        "voldown" => Btn::VolDown,
        "power" => Btn::Power,
        "lid" => Btn::Lid,
        _ => return None,
    })
}

impl Slot {
    /// Debug/QA: replay one due step of `SLOT_SCRIPT` per tick.
    fn run_script(&mut self) {
        if self.script.is_empty() {
            return;
        }

        let at = *self.script_at.get_or_insert_with(Instant::now);
        let elapsed = at.elapsed();
        while let Some((due, event)) = self.script.first().copied() {
            if due > elapsed {
                break;
            }
            self.script.remove(0);
            eprintln!("slot: script {event:?} at {}ms", due.as_millis());
            self.input.inject(event);
        }
    }
}

impl ApplicationHandler<()> for Slot {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let built = HostSurface::new(events).and_then(|s| {
            let canvas = slot::screen::boot_canvas(s.window_size());
            slot_ui::set_canvas(canvas);
            eprintln!("slot: host canvas {}", slot::screen::describe(canvas));
            Compositor::new(&s, canvas).map(|c| (s, c, canvas))
        });
        let (surface, mut compositor, canvas) = match built {
            Ok(gfx) => gfx,
            Err(e) => {
                eprintln!("slot: {e}");
                events.exit();
                return;
            }
        };
        self.canvas = canvas;
        self.frontend.upload_faces(&mut compositor);
        // The device uploads these after the first frame (or on the fast-resume
        // path); without them the PC host has no sync animation art, no
        // transfer legend, no collection overlays and no rack plates.
        self.frontend.upload_deferred_faces(&mut compositor);
        self.frontend
            .upload_bezel(&mut compositor, surface.window_size());
        self.gfx = Some((surface, compositor));
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.tick(events);
    }

    fn user_event(&mut self, events: &ActiveEventLoop, _event: ()) {
        // The frame-driver thread wakes an occluded window here.  Its winit
        // redraw requests can be throttled while it is not focused, but user
        // events still reach the loop, so this instance keeps ticking and
        // presenting the same as the focused windows.
        self.tick(events);
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        probe_input(&event);
        self.input.on_window_event(&event);
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => {
                if let Some((surface, _)) = self.gfx.as_mut() {
                    surface.resize(size);
                }
            }
            // An occluded window stops receiving RedrawRequested while the
            // game keeps running (a link peer is a good example).  Ask for a
            // fresh frame as soon as it comes back instead of leaving the
            // last pre-link picture on screen.
            WindowEvent::Focused(true) | WindowEvent::Occluded(false) => {
                if let Some((surface, _)) = self.gfx.as_mut() {
                    surface.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.tick(events);
            }
            _ => {}
        }
    }
}

pub fn run() {
    let events = match EventLoop::<()>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("slot: {e}");
            return;
        }
    };
    let proxy = events.create_proxy();
    std::thread::Builder::new()
        .name("slot-frame-driver".into())
        .spawn(move || loop {
            std::thread::sleep(FRAME);
            if proxy.send_event(()).is_err() {
                break;
            }
        })
        .ok();
    events.set_control_flow(ControlFlow::Poll);
    if let Err(e) = events.run_app(&mut Slot::new()) {
        eprintln!("slot: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::picture_stalled;

    /// A static menu (or the room page over a static game) must not be treated
    /// as a stalled render: that rebuilt the compositor every three seconds and
    /// wiped the cached room page the host was looking at.
    #[test]
    fn a_static_picture_is_not_a_stalled_render() {
        assert!(!picture_stalled(true, false), "a menu is a static picture");
        assert!(!picture_stalled(false, true), "the window kept up");
        assert!(!picture_stalled(false, false));
        assert!(picture_stalled(true, true), "a changing source never reached the window");
    }
}
