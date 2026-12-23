use std::ffi::{c_void, CString};

use libloading::Library;

use crate::egl::{
    choose_window_config, query_size, Egl, EglLibs, Ptr, EGL_CONTEXT_CLIENT_VERSION, EGL_NONE,
    EGL_OPENGL_ES_API,
};
use crate::panel::{panel_mode, panel_size};
use crate::surface::{GfxError, Surface};

const FALLBACK_PANEL: (u32, u32) = (720, 480);

const FB0: &str = "/sys/class/graphics/fb0";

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
            let config = choose_window_config(&egl, display)?;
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
