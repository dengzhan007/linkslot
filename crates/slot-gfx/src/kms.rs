//! DRM/KMS + GBM display surface on PaperPlane (mainline kernel, Mesa Panfrost):
//!
//! * open `/dev/dri/card0` and pick a connected connector + CRTC (`libdrm`);
//! * create a GBM surface for the connector's mode;
//! * create the EGL display with `eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR)`
//!   and the window surface from the GBM surface;
//! * on every swap, lock the front buffer, wrap it in a DRM framebuffer and
//!   present it with a page flip, waiting for the flip-complete event until vblank.
//!
//! `libdrm`, `libgbm`, `libEGL` and `libGLESv2` are all loaded with `dlopen`, so
//! the binary keeps no new link-time dependency.


use std::ffi::{c_int, c_uint, c_ulong, c_void, CString};
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::time::{Duration, Instant};

use libloading::Library;

use crate::egl::{
    choose_window_config, query_size, Egl, EglLibs, Ptr, EGL_CONTEXT_CLIENT_VERSION, EGL_NONE,
    EGL_OPENGL_ES_API, EGL_PLATFORM_GBM_KHR,
};
use crate::panel::{lowest_bit, panel_from_cmdline};
use crate::surface::{GfxError, Surface};

// Safety: `KmsDumbDisplay` owns its DRM fd and dumb buffer exclusively and is
// moved between threads (never shared concurrently).
unsafe impl Send for KmsDumbDisplay {}

const FALLBACK_PANEL: (u32, u32) = (720, 480);
const CARD_PATH: &str = "/dev/dri/card0";
const CMDLINE_PATH: &str = "/proc/cmdline";

const DRM_MODE_CONNECTED: u32 = 1;
const DRM_MODE_TYPE_PREFERRED: u32 = 8;
const DRM_MODE_CONNECTOR_HDMIA: u32 = 11;
const DRM_EVENT_FLIP_COMPLETE: u32 = 2;
const DRM_MODE_PAGE_FLIP_EVENT: u32 = 1;

/// DRM_FORMAT_XRGB8888 (little-endian fourcc `XR24`).
const DRM_FORMAT_XRGB8888: u32 = 0x3432_5258;
const GBM_BO_USE_SCANOUT: u32 = 1 << 0;
const GBM_BO_USE_RENDERING: u32 = 1 << 2;

const POLLIN: i16 = 0x0001;

/// Which DRM connector a surface drives: the handheld panel or the HDMI TV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KmsTarget {
    Panel,
    Hdmi,
}
const KDSETMODE: c_ulong = 0x4B3A;
const KDSKBMODE: c_ulong = 0x4B45;
const K_OFF: c_int = 0x04;
const KD_GRAPHICS: c_int = 1;
const KD_TEXT: c_int = 0;

const DRM_IOCTL_SET_MASTER: c_ulong = 0x0000_641e;
const DRM_IOCTL_DROP_MASTER: c_ulong = 0x0000_641f;
const DRM_IOCTL_MODE_CREATE_DUMB: c_ulong = 0xc020_64b2;
const DRM_IOCTL_MODE_MAP_DUMB: c_ulong = 0xc010_64b3;
const DRM_IOCTL_MODE_DESTROY_DUMB: c_ulong = 0xc004_64b4;

const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;
const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;

extern "C" {
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, length: usize) -> c_int;
}

#[repr(C)]
#[derive(Default)]
struct DrmModeCreateDumb {
    height: u32,
    width: u32,
    bpp: u32,
    flags: u32,
    handle: u32,
    pitch: u32,
    size: u64,
}

#[repr(C)]
#[derive(Default)]
struct DrmModeMapDumb {
    handle: u32,
    pad: u32,
    offset: u64,
}

#[repr(C)]
#[derive(Default)]
struct DrmModeDestroyDumb {
    handle: u32,
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeModeInfo {
    clock: u32,
    hdisplay: u16,
    hsync_start: u16,
    hsync_end: u16,
    htotal: u16,
    hskew: u16,
    vdisplay: u16,
    vsync_start: u16,
    vsync_end: u16,
    vtotal: u16,
    vscan: u16,
    vrefresh: u32,
    flags: u32,
    kind: u32,
    name: [u8; 32],
}

#[repr(C)]
struct DrmModeRes {
    count_fbs: c_int,
    fbs: *mut u32,
    count_crtcs: c_int,
    crtcs: *mut u32,
    count_connectors: c_int,
    connectors: *mut u32,
    count_encoders: c_int,
    encoders: *mut u32,
    min_width: c_int,
    max_width: c_int,
    min_height: c_int,
    max_height: c_int,
}

#[repr(C)]
struct DrmModeProperty {
    _opaque: [u8; 0],
}

/// Must match `struct _drmModeConnector` in libdrm's `xf86drmMode.h` field for
/// field (the field order is what the C ABI lays out; `count_modes` comes
/// BEFORE `modes`, and `prop_values` is a plain pointer).
#[repr(C)]
struct DrmModeConnector {
    connector_id: u32,
    encoder_id: u32,
    connector_type: u32,
    connector_type_id: u32,
    connection: u32,
    mm_width: u32,
    mm_height: u32,
    subpixel: u32,
    count_modes: c_int,
    modes: *mut DrmModeModeInfo,
    count_props: c_int,
    props: *mut *mut DrmModeProperty,
    prop_values: *mut u64,
    count_encoders: c_int,
    encoders: *mut u32,
}

#[repr(C)]
struct DrmModeEncoder {
    encoder_id: u32,
    encoder_type: u32,
    crtc_id: u32,
    possible_crtcs: u32,
    possible_clones: u32,
}

#[repr(C)]
struct DrmEvent {
    event_type: u32,
    length: u32,
}

#[repr(C)]
struct DrmEventVblank {
    base: DrmEvent,
    user_data: u64,
    _time: [i32; 2],
    _sequence: u32,
    _crtc_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
union GbmBoHandle {
    _ptr: *mut c_void,
    u32_: u32,
    _s32: i32,
    _u64: u64,
    _s64: i64,
}

type GetResources = unsafe extern "C" fn(c_int) -> *mut DrmModeRes;
type FreeResources = unsafe extern "C" fn(*mut DrmModeRes);
type GetConnector = unsafe extern "C" fn(c_int, u32) -> *mut DrmModeConnector;
type FreeConnector = unsafe extern "C" fn(*mut DrmModeConnector);
type GetEncoder = unsafe extern "C" fn(c_int, u32) -> *mut DrmModeEncoder;
type FreeEncoder = unsafe extern "C" fn(*mut DrmModeEncoder);
type SetCrtc = unsafe extern "C" fn(
    c_int,
    u32,
    u32,
    c_int,
    c_int,
    *mut u32,
    c_int,
    *mut DrmModeModeInfo,
) -> c_int;
type AddFb = unsafe extern "C" fn(c_int, u32, u32, u32, u32, u32, u32, *mut u32) -> c_int;
type RmFb = unsafe extern "C" fn(c_int, u32) -> c_int;
type PageFlip = unsafe extern "C" fn(c_int, u32, u32, c_uint, *mut c_void) -> c_int;

type GbmCreateDevice = unsafe extern "C" fn(c_int) -> *mut c_void;
type GbmDestroyDevice = unsafe extern "C" fn(*mut c_void);
type GbmSurfaceCreate = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32) -> *mut c_void;
type GbmSurfaceDestroy = unsafe extern "C" fn(*mut c_void);
type GbmLockFrontBuffer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GbmReleaseBuffer = unsafe extern "C" fn(*mut c_void, *mut c_void);
type GbmBoU32 = unsafe extern "C" fn(*mut c_void) -> u32;
type GbmBoHandleFn = unsafe extern "C" fn(*mut c_void) -> GbmBoHandle;

fn open_lib(names: &[&str]) -> Result<Library, GfxError> {
    let mut last = String::new();
    for name in names {
        match unsafe { Library::new(name) } {
            Ok(lib) => return Ok(lib),
            Err(e) => last = format!("{name}: {e}"),
        }
    }
    Err(GfxError::Context(last))
}

unsafe fn sym<T: Copy>(lib: &Library, name: &str) -> Result<T, GfxError> {
    lib.get::<T>(name.as_bytes())
        .map(|s| *s)
        .map_err(|e| GfxError::Context(format!("{name}: {e}")))
}

/// Lightweight DRM-only library handle (no libgbm, no Mesa, no Panfrost).
struct DrmLib {
    get_resources: GetResources,
    free_resources: FreeResources,
    get_connector: GetConnector,
    free_connector: FreeConnector,
    get_encoder: GetEncoder,
    free_encoder: FreeEncoder,
    set_crtc: SetCrtc,
    add_fb: AddFb,
    rm_fb: RmFb,
    page_flip: PageFlip,
    _drm: Library,
}

impl DrmLib {
    fn load() -> Result<Self, GfxError> {
        let drm = open_lib(&["libdrm.so.2", "libdrm.so"])?;
        unsafe {
            Ok(DrmLib {
                get_resources: sym(&drm, "drmModeGetResources")?,
                free_resources: sym(&drm, "drmModeFreeResources")?,
                get_connector: sym(&drm, "drmModeGetConnector")?,
                free_connector: sym(&drm, "drmModeFreeConnector")?,
                get_encoder: sym(&drm, "drmModeGetEncoder")?,
                free_encoder: sym(&drm, "drmModeFreeEncoder")?,
                set_crtc: sym(&drm, "drmModeSetCrtc")?,
                add_fb: sym(&drm, "drmModeAddFB")?,
                rm_fb: sym(&drm, "drmModeRmFB")?,
                page_flip: sym(&drm, "drmModePageFlip")?,
                _drm: drm,
            })
        }
    }
}

/// Shared DRM + GBM library handles.  Loaded once per surface open.
struct KmsLib {
    drm: DrmLib,

    create_device: GbmCreateDevice,
    destroy_device: GbmDestroyDevice,
    surface_create: GbmSurfaceCreate,
    surface_destroy: GbmSurfaceDestroy,
    lock_front_buffer: GbmLockFrontBuffer,
    release_buffer: GbmReleaseBuffer,
    bo_width: GbmBoU32,
    bo_height: GbmBoU32,
    bo_stride: GbmBoU32,
    bo_handle: GbmBoHandleFn,

    _gbm: Library,
}

impl KmsLib {
    fn load() -> Result<Self, GfxError> {
        let drm = DrmLib::load()?;
        let gbm = open_lib(&["libgbm.so.1", "libgbm.so"])?;
        unsafe {
            Ok(KmsLib {
                drm,
                create_device: sym(&gbm, "gbm_create_device")?,
                destroy_device: sym(&gbm, "gbm_device_destroy")?,
                surface_create: sym(&gbm, "gbm_surface_create")?,
                surface_destroy: sym(&gbm, "gbm_surface_destroy")?,
                lock_front_buffer: sym(&gbm, "gbm_surface_lock_front_buffer")?,
                release_buffer: sym(&gbm, "gbm_surface_release_buffer")?,
                bo_width: sym(&gbm, "gbm_bo_get_width")?,
                bo_height: sym(&gbm, "gbm_bo_get_height")?,
                bo_stride: sym(&gbm, "gbm_bo_get_stride")?,
                bo_handle: sym(&gbm, "gbm_bo_get_handle")?,
                _gbm: gbm,
            })
        }
    }
}

struct Output {
    connector_id: u32,
    crtc_id: u32,
    mode: DrmModeModeInfo,
}

/// `slice::from_raw_parts` needs a non-null aligned pointer even for an empty
/// slice; libdrm returns NULL for empty connector/CRTC tables.
unsafe fn drm_slice<'a, T>(ptr: *const T, len: c_int) -> &'a [T] {
    if len <= 0 || ptr.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len as usize)
    }
}

fn connector_type_name(connector_type: u32) -> &'static str {
    match connector_type {
        1 => "VGA",
        2 => "DVI-I",
        3 => "DVI-D",
        4 => "DVI-A",
        5 => "Composite",
        6 => "SVIDEO",
        7 => "LVDS",
        8 => "Component",
        9 => "9PinDIN",
        10 => "DisplayPort",
        11 => "HDMI-A",
        12 => "HDMI-B",
        13 => "TV",
        14 => "eDP",
        15 => "Virtual",
        16 => "DSI",
        17 => "DPI",
        18 => "Writeback",
        19 => "SPI",
        _ => "type?",
    }
}

/// Pick a connected output with modes.  The handheld panel is preferred over
/// HDMI (the kernel argument `video=HDMI-A-1:d` usually keeps HDMI off during
/// handheld boot); when `hint` is given, a mode of that size is preferred.
fn pick_output(
    lib: &DrmLib,
    fd: c_int,
    target: KmsTarget,
    hint: Option<(u32, u32)>,
) -> Result<Output, GfxError> {
    unsafe {
        let res = (lib.get_resources)(fd);
        if res.is_null() {
            return Err(GfxError::Context(format!(
                "drmModeGetResources: {}",
                std::io::Error::last_os_error()
            )));
        }
        let mut best: Option<(i32, Output)> = None;
        let mut diag: Vec<String> = Vec::new();
        let ids = drm_slice((*res).connectors, (*res).count_connectors);
        let crtcs = drm_slice((*res).crtcs, (*res).count_crtcs);
        for &id in ids {
            let conn = (lib.get_connector)(fd, id);
            if conn.is_null() {
                continue;
            }
            let ty = (*conn).connector_type;
            let is_hdmi = ty == DRM_MODE_CONNECTOR_HDMIA;
            let count_modes = (*conn).count_modes.max(0);
            let encoders = drm_slice((*conn).encoders, (*conn).count_encoders);
            diag.push(format!(
                "{}-{}(type={ty},status={},modes={count_modes},encoder={},encoders=[{}])",
                connector_type_name(ty),
                (*conn).connector_type_id,
                (*conn).connection,
                (*conn).encoder_id,
                encoders
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ));
            if (*conn).connection == DRM_MODE_CONNECTED
                && count_modes > 0
                && ((target == KmsTarget::Hdmi) == is_hdmi)
            {
                let modes = drm_slice((*conn).modes, count_modes);
                if modes.is_empty() {
                    (lib.free_connector)(conn);
                    continue;
                }
                let mode = select_mode(modes, hint, target);
                let hdmi_penalty = 0;
                let hint_penalty = match hint {
                    Some((w, h)) if mode.hdisplay as u32 == w && mode.vdisplay as u32 == h => 0,
                    Some(_) => 4,
                    None => 0,
                };
                let score = hdmi_penalty + hint_penalty;
                // Resolve an encoder and its CRTC before accepting the output.
                let mut encoder_id = (*conn).encoder_id;
                if encoder_id == 0 {
                    encoder_id = encoders.first().copied().unwrap_or(0);
                }
                if encoder_id != 0 && best.as_ref().is_none_or(|(s, _)| score < *s) {
                    let enc = (lib.get_encoder)(fd, encoder_id);
                    if !enc.is_null() {
                        let mask = (*enc).possible_crtcs;
                        (lib.free_encoder)(enc);
                        if let Some(idx) = lowest_bit(mask).filter(|i| *i < crtcs.len()) {
                            best = Some((
                                score,
                                Output {
                                    connector_id: id,
                                    crtc_id: crtcs[idx],
                                    mode,
                                },
                            ));
                        }
                    }
                }
            }
            (lib.free_connector)(conn);
        }
        (lib.free_resources)(res);
        best.map(|(_, o)| o).ok_or_else(|| {
            GfxError::Context(format!(
                "no connected DRM output with a usable CRTC and mode (target={}, hint={:?}, connectors: [{}])",
                if target == KmsTarget::Hdmi { "hdmi" } else { "panel" },
                hint,
                diag.join(", ")
            ))
        })
    }
}

fn select_mode(
    modes: &[DrmModeModeInfo],
    hint: Option<(u32, u32)>,
    target: KmsTarget,
) -> DrmModeModeInfo {
    let find = |w: u32, h: u32| {
        modes
            .iter()
            .find(|m| m.hdisplay as u32 == w && m.vdisplay as u32 == h)
            .copied()
    };
    if let Some((w, h)) = hint {
        if let Some(m) = find(w, h) {
            return m;
        }
    }
    if target == KmsTarget::Hdmi {
        // Host mode renders at 1280x720; prefer that mode, then 1080p.
        if let Some(m) = find(1280, 720).or_else(|| find(1920, 1080)) {
            return m;
        }
    }
    modes
        .iter()
        .find(|m| m.flags & DRM_MODE_TYPE_PREFERRED != 0)
        .copied()
        .unwrap_or(modes[0])
}

fn cmdline_panel() -> Option<(u32, u32)> {
    std::fs::read_to_string(CMDLINE_PATH)
        .ok()
        .and_then(|text| panel_from_cmdline(&text))
}

/// Render nodes present under `/dev/dri` (`renderD128`, ...).  PaperPlane's
/// mainline kernel only creates one once `panfrost.ko` is loaded.
fn render_nodes() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/dev/dri") else {
        return Vec::new();
    };
    let mut nodes: Vec<String> = dir
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("renderD"))
        .collect();
    nodes.sort();
    nodes
}

fn run_quiet(prog: &str, args: &[&str]) -> Option<std::process::ExitStatus> {
    if !std::path::Path::new(prog).is_file() {
        return None;
    }
    std::process::Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()
}

fn kernel_release() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// GPU modules currently loaded, for the boot log (`/proc/modules` column 1).
fn loaded_gpu_modules() -> String {
    let Ok(text) = std::fs::read_to_string("/proc/modules") else {
        return String::new();
    };
    let mut names: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| {
            *name == "panfrost"
                || *name == "drm"
                || name.starts_with("gpu-sched")
                || name.starts_with("drm_shmem_helper")
        })
        .collect();
    names.sort_unstable();
    names.join(",")
}

/// Fallback when BusyBox's `modprobe` is missing or fails: read the running
/// kernel's `modules.dep` and `insmod` panfrost's dependencies first, then
/// panfrost itself.  Names are relative to `/lib/modules/<release>`.
fn insmod_panfrost_from_dep_map() -> bool {
    let Some(release) = kernel_release() else {
        return false;
    };
    let root = format!("/lib/modules/{release}");
    let Ok(text) = std::fs::read_to_string(format!("{root}/modules.dep")) else {
        return false;
    };
    let map: Vec<(String, Vec<String>)> = text
        .lines()
        .filter_map(|line| {
            let (path, deps) = line.split_once(':')?;
            Some((
                path.trim().to_string(),
                deps.split_whitespace().map(str::to_string).collect(),
            ))
        })
        .collect();
    fn load(
        rel: &str,
        root: &str,
        map: &[(String, Vec<String>)],
        done: &mut Vec<String>,
    ) -> bool {
        if done.iter().any(|d| d == rel) {
            return true;
        }
        let Some((_, deps)) = map.iter().find(|(p, _)| p == rel) else {
            return false;
        };
        for dep in deps {
            if !load(dep, root, map, done) {
                return false;
            }
        }
        let full = format!("{root}/{rel}");
        let ok = run_quiet("/bin/busybox", &["insmod", &full])
            .or_else(|| run_quiet("/bin/insmod", &[&full]))
            .or_else(|| run_quiet("/sbin/insmod", &[&full]))
            .is_some_and(|status| status.success());
        if ok {
            done.push(rel.to_string());
        }
        ok
    }
    let Some(panfrost) = map
        .iter()
        .find(|(path, _)| path.ends_with("panfrost.ko"))
        .map(|(path, _)| path.clone())
    else {
        return false;
    };
    let mut done = Vec::new();
    load(&panfrost, &root, &map, &mut done)
}

/// Load mainline's Panfrost GPU module when it is not loaded yet.
///
/// PaperPlane's mainline kernel builds `panfrost` as a module and nothing
/// loads it at boot (`/etc/paperplane-modules` is empty; PaperPlane's own menu
/// runs `/bin/busybox modprobe panfrost` itself before its first frame).
/// EGL/GBM on the display-only `sun4i-drm` card uses Mesa's kmsro, which
/// renders through the panfrost render node (`/dev/dri/renderD128`); without
/// the module EGL initialization fails.
fn ensure_panfrost_module() {
    if !render_nodes().is_empty() {
        return;
    }
    if !std::path::Path::new("/lib/modules").is_dir() {
        return;
    }
    let via_modprobe = [
        ("/bin/busybox", &["modprobe", "panfrost"][..]),
        ("/sbin/modprobe", &["panfrost"][..]),
        ("/bin/modprobe", &["panfrost"][..]),
    ]
    .iter()
    .any(|(prog, args)| run_quiet(prog, args).is_some_and(|status| status.success()));
    if !via_modprobe || render_nodes().is_empty() {
        let _ = insmod_panfrost_from_dep_map();
    }
    for _ in 0..80 {
        if !render_nodes().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    eprintln!(
        "slot: kms panfrost modprobe={via_modprobe} loaded=[{}] render=[{}]",
        loaded_gpu_modules(),
        render_nodes().join(",")
    );
}

/// One-line state of `/dev/dri` (cards with their drivers, render nodes),
/// appended to display errors so the log answers whether Panfrost, its render
/// node and which KMS card existed when the display failed to open.
fn dri_snapshot() -> String {
    let cards: Vec<String> = std::fs::read_dir("/dev/dri")
        .map(|dir| {
            dir.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    let mut cards = cards;
    cards.sort();
    if cards.is_empty() {
        return "/dev/dri empty".to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    for name in cards {
        if let Some(num) = name.strip_prefix("card") {
            if num.chars().all(|c| c.is_ascii_digit()) {
                let driver = card_driver_name(&name).unwrap_or_else(|| "?".into());
                parts.push(format!("{name}:{driver}"));
                continue;
            }
        }
        parts.push(name);
    }
    format!("/dev/dri [{}] loaded=[{}]", parts.join(" "), loaded_gpu_modules())
}

fn with_dri(err: GfxError) -> GfxError {
    GfxError::Context(format!("{err}; {}", dri_snapshot()))
}

/// DRM driver name from `/sys/class/drm/cardN/device/uevent`
/// (`DRIVER=sun4i-drm` on the H700 display, `panfrost` on the GPU card).
fn card_driver_name(card: &str) -> Option<String> {
    let text = std::fs::read_to_string(format!("/sys/class/drm/{card}/device/uevent")).ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix("DRIVER=").map(|v| v.trim().to_string()))
}

/// Open the KMS display card.  H700 mainline has two DRM devices once
/// Panfrost is loaded: card0 is `sun4i-drm` (KMS) and card1 is `panfrost`
/// (render only).  Pick the display card by driver name, never assuming the
/// number; fall back to any non-panfrost card, then `/dev/dri/card0`.
fn open_display_card() -> Result<(std::fs::File, String), GfxError> {
    let mut fallback: Option<(std::fs::File, String)> = None;
    for i in 0..8 {
        let path = format!("/dev/dri/card{i}");
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        else {
            continue;
        };
        let driver = card_driver_name(&format!("card{i}")).unwrap_or_default();
        if driver == "sun4i-drm" {
            return Ok((file, path));
        }
        if driver != "panfrost" && fallback.is_none() {
            fallback = Some((file, path));
        }
    }
    if let Some(found) = fallback {
        return Ok(found);
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(CARD_PATH)
        .map(|f| (f, CARD_PATH.to_string()))
        .map_err(|e| GfxError::Context(format!("{CARD_PATH}: {e}")))
}

fn drm_panel_size() -> Option<(u32, u32)> {
    let lib = DrmLib::load().ok()?;
    let (fd, _) = open_display_card().ok()?;
    let out = pick_output(&lib, fd.as_raw_fd(), KmsTarget::Panel, cmdline_panel()).ok()?;
    Some((out.mode.hdisplay as u32, out.mode.vdisplay as u32))
}

/// Probe the HDMI output's host mode (1280x720 preferred, then 1920x1080).
pub fn probe_hdmi_size() -> Option<(u32, u32)> {
    ensure_panfrost_module();
    let lib = DrmLib::load().ok()?;
    let (fd, _) = open_display_card().ok()?;
    let out = pick_output(&lib, fd.as_raw_fd(), KmsTarget::Hdmi, Some((1280, 720))).ok()?;
    Some((out.mode.hdisplay as u32, out.mode.vdisplay as u32))
}

/// Read-only panel probe: `pp_screen` on the kernel command line, then the
/// connected DRM output's mode, then the 720×480 fallback.
pub fn probe_panel_size() -> (u32, u32) {
    cmdline_panel()
        .or_else(drm_panel_size)
        .unwrap_or(FALLBACK_PANEL)
}

/// Ask the virtual console to stop (or resume) drawing over the DRM output.
///
/// Also switches the VT keyboard handler off: linkSlot and the app carts read
/// `/dev/input` directly, but otherwise the kernel VT still translates builtin
/// key/volume events into escape sequences and echoes them into tty1 (the
/// accumulated `^[[26~` text would be painted on the panel whenever the DRM
/// master is released for an app/host handoff).  Clear any existing console
/// text once while still in text mode so a handoff only ever exposes a blank
/// frame, never stale fbcon contents.
fn console_graphics(on: bool) {
    let Ok(mut tty) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty1")
    else {
        return;
    };
    if on {
        unsafe {
            let _ = ioctl(tty.as_raw_fd(), KDSKBMODE, K_OFF);
            let _ = ioctl(tty.as_raw_fd(), KDSETMODE, KD_TEXT);
        }
        let _ = tty.write_all(b"\x1b[2J\x1b[3J\x1b[H");
        let _ = tty.flush();
        let rc = unsafe { ioctl(tty.as_raw_fd(), KDSETMODE, KD_GRAPHICS) };
        if rc != 0 {
            eprintln!(
                "slot: KDSETMODE graphics failed: {}",
                std::io::Error::last_os_error()
            );
        }
    } else {
        let rc = unsafe { ioctl(tty.as_raw_fd(), KDSETMODE, KD_TEXT) };
        if rc != 0 {
            eprintln!(
                "slot: KDSETMODE text failed: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}

/// Partially initialized DRM/GBM + `EGLDisplay` ready to finish context
/// creation on the main render thread.
pub struct KmsPrepared {
    kms: KmsLib,
    drm_fd: std::fs::File,
    gbm_device: *mut c_void,
    gbm_surface: *mut c_void,
    egl: Egl,
    gles: Library,
    display: Ptr,
    output: Output,
    w: u32,
    h: u32,
    active: bool,
}

// Safety: `KmsPrepared` owns an initialized `EGLDisplay` with no thread-bound
// context and moves exclusively from the preload worker to the render thread.
unsafe impl Send for KmsPrepared {}

impl Drop for KmsPrepared {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        unsafe {
            (self.egl.terminate)(self.display);
            (self.kms.surface_destroy)(self.gbm_surface);
            if !self.gbm_device.is_null() {
                (self.kms.destroy_device)(self.gbm_device);
            }
        }
    }
}

impl KmsPrepared {
    fn prepare(target: KmsTarget, hint: (u32, u32), libs: EglLibs) -> Result<Self, GfxError> {
        // mainline: Panfrost is a module nobody loads at boot; kmsro needs it.
        ensure_panfrost_module();
        crate::boot_mark::mark("panfrost ready");
        let EglLibs { egl, gles } = libs;
        let kms = KmsLib::load()?;
        crate::boot_mark::mark("kms lib loaded");
        let (drm_fd, card) = open_display_card().map_err(with_dri)?;
        // Drop DRM master while preparing GBM/EGL in the background so an
        // early dumb-buffer display on the main thread can drive scanout
        // without EACCES.  KmsSurface re-acquires master before first swap.
        unsafe {
            let _ = ioctl(drm_fd.as_raw_fd(), DRM_IOCTL_DROP_MASTER, 0);
        }
        eprintln!("slot: kms card {card} ({})", dri_snapshot());
        let output = pick_output(&kms.drm, drm_fd.as_raw_fd(), target, Some(hint)).map_err(with_dri)?;
        crate::boot_mark::mark("kms output picked");
        let (w, h) = (output.mode.hdisplay as u32, output.mode.vdisplay as u32);
        eprintln!(
            "slot: kms output connector={} crtc={} mode {}x{}@{}",
            output.connector_id, output.crtc_id, w, h, output.mode.vrefresh
        );

        let gbm_device = unsafe { (kms.create_device)(drm_fd.as_raw_fd()) };
        if gbm_device.is_null() {
            return Err(with_dri(GfxError::Context(
                "gbm_create_device failed".into(),
            )));
        }
        eprintln!("slot: kms gbm device ok");
        crate::boot_mark::mark("kms gbm device ok");
        let gbm_surface = unsafe {
            (kms.surface_create)(
                gbm_device,
                w,
                h,
                DRM_FORMAT_XRGB8888,
                GBM_BO_USE_SCANOUT | GBM_BO_USE_RENDERING,
            )
        };
        if gbm_surface.is_null() {
            unsafe { (kms.destroy_device)(gbm_device) };
            return Err(with_dri(GfxError::Context(
                "gbm_surface_create failed".into(),
            )));
        }
        eprintln!("slot: kms gbm surface {w}x{h} ok");
        crate::boot_mark::mark("kms gbm ready");

        let cleanup = |gbm_surface: *mut c_void, gbm_device: *mut c_void| unsafe {
            (kms.surface_destroy)(gbm_surface);
            (kms.destroy_device)(gbm_device);
        };

        unsafe {
            let display = egl.platform_display(EGL_PLATFORM_GBM_KHR, gbm_device);
            if display.is_null() {
                cleanup(gbm_surface, gbm_device);
                return Err(with_dri(GfxError::Context(
                    "eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR) failed: no GBM EGL platform"
                        .into(),
                )));
            }
            if (egl.initialize)(display, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                let err = egl.fail("eglInitialize");
                cleanup(gbm_surface, gbm_device);
                return Err(with_dri(err));
            }
            crate::boot_mark::mark("egl initialize");
            eprintln!("slot: kms egl initialized");
            Ok(KmsPrepared {
                kms,
                drm_fd,
                gbm_device,
                gbm_surface,
                egl,
                gles,
                display,
                output,
                w,
                h,
                active: true,
            })
        }
    }

    fn finish(mut self) -> Result<KmsSurface, GfxError> {
        let w = self.w;
        let h = self.h;
        unsafe {
            let init = (|| -> Result<(Ptr, Ptr, (u32, u32)), GfxError> {
                if (self.egl.bind_api)(EGL_OPENGL_ES_API) == 0 {
                    return Err(self.egl.fail("eglBindAPI"));
                }
                let config = choose_window_config(&self.egl, self.display)?;
                let surface = (self.egl.create_window_surface)(
                    self.display,
                    config,
                    self.gbm_surface,
                    std::ptr::null(),
                );
                if surface.is_null() {
                    return Err(self.egl.fail("eglCreateWindowSurface"));
                }
                crate::boot_mark::mark("egl window surface");
                let context_attrs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
                let context = (self.egl.create_context)(
                    self.display,
                    config,
                    std::ptr::null_mut(),
                    context_attrs.as_ptr(),
                );
                if context.is_null() {
                    return Err(self.egl.fail("eglCreateContext"));
                }
                if (self.egl.make_current)(self.display, surface, surface, context) == 0 {
                    return Err(self.egl.fail("eglMakeCurrent"));
                }
                // Pacing comes from waiting for the page-flip completion in
                // `swap`; a blocking eglSwapBuffers would wait a second time.
                (self.egl.swap_interval)(self.display, 0);
                crate::boot_mark::mark("egl make current");
                let size = query_size(&self.egl, self.display, surface).unwrap_or((w, h));
                eprintln!("slot: kms egl context ready");
                Ok((surface, context, size))
            })();
            let (surface, context, size) = match init {
                Ok(v) => v,
                Err(e) => {
                    // `Drop` for `self` terminates EGL and destroys GBM objects.
                    return Err(with_dri(e));
                }
            };
            // Only now stop fbcon from painting over the KMS output: when the
            // setup above fails the console must stay usable for PaperPlane's
            // text failure screen (KD_GRAPHICS would hide it).
            console_graphics(true);
            self.active = false;
            let this = std::mem::ManuallyDrop::new(self);
            Ok(KmsSurface {
                kms: std::ptr::read(&this.kms),
                drm_fd: std::ptr::read(&this.drm_fd),
                gbm_device: this.gbm_device,
                gbm_surface: this.gbm_surface,
                egl: std::ptr::read(&this.egl),
                gles: std::ptr::read(&this.gles),
                display: this.display,
                surface,
                context,
                size,
                output: std::ptr::read(&this.output),
                current_fb: None,
                current_bo: std::ptr::null_mut(),
                pending_flip: None,
                presented: false,
                flip_timeout_logged: false,
            })
        }
    }
}
pub struct KmsSurface {
    kms: KmsLib,
    drm_fd: std::fs::File,
    gbm_device: *mut c_void,
    gbm_surface: *mut c_void,
    egl: Egl,
    gles: Library,
    display: Ptr,
    surface: Ptr,
    context: Ptr,
    size: (u32, u32),
    output: Output,
    current_fb: Option<u32>,
    current_bo: *mut c_void,
    pending_flip: Option<(u32, *mut c_void)>,
    presented: bool,
    flip_timeout_logged: bool,
}

impl KmsSurface {
    pub fn probe_panel_size() -> (u32, u32) {
        probe_panel_size()
    }

    pub fn new() -> Result<Self, GfxError> {
        KmsSurface::new_with_libs(EglLibs::load()?)
    }

    pub fn new_with_libs(libs: EglLibs) -> Result<Self, GfxError> {
        let hint = probe_panel_size();
        eprintln!("slot: kms hint {}x{}", hint.0, hint.1);
        KmsSurface::open(KmsTarget::Panel, hint, libs)
    }

    /// Open a surface on a specific connector (`Panel` or `Hdmi`), used by TV
    /// host mode on PaperPlane where DRM/KMS replaces the vendor disp ioctls.
    pub fn new_on(target: KmsTarget, hint: (u32, u32), libs: EglLibs) -> Result<Self, GfxError> {
        eprintln!(
            "slot: kms target {} hint {}x{}",
            if target == KmsTarget::Hdmi { "hdmi" } else { "panel" },
            hint.0,
            hint.1
        );
        KmsSurface::open(target, hint, libs)
    }

    /// Prepare the DRM/GBM/EGLDisplay side on a background worker thread so
    /// Panfrost module loading and `eglInitialize` (~380 ms) overlap with boot
    /// I/O, font loading, and CPU texture pre-baking.  No EGL context is
    /// created or bound until [`KmsSurface::finish_prepared`] runs on the
    /// render thread.
    pub fn prepare_panel(libs: EglLibs) -> Result<KmsPrepared, GfxError> {
        let hint = probe_panel_size();
        eprintln!("slot: kms hint {}x{}", hint.0, hint.1);
        KmsPrepared::prepare(KmsTarget::Panel, hint, libs)
    }

    /// Finish creating the EGL surface and context on the render thread from a
    /// display prepared by [`KmsSurface::prepare_panel`].
    pub fn finish_prepared(prepared: KmsPrepared) -> Result<Self, GfxError> {
        prepared.finish()
    }

    fn open(target: KmsTarget, hint: (u32, u32), libs: EglLibs) -> Result<Self, GfxError> {
        KmsPrepared::prepare(target, hint, libs)?.finish()
    }

    /// Re-acquire DRM master on this surface's display fd after an early
    /// dumb-buffer display drops master for seamless CRTC handoff.
    pub fn claim_master(&self) {
        unsafe {
            let _ = ioctl(self.drm_fd.as_raw_fd(), DRM_IOCTL_SET_MASTER, 0);
        }
    }

    /// Wait for any in-flight page flip queued by the previous frame to land
    /// on vblank, then retire the superseded framebuffer and GBM buffer.
    unsafe fn finish_pending_flip(&mut self) {
        let Some((fb, bo)) = self.pending_flip.take() else {
            return;
        };
        self.wait_flip(fb as u64);
        let fd = self.drm_fd.as_raw_fd();
        if let Some(old) = self.current_fb.replace(fb) {
            (self.kms.drm.rm_fb)(fd, old);
        }
        if !self.current_bo.is_null() {
            (self.kms.release_buffer)(self.gbm_surface, self.current_bo);
        }
        self.current_bo = bo;
    }

    /// Present one GBM front buffer through DRM.
    ///
    /// Pipelined one frame deep: any page flip queued by the previous swap is
    /// retired here (after `eglSwapBuffers` has already kicked the new frame
    /// to Panfrost), and the new flip is submitted without waiting for vblank.
    /// That lets CPU emulation and GL submission for frame N+1 overlap with
    /// Panfrost rendering frame N instead of serializing CPU + GPU + vblank.
    unsafe fn present_current(&mut self) -> Result<(), GfxError> {
        self.finish_pending_flip();
        let fd = self.drm_fd.as_raw_fd();
        let bo = (self.kms.lock_front_buffer)(self.gbm_surface);
        if bo.is_null() {
            return Err(GfxError::Context(
                "gbm_surface_lock_front_buffer returned null".into(),
            ));
        }
        let w = (self.kms.bo_width)(bo);
        let h = (self.kms.bo_height)(bo);
        let stride = (self.kms.bo_stride)(bo);
        let handle = (self.kms.bo_handle)(bo).u32_;
        let mut fb: u32 = 0;
        let rc = (self.kms.drm.add_fb)(fd, w, h, 24, 32, stride, handle, &mut fb);
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            (self.kms.release_buffer)(self.gbm_surface, bo);
            return Err(GfxError::Context(format!("drmModeAddFB: {err}")));
        }

        if !self.presented {
            let _ = ioctl(fd, DRM_IOCTL_SET_MASTER, 0);
            let mut connector = self.output.connector_id;
            let mut mode = self.output.mode;
            let rc = (self.kms.drm.set_crtc)(
                fd,
                self.output.crtc_id,
                fb,
                0,
                0,
                &mut connector,
                1,
                &mut mode,
            );
            if rc != 0 {
                let err = std::io::Error::last_os_error();
                (self.kms.drm.rm_fb)(fd, fb);
                (self.kms.release_buffer)(self.gbm_surface, bo);
                return Err(GfxError::Context(format!("drmModeSetCrtc: {err}")));
            }
            self.presented = true;
        } else {
            let cookie = fb as usize as *mut c_void;
            let rc = (self.kms.drm.page_flip)(
                fd,
                self.output.crtc_id,
                fb,
                DRM_MODE_PAGE_FLIP_EVENT,
                cookie,
            );
            if rc != 0 {
                // Some drivers refuse page flips on a just-programmed CRTC;
                // fall back to an immediate modeset instead of dropping frames.
                let mut connector = self.output.connector_id;
                let mut mode = self.output.mode;
                let rc = (self.kms.drm.set_crtc)(
                    fd,
                    self.output.crtc_id,
                    fb,
                    0,
                    0,
                    &mut connector,
                    1,
                    &mut mode,
                );
                if rc != 0 {
                    let err = std::io::Error::last_os_error();
                    (self.kms.drm.rm_fb)(fd, fb);
                    (self.kms.release_buffer)(self.gbm_surface, bo);
                    return Err(GfxError::Context(format!("drmModePageFlip/SetCrtc: {err}")));
                }
            } else {
                self.pending_flip = Some((fb, bo));
                return Ok(());
            }
        }

        if let Some(old) = self.current_fb.replace(fb) {
            (self.kms.drm.rm_fb)(fd, old);
        }
        if !self.current_bo.is_null() {
            (self.kms.release_buffer)(self.gbm_surface, self.current_bo);
        }
        self.current_bo = bo;
        Ok(())
    }

    /// Wait for the flip-complete event of the page flip we just queued.
    unsafe fn wait_flip(&mut self, cookie: u64) {
        let fd = self.drm_fd.as_raw_fd();
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut buf = [0u8; 1024];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                if !self.flip_timeout_logged {
                    self.flip_timeout_logged = true;
                    eprintln!(
                        "slot: kms page flip event timed out; continuing without vblank wait"
                    );
                }
                return;
            }
            let mut pfd = PollFd {
                fd,
                events: POLLIN,
                revents: 0,
            };
            let rc = poll(&mut pfd, 1, left.as_millis().min(50) as c_int + 1);
            if rc < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(4) {
                    continue;
                }
                return;
            }
            if rc == 0 || pfd.revents & POLLIN == 0 {
                continue;
            }
            let n = read_fd(fd, &mut buf);
            if n < 8 {
                continue;
            }
            let mut off = 0usize;
            while off + 8 <= n {
                let event = (buf.as_ptr().add(off) as *const DrmEvent).read_unaligned();
                let len = event.length as usize;
                if len < 8 || off + len > n {
                    break;
                }
                if event.event_type == DRM_EVENT_FLIP_COMPLETE
                    && len >= std::mem::size_of::<DrmEventVblank>()
                {
                    let vblank = (buf.as_ptr().add(off) as *const DrmEventVblank).read_unaligned();
                    if vblank.user_data == cookie {
                        return;
                    }
                }
                off += len;
            }
        }
    }
}

unsafe fn read_fd(fd: c_int, buf: &mut [u8]) -> usize {
    extern "C" {
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    }
    let n = read(fd, buf.as_mut_ptr() as *mut c_void, buf.len());
    if n > 0 {
        n as usize
    } else {
        0
    }
}

impl Surface for KmsSurface {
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
        if unsafe { (self.egl.swap_buffers)(self.display, self.surface) } == 0 {
            return Err(self.egl.fail("eglSwapBuffers"));
        }
        unsafe { self.present_current() }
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

impl Drop for KmsSurface {
    fn drop(&mut self) {
        unsafe {
            self.finish_pending_flip();
            (self.egl.make_current)(
                self.display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if let Some(fb) = self.current_fb.take() {
                (self.kms.drm.rm_fb)(self.drm_fd.as_raw_fd(), fb);
            }
            if !self.current_bo.is_null() {
                (self.kms.release_buffer)(self.gbm_surface, self.current_bo);
                self.current_bo = std::ptr::null_mut();
            }
            (self.kms.surface_destroy)(self.gbm_surface);
            if !self.gbm_device.is_null() {
                (self.kms.destroy_device)(self.gbm_device);
            }
            (self.egl.terminate)(self.display);
            console_graphics(false);
        }
    }
}

/// Pure-DRM dumb-buffer display surface for early CPU-rendered boot frames.
///
/// Opens `/dev/dri/card0` (`sun4i-drm`) using only `libdrm` and kernel dumb
/// buffer ioctls — zero Panfrost, zero Mesa, zero EGL — so linkSlot can put an
/// interactive shelf frame on screen while EGL/GBM initializes in the
/// background.  Call [`release_master`] right before the GL `KmsSurface` does
/// its first `swap()`, then [`handoff`] immediately after `swap()` succeeds
/// so the CRTC switches cleanly from the dumb FB to the GBM FB with zero black
/// frames.
pub struct KmsDumbDisplay {
    drm: DrmLib,
    drm_fd: std::fs::File,
    output: Output,
    w: u32,
    h: u32,
    handle: u32,
    pitch: u32,
    size: usize,
    fb_id: u32,
    map: *mut u8,
    presented: bool,
    console_claimed: bool,
    handed_off: bool,
}

impl KmsDumbDisplay {
    pub fn open_panel() -> Result<Self, GfxError> {
        let drm = DrmLib::load()?;
        let (drm_fd, _card) = open_display_card().map_err(with_dri)?;
        let fd = drm_fd.as_raw_fd();
        unsafe {
            let _ = ioctl(fd, DRM_IOCTL_SET_MASTER, 0);
        }
        let output = pick_output(&drm, fd, KmsTarget::Panel, cmdline_panel()).map_err(with_dri)?;
        let (w, h) = (output.mode.hdisplay as u32, output.mode.vdisplay as u32);
        if w == 0 || h == 0 || w < h {
            return Err(GfxError::Context(format!(
                "early dumb display skipped for panel {w}x{h}"
            )));
        }

        let mut create = DrmModeCreateDumb {
            height: h,
            width: w,
            bpp: 32,
            ..Default::default()
        };
        if unsafe { ioctl(fd, DRM_IOCTL_MODE_CREATE_DUMB, &mut create) } != 0 {
            return Err(GfxError::Context(format!(
                "DRM_IOCTL_MODE_CREATE_DUMB: {}",
                std::io::Error::last_os_error()
            )));
        }
        let handle = create.handle;
        let pitch = create.pitch;
        let size = create.size as usize;

        let mut fb_id = 0u32;
        if unsafe { (drm.add_fb)(fd, w, h, 24, 32, pitch, handle, &mut fb_id) } != 0 {
            let err = std::io::Error::last_os_error();
            let mut destroy = DrmModeDestroyDumb { handle };
            unsafe {
                let _ = ioctl(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &mut destroy);
            }
            return Err(GfxError::Context(format!("drmModeAddFB (dumb): {err}")));
        }

        let mut map_req = DrmModeMapDumb {
            handle,
            ..Default::default()
        };
        if unsafe { ioctl(fd, DRM_IOCTL_MODE_MAP_DUMB, &mut map_req) } != 0 {
            let err = std::io::Error::last_os_error();
            let mut destroy = DrmModeDestroyDumb { handle };
            unsafe {
                (drm.rm_fb)(fd, fb_id);
                let _ = ioctl(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &mut destroy);
            }
            return Err(GfxError::Context(format!("DRM_IOCTL_MODE_MAP_DUMB: {err}")));
        }

        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                size,
                PROT_READ | PROT_WRITE,
                MAP_SHARED,
                fd,
                map_req.offset as i64,
            )
        };
        if ptr.is_null() || ptr == MAP_FAILED {
            let err = std::io::Error::last_os_error();
            let mut destroy = DrmModeDestroyDumb { handle };
            unsafe {
                (drm.rm_fb)(fd, fb_id);
                let _ = ioctl(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &mut destroy);
            }
            return Err(GfxError::Context(format!("mmap (dumb): {err}")));
        }

        Ok(Self {
            drm,
            drm_fd,
            output,
            w,
            h,
            handle,
            pitch,
            size,
            fb_id,
            map: ptr as *mut u8,
            presented: false,
            console_claimed: false,
            handed_off: false,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    pub fn present_rgba(&mut self, src_w: u32, src_h: u32, rgba: &[u8]) -> Result<(), GfxError> {
        let dst = unsafe { std::slice::from_raw_parts_mut(self.map, self.size) };
        blit_rgba_to_xrgb8888(src_w, src_h, rgba, self.w, self.h, self.pitch as usize, dst);
        if !self.presented {
            console_graphics(true);
            self.console_claimed = true;
            let fd = self.drm_fd.as_raw_fd();
            let mut connector = self.output.connector_id;
            let mut mode = self.output.mode;
            let rc = unsafe {
                (self.drm.set_crtc)(
                    fd,
                    self.output.crtc_id,
                    self.fb_id,
                    0,
                    0,
                    &mut connector,
                    1,
                    &mut mode,
                )
            };
            if rc != 0 {
                return Err(GfxError::Context(format!(
                    "drmModeSetCrtc (dumb): {}",
                    std::io::Error::last_os_error()
                )));
            }
            self.presented = true;
        }
        Ok(())
    }

    /// Release DRM master while keeping the dumb FB alive and scanning out on
    /// the CRTC so `KmsSurface` can atomically switch scanout on its first swap.
    pub fn release_master(&mut self) {
        unsafe {
            let _ = ioctl(self.drm_fd.as_raw_fd(), DRM_IOCTL_DROP_MASTER, 0);
        }
    }

    /// Tear down the dumb buffer after `KmsSurface` has taken over the CRTC,
    /// leaving `KD_GRAPHICS` active so fbcon never flashes.
    pub fn handoff(mut self) {
        self.handed_off = true;
        drop(self);
    }
}

impl Drop for KmsDumbDisplay {
    fn drop(&mut self) {
        let fd = self.drm_fd.as_raw_fd();
        unsafe {
            if !self.map.is_null() {
                let _ = munmap(self.map as *mut c_void, self.size);
                self.map = std::ptr::null_mut();
            }
            if self.fb_id != 0 {
                let _ = (self.drm.rm_fb)(fd, self.fb_id);
                self.fb_id = 0;
            }
            if self.handle != 0 {
                let mut destroy = DrmModeDestroyDumb {
                    handle: self.handle,
                };
                let _ = ioctl(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &mut destroy);
                self.handle = 0;
            }
            let _ = ioctl(fd, DRM_IOCTL_DROP_MASTER, 0);
            if self.console_claimed && !self.handed_off {
                console_graphics(false);
            }
        }
    }
}

/// Convert packed RGBA8888 (`src_w`×`src_h`) into little-endian XRGB8888
/// (`dst_w`×`dst_h`, row stride `dst_pitch` bytes).  Uses a tight row copy when
/// dimensions match and nearest-neighbor scaling otherwise.
fn blit_rgba_to_xrgb8888(
    src_w: u32,
    src_h: u32,
    src_rgba: &[u8],
    dst_w: u32,
    dst_h: u32,
    dst_pitch: usize,
    dst: &mut [u8],
) {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src_rgba.len() < sw * sh * 4 {
        return;
    }
    if sw == dw && sh == dh {
        for y in 0..dh {
            let row_off = y * dst_pitch;
            if row_off + dw * 4 > dst.len() {
                break;
            }
            let srow = &src_rgba[y * sw * 4..(y + 1) * sw * 4];
            let drow = &mut dst[row_off..row_off + dw * 4];
            for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                d[0] = s[2]; // B
                d[1] = s[1]; // G
                d[2] = s[0]; // R
                d[3] = 0xff; // X
            }
        }
        return;
    }
    for y in 0..dh {
        let row_off = y * dst_pitch;
        if row_off + dw * 4 > dst.len() {
            break;
        }
        let sy = (y * sh) / dh;
        let srow = &src_rgba[sy * sw * 4..(sy + 1) * sw * 4];
        let drow = &mut dst[row_off..row_off + dw * 4];
        for x in 0..dw {
            let sx = (x * sw) / dw;
            let so = sx * 4;
            let doff = x * 4;
            drow[doff] = srow[so + 2];
            drow[doff + 1] = srow[so + 1];
            drow[doff + 2] = srow[so];
            drow[doff + 3] = 0xff;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The C ABI layouts from libdrm's `xf86drmMode.h`.  A field-order slip
    /// here makes `count_modes` read a pointer (the first H700 boot failed
    /// with "no connected DRM output" because of exactly that).
    #[test]
    fn drm_ffi_structs_match_the_libdrm_c_layout() {
        assert_eq!(offset_of!(DrmModeConnector, connector_id), 0);
        assert_eq!(offset_of!(DrmModeConnector, encoder_id), 4);
        assert_eq!(offset_of!(DrmModeConnector, connector_type), 8);
        assert_eq!(offset_of!(DrmModeConnector, connector_type_id), 12);
        assert_eq!(offset_of!(DrmModeConnector, connection), 16);
        assert_eq!(offset_of!(DrmModeConnector, mm_width), 20);
        assert_eq!(offset_of!(DrmModeConnector, mm_height), 24);
        assert_eq!(offset_of!(DrmModeConnector, subpixel), 28);
        assert_eq!(offset_of!(DrmModeConnector, count_modes), 32);
        assert_eq!(offset_of!(DrmModeConnector, modes), 40);
        assert_eq!(offset_of!(DrmModeConnector, count_props), 48);
        assert_eq!(offset_of!(DrmModeConnector, props), 56);
        assert_eq!(offset_of!(DrmModeConnector, prop_values), 64);
        assert_eq!(offset_of!(DrmModeConnector, count_encoders), 72);
        assert_eq!(offset_of!(DrmModeConnector, encoders), 80);

        assert_eq!(offset_of!(DrmModeRes, count_fbs), 0);
        assert_eq!(offset_of!(DrmModeRes, fbs), 8);
        assert_eq!(offset_of!(DrmModeRes, count_crtcs), 16);
        assert_eq!(offset_of!(DrmModeRes, crtcs), 24);
        assert_eq!(offset_of!(DrmModeRes, count_connectors), 32);
        assert_eq!(offset_of!(DrmModeRes, connectors), 40);
        assert_eq!(offset_of!(DrmModeRes, count_encoders), 48);
        assert_eq!(offset_of!(DrmModeRes, encoders), 56);
        assert_eq!(offset_of!(DrmModeRes, min_width), 64);
        assert_eq!(offset_of!(DrmModeRes, max_height), 76);

        assert_eq!(offset_of!(DrmModeEncoder, encoder_id), 0);
        assert_eq!(offset_of!(DrmModeEncoder, possible_crtcs), 12);
        assert_eq!(offset_of!(DrmModeEncoder, possible_clones), 16);

        assert_eq!(offset_of!(DrmModeModeInfo, clock), 0);
        assert_eq!(offset_of!(DrmModeModeInfo, hdisplay), 4);
        assert_eq!(offset_of!(DrmModeModeInfo, vscan), 22);
        assert_eq!(offset_of!(DrmModeModeInfo, vrefresh), 24);
        assert_eq!(offset_of!(DrmModeModeInfo, flags), 28);
        assert_eq!(offset_of!(DrmModeModeInfo, kind), 32);
        assert_eq!(offset_of!(DrmModeModeInfo, name), 36);

        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<DrmModeConnector>(), 88);
            assert_eq!(size_of::<DrmModeRes>(), 80);
        }
        assert_eq!(size_of::<DrmModeEncoder>(), 20);
        assert_eq!(size_of::<DrmModeModeInfo>(), 68);
    }

    #[test]
    fn drm_slice_treats_null_or_empty_as_empty() {
        let empty: &[u32] = unsafe { drm_slice(std::ptr::null(), 0) };
        assert!(empty.is_empty());
        let empty: &[u32] = unsafe { drm_slice(std::ptr::null(), -1) };
        assert!(empty.is_empty());
        let values = [7u32, 9, 11];
        let slice: &[u32] = unsafe { drm_slice(values.as_ptr(), 3) };
        assert_eq!(slice, &values);
        assert_eq!(connector_type_name(16), "DSI");
        assert_eq!(connector_type_name(11), "HDMI-A");
    }

    #[test]
    fn dumb_buffer_abi_and_rgba_blit() {
        assert_eq!(size_of::<DrmModeCreateDumb>(), 32);
        assert_eq!(size_of::<DrmModeMapDumb>(), 16);
        assert_eq!(size_of::<DrmModeDestroyDumb>(), 4);
        let src = [0x11u8, 0x22, 0x33, 0xaa, 0x44, 0x55, 0x66, 0xff];
        let mut dst = vec![0u8; 16];
        blit_rgba_to_xrgb8888(2, 1, &src, 2, 1, 16, &mut dst);
        assert_eq!(&dst[0..8], &[0x33, 0x22, 0x11, 0xff, 0x66, 0x55, 0x44, 0xff]);
    }
}
