//! Real Linux/H700 implementation of [`Device`].
//!
//! Every path defaults to the constants in [`crate::profile`].  On non-Linux
//! hosts (unit tests on the development machine) the same type compiles with
//! inert stubs so the crate builds everywhere; the probe then reports
//! `not_h700` as designed.
#![cfg_attr(not(target_os = "linux"), allow(dead_code, unused_variables))]

use crate::hw::{BacklightHandle, Device, FbScreenInfo, HwError, HwResult};
use crate::profile;
use crate::state::Paths;

pub struct SystemDevice {
    #[allow(dead_code)]
    pub paths: Paths,
    pub dispdbg_dir: String,
    pub fb_dev: String,
    pub blank_path: String,
    pub disp_dev: String,
    pub hdmi_extcon: [&'static str; 3],
    pub output_status: String,
    pub power_supply: String,
    pub backlight_class: String,
    pid: u32,
    backlight: Option<BacklightHandle>,
}

impl SystemDevice {
    pub fn new(paths: Paths) -> Self {
        SystemDevice {
            paths,
            dispdbg_dir: profile::DISPDBG_DIR.to_string(),
            fb_dev: profile::FB_DEV.to_string(),
            blank_path: profile::FB_BLANK.to_string(),
            disp_dev: profile::DISP_DEV.to_string(),
            hdmi_extcon: profile::EXTCON_HDMI,
            output_status: profile::DISP_STATUS.to_string(),
            power_supply: profile::POWER_SUPPLY.to_string(),
            backlight_class: profile::BACKLIGHT_CLASS.to_string(),
            pid: std::process::id(),
            backlight: None,
        }
    }

    pub fn platform(&self) -> String {
        read_baseos_key("BASEOS_PLATFORM")
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "unknown".to_string())
    }

    pub fn target(&self) -> Option<String> {
        read_baseos_key("BASEOS_TARGET").filter(|value| !value.is_empty())
    }
}

/// Environment variable wins over `/etc/baseos-release`.
fn read_baseos_key(key: &str) -> Option<String> {
    if let Ok(value) = std::env::var(key) {
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    let text = std::fs::read_to_string(profile::BASEOS_RELEASE).ok()?;
    crate::hw::power::parse_baseos_release(&text)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    impl Device for SystemDevice {
        fn platform(&self) -> String {
            SystemDevice::platform(self)
        }

        fn target(&self) -> Option<String> {
            SystemDevice::target(self)
        }

        fn hdmi_connected(&mut self) -> Option<bool> {
            // Try each known extcon state node; any node reporting a plugged
            // cable wins, otherwise a readable unplugged state is `false`, and
            // only when no node is parseable is the state unknown.
            let mut known_unplugged = false;
            for path in self.hdmi_extcon {
                if let Ok(text) = fs::read_to_string(path) {
                    match crate::hw::power::parse_extcon_state(&text) {
                        Some(true) => return Some(true),
                        Some(false) => known_unplugged = true,
                        None => {}
                    }
                }
            }
            if known_unplugged {
                Some(false)
            } else {
                // Mainline kernels (PaperPlane) have no extcon HDMI node: fall
                // back to the DRM connector class.
                crate::hw::drm::hdmi_connected()
            }
        }

        fn output_is_hdmi(&mut self) -> Option<bool> {
            let text = fs::read_to_string(&self.output_status).ok()?;
            crate::hw::power::parse_disp_status(&text)
        }

        fn reported_panel_size(&mut self) -> Option<(u32, u32)> {
            let text = fs::read_to_string(&self.output_status).ok()?;
            crate::hw::power::parse_lcd_size(&text)
        }

        fn external_power(&mut self) -> bool {
            let dir = Path::new(&self.power_supply);
            let Ok(read_dir) = fs::read_dir(dir) else {
                return false;
            };
            let mut entries: Vec<_> = read_dir.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            entries.sort();
            for entry in entries.into_iter().take(32) {
                // /sys/class/power_supply/<supply> entries are symlinks to
                // directories; is_dir() follows them.  Read the raw `online`
                // and `status` attribute files inside each supply.
                if entry.is_dir() {
                    if let Ok(sub) = fs::read_dir(&entry) {
                        let mut files: Vec<_> =
                            sub.filter_map(|e| e.ok()).map(|e| e.path()).collect();
                        files.sort();
                        for file in files.into_iter().take(64) {
                            let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
                                continue;
                            };
                            if !matches!(name, "online" | "status") {
                                continue;
                            }
                            if let Ok(text) = fs::read_to_string(&file) {
                                if crate::hw::power::parse_supply_file(name, &text) {
                                    return true;
                                }
                            }
                        }
                    }
                } else if let Some(name) = entry.file_name().and_then(|n| n.to_str()) {
                    if matches!(name, "online" | "status") {
                        if let Ok(text) = fs::read_to_string(&entry) {
                            if crate::hw::power::parse_supply_file(name, &text) {
                                return true;
                            }
                        }
                    }
                }
            }
            false
        }

        fn debugfs_ready(&mut self) -> bool {
            crate::hw::dispdbg::ready(&self.dispdbg_dir)
        }

        fn fb0_ready(&mut self) -> bool {
            crate::hw::fbdev::fb0_ready(&self.fb_dev, &self.blank_path)
        }

        fn disp_ready(&mut self) -> bool {
            crate::hw::fbdev::path_rw(&self.disp_dev)
        }

        fn detect_backlight(&mut self) -> Option<BacklightHandle> {
            let handle = crate::hw::backlight::detect(
                Path::new(&self.backlight_class),
                Path::new(&self.dispdbg_dir),
            );
            self.backlight = handle.clone();
            handle
        }

        fn backlight_value(&mut self, handle: &BacklightHandle) -> Option<String> {
            crate::hw::backlight::read_value(handle)
        }

        fn fb_geometry(&mut self) -> Option<(u32, u32)> {
            crate::hw::fbdev::geometry(&self.fb_dev)
        }

        fn fb_screen_info(&mut self) -> Option<FbScreenInfo> {
            crate::hw::fbdev::screen_info(&self.fb_dev).ok()
        }

        fn fb_blank(&mut self) -> Option<u32> {
            crate::hw::fbdev::read_blank(&self.blank_path)
        }

        fn set_fb_blank(&mut self, value: u32) -> HwResult<()> {
            crate::hw::fbdev::set_blank(&self.blank_path, value)
        }

        fn clear_framebuffer(&mut self) -> HwResult<()> {
            crate::hw::fbdev::clear(&self.fb_dev)
        }

        fn switch_disp0(&mut self, param: &str) -> HwResult<()> {
            crate::hw::dispdbg::write_command(
                Path::new(&self.dispdbg_dir),
                &[("name", "disp0"), ("command", "switch")],
                param,
            )
        }

        fn set_fb_geometry(&mut self, w: u32, h: u32) -> HwResult<()> {
            crate::hw::fbdev::set_geometry(&self.fb_dev, w, h)
        }

        fn commit_layer(&mut self, fb_w: u32, fb_h: u32, out_w: u32, out_h: u32) -> HwResult<()> {
            crate::hw::disp_layer::commit_layer(&self.disp_dev, fb_w, fb_h, out_w, out_h)
        }

        fn write_fb(&mut self, offset: u64, bytes: &[u8]) -> HwResult<()> {
            crate::hw::fbdev::write_at(&self.fb_dev, offset, bytes)
        }

        fn pan_fb(&mut self, yoffset: u32) -> HwResult<()> {
            crate::hw::fbdev::pan(&self.fb_dev, yoffset)
        }

        fn set_backlight(&mut self, value: &str) -> HwResult<()> {
            let handle = match self.backlight.clone() {
                Some(handle) => handle,
                None => self
                    .detect_backlight()
                    .ok_or_else(|| HwError::new("backlight not detected"))?,
            };
            let max = handle.path.as_ref().and_then(|path| {
                let max_path = Path::new(path).with_file_name("max_brightness");
                std::fs::read_to_string(max_path).ok()
            });
            let normalized = crate::hw::backlight::normalize_value(&handle, value, max.as_deref());
            crate::hw::backlight::write_value(&handle, Path::new(&self.dispdbg_dir), &normalized)
        }

        fn cpu_boost(&mut self) -> Result<Option<crate::hw::CpuBoost>, String> {
            crate::hw::cpufreq::CpuPerf::system().boost()
        }

        fn cpu_restore(&mut self, snapshot: &crate::hw::CpuPerfSnapshot) -> Result<(), String> {
            crate::hw::cpufreq::CpuPerf::system().restore(snapshot)
        }

        fn sleep_ms(&mut self, ms: u64) {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }

        fn now_ms(&mut self) -> u64 {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        }

        fn pid(&self) -> u32 {
            self.pid
        }

        fn process_alive(&mut self, pid: u32) -> bool {
            if pid == 0 {
                return false;
            }
            // SAFETY: signal 0 only checks for existence/permission.
            let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
            if rc == 0 {
                return true;
            }
            std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        }

        fn terminate(&mut self, pid: u32) {
            if pid == 0 || pid == self.pid {
                return;
            }
            // SAFETY: sending SIGTERM to the session owner.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;

    impl Device for SystemDevice {
        fn platform(&self) -> String {
            SystemDevice::platform(self)
        }
        fn target(&self) -> Option<String> {
            SystemDevice::target(self)
        }
        fn hdmi_connected(&mut self) -> Option<bool> {
            None
        }
        fn output_is_hdmi(&mut self) -> Option<bool> {
            None
        }
        fn external_power(&mut self) -> bool {
            false
        }
        fn debugfs_ready(&mut self) -> bool {
            false
        }
        fn fb0_ready(&mut self) -> bool {
            false
        }
        fn disp_ready(&mut self) -> bool {
            false
        }
        fn detect_backlight(&mut self) -> Option<BacklightHandle> {
            None
        }
        fn backlight_value(&mut self, _handle: &BacklightHandle) -> Option<String> {
            None
        }
        fn fb_geometry(&mut self) -> Option<(u32, u32)> {
            None
        }
        fn fb_screen_info(&mut self) -> Option<FbScreenInfo> {
            None
        }
        fn fb_blank(&mut self) -> Option<u32> {
            None
        }
        fn set_fb_blank(&mut self, _value: u32) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn clear_framebuffer(&mut self) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn switch_disp0(&mut self, _param: &str) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn set_fb_geometry(&mut self, _w: u32, _h: u32) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn commit_layer(
            &mut self,
            _fb_w: u32,
            _fb_h: u32,
            _out_w: u32,
            _out_h: u32,
        ) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn write_fb(&mut self, _offset: u64, _bytes: &[u8]) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn pan_fb(&mut self, _yoffset: u32) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn set_backlight(&mut self, _value: &str) -> HwResult<()> {
            Err(HwError::new("not supported on this host"))
        }
        fn sleep_ms(&mut self, _ms: u64) {}
        fn now_ms(&mut self) -> u64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        }
        fn pid(&self) -> u32 {
            self.pid
        }
        fn process_alive(&mut self, pid: u32) -> bool {
            pid == self.pid
        }
        fn terminate(&mut self, _pid: u32) {}
    }
}
