use std::ffi::{c_char, c_void, CString};

use libloading::Library;

use crate::panel::{egl_error, panel_mode, panel_size};
use crate::surface::{GfxError, Surface};

const FALLBACK_PANEL: (u32, u32) = (720, 480);

const FB0: &str = "/sys/class/graphics/fb0";

const EGL_NONE: i32 = 0x3038;
const EGL_ALPHA_SIZE: i32 = 0x3021;
const EGL_BLUE_SIZE: i32 = 0x3022;
const EGL_GREEN_SIZE: i32 = 0x3023;
const EGL_RED_SIZE: i32 = 0x3024;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_HEIGHT: i32 = 0x3056;
const EGL_WIDTH: i32 = 0x3057;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
const EGL_OPENGL_ES_API: u32 = 0x30A0;
const EGL_WINDOW_BIT: i32 = 0x0004;
const EGL_OPENGL_ES2_BIT: i32 = 0x0004;

type Ptr = *mut c_void;
type GetDisplay = unsafe extern "C" fn(Ptr) -> Ptr;
type Initialize = unsafe extern "C" fn(Ptr, *mut i32, *mut i32) -> u32;
type BindApi = unsafe extern "C" fn(u32) -> u32;
type ChooseConfig = unsafe extern "C" fn(Ptr, *const i32, *mut Ptr, i32, *mut i32) -> u32;
type CreateWindowSurface = unsafe extern "C" fn(Ptr, Ptr, Ptr, *const i32) -> Ptr;
type CreateContext = unsafe extern "C" fn(Ptr, Ptr, Ptr, *const i32) -> Ptr;
type MakeCurrent = unsafe extern "C" fn(Ptr, Ptr, Ptr, Ptr) -> u32;
type QuerySurface = unsafe extern "C" fn(Ptr, Ptr, i32, *mut i32) -> u32;
type SwapBuffers = unsafe extern "C" fn(Ptr, Ptr) -> u32;
type SwapInterval = unsafe extern "C" fn(Ptr, i32) -> u32;
type GetProcAddress = unsafe extern "C" fn(*const c_char) -> *const c_void;
type GetError = unsafe extern "C" fn() -> i32;
type Terminate = unsafe extern "C" fn(Ptr) -> u32;

struct Egl {
    get_display: GetDisplay,
    initialize: Initialize,
    bind_api: BindApi,
    choose_config: ChooseConfig,
    create_window_surface: CreateWindowSurface,
    create_context: CreateContext,
    make_current: MakeCurrent,
    query_surface: QuerySurface,
    swap_buffers: SwapBuffers,
    swap_interval: SwapInterval,
    get_proc_address: GetProcAddress,
    get_error: GetError,
    terminate: Terminate,
    _lib: Library,
}

#[repr(C)]
struct FbdevWindow {
    width: u16,
    height: u16,
}

pub struct FbdevSurface {
    egl: Egl,
    gles: Library,
    display: Ptr,
    surface: Ptr,
    context: Ptr,
    size: (u32, u32),
    _window: Box<FbdevWindow>,
    fb: Option<std::fs::File>,
    vblank_sync: bool,
    vblank_unavailable: bool,
    vblank_logged: bool,
}

const FBIOGET_VSCREENINFO: std::ffi::c_ulong = 0x4600;
const FBIO_WAITFORVSYNC: std::ffi::c_ulong = 0x4004_4620;
const EINTR: i32 = 4;

extern "C" {
    fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
}

fn visible_size() -> Option<(u32, u32)> {
    use std::os::unix::io::AsRawFd;
    let fb = std::fs::File::open("/dev/fb0").ok()?;
    let mut info = [0u32; 40];
    let rc = unsafe { ioctl(fb.as_raw_fd(), FBIOGET_VSCREENINFO, info.as_mut_ptr()) };
    (rc == 0 && info[0] > 0 && info[1] > 0).then_some((info[0], info[1]))
}

fn open(name: &str) -> Result<Library, GfxError> {
    unsafe { Library::new(name) }.map_err(|e| GfxError::Context(format!("{name}: {e}")))
}

unsafe fn sym<T: Copy>(lib: &Library, name: &str) -> Result<T, GfxError> {
    lib.get::<T>(name.as_bytes())
        .map(|s| *s)
        .map_err(|e| GfxError::Context(format!("{name}: {e}")))
}

impl Egl {
    fn load() -> Result<Self, GfxError> {
        let lib = open("libEGL.so.1").or_else(|_| open("libEGL.so"))?;
        unsafe {
            Ok(Egl {
                get_display: sym(&lib, "eglGetDisplay")?,
                initialize: sym(&lib, "eglInitialize")?,
                bind_api: sym(&lib, "eglBindAPI")?,
                choose_config: sym(&lib, "eglChooseConfig")?,
                create_window_surface: sym(&lib, "eglCreateWindowSurface")?,
                create_context: sym(&lib, "eglCreateContext")?,
                make_current: sym(&lib, "eglMakeCurrent")?,
                query_surface: sym(&lib, "eglQuerySurface")?,
                swap_buffers: sym(&lib, "eglSwapBuffers")?,
                swap_interval: sym(&lib, "eglSwapInterval")?,
                get_proc_address: sym(&lib, "eglGetProcAddress")?,
                get_error: sym(&lib, "eglGetError")?,
                terminate: sym(&lib, "eglTerminate")?,
                _lib: lib,
            })
        }
    }

    fn fail(&self, what: &str) -> GfxError {
        egl_error(what, unsafe { (self.get_error)() })
    }
}

/// The GPU user-space libraries, loaded ahead of the surface.
///
/// `dlopen`ing the Mali blobs costs ~0.8 s on the H700.  They can be loaded on
/// a worker while the card is still being read, then handed to the main thread;
/// only the EGL display/surface/context are created there.
pub struct EglLibs {
    egl: Egl,
    gles: Library,
}

impl EglLibs {
    pub fn load() -> Result<Self, GfxError> {
        let egl = Egl::load()?;
        let gles = open("libGLESv2.so.2").or_else(|_| open("libGLESv2.so"))?;
        crate::boot_mark::mark("egl libs");
        Ok(EglLibs { egl, gles })
    }
}

impl FbdevSurface {
    pub fn new() -> Result<Self, GfxError> {
        FbdevSurface::new_with_libs(EglLibs::load()?)
    }

    /// Read-only probe of the framebuffer's panel dimensions without claiming
    /// `/dev/fb0` or initializing EGL.  Safe to call while an external boot
    /// animation is still drawing to the framebuffer.
    pub fn probe_panel_size() -> (u32, u32) {
        let attr = |name: &str| std::fs::read_to_string(format!("{FB0}/{name}")).ok();
        attr("mode")
            .as_deref()
            .and_then(panel_mode)
            .or_else(|| attr("modes").as_deref().and_then(panel_mode))
            .or_else(visible_size)
            .or_else(|| attr("virtual_size").as_deref().and_then(panel_size))
            .unwrap_or(FALLBACK_PANEL)
    }

    /// Build the surface from libraries that were already loaded (possibly on
    /// another thread).  The display/context are created here, on the thread
    /// that will make them current.
    pub fn new_with_libs(libs: EglLibs) -> Result<Self, GfxError> {
        let hint = Self::probe_panel_size();
        eprintln!("slot: fb0 hint {}x{}", hint.0, hint.1);
        FbdevSurface::open(hint, libs)
    }

    fn open(hint: (u32, u32), libs: EglLibs) -> Result<Self, GfxError> {
        let EglLibs { egl, gles } = libs;
        unsafe {
            let display = (egl.get_display)(std::ptr::null_mut());
            if display.is_null() {
                return Err(egl.fail("eglGetDisplay"));
            }
            if (egl.initialize)(display, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                return Err(egl.fail("eglInitialize"));
            }
            crate::boot_mark::mark("egl initialize");
            if (egl.bind_api)(EGL_OPENGL_ES_API) == 0 {
                return Err(egl.fail("eglBindAPI"));
            }
            let attrs = [
                EGL_SURFACE_TYPE,
                EGL_WINDOW_BIT,
                EGL_RED_SIZE,
                8,
                EGL_GREEN_SIZE,
                8,
                EGL_BLUE_SIZE,
                8,
                EGL_ALPHA_SIZE,
                0,
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES2_BIT,
                EGL_NONE,
            ];
            let mut config: Ptr = std::ptr::null_mut();
            let mut found = 0;
            if (egl.choose_config)(display, attrs.as_ptr(), &mut config, 1, &mut found) == 0 {
                return Err(egl.fail("eglChooseConfig"));
            }
            if found == 0 {
                return Err(GfxError::Context(
                    "eglChooseConfig: no es2 window config with 8/8/8 colour".into(),
                ));
            }
            crate::boot_mark::mark("egl choose config");
            let mut window = Box::new(FbdevWindow {
                width: hint.0 as u16,
                height: hint.1 as u16,
            });
            let native = &mut *window as *mut FbdevWindow as Ptr;
            let mut surface =
                (egl.create_window_surface)(display, config, native, std::ptr::null());
            if surface.is_null() {
                surface = (egl.create_window_surface)(
                    display,
                    config,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
            }
            if surface.is_null() {
                return Err(egl.fail("eglCreateWindowSurface"));
            }
            crate::boot_mark::mark("egl window surface");
            let context_attrs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
            let context = (egl.create_context)(
                display,
                config,
                std::ptr::null_mut(),
                context_attrs.as_ptr(),
            );
            if context.is_null() {
                return Err(egl.fail("eglCreateContext"));
            }
            if (egl.make_current)(display, surface, surface, context) == 0 {
                return Err(egl.fail("eglMakeCurrent"));
            }
            (egl.swap_interval)(display, 1);
            crate::boot_mark::mark("egl make current");
            let size = query_size(&egl, display, surface).unwrap_or(hint);
            let fb = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/fb0")
                .ok()
                .or_else(|| std::fs::File::open("/dev/fb0").ok());
            Ok(FbdevSurface {
                egl,
                gles,
                display,
                surface,
                context,
                size,
                _window: window,
                fb,
                vblank_sync: false,
                vblank_unavailable: false,
                vblank_logged: false,
            })
        }
    }

    /// Wait for the next display vblank before `eglSwapBuffers`.
    ///
    /// On the H700 fbdev EGL driver `eglSwapInterval(1)` does not reliably
    /// block a swap until vblank; a fast swap pan can land in the middle of
    /// scanout and show horizontal tear bands.  Host mode enables this so its
    /// swap (and the in-process game's swap on HDMI) is issued during vblank,
    /// matching what the old CPU host presenter did before `FBIOPAN_DISPLAY`.
    pub fn set_vblank_sync(&mut self, enabled: bool) {
        self.vblank_sync = enabled;
        self.vblank_unavailable = false;
        self.vblank_logged = false;
    }

    fn wait_for_vblank(&mut self) {
        if !self.vblank_sync || self.vblank_unavailable {
            return;
        }
        use std::os::unix::io::AsRawFd;
        let fd = match self.fb.as_ref() {
            Some(fb) => fb.as_raw_fd(),
            None => {
                self.vblank_unavailable = true;
                eprintln!("slot: FBIO_WAITFORVSYNC unavailable (no /dev/fb0 handle); using eglSwapInterval");
                return;
            }
        };
        let mut crtc: u32 = 0;
        loop {
            let rc = unsafe { ioctl(fd, FBIO_WAITFORVSYNC, &mut crtc) };
            if rc == 0 {
                if !self.vblank_logged {
                    self.vblank_logged = true;
                    eprintln!("slot: FBIO_WAITFORVSYNC active (host swap locked to vblank)");
                }
                return;
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(EINTR) {
                continue;
            }
            self.vblank_unavailable = true;
            eprintln!(
                "slot: FBIO_WAITFORVSYNC unavailable ({err}); falling back to eglSwapInterval"
            );
            return;
        }
    }
}

fn query_size(egl: &Egl, display: Ptr, surface: Ptr) -> Option<(u32, u32)> {
    let (mut w, mut h) = (0, 0);
    unsafe {
        if (egl.query_surface)(display, surface, EGL_WIDTH, &mut w) == 0
            || (egl.query_surface)(display, surface, EGL_HEIGHT, &mut h) == 0
        {
            return None;
        }
    }
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

impl Surface for FbdevSurface {
    fn make_current(&mut self) -> Result<(), GfxError> {
        let ok = unsafe {
            (self.egl.make_current)(self.display, self.surface, self.surface, self.context)
        };
        match ok {
            0 => Err(self.egl.fail("eglMakeCurrent")),
            _ => Ok(()),
        }
    }

    fn window_size(&self) -> (u32, u32) {
        self.size
    }

    fn swap(&mut self) -> Result<(), GfxError> {
        if self.vblank_sync && !self.vblank_unavailable {
            // Let the GPU finish writing the back buffer before waiting for
            // vblank, so the swap call itself only submits the page flip.
            unsafe { gl::Finish() };
            self.wait_for_vblank();
        }
        match unsafe { (self.egl.swap_buffers)(self.display, self.surface) } {
            0 => Err(self.egl.fail("eglSwapBuffers")),
            _ => Ok(()),
        }
    }

    fn proc_address(&self, name: &str) -> *const c_void {
        let Ok(c) = CString::new(name) else {
            return std::ptr::null();
        };
        let exported = unsafe { self.gles.get::<unsafe extern "C" fn()>(name.as_bytes()) };
        match exported {
            Ok(f) => *f as *const c_void,
            Err(_) => unsafe { (self.egl.get_proc_address)(c.as_ptr()) },
        }
    }
}

impl Drop for FbdevSurface {
    fn drop(&mut self) {
        unsafe {
            (self.egl.make_current)(
                self.display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            (self.egl.terminate)(self.display);
        }
    }
}
