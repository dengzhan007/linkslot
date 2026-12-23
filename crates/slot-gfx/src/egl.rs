//! EGL / GLESv2 loading shared by the display backends.
//!
//! Both the BaseOS fbdev surface (`fbdev.rs`) and the mainline DRM/KMS surface
//! (`kms.rs`) `dlopen` the same user-space libraries on a worker thread and
//! only create the display/context on the thread that makes them current.

use std::ffi::{c_char, c_void, CString};

use libloading::Library;

use crate::panel::egl_error;
use crate::surface::GfxError;

pub(crate) const EGL_NONE: i32 = 0x3038;
pub(crate) const EGL_ALPHA_SIZE: i32 = 0x3021;
pub(crate) const EGL_BLUE_SIZE: i32 = 0x3022;
pub(crate) const EGL_GREEN_SIZE: i32 = 0x3023;
pub(crate) const EGL_RED_SIZE: i32 = 0x3024;
pub(crate) const EGL_SURFACE_TYPE: i32 = 0x3033;
pub(crate) const EGL_HEIGHT: i32 = 0x3056;
pub(crate) const EGL_WIDTH: i32 = 0x3057;
pub(crate) const EGL_RENDERABLE_TYPE: i32 = 0x3040;
pub(crate) const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
pub(crate) const EGL_OPENGL_ES_API: u32 = 0x30A0;
pub(crate) const EGL_WINDOW_BIT: i32 = 0x0004;
pub(crate) const EGL_OPENGL_ES2_BIT: i32 = 0x0004;
pub(crate) const EGL_COLOR_BUFFER_TYPE: i32 = 0x303F;
pub(crate) const EGL_RGB_BUFFER: i32 = 0x308E;
#[cfg(test)]
pub(crate) const EGL_LUMINANCE_BUFFER: i32 = 0x308F;

/// `EGL_PLATFORM_GBM_KHR` / `EGL_PLATFORM_GBM_MESA` (same value).
pub(crate) const EGL_PLATFORM_GBM_KHR: u32 = 0x31D7;

pub(crate) type Ptr = *mut c_void;
type GetDisplay = unsafe extern "C" fn(Ptr) -> Ptr;
pub(crate) type GetPlatformDisplay = unsafe extern "C" fn(u32, Ptr, *const i32) -> Ptr;
type Initialize = unsafe extern "C" fn(Ptr, *mut i32, *mut i32) -> u32;
type BindApi = unsafe extern "C" fn(u32) -> u32;
type ChooseConfig = unsafe extern "C" fn(Ptr, *const i32, *mut Ptr, i32, *mut i32) -> u32;
type GetConfigAttrib = unsafe extern "C" fn(Ptr, Ptr, i32, *mut i32) -> u32;
type CreateWindowSurface = unsafe extern "C" fn(Ptr, Ptr, Ptr, *const i32) -> Ptr;
type CreateContext = unsafe extern "C" fn(Ptr, Ptr, Ptr, *const i32) -> Ptr;
type MakeCurrent = unsafe extern "C" fn(Ptr, Ptr, Ptr, Ptr) -> u32;
type QuerySurface = unsafe extern "C" fn(Ptr, Ptr, i32, *mut i32) -> u32;
type SwapBuffers = unsafe extern "C" fn(Ptr, Ptr) -> u32;
type SwapInterval = unsafe extern "C" fn(Ptr, i32) -> u32;
type GetProcAddress = unsafe extern "C" fn(*const c_char) -> *const c_void;
type GetError = unsafe extern "C" fn() -> i32;
type Terminate = unsafe extern "C" fn(Ptr) -> u32;

pub(crate) struct Egl {
    pub(crate) get_display: GetDisplay,
    pub(crate) initialize: Initialize,
    pub(crate) bind_api: BindApi,
    pub(crate) choose_config: ChooseConfig,
    pub(crate) get_config_attrib: GetConfigAttrib,
    pub(crate) create_window_surface: CreateWindowSurface,
    pub(crate) create_context: CreateContext,
    pub(crate) make_current: MakeCurrent,
    pub(crate) query_surface: QuerySurface,
    pub(crate) swap_buffers: SwapBuffers,
    pub(crate) swap_interval: SwapInterval,
    pub(crate) get_proc_address: GetProcAddress,
    /// EGL 1.5 core symbol when the library exports it directly.
    pub(crate) get_platform_display: Option<GetPlatformDisplay>,
    pub(crate) get_error: GetError,
    pub(crate) terminate: Terminate,
    pub(crate) _lib: Library,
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
    pub(crate) fn load() -> Result<Self, GfxError> {
        let lib = open("libEGL.so.1").or_else(|_| open("libEGL.so"))?;
        let get_platform_display = unsafe {
            lib.get::<GetPlatformDisplay>(b"eglGetPlatformDisplay\0")
                .ok()
                .map(|symbol| *symbol)
        };
        unsafe {
            Ok(Egl {
                get_display: sym(&lib, "eglGetDisplay")?,
                initialize: sym(&lib, "eglInitialize")?,
                bind_api: sym(&lib, "eglBindAPI")?,
                choose_config: sym(&lib, "eglChooseConfig")?,
                get_config_attrib: sym(&lib, "eglGetConfigAttrib")?,
                create_window_surface: sym(&lib, "eglCreateWindowSurface")?,
                create_context: sym(&lib, "eglCreateContext")?,
                make_current: sym(&lib, "eglMakeCurrent")?,
                query_surface: sym(&lib, "eglQuerySurface")?,
                swap_buffers: sym(&lib, "eglSwapBuffers")?,
                swap_interval: sym(&lib, "eglSwapInterval")?,
                get_proc_address: sym(&lib, "eglGetProcAddress")?,
                get_platform_display,
                get_error: sym(&lib, "eglGetError")?,
                terminate: sym(&lib, "eglTerminate")?,
                _lib: lib,
            })
        }
    }

    pub(crate) fn fail(&self, what: &str) -> GfxError {
        egl_error(what, unsafe { (self.get_error)() })
    }

    /// Resolve `eglGetPlatformDisplay` (or its `EXT` alias) through
    /// `eglGetProcAddress`.  The core symbol is an extension before EGL 1.5,
    /// so the proc address is the portable way to reach it.
    pub(crate) fn platform_display(&self, platform: u32, native: Ptr) -> Ptr {
        if let Some(func) = self.get_platform_display {
            let display = unsafe { func(platform, native, std::ptr::null()) };
            if !display.is_null() {
                return display;
            }
        }
        for name in ["eglGetPlatformDisplay", "eglGetPlatformDisplayEXT"] {
            let Ok(c) = CString::new(name) else {
                continue;
            };
            let addr = unsafe { (self.get_proc_address)(c.as_ptr()) };
            if addr.is_null() {
                continue;
            }
            let func: GetPlatformDisplay = unsafe { std::mem::transmute(addr) };
            let display = unsafe { func(platform, native, std::ptr::null()) };
            if !display.is_null() {
                return display;
            }
        }
        std::ptr::null_mut()
    }
}

/// The GPU user-space libraries, loaded ahead of the surface.
///
/// `dlopen`ing the Mali blobs (BaseOS) or the Mesa loader (PaperPlane) costs
/// hundreds of milliseconds on the H700.  They can be loaded on a worker while
/// the card is still being read, then handed to the main thread; only the EGL
/// display/surface/context are created there.
pub struct EglLibs {
    pub(crate) egl: Egl,
    pub(crate) gles: Library,
}

impl EglLibs {
    pub fn load() -> Result<Self, GfxError> {
        let egl = Egl::load()?;
        let gles = open("libGLESv2.so.2").or_else(|_| open("libGLESv2.so"))?;
        crate::boot_mark::mark("egl libs");
        Ok(EglLibs { egl, gles })
    }
}

pub(crate) fn query_size(egl: &Egl, display: Ptr, surface: Ptr) -> Option<(u32, u32)> {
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

/// Whether an EGL config has the channel layout of the `DRM_FORMAT_XRGB8888`
/// GBM surface: 8/8/8 RGB, an RGB colour buffer, and 0 or 8 alpha bits.
///
/// Mesa's DRM platform refuses a window surface whose config does not match
/// the GBM surface format (`EGL_BAD_MATCH`, "EGL config not compatible with
/// GBM format").  `eglChooseConfig` treats the sizes as minimums and its
/// default sort puts wider or float buffers (10-bit, RGBA16F) first, so the
/// first match is not necessarily 8-bit.
pub(crate) fn config_fits_xrgb8888(r: i32, g: i32, b: i32, a: i32, buffer_type: i32) -> bool {
    r == 8 && g == 8 && b == 8 && (a == 0 || a == 8) && buffer_type == EGL_RGB_BUFFER
}

/// Choose an 8/8/8 ES2 window config compatible with the XRGB8888 GBM
/// surface, refusing with a readable error.  Returns the first of Mesa's
/// matches whose channels are exactly 8 bits (falling back to the first match
/// when none is exact, so the caller's egl error still explains itself).
pub(crate) fn choose_window_config(egl: &Egl, display: Ptr) -> Result<Ptr, GfxError> {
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
    let mut configs = [std::ptr::null_mut(); 64];
    let mut found = 0;
    if unsafe {
        (egl.choose_config)(
            display,
            attrs.as_ptr(),
            configs.as_mut_ptr(),
            configs.len() as i32,
            &mut found,
        )
    } == 0
    {
        return Err(egl.fail("eglChooseConfig"));
    }
    let count = (found.max(0) as usize).min(configs.len());
    if count == 0 {
        return Err(GfxError::Context(
            "eglChooseConfig: no es2 window config with 8/8/8 colour".into(),
        ));
    }
    let chosen = configs[0];
    for &config in &configs[..count] {
        let (mut r, mut g, mut b, mut a, mut kind) = (0, 0, 0, 0, 0);
        let ok = unsafe {
            (egl.get_config_attrib)(display, config, EGL_RED_SIZE, &mut r) != 0
                && (egl.get_config_attrib)(display, config, EGL_GREEN_SIZE, &mut g) != 0
                && (egl.get_config_attrib)(display, config, EGL_BLUE_SIZE, &mut b) != 0
                && (egl.get_config_attrib)(display, config, EGL_ALPHA_SIZE, &mut a) != 0
                && (egl.get_config_attrib)(display, config, EGL_COLOR_BUFFER_TYPE, &mut kind) != 0
        };
        if ok && config_fits_xrgb8888(r, g, b, a, kind) {
            eprintln!("slot: kms egl config r={r} g={g} b={b} a={a}");
            crate::boot_mark::mark("egl choose config");
            return Ok(config);
        }
    }
    eprintln!("slot: kms egl config: no exact 8/8/8 match among {count}, using first");
    crate::boot_mark::mark("egl choose config");
    Ok(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_xrgb8888_surface_only_accepts_8_bit_rgb_configs() {
        assert!(config_fits_xrgb8888(8, 8, 8, 0, EGL_RGB_BUFFER));
        assert!(config_fits_xrgb8888(8, 8, 8, 8, EGL_RGB_BUFFER));
        // eglChooseConfig's default sort can hand out these first.
        assert!(!config_fits_xrgb8888(10, 10, 10, 2, EGL_RGB_BUFFER));
        assert!(!config_fits_xrgb8888(16, 16, 16, 16, EGL_RGB_BUFFER));
        assert!(!config_fits_xrgb8888(8, 8, 8, 8, EGL_LUMINANCE_BUFFER));
        assert!(!config_fits_xrgb8888(5, 6, 5, 0, EGL_RGB_BUFFER));
    }
}
