//! sunxi display-engine layer ioctls on `/dev/disp`.
//!
//! `DISP_LAYER_GET_CONFIG` (0x48) / `DISP_LAYER_SET_CONFIG` (0x47) address
//! channel 1, layer 0 — the layer the kernel's fbdev glue binds to fb0.
//! The commit loop reads the driver's own config first and only patches
//! `enable`, `fb.size`, `fb.crop` and `screen_win`, keeping address, format
//! and zorder untouched.  Verification is a hard requirement in v0.1.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

#[cfg(target_os = "linux")]
use crate::hw::{HwError, HwResult};
use crate::profile::{FB_LAYER_CHANNEL, FB_LAYER_ID};

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct DispRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct DispRectSz {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct DispRect64 {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct DispFbInfo {
    pub addr: [u64; 3],
    pub size: [DispRectSz; 3],
    pub align: [u32; 3],
    pub format: i32,
    pub color_space: i32,
    pub trd_right_addr: [u32; 3],
    /// A C `bool` (kept as `u8` so arbitrary kernel bytes are always valid).
    pub pre_multiply: u8,
    pub crop: DispRect64,
    pub flags: i32,
    pub scan: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub union LayerData {
    pub color: u32,
    pub fb: DispFbInfo,
}

impl Default for LayerData {
    fn default() -> Self {
        LayerData { color: 0 }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct DispLayerInfo {
    pub mode: i32,
    pub zorder: u8,
    pub alpha_mode: u8,
    pub alpha_value: u8,
    pub screen_win: DispRect,
    /// A C `bool` (kept as `u8` so arbitrary kernel bytes are always valid).
    pub b_trd_out: u8,
    pub out_trd_mode: i32,
    pub data: LayerData,
    pub id: u32,
}

impl DispLayerInfo {
    /// The framebuffer arm of the union (valid after a GET_CONFIG).
    pub fn fb(&self) -> DispFbInfo {
        // SAFETY: callers only use this on configs returned by the driver.
        unsafe { self.data.fb }
    }

    pub fn fb_mut(&mut self) -> &mut DispFbInfo {
        // SAFETY: callers only use this on configs returned by the driver.
        unsafe { &mut self.data.fb }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct LayerConfig {
    pub info: DispLayerInfo,
    /// A C `bool` (kept as `u8` so arbitrary kernel bytes are always valid).
    pub enable: u8,
    pub channel: u32,
    pub layer_id: u32,
}

/// A GET_CONFIG request naming the fbdev layer (channel 1, layer 0).
pub fn framebuffer_layer() -> LayerConfig {
    LayerConfig {
        channel: FB_LAYER_CHANNEL,
        layer_id: FB_LAYER_ID,
        ..LayerConfig::default()
    }
}

/// Patch a driver-returned config for `fb_w x fb_h` shown in an `out_w x
/// out_h` window.  Everything except enable/size/crop/screen_win is kept.
pub fn apply_geometry(config: &mut LayerConfig, fb_w: u32, fb_h: u32, out_w: u32, out_h: u32) {
    config.enable = 1;
    let info = &mut config.info;
    let fb = info.fb_mut();
    for size in &mut fb.size {
        size.width = fb_w;
        size.height = fb_h * 2;
    }
    fb.crop.x = 0;
    fb.crop.y = 0;
    fb.crop.width = i64::from(fb_w) << 32;
    fb.crop.height = i64::from(fb_h) << 32;
    info.screen_win.x = 0;
    info.screen_win.y = 0;
    info.screen_win.width = out_w;
    info.screen_win.height = out_h;
}

/// Verification rule from the design: layer 0 size width == fb width, window
/// width == output width and crop y == 0 must all hold.
pub fn config_matches(config: &LayerConfig, fb_w: u32, out_w: u32) -> bool {
    let info = &config.info;
    let fb = info.fb();
    fb.size[0].width == fb_w && info.screen_win.width == out_w && fb.crop.y == 0
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs::OpenOptions;
    use std::os::fd::AsRawFd;
    use std::time::Duration;

    const DISP_LAYER_SET_CONFIG: libc::c_ulong = 0x47;
    const DISP_LAYER_GET_CONFIG: libc::c_ulong = 0x48;
    pub const LAYER_ATTEMPTS: u32 = 20;
    pub const LAYER_RETRY_MS: u64 = 100;

    fn get_config(fd: i32, config: &mut LayerConfig) -> HwResult<()> {
        let mut args = [
            0usize,
            config as *mut LayerConfig as usize,
            FB_LAYER_CHANNEL as usize,
            FB_LAYER_ID as usize,
        ];
        // SAFETY: `config` is live and the kernel writes the layer state
        // through the pointer; args is a valid 4-word request array.
        let rc = unsafe { libc::ioctl(fd, DISP_LAYER_GET_CONFIG, args.as_mut_ptr()) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "DISP_LAYER_GET_CONFIG: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    fn set_config(fd: i32, config: &mut LayerConfig) -> HwResult<()> {
        let mut args = [
            0usize,
            config as *mut LayerConfig as usize,
            FB_LAYER_CHANNEL as usize,
            FB_LAYER_ID as usize,
        ];
        // SAFETY: `config` is live and fully initialised from GET_CONFIG.
        let rc = unsafe { libc::ioctl(fd, DISP_LAYER_SET_CONFIG, args.as_mut_ptr()) };
        if rc < 0 {
            return Err(HwError::new(format!(
                "DISP_LAYER_SET_CONFIG: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    /// GET -> patch -> SET -> sleep 100 ms -> GET readback, up to 20 times.
    pub fn commit_layer(dev: &str, fb_w: u32, fb_h: u32, out_w: u32, out_h: u32) -> HwResult<()> {
        let disp = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dev)
            .map_err(|err| HwError::new(format!("{dev}: {err}")))?;
        let fd = disp.as_raw_fd();
        for _ in 0..LAYER_ATTEMPTS {
            let mut config = framebuffer_layer();
            get_config(fd, &mut config)?;
            apply_geometry(&mut config, fb_w, fb_h, out_w, out_h);
            set_config(fd, &mut config)?;
            std::thread::sleep(Duration::from_millis(LAYER_RETRY_MS));

            let mut read_back = framebuffer_layer();
            get_config(fd, &mut read_back)?;
            if config_matches(&read_back, fb_w, out_w) {
                return Ok(());
            }
        }
        Err(HwError::new(format!(
            "layer geometry {fb_w}x{fb_h} -> {out_w}x{out_h} did not stick after {LAYER_ATTEMPTS} attempts"
        )))
    }
}

#[cfg(target_os = "linux")]
pub use linux::{commit_layer, LAYER_ATTEMPTS, LAYER_RETRY_MS};

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn disp_layer_structs_match_the_kernel_abi() {
        assert_eq!(size_of::<DispRect>(), 16);
        assert_eq!(size_of::<DispRectSz>(), 8);
        assert_eq!(size_of::<DispRect64>(), 32);
        assert_eq!(size_of::<DispFbInfo>(), 128);
        assert_eq!(size_of::<DispLayerInfo>(), 168);
        assert_eq!(size_of::<LayerConfig>(), 184);

        assert_eq!(offset_of!(DispLayerInfo, screen_win), 8);
        assert_eq!(offset_of!(DispLayerInfo, out_trd_mode), 28);
        assert_eq!(offset_of!(DispLayerInfo, data), 32);
        assert_eq!(offset_of!(DispLayerInfo, id), 160);
        assert_eq!(offset_of!(LayerConfig, enable), 168);
        assert_eq!(offset_of!(LayerConfig, channel), 172);
        assert_eq!(offset_of!(LayerConfig, layer_id), 176);

        assert_eq!(offset_of!(DispFbInfo, size), 24);
        assert_eq!(offset_of!(DispFbInfo, align), 48);
        assert_eq!(offset_of!(DispFbInfo, crop), 88);
        assert_eq!(offset_of!(DispFbInfo, flags), 120);
        assert_eq!(offset_of!(DispFbInfo, scan), 124);
    }

    #[test]
    fn layer_requests_name_the_framebuffer_layer() {
        let layer = framebuffer_layer();
        assert_eq!(layer.channel, 1);
        assert_eq!(layer.layer_id, 0);
        assert_eq!(layer.info.mode, 0);
    }

    #[test]
    fn apply_geometry_patches_size_crop_and_window_but_keeps_the_rest() {
        let mut config = framebuffer_layer();
        {
            let fb = config.info.fb_mut();
            fb.addr = [0x1111, 0x2222, 0x3333];
            fb.format = 5;
            fb.color_space = 2;
        }
        config.info.zorder = 7;
        config.info.alpha_value = 3;
        config.info.id = 9;
        // First simulate a driver-returned default geometry.
        apply_geometry(&mut config, 1280, 720, 1920, 1080);

        let fb = config.info.fb();
        assert_eq!(config.enable, 1);
        assert_eq!(config.channel, 1);
        assert_eq!(config.layer_id, 0);
        assert_eq!(fb.addr, [0x1111, 0x2222, 0x3333]);
        assert_eq!(fb.format, 5);
        assert_eq!(fb.color_space, 2);
        assert_eq!(config.info.zorder, 7);
        assert_eq!(config.info.alpha_value, 3);
        assert_eq!(config.info.id, 9);
        for size in fb.size {
            assert_eq!(size.width, 1280);
            assert_eq!(size.height, 1440);
        }
        assert_eq!(fb.crop.x, 0);
        assert_eq!(fb.crop.y, 0);
        assert_eq!(fb.crop.width, 1280i64 << 32);
        assert_eq!(fb.crop.height, 720i64 << 32);
        assert_eq!(config.info.screen_win.x, 0);
        assert_eq!(config.info.screen_win.y, 0);
        assert_eq!(config.info.screen_win.width, 1920);
        assert_eq!(config.info.screen_win.height, 1080);
    }

    #[test]
    fn the_verification_rule_requires_all_three_conditions() {
        let mut config = framebuffer_layer();
        apply_geometry(&mut config, 1280, 720, 1920, 1080);
        assert!(config_matches(&config, 1280, 1920));

        let mut wrong_width = config;
        wrong_width.info.fb_mut().size[0].width = 720;
        assert!(!config_matches(&wrong_width, 1280, 1920));

        let mut wrong_window = config;
        wrong_window.info.screen_win.width = 1280;
        assert!(!config_matches(&wrong_window, 1280, 1920));

        let mut wrong_crop = config;
        wrong_crop.info.fb_mut().crop.y = 1;
        assert!(!config_matches(&wrong_crop, 1280, 1920));
    }

    #[test]
    fn restoring_the_panel_uses_the_panel_size_for_both_fb_and_window() {
        let mut config = framebuffer_layer();
        apply_geometry(&mut config, 720, 480, 720, 480);
        let fb = config.info.fb();
        assert_eq!(fb.size[0].width, 720);
        assert_eq!(fb.size[0].height, 960);
        assert_eq!(config.info.screen_win.width, 720);
        assert_eq!(config.info.screen_win.height, 480);
        assert!(config_matches(&config, 720, 720));
    }
}
