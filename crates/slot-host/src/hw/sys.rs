//! Linux/sysfs implementation of [`Device`] for PaperPlane (with inert stubs
//! on non-Linux development hosts).
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::hw::Device;
use crate::profile;
use crate::state::Paths;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct SystemDevice {
    pub paths: Paths,
    pub hdmi_extcon: [&'static str; 3],
    pub power_supply: String,
    pid: u32,
}

impl SystemDevice {
    pub fn new(paths: Paths) -> Self {
        SystemDevice {
            paths,
            hdmi_extcon: profile::EXTCON_HDMI,
            power_supply: profile::POWER_SUPPLY.to_string(),
            pid: std::process::id(),
        }
    }
}

/// Merge extcon readings: any plugged node wins, otherwise a readable
/// unplugged node reports `false`, and nothing parseable reports `None`.
pub fn merge_extcon_states<I: IntoIterator<Item = Option<bool>>>(states: I) -> Option<bool> {
    let mut known_unplugged = false;
    for state in states {
        match state {
            Some(true) => return Some(true),
            Some(false) => known_unplugged = true,
            None => {}
        }
    }
    if known_unplugged {
        Some(false)
    } else {
        None
    }
}

/// Scan `/sys/class/power_supply/<supply>/` for `online` or `status` attributes.
pub fn external_power_in(dir: &Path) -> bool {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut entries: Vec<_> = read_dir.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    for entry in entries.into_iter().take(32) {
        // /sys/class/power_supply/<supply> entries are symlinks to directories.
        if entry.is_dir() {
            if let Ok(sub) = std::fs::read_dir(&entry) {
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
                    if let Ok(text) = std::fs::read_to_string(&file) {
                        if crate::hw::power::parse_supply_file(name, &text) {
                            return true;
                        }
                    }
                }
            }
        } else if let Some(name) = entry.file_name().and_then(|n| n.to_str()) {
            if matches!(name, "online" | "status") {
                if let Ok(text) = std::fs::read_to_string(&entry) {
                    if crate::hw::power::parse_supply_file(name, &text) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
impl Device for SystemDevice {
    fn hdmi_connected(&mut self) -> Option<bool> {
        let states = self.hdmi_extcon.iter().map(|path| {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|text| crate::hw::power::parse_extcon_state(&text))
        });
        // Mainline kernels (PaperPlane) have no extcon HDMI node: fall back to
        // the DRM connector class when extcon gives no answer.
        merge_extcon_states(states).or_else(crate::hw::drm::hdmi_connected)
    }

    fn external_power(&mut self) -> bool {
        external_power_in(Path::new(&self.power_supply))
    }

    fn now_ms(&mut self) -> u64 {
        epoch_ms()
    }

    fn pid(&self) -> u32 {
        self.pid
    }
}

#[cfg(not(target_os = "linux"))]
impl Device for SystemDevice {
    fn hdmi_connected(&mut self) -> Option<bool> {
        None
    }

    fn external_power(&mut self) -> bool {
        false
    }

    fn now_ms(&mut self) -> u64 {
        epoch_ms()
    }

    fn pid(&self) -> u32 {
        self.pid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extcon_merge_prefers_plugged_and_handles_unknown() {
        assert_eq!(merge_extcon_states([None, None]), None);
        assert_eq!(merge_extcon_states([Some(false), None]), Some(false));
        assert_eq!(merge_extcon_states([Some(false), Some(true)]), Some(true));
    }

    #[test]
    fn external_power_reads_online_and_status_files() {
        let dir = std::env::temp_dir().join(format!(
            "slot-host-pwr-{}-{}",
            std::process::id(),
            epoch_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let supply = dir.join("usb");
        std::fs::create_dir_all(&supply).unwrap();
        std::fs::write(supply.join("online"), "0\n").unwrap();
        std::fs::write(supply.join("status"), "Discharging\n").unwrap();
        assert!(!external_power_in(&dir));
        std::fs::write(supply.join("online"), "1\n").unwrap();
        assert!(external_power_in(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
