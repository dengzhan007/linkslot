use std::time::{Duration, Instant};

use slot::frontend::Frontend;
use slot::input::HostInput;
use slot_gfx::{Canvas, Compositor, HostSurface, Surface};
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
    let path = std::path::PathBuf::from(root).join("input_probe.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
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
}

impl Slot {
    fn new() -> Self {
        Slot {
            gfx: None,
            canvas: Canvas::WIDE,
            frontend: Frontend::boot(Box::new(SimPlatform::new())),
            input: HostInput::new(),
            last_frame: Instant::now(),
            room_started_was: false,
            ticks: 0,
            frame_hash: 0,
            last_source: 0,
            frozen_ticks: 0,
            last_published: 0,
            rebuilds: 0,
        }
    }

    /// Draw and advance one frame.  This is deliberately not tied only to
    /// `RedrawRequested`: Windows can stop delivering that event for an
    /// occluded window while the emulator keeps running and its input still
    /// reaches the link peers.  The event loop's `about_to_wait` also ticks,
    /// so the picture cannot freeze behind a still-live game.
    fn tick(&mut self, events: &ActiveEventLoop) {
        let Some((surface, compositor)) = self.gfx.as_mut() else {
            return;
        };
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
        let path = std::path::PathBuf::from(root).join("host_trace.log");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{line}");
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
