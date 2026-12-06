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

/// Native handheld panel: 720x480.  Desktop opens at 1x so the window reads
/// as a handheld screen instead of a 2x desktop canvas.  `SLOT_WINDOW` still
/// overrides this for screenshots / high-density displays.
const DEFAULT_W: u32 = 720;
const DEFAULT_H: u32 = 480;

pub struct HostSurface {
    window: Window,
    /// On Windows the visible window is painted from a stored bitmap instead
    /// of from the GL swap chain.
    #[cfg(windows)]
    paint: gdi::PaintHook,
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
    pub fn new(events: &ActiveEventLoop) -> Result<Self, GfxError> {
        let mut attrs = Window::default_attributes()
            .with_title("slot.")
            .with_inner_size(winit::dpi::PhysicalSize::<u32>::from(size()));
        if bare() {
            attrs = attrs.with_decorations(false);
        }
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(events, ConfigTemplateBuilder::new(), pick_config)
            .map_err(err)?;
        let window = window.ok_or_else(|| GfxError::Context("no window was created".into()))?;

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

        let _ = gl_surface.set_swap_interval(&context, SwapInterval::DontWait);

        #[cfg(windows)]
        let paint = {
            let hwnd = match window.window_handle().map_err(err)?.as_raw() {
                RawWindowHandle::Win32(win) => win.hwnd.get(),
                _ => return Err(GfxError::Context("not a Win32 window".into())),
            };
            gdi::PaintHook::install(hwnd)?
        };

        Ok(HostSurface {
            window,
            #[cfg(windows)]
            paint,
            display,
            gl_surface,
            context,
        })
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Paint a finished RGBA composition.  The picture is kept in memory and
    /// presented by the window's own paint handler, so the display never
    /// depends on the GL swap chain being composed.
    pub fn present_rgba(&self, w: u32, h: u32, rgba: &[u8]) {
        #[cfg(windows)]
        self.paint.present(w, h, rgba);
        #[cfg(not(windows))]
        let _ = (w, h, rgba);
    }

    pub fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        self.gl_surface.resize(&self.context, w, h);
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
        // Windows presents through the stored bitmap painted by the window
        // procedure; the GL window's own swap chain is never shown.
        #[cfg(windows)]
        {
            Ok(())
        }
        #[cfg(not(windows))]
        {
            self.gl_surface.swap_buffers(&self.context).map_err(err)
        }
    }

    fn proc_address(&self, name: &str) -> *const c_void {
        match CString::new(name) {
            Ok(c) => self.display.get_proc_address(&c),
            Err(_) => std::ptr::null(),
        }
    }
}

/// A paint hook sub-classed onto the winit window itself.
///
/// There is deliberately no helper child window: a child covering the client
/// area swallowed clicks and keyboard focus.  Handling `WM_PAINT` on the real
/// window keeps every input message with winit while still answering each
/// exposure from our own bitmap.
#[cfg(windows)]
mod gdi {
    use super::GfxError;
    use std::sync::{Mutex, OnceLock};

    type Hwnd = isize;

    #[repr(C)]
    struct PaintStruct {
        hdc: isize,
        erase: i32,
        paint: [i32; 4],
        restore: i32,
        inc_update: i32,
        reserved: [u8; 32],
    }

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

    #[link(name = "user32")]
    extern "system" {
        fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> isize;
        fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
        fn InvalidateRect(hwnd: Hwnd, rect: *const [i32; 4], erase: i32) -> i32;
        fn UpdateWindow(hwnd: Hwnd) -> i32;
        fn GetDC(hwnd: Hwnd) -> isize;
        fn ReleaseDC(hwnd: Hwnd, hdc: isize) -> i32;
    }

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(
            hwnd: Hwnd,
            proc_: Option<
                unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize,
            >,
            id: usize,
            data: usize,
        ) -> i32;
        fn RemoveWindowSubclass(
            hwnd: Hwnd,
            proc_: Option<
                unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize,
            >,
            id: usize,
        ) -> i32;
        fn DefSubclassProc(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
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

    const WM_PAINT: u32 = 0x000F;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_PRINT: u32 = 0x0317;
    const WM_PRINTCLIENT: u32 = 0x0318;
    const DIB_RGB_COLORS: u32 = 0;
    const SRCCOPY: u32 = 0x00CC_0020;
    const SUBCLASS_ID: usize = 0x5147_4449;

    /// The last composition, already in BGRA and top-down.
    static FRAME: OnceLock<Mutex<Option<Frame>>> = OnceLock::new();

    struct Frame {
        w: u32,
        h: u32,
        pixels: Vec<u8>,
    }

    fn frame() -> &'static Mutex<Option<Frame>> {
        FRAME.get_or_init(|| Mutex::new(None))
    }

    unsafe fn blit(hdc: isize) {
        if hdc == 0 {
            return;
        }
        if let Ok(guard) = frame().lock() {
            if let Some(f) = guard.as_ref() {
                let info = BitmapInfo {
                    header: BitmapInfoHeader {
                        size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                        width: f.w as i32,
                        height: -(f.h as i32),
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
                StretchDIBits(
                    hdc,
                    0,
                    0,
                    f.w as i32,
                    f.h as i32,
                    0,
                    0,
                    f.w as i32,
                    f.h as i32,
                    f.pixels.as_ptr(),
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
        }
    }

    unsafe extern "system" fn paint_proc(
        hwnd: Hwnd,
        msg: u32,
        w: usize,
        l: isize,
        _id: usize,
        _data: usize,
    ) -> isize {
        match msg {
            WM_PAINT => {
                let mut paint: PaintStruct = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut paint);
                blit(hdc);
                EndPaint(hwnd, &paint);
                return 0;
            }
            // `PrintWindow` and modern capture APIs send WM_PRINT, not
            // WM_PAINT; answering it keeps captured frames honest.
            WM_PRINT | WM_PRINTCLIENT => {
                blit(l);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }

    pub struct PaintHook {
        hwnd: Hwnd,
    }

    impl PaintHook {
        pub fn install(hwnd: Hwnd) -> Result<Self, GfxError> {
            if hwnd == 0 {
                return Err(GfxError::Context("no window to paint".into()));
            }
            let ok = unsafe { SetWindowSubclass(hwnd, Some(paint_proc), SUBCLASS_ID, 0) };
            if ok == 0 {
                return Err(GfxError::Context(
                    "could not install the paint hook".into(),
                ));
            }
            Ok(PaintHook { hwnd })
        }

        pub fn present(&self, w: u32, h: u32, rgba: &[u8]) {
            let need = w as usize * h as usize * 4;
            if rgba.len() < need {
                return;
            }
            let mut pixels = rgba[..need].to_vec();
            for px in pixels.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            if let Ok(mut guard) = frame().lock() {
                *guard = Some(Frame { w, h, pixels });
            }
            unsafe {
                // Paint straight to the window DC every frame.  Relying on
                // WM_PAINT alone left the host window showing an older frame
                // while its core kept running; the hook still answers every
                // exposure, but the screen no longer waits for a paint cycle.
                let hdc = GetDC(self.hwnd);
                blit(hdc);
                ReleaseDC(self.hwnd, hdc);
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
                UpdateWindow(self.hwnd);
            }
        }
    }

    impl Drop for PaintHook {
        fn drop(&mut self) {
            unsafe {
                RemoveWindowSubclass(self.hwnd, Some(paint_proc), SUBCLASS_ID);
            }
        }
    }
}
