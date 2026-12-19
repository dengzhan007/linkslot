//! Framebuffer (`/dev/fb0`, `/sys/class/graphics/fb0/blank`) access.
//!
//! The `#[repr(C)]` structures and the geometry sequence mirror the H700
//! reference implementation:
//! 1. read `FBIOGET_VSCREENINFO`;
//! 2. reset xres/yres/virtual to 0 at 32 bpp via `FBIOPUT_VSCREENINFO`
//!    (driver transition, wait 250 ms, return value ignored as upstream);
//! 3. set the target geometry (`yres_virtual = h * 2`, `activate = 0x80`);
//! 4. read back and require `xres == w && yres == h`.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

#[cfg(target_os = "linux")]
use crate::hw::{HwError, HwResult};

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct FbBitfield {
    pub offset: u32,
    pub length: u32,
    pub msb_right: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct FbVarScreeninfo {
    pub xres: u32,
    pub yres: u32,
    pub xres_virtual: u32,
    pub yres_virtual: u32,
    pub xoffset: u32,
    pub yoffset: u32,
    pub bits_per_pixel: u32,
    pub grayscale: u32,
    pub red: FbBitfield,
    pub green: FbBitfield,
    pub blue: FbBitfield,
    pub transp: FbBitfield,
    pub nonstd: u32,
    pub activate: u32,
    pub height: u32,
    pub width: u32,
    pub accel_flags: u32,
    pub pixclock: u32,
    pub left_margin: u32,
    pub right_margin: u32,
    pub upper_margin: u32,
    pub lower_margin: u32,
    pub hsync_len: u32,
    pub vsync_len: u32,
    pub sync: u32,
    pub vmode: u32,
    pub rotate: u32,
    pub colorspace: u32,
    pub reserved: [u32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct FbFixScreeninfo {
    pub id: [u8; 16],
    pub smem_start: usize,
    pub smem_len: u32,
    pub type_: u32,
    pub type_aux: u32,
    pub visual: u32,
    pub xpanstep: u16,
    pub ypanstep: u16,
    pub ywrapstep: u16,
    pub line_length: u32,
    pub mmio_start: usize,
    pub mmio_len: u32,
    pub accel: u32,
    pub capabilities: u16,
    pub reserved: [u16; 2],
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FbScreenInfo {
    pub var: FbVarScreeninfo,
    pub line_length: u32,
    /// Bytes reserved for the framebuffer in `fb_fix_screeninfo.smem_len`.
    pub smem_len: u32,
}

/// Whether the framebuffer's fixed memory reservation can hold the two 32 bpp
/// pages requested by [`set_geometry`] (`yres_virtual = h * 2`).
///
/// On the H700 `fb0` is reserved at boot for the 720P host layout (about
/// 7.4 MB); `FBIOPUT_VSCREENINFO` still accepts 1920x1080 and reports the new
/// visible size, but the memory is not there: EGL then fails with
/// `EGL_BAD_ALLOC` and writing the framebuffer fails with `ENOSPC`. Check the
/// reservation up front instead of accepting a geometry that cannot be drawn.
pub fn geometry_fits_smem(w: u32, h: u32, smem_len: u32) -> bool {
    let required = (w as u64) * (h as u64) * 4 * 2;
    smem_len != 0 && (smem_len as u64) >= required
}

/// Row stride in bytes for the active framebuffer geometry.
///
/// The H700 vendor fbdev driver keeps reporting the boot panel's stride in
/// `fb_fix_screeninfo.line_length` after `FBIOPUT_VSCREENINFO` changes the
/// visible geometry to 1280x720.  The real scanout rows follow `var.xres`,
/// so a stale fixed stride smaller than one visible row must not be trusted.
/// A genuinely larger fixed stride (driver padding) is preserved.
pub fn effective_line_length(var: &FbVarScreeninfo, fixed_line_length: u32) -> u32 {
    let bytes_per_pixel = var.bits_per_pixel.saturating_add(7) / 8;
    let row_bytes = var.xres.saturating_mul(bytes_per_pixel);
    fixed_line_length.max(row_bytes)
}

/// The invisible back-buffer page offset when double-buffered, or `None`
/// when fb0 only owns a single visible page.
pub fn back_page_yoffset(yres: u32, yres_virtual: u32, visible_yoffset: u32) -> Option<u32> {
    if yres == 0 || yres_virtual < yres.saturating_mul(2) {
        return None;
    }
    Some(if visible_yoffset == 0 { yres } else { 0 })
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::AsRawFd;
    use std::time::Duration;

    const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
    const FBIOPUT_VSCREENINFO: libc::c_ulong = 0x4601;
    const FBIOGET_FSCREENINFO: libc::c_ulong = 0x4602;
    const FBIOPAN_DISPLAY: libc::c_ulong = 0x4606;
    /// `_IOW('F', 0x20, u32)`
    const FBIO_WAITFORVSYNC: libc::c_ulong = 0x4004_4620;

    fn open_fb(dev: &str) -> HwResult<std::fs::File> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(dev)
            .map_err(|err| HwError::new(format!("{dev}: {err}")))
    }

    pub fn var_info(dev: &str) -> HwResult<FbVarScreeninfo> {
        let fb = open_fb(dev)?;
        let mut var = FbVarScreeninfo::default();
        // SAFETY: `var` is a live fb_var_screeninfo and the kernel fills it.
        let rc = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOGET_VSCREENINFO, &mut var) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "FBIOGET_VSCREENINFO: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(var)
    }

    pub fn fix_info(dev: &str) -> HwResult<FbFixScreeninfo> {
        let fb = open_fb(dev)?;
        let mut fix = FbFixScreeninfo::default();
        // SAFETY: `fix` is a live fb_fix_screeninfo and the kernel fills it.
        let rc = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOGET_FSCREENINFO, &mut fix) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "FBIOGET_FSCREENINFO: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(fix)
    }

    pub fn screen_info(dev: &str) -> HwResult<FbScreenInfo> {
        let var = var_info(dev)?;
        let fix = fix_info(dev)?;
        Ok(FbScreenInfo {
            var,
            line_length: effective_line_length(&var, fix.line_length),
            smem_len: fix.smem_len,
        })
    }

    pub fn geometry(dev: &str) -> Option<(u32, u32)> {
        var_info(dev).ok().map(|v| (v.xres, v.yres))
    }

    pub fn set_geometry(dev: &str, w: u32, h: u32) -> HwResult<()> {
        let fix = fix_info(dev)?;
        if fix.smem_len != 0 && !geometry_fits_smem(w, h, fix.smem_len) {
            return Err(HwError::new(format!(
                "fb0 {w}x{h} needs {} bytes for two 32 bpp pages but framebuffer reserves {} bytes",
                (w as u64) * (h as u64) * 8,
                fix.smem_len
            )));
        }
        let fb = open_fb(dev)?;
        let mut info = FbVarScreeninfo::default();
        // SAFETY: live structure; kernel writes it.
        let rc = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOGET_VSCREENINFO, &mut info) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "FBIOGET_VSCREENINFO: {}",
                std::io::Error::last_os_error()
            )));
        }

        info.xres = 0;
        info.yres = 0;
        info.xres_virtual = 0;
        info.yres_virtual = 0;
        info.bits_per_pixel = 32;
        // SAFETY: live structure; the reference implementation deliberately
        // ignores the transition call's return value.
        let transition = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOPUT_VSCREENINFO, &mut info) };
        std::thread::sleep(Duration::from_millis(250));

        info.xres = w;
        info.yres = h;
        info.xres_virtual = w;
        info.yres_virtual = h * 2;
        info.xoffset = 0;
        info.yoffset = 0;
        info.bits_per_pixel = 32;
        info.activate = crate::profile::FB_ACTIVATE_NOW_FORCE;
        // SAFETY: live structure; driver reads the requested geometry.
        let rc = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOPUT_VSCREENINFO, &mut info) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "FBIOPUT_VSCREENINFO {w}x{h}: {}",
                std::io::Error::last_os_error()
            )));
        }

        let mut read_back = FbVarScreeninfo::default();
        // SAFETY: live structure; kernel fills it.
        let rc = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOGET_VSCREENINFO, &mut read_back) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "FBIOGET_VSCREENINFO (readback): {}",
                std::io::Error::last_os_error()
            )));
        }
        if read_back.xres != w || read_back.yres != h {
            return Err(HwError::new(format!(
                "fb0 geometry readback {}x{} does not match requested {w}x{h} (transition rc={transition})",
                read_back.xres, read_back.yres
            )));
        }
        Ok(())
    }

    /// Zero the currently visible framebuffer area.
    pub fn clear(dev: &str) -> HwResult<()> {
        let mut fb = open_fb(dev)?;
        let bytes = match screen_info(dev) {
            Ok(info) => {
                let h = if info.var.yres > 0 {
                    info.var.yres
                } else {
                    720
                };
                let stride = if info.line_length > 0 {
                    info.line_length as usize
                } else {
                    (info.var.xres.max(1280) as usize) * 4
                };
                stride * h as usize
            }
            Err(_) => 1280 * 720 * 4,
        };
        let zeros = [0u8; 4096];
        let mut left = bytes;
        while left > 0 {
            let chunk = left.min(zeros.len());
            fb.write_all(&zeros[..chunk])
                .map_err(|err| HwError::new(format!("clear {dev}: {err}")))?;
            left -= chunk;
        }
        let _ = fb.flush();
        Ok(())
    }

    pub fn write_at(dev: &str, offset: u64, bytes: &[u8]) -> HwResult<()> {
        let mut fb = open_fb(dev)?;
        fb.seek(SeekFrom::Start(offset))
            .map_err(|err| HwError::new(format!("seek {dev}@{offset}: {err}")))?;
        fb.write_all(bytes)
            .map_err(|err| HwError::new(format!("write {dev}@{offset}: {err}")))?;
        Ok(())
    }

    /// Atomically flip the visible framebuffer page to `yoffset`.
    ///
    /// Full-frame writes to the visible page race with the display scanout
    /// and tear into horizontal bands.  Host mode already allocates two pages
    /// (`yres_virtual = yres * 2`); draw into the hidden page, then flip here.
    pub fn pan(dev: &str, yoffset: u32) -> HwResult<()> {
        let fb = open_fb(dev)?;
        let mut info = FbVarScreeninfo::default();
        // SAFETY: `info` is a live fb_var_screeninfo and the kernel fills it.
        let rc = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOGET_VSCREENINFO, &mut info) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "FBIOGET_VSCREENINFO (pan): {}",
                std::io::Error::last_os_error()
            )));
        }
        // Best-effort vblank pacing.  The pan itself is latched by the display
        // engine, so an unsupported WAITFORVSYNC ioctl is harmless.
        let mut crtc: u32 = 0;
        // SAFETY: `crtc` is a valid out-argument for the fbdev ioctl.
        let _ = unsafe { libc::ioctl(fb.as_raw_fd(), FBIO_WAITFORVSYNC, &mut crtc) };

        info.xoffset = 0;
        info.yoffset = yoffset;
        // SAFETY: `info` is fully initialised by FBIOGET_VSCREENINFO.
        let rc = unsafe { libc::ioctl(fb.as_raw_fd(), FBIOPAN_DISPLAY, &mut info) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "FBIOPAN_DISPLAY yoffset={yoffset}: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    pub fn read_blank(path: &str) -> Option<u32> {
        let mut file = OpenOptions::new().read(true).open(path).ok()?;
        let mut text = String::new();
        file.read_to_string(&mut text).ok()?;
        text.trim().parse().ok()
    }

    pub fn set_blank(path: &str, value: u32) -> HwResult<()> {
        std::fs::write(path, value.to_string())
            .map_err(|err| HwError::new(format!("{path}: {err}")))
    }

    pub fn path_rw(path: &str) -> bool {
        let c = match std::ffi::CString::new(path) {
            Ok(c) => c,
            Err(_) => return false,
        };
        // SAFETY: `c` is a valid NUL-terminated path string.
        unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
    }

    pub fn path_writable(path: &str) -> bool {
        let c = match std::ffi::CString::new(path) {
            Ok(c) => c,
            Err(_) => return false,
        };
        // SAFETY: `c` is a valid NUL-terminated path string.
        unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
    }

    pub fn fb0_ready(dev: &str, blank: &str) -> bool {
        path_rw(dev) && path_writable(blank)
    }
}

#[cfg(target_os = "linux")]
pub use linux::{
    clear, fb0_ready, fix_info, geometry, pan, path_rw, path_writable, read_blank, screen_info,
    set_blank, set_geometry, var_info, write_at,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn fb_var_and_fix_structs_match_the_kernel_abi() {
        assert_eq!(size_of::<FbBitfield>(), 12);
        assert_eq!(size_of::<FbVarScreeninfo>(), 160);
        assert_eq!(offset_of!(FbVarScreeninfo, xres), 0);
        assert_eq!(offset_of!(FbVarScreeninfo, bits_per_pixel), 24);
        assert_eq!(offset_of!(FbVarScreeninfo, red), 32);
        assert_eq!(offset_of!(FbVarScreeninfo, transp), 68);
        assert_eq!(offset_of!(FbVarScreeninfo, activate), 84);
        assert_eq!(offset_of!(FbVarScreeninfo, reserved), 144);

        assert_eq!(size_of::<FbFixScreeninfo>(), 80);
        assert_eq!(offset_of!(FbFixScreeninfo, smem_start), 16);
        assert_eq!(offset_of!(FbFixScreeninfo, line_length), 48);
        assert_eq!(offset_of!(FbFixScreeninfo, mmio_start), 56);
    }

    #[test]
    fn frame_geometry_must_fit_reserved_fb_memory() {
        // H700 fb0 is reserved for 1280x720 double-buffered (7,372,800 B).
        assert!(geometry_fits_smem(1280, 720, 7_372_800));
        // Native 1080p needs 16,588,800 B; the driver accepting the geometry
        // does not mean the memory exists.
        assert!(!geometry_fits_smem(1920, 1080, 7_372_800));
        assert!(!geometry_fits_smem(1920, 1080, 8_000_000));
        assert!(geometry_fits_smem(1920, 1080, 16_588_800));
        assert!(!geometry_fits_smem(1920, 1080, 0));
    }

    #[test]
    fn a_default_screeninfo_is_zeroed() {
        let var = FbVarScreeninfo::default();
        assert_eq!(var.xres, 0);
        assert_eq!(var.red.length, 0);
        let fix = FbFixScreeninfo::default();
        assert_eq!(fix.line_length, 0);
    }

    #[test]
    fn stale_fixed_stride_falls_back_to_the_active_width() {
        let host = FbVarScreeninfo {
            xres: 1280,
            yres: 720,
            bits_per_pixel: 32,
            ..Default::default()
        };
        // RG SP: fb_fix_screeninfo still carries the old 720-wide panel stride.
        assert_eq!(effective_line_length(&host, 2880), 5120);
        // A driver-provided stride larger than the visible row is real padding.
        assert_eq!(effective_line_length(&host, 5184), 5184);
        // Restored to the handheld geometry the old stride is exact again.
        let panel = FbVarScreeninfo {
            xres: 720,
            bits_per_pixel: 32,
            ..Default::default()
        };
        assert_eq!(effective_line_length(&panel, 2880), 2880);
        // Zeroed probe structures must not panic or invent a negative stride.
        assert_eq!(
            effective_line_length(&FbVarScreeninfo::default(), 2880),
            2880
        );
    }

    #[test]
    fn the_back_page_toggles_only_when_double_buffered() {
        assert_eq!(back_page_yoffset(720, 1440, 0), Some(720));
        assert_eq!(back_page_yoffset(720, 1440, 720), Some(0));
        // A single-page framebuffer has no hidden page to draw into.
        assert_eq!(back_page_yoffset(720, 720, 0), None);
        assert_eq!(back_page_yoffset(720, 1080, 0), None);
        assert_eq!(back_page_yoffset(0, 1440, 0), None);
    }
}
