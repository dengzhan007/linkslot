//! Hardware abstraction: one `Device` trait so session logic can be driven by
//! a real H700 (`sys::SystemDevice`) or by the scripted fake in tests.

pub mod backlight;
pub mod cpufreq;
pub mod disp_layer;
pub mod dispdbg;
pub mod drm;
pub mod fbdev;
pub mod power;
pub mod sys;

pub use cpufreq::{CpuBoost, CpuPerfSnapshot};
pub use fbdev::{back_page_yoffset, effective_line_length, geometry_fits_smem, FbScreenInfo};
#[cfg(target_os = "linux")]
pub use fbdev::{
    clear as fb_clear, fb0_ready, geometry as fb_geometry, pan as fb_pan, read_blank, screen_info,
    set_blank, set_geometry, write_at as fb_write_at,
};

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwError(pub String);

impl HwError {
    pub fn new(message: impl Into<String>) -> Self {
        HwError(message.into())
    }
}

impl fmt::Display for HwError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HwError {}

pub type HwResult<T> = Result<T, HwError>;

/// One detected backlight control and its pre-session raw value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklightHandle {
    /// `"class"` or `"dispdbg"`.
    pub kind: String,
    /// Brightness file for `kind == "class"`.
    pub path: Option<String>,
    /// Human-readable label used by probe (`class:/sys/...` or `dispdbg:lcd0`).
    pub label: String,
    /// Raw brightness value read before touching anything (`"255"` for dispdbg).
    pub raw: String,
}

/// Every hardware action linkdock performs, plus the small set of process
/// helpers the session protocol needs (owner pid, liveness, terminate).
pub trait Device {
    // --- platform identity -------------------------------------------------
    fn platform(&self) -> String;
    fn target(&self) -> Option<String>;

    // --- read-only observation ---------------------------------------------
    /// `Some(true/false)` when HDMI state is known, `None` when uncertain.
    fn hdmi_connected(&mut self) -> Option<bool>;
    fn output_is_hdmi(&mut self) -> Option<bool>;
    fn external_power(&mut self) -> bool;
    fn debugfs_ready(&mut self) -> bool;
    fn fb0_ready(&mut self) -> bool;
    fn disp_ready(&mut self) -> bool;

    fn detect_backlight(&mut self) -> Option<BacklightHandle>;
    fn backlight_value(&mut self, handle: &BacklightHandle) -> Option<String>;
    fn fb_geometry(&mut self) -> Option<(u32, u32)>;
    /// Panel timing reported by the display driver's sysfs summary, if any.
    fn reported_panel_size(&mut self) -> Option<(u32, u32)> {
        None
    }
    fn fb_screen_info(&mut self) -> Option<FbScreenInfo>;
    /// Current `/sys/class/graphics/fb0/blank` value, if readable.
    fn fb_blank(&mut self) -> Option<u32>;

    // --- mutations ---------------------------------------------------------
    fn set_fb_blank(&mut self, value: u32) -> HwResult<()>;
    fn clear_framebuffer(&mut self) -> HwResult<()>;
    fn switch_disp0(&mut self, param: &str) -> HwResult<()>;
    fn set_fb_geometry(&mut self, w: u32, h: u32) -> HwResult<()>;
    fn commit_layer(&mut self, fb_w: u32, fb_h: u32, out_w: u32, out_h: u32) -> HwResult<()>;
    fn write_fb(&mut self, offset: u64, bytes: &[u8]) -> HwResult<()>;
    /// Flip the visible page to `yoffset` after drawing into the back page.
    fn pan_fb(&mut self, yoffset: u32) -> HwResult<()>;
    fn set_backlight(&mut self, value: &str) -> HwResult<()>;

    // --- time and processes ------------------------------------------------
    fn sleep_ms(&mut self, ms: u64);
    fn now_ms(&mut self) -> u64;
    fn pid(&self) -> u32;
    fn process_alive(&mut self, pid: u32) -> bool;
    fn terminate(&mut self, pid: u32);

    // --- CPU performance for host mode -------------------------------------
    /// Raise CPU limits for the session.  Default is a no-op so fake hardware
    /// and non-H700 hosts behave as before.
    fn cpu_boost(&mut self) -> Result<Option<CpuBoost>, String> {
        Ok(None)
    }
    fn cpu_restore(&mut self, _snapshot: &CpuPerfSnapshot) -> Result<(), String> {
        Ok(())
    }
}
