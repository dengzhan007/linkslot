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
    /// Windows paints this process through a child GDI window laid over the
    /// client area, so the visible picture never depends on the GL swap chain.
    #[cfg(windows)]
    overlay: gdi::Overlay,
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
        let overlay = {
            let inner = window.inner_size();
            let parent = match window.window_handle().map_err(err)?.as_raw() {
                RawWindowHandle::Win32(win) => win.hwnd.get(),
                _ => return Err(GfxError::Context("not a Win32 window".into())),
            };
            gdi::Overlay::new(parent, inner.width as i32, inner.height as i32)?
        };

        Ok(HostSurface {
            window,
            #[cfg(windows)]
            overlay,
            display,
            gl_surface,
            context,
        })
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Paint a finished RGBA composition.  On Windows the picture goes into a
    /// child GDI window that owns its own surface and repaints itself from a
    /// stored bitmap, so occluding or unfocusing the window cannot leave an
    /// old frame on screen.
    pub fn present_rgba(&self, w: u32, h: u32, rgba: &[u8]) {
        #[cfg(windows)]
        self.overlay.paint(w, h, rgba);
        #[cfg(not(windows))]
        let _ = (w, h, rgba);
    }

    pub fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        self.gl_surface.resize(&self.context, w, h);
        #[cfg(windows)]
        self.overlay.resize(w.get() as i32, h.get() as i32);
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
        // Windows presents through the GDI overlay; the GL window's own swap
        // chain is never shown, so presenting it would only add jitter.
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

/// A plain GDI child window laid over the GL window's client area.
///
/// The window class owns a `WM_PAINT` that redraws the last composition from
/// memory, so any exposure — occlusion, un-minimising, a compositor refresh —
/// is answered with the current picture instead of whatever the GL window last
/// presented.
#[cfg(windows)]
mod gdi {
    use super::GfxError;
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    type Hwnd = isize;

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: isize,
        icon: isize,
        cursor: isize,
        background: isize,
        menu_name: *const u16,
        class_name: *const u16,
        icon_small: isize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct PaintStruct {
        hdc: isize,
        erase: i32,
        paint: Rect,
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
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn RegisterClassExW(class: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: isize,
            instance: isize,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> isize;
        fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
        fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
        fn UpdateWindow(hwnd: Hwnd) -> i32;
        fn SetWindowPos(hwnd: Hwnd, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32)
            -> i32;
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
    const WM_NCHITTEST: u32 = 0x0084;
    const HTTRANSPARENT: isize = -1;
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const DIB_RGB_COLORS: u32 = 0;
    const SRCCOPY: u32 = 0x00CC_0020;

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

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize {
        match msg {
            WM_PAINT => {
                let mut paint: PaintStruct = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut paint);
                if hdc != 0 {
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
                    EndPaint(hwnd, &paint);
                }
                return 0;
            }
            WM_ERASEBKGND => return 1,
            // Let clicks and the wheel fall through to the GL window below, so
            // focus and input never belong to the overlay.
            WM_NCHITTEST => return HTTRANSPARENT,
            _ => {}
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    pub struct Overlay {
        hwnd: Hwnd,
    }

    impl Overlay {
        pub fn new(parent: Hwnd, w: i32, h: i32) -> Result<Self, GfxError> {
            let class_name = wide("linkSlotGdiOverlay");
            let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
            let class = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: 0,
                wnd_proc: Some(wnd_proc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: 0,
                cursor: 0,
                background: 0,
                menu_name: std::ptr::null(),
                class_name: class_name.as_ptr(),
                icon_small: 0,
            };
            // A second surface in one process re-registers the same class; the
            // failure is expected and harmless.
            unsafe {
                RegisterClassExW(&class);
            }
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                    0,
                    0,
                    w.max(1),
                    h.max(1),
                    parent,
                    0,
                    instance,
                    std::ptr::null_mut(),
                )
            };
            if hwnd == 0 {
                return Err(GfxError::Context("no GDI overlay window".into()));
            }
            Ok(Overlay { hwnd })
        }

        pub fn resize(&self, w: i32, h: i32) {
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    0,
                    0,
                    0,
                    w.max(1),
                    h.max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }

        pub fn paint(&self, w: u32, h: u32, rgba: &[u8]) {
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
            // Paint now instead of waiting for the queue: an unfocused window
            // may be throttled, and UpdateWindow dispatches WM_PAINT straight
            // to `wnd_proc` from the stored bitmap.
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
                UpdateWindow(self.hwnd);
            }
        }
    }

    impl Drop for Overlay {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
    }
}