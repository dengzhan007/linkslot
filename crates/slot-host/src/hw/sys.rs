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
///
/// Battery supplies (`type` = `Battery`) are skipped: Linux reports `online=1`
/// (and `status=Full` when charged) on the battery itself even while discharging
/// with no charger attached, so reading a battery's `online`/`status` makes
/// external-power detection always succeed. Only non-battery supplies (USB,
/// mains, AC adapter, etc.) can prove external power is present.
pub fn external_power_in(dir: &Path) -> bool {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut entries: Vec<_> = read_dir.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    for entry in entries.into_iter().take(32) {
        // /sys/class/power_supply/<supply> entries are symlinks to directories.
        if entry.is_dir() {
            let supply_type = std::fs::read_to_string(entry.join("type")).unwrap_or_default();
            if supply_type.trim().eq_ignore_ascii_case("battery") {
                continue;
            }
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

    #[test]
    fn battery_online_and_full_never_count_as_external_power() {
        let dir = tempfile::tempdir().unwrap();
        let battery = dir.path().join("battery");
        std::fs::create_dir_all(&battery).unwrap();
        std::fs::write(battery.join("type"), "Battery\n").unwrap();
        std::fs::write(battery.join("online"), "1\n").unwrap();
        std::fs::write(battery.join("status"), "Discharging\n").unwrap();

        let usb = dir.path().join("usb");
        std::fs::create_dir_all(&usb).unwrap();
        std::fs::write(usb.join("type"), "USB\n").unwrap();
        std::fs::write(usb.join("online"), "0\n").unwrap();
        std::fs::write(usb.join("status"), "Discharging\n").unwrap();

        // On battery alone (matches RG34XX axp20x uevent: battery online=1 while usb online=0).
        assert!(!external_power_in(dir.path()));
        // A full battery still must not be mistaken for an external power supply.
        std::fs::write(battery.join("status"), "Full\n").unwrap();
        assert!(!external_power_in(dir.path()));
        // Plugging in USB is what proves external power.
        std::fs::write(usb.join("online"), "1\n").unwrap();
        assert!(external_power_in(dir.path()));
        std::fs::write(usb.join("online"), "0\n").unwrap();
        std::fs::write(usb.join("status"), "Charging\n").unwrap();
        assert!(external_power_in(dir.path()));
    }
}
