use std::time::{Duration, Instant};

use slot::frontend::Frontend;
use slot::input::HostInput;
use slot_gfx::{Compositor, HostSurface, Surface};
use slot_power::SimPlatform;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

const FRAME: Duration = Duration::from_micros(16_667);

struct Slot {
    gfx: Option<(HostSurface, Compositor)>,
    frontend: Frontend,
    input: HostInput,
    last_frame: Instant,
    room_started_was: bool,
    last_nudge: Instant,
}

impl Slot {
    fn new() -> Self {
        Slot {
            gfx: None,
            frontend: Frontend::boot(Box::new(SimPlatform::new())),
            input: HostInput::new(),
            last_frame: Instant::now(),
            room_started_was: false,
            last_nudge: Instant::now() - Duration::from_secs(10),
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
        self.frontend.render(compositor, surface.window_size());
        let swap = Instant::now();
        let swapped = surface.swap();
        slot::latency::swapped(swap.elapsed().as_secs_f64() * 1000.0);
        if let Err(e) = swapped {
            eprintln!("slot: {e}");
            events.exit();
            return;
        }
        surface.request_redraw();
        if self.frontend.restarting() {
            self.frontend.restart();
        }
        let started = self.frontend.room_started();
        if started && !self.room_started_was {
            // The room page has just been replaced by the game.  DWM can
            // keep displaying the old composed page on Windows; one
            // visibility change makes it pick up the new frame.
            surface.nudge_present();
            self.last_nudge = Instant::now();
        }
        self.room_started_was = started;
        if self.frontend.powering_off() {
            self.frontend.poweroff();
            events.exit();
        }
    }
}

impl ApplicationHandler<()> for Slot {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let built = HostSurface::new(events).and_then(|s| Compositor::new(&s).map(|c| (s, c)));
        let (surface, mut compositor) = match built {
            Ok(gfx) => gfx,
            Err(e) => {
                eprintln!("slot: {e}");
                events.exit();
                return;
            }
        };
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
