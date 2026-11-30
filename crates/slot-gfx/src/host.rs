use crate::surface::{GfxError, Surface};
use glutin::config::{Config, ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext,
    PossiblyCurrentGlContext, Version,
};
use glutin::display::{Display, GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::{c_void, CString};
use std::num::NonZeroU32;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

/// Native handheld panel: 720×480.  Desktop opens at 1× so the window reads
/// as a handheld screen instead of a 2× desktop canvas.  `SLOT_WINDOW` still
/// overrides this for screenshots / high-density displays.
const DEFAULT_W: u32 = 720;
const DEFAULT_H: u32 = 480;

pub struct HostSurface {
    window: Window,
    #[cfg(windows)]
    gl_window: Window,
    display: Display,
    gl_surface: glutin::surface::Surface<WindowSurface>,
    context: PossiblyCurrentContext,
}

fn err<E: std::fmt::Display>(e: E) -> GfxError {
    GfxError::Context(e.to_string())
}

fn size() -> (u32, u32) {
    std::env::var("SLOT_WINDOW")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((DEFAULT_W, DEFAULT_H))
}

fn bare() -> bool {
    std::env::var_os("SLOT_BARE").is_some_and(|v| v != "0")
}

impl HostSurface {
    fn attributes(title: &str, visible: bool) -> winit::window::WindowAttributes {
        let mut attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(winit::dpi::PhysicalSize::<u32>::from(size()))
            .with_visible(visible);
        if bare() {
            attrs = attrs.with_decorations(false);
        }
        attrs
    }

    pub fn new(events: &ActiveEventLoop) -> Result<Self, GfxError> {
        #[cfg(windows)]
        let visible = events
            .create_window(Self::attributes("slot.", true))
            .map_err(err)?;
        #[cfg(windows)]
        let (gl_window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(Self::attributes("slot-gl", false)))
            .build(events, ConfigTemplateBuilder::new(), pick_config)
            .map_err(err)?;
        #[cfg(windows)]
        let gl_window =
            gl_window.ok_or_else(|| GfxError::Context("no GL window was created".into()))?;

        #[cfg(not(windows))]
        let (visible, config) = DisplayBuilder::new()
            .with_window_attributes(Some(Self::attributes("slot.", true)))
            .build(events, ConfigTemplateBuilder::new(), pick_config)
            .map_err(err)?;
        #[cfg(not(windows))]
        let visible =
            visible.ok_or_else(|| GfxError::Context("no window was created".into()))?;

        #[cfg(windows)]
        let window = &gl_window;
        #[cfg(not(windows))]
        let window = &visible;
        let display = config.display();
        let handle = window.window_handle().map_err(err)?.as_raw();
        let context_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .with_profile(GlProfile::Core)
            .build(Some(handle));
        let context = unsafe { display.create_context(&config, &context_attrs) }.map_err(err)?;

        let surface_attrs = window
            .build_surface_attributes(Default::default())
            .map_err(err)?;
        let gl_surface =
            unsafe { display.create_window_surface(&config, &surface_attrs) }.map_err(err)?;
        let context = context.make_current(&gl_surface).map_err(err)?;

        // Four Windows instances can share the desktop compositor.  A
        // blocking swap on one of them can leave its window presenting an old
        // frame while the emulator and its link peers keep running.  The host
        // loop already paces itself, so do not wait on vblank here.
        let _ = gl_surface.set_swap_interval(&context, SwapInterval::DontWait);

        let inner = visible.inner_size();
        if let (Some(w), Some(h)) = (NonZeroU32::new(inner.width), NonZeroU32::new(inner.height)) {
            gl_surface.resize(&context, w, h);
        }
        Ok(HostSurface {
            window: visible,
            #[cfg(windows)]
            gl_window,
            display,
            gl_surface,
            context,
        })
    }

    pub fn window_id(&self) -> winit::window::WindowId {
        self.window.id()
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Paint the finished composition into the plain visible window.
    pub fn present_rgba(&self, w: u32, h: u32, rgba: &[u8]) {
        #[cfg(windows)]
        {
            #[repr(C)]
            struct BitmapInfoHeader {
                size: u32,
                width: i32,
                height: i32,
                planes: u16,
                bit_count: u16,
                compression: u32,
                size_image: u32,
                x_pels: i32,
                y_pels: i32,
                clr_used: u32,
                clr_important: u32,
            }
            #[repr(C)]
            struct BitmapInfo {
                header: BitmapInfoHeader,
                colours: [u32; 1],
            }
            #[link(name = "gdi32")]
            extern "system" {
                fn StretchDIBits(
                    hdc: isize,
                    x_dest: i32,
                    y_dest: i32,
                    w_dest: i32,
                    h_dest: i32,
                    x_src: i32,
                    y_src: i32,
                    w_src: i32,
                    h_src: i32,
                    bits: *const u8,
                    info: *const BitmapInfo,
                    usage: u32,
                    rop: u32,
                ) -> i32;
            }
            #[link(name = "user32")]
            extern "system" {
                fn GetDC(hwnd: isize) -> isize;
                fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
            }
            const DIB_RGB_COLORS: u32 = 0;
            const SRCCOPY: u32 = 0x00CC_0020;
            if rgba.len() < w as usize * h as usize * 4 {
                return;
            }
            let mut bgra = rgba[..w as usize * h as usize * 4].to_vec();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let info = BitmapInfo {
                header: BitmapInfoHeader {
                    size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    width: w as i32,
                    height: -(h as i32),
                    planes: 1,
                    bit_count: 32,
                    compression: 0,
                    size_image: 0,
                    x_pels: 0,
                    y_pels: 0,
                    clr_used: 0,
                    clr_important: 0,
                },
                colours: [0],
            };
            if let Ok(handle) = self.window.window_handle() {
                if let RawWindowHandle::Win32(win) = handle.as_raw() {
                    let hwnd = win.hwnd.get();
                    unsafe {
                        let dc = GetDC(hwnd);
                        if dc != 0 {
                            StretchDIBits(
                                dc, 0, 0, w as i32, h as i32, 0, 0, w as i32, h as i32,
                                bgra.as_ptr(), &info, DIB_RGB_COLORS, SRCCOPY,
                            );
                            ReleaseDC(hwnd, dc);
                        }
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (w, h, rgba);
        }
    }

    /// Force DWM to rebuild this window's composed surface.  On Windows a
    /// window whose GL swap chain was idle or occluded can keep showing its
    /// last frame even after the game and its link peers have moved on;
    /// briefly changing visibility makes the compositor pick up the new one.
    pub fn nudge_present(&self) {
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            extern "system" {
                fn ShowWindow(hwnd: isize, command: i32) -> i32;
                fn SetForegroundWindow(hwnd: isize) -> i32;
            }
            const SW_HIDE: i32 = 0;
            const SW_SHOW: i32 = 5;
            if let Ok(handle) = self.window.window_handle() {
                if let RawWindowHandle::Win32(win) = handle.as_raw() {
                    let hwnd = win.hwnd.get();
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                        ShowWindow(hwnd, SW_SHOW);
                        SetForegroundWindow(hwnd);
                    }
                    return;
                }
            }
        }
        self.window.set_visible(false);
        self.window.set_visible(true);
        self.window.focus_window();
    }

    pub fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        self.gl_surface.resize(&self.context, w, h);
        #[cfg(windows)]
        {
            let _ = self.gl_window.request_inner_size(size);
        }
    }
}

fn pick_config(configs: Box<dyn Iterator<Item = Config> + '_>) -> Config {
    let mut best: Option<Config> = None;
    for c in configs {
        let better = match &best {
            None => true,
            Some(b) => c.num_samples() < b.num_samples(),
        };
        if better {
            best = Some(c);
        }
    }
    best.unwrap_or_else(|| unreachable!("glutin yielded no configs"))
}

impl Surface for HostSurface {
    fn make_current(&mut self) -> Result<(), GfxError> {
        self.context.make_current(&self.gl_surface).map_err(err)
    }

    fn window_size(&self) -> (u32, u32) {
        let s = self.window.inner_size();
        (s.width, s.height)
    }

    fn swap(&mut self) -> Result<(), GfxError> {
        let swapped = self.gl_surface.swap_buffers(&self.context).map_err(err);
        #[cfg(windows)]
        {
            // Make DWM pick up the just-presented buffer.  Without this a
            // window in a four-instance room can keep its old composed frame
            // even though the GL surface has advanced.
            #[link(name = "dwmapi")]
            extern "system" {
                fn DwmFlush() -> i32;
            }
            unsafe {
                let _ = DwmFlush();
            }
        }
        swapped
    }

    fn proc_address(&self, name: &str) -> *const c_void {
        match CString::new(name) {
            Ok(c) => self.display.get_proc_address(&c),
            Err(_) => std::ptr::null(),
        }
    }
}
