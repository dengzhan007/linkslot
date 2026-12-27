//! AXP2202 / AXP717 PMIC short-press power-on configuration.
//!
//! Ported from BaseOS v1.7.2 (`axp-off.c`, commit `420a9df`): clears bits `1:0`
//! (`ONLEVEL`) of `REG_BUTTON_TIMING` (`0x26`) on the AXP2202/AXP717 PMIC at
//! I2C address `0x34` so the next cold power-on only requires a 128 ms press
//! instead of the stock multi-second hold, while preserving sleep/wake and
//! forced-shutdown timing bits (`7:2`).
//!
//! PaperPlane's H700 mainline Linux kernel builds in `CONFIG_I2C_CHARDEV=y`
//! and `CONFIG_MFD_AXP20X_I2C=y` (`axp717`), so linkSlot can program `0x26`
//! directly from userspace without forking PaperPlane.

use std::fs;
use std::path::Path;

pub const AXP_DRIVER_SUBPATH: &str = "bus/i2c/drivers/axp20x-i2c";
pub const AXP_ADDR: u16 = 0x34;
pub const REG_BUTTON_TIMING: u8 = 0x26;
pub const ONLEVEL_MASK: u8 = 0x03;

const KNOWN_PARTS: &[&str] = &["axp717", "axp2202"];
const OPT_OUT_ENV: &str = "SLOT_SHORT_PRESS_POWERON";
const OPT_OUT_REL: &str = "linkSlot/Config/short_press_poweron.off";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PmicLocation {
    pub bus: u32,
    pub addr: u16,
    pub part: String,
    pub entry: String,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ShortPressOutcome {
    AlreadySet(u8),
    Updated { before: u8, after: u8 },
}

/// Clear only bits `1:0` (`ONLEVEL_MASK`) so `00` selects the 128 ms power-on
/// threshold without disturbing bits `7:2`.
pub const fn short_press_target(current: u8) -> u8 {
    current & !ONLEVEL_MASK
}

pub fn short_press_disabled(root: Option<&Path>) -> bool {
    if std::env::var(OPT_OUT_ENV)
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    {
        return true;
    }
    root.is_some_and(|r| r.join(OPT_OUT_REL).is_file())
}

/// Locate an AXP717/AXP2202 client bound to `axp20x-i2c` at address `0x34`
/// under `sysfs` (typically `/sys`).
pub fn find_pmic_in(sysfs: &Path) -> Option<PmicLocation> {
    let dir = sysfs.join(AXP_DRIVER_SUBPATH);
    let entries = fs::read_dir(&dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(entry_str) = name.to_str() else {
            continue;
        };
        let Some((bus, addr)) = parse_i2c_client_name(entry_str) else {
            continue;
        };
        if addr != AXP_ADDR {
            continue;
        }
        let part = fs::read_to_string(dir.join(entry_str).join("name"))
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if KNOWN_PARTS.iter().any(|known| *known == part) {
            return Some(PmicLocation {
                bus,
                addr,
                part,
                entry: entry_str.to_string(),
            });
        }
    }
    None
}

fn parse_i2c_client_name(name: &str) -> Option<(u32, u16)> {
    let (bus_str, addr_str) = name.split_once('-')?;
    if bus_str.is_empty() || addr_str.is_empty() || addr_str.len() > 4 {
        return None;
    }
    let bus = bus_str.parse::<u32>().ok()?;
    let addr = u16::from_str_radix(addr_str, 16).ok()?;
    Some((bus, addr))
}

/// Best-effort configuration of AXP717/AXP2202 128 ms short-press power-on.
/// Logs one diagnostic line on success or error and never panics.
pub fn configure_short_press_power_on(root: Option<&Path>) {
    if short_press_disabled(root) {
        return;
    }
    let Some(pmic) = find_pmic_in(Path::new("/sys")) else {
        return;
    };
    match apply_short_press(&pmic) {
        Ok(ShortPressOutcome::AlreadySet(val)) => {
            eprintln!(
                "slot: {} ({}) short-press power-on: reg 0x{:02x} already 0x{:02x}",
                pmic.part, pmic.entry, REG_BUTTON_TIMING, val
            );
        }
        Ok(ShortPressOutcome::Updated { before, after }) => {
            eprintln!(
                "slot: {} ({}) short-press power-on: reg 0x{:02x} 0x{:02x} -> 0x{:02x}",
                pmic.part, pmic.entry, REG_BUTTON_TIMING, before, after
            );
        }
        Err(err) => {
            eprintln!(
                "slot: {} ({}) short-press power-on skipped: {}",
                pmic.part, pmic.entry, err
            );
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn apply_short_press(_pmic: &PmicLocation) -> Result<ShortPressOutcome, String> {
    Err("not linux".into())
}

#[cfg(target_os = "linux")]
fn apply_short_press(pmic: &PmicLocation) -> Result<ShortPressOutcome, String> {
    use std::ffi::{c_int, c_ulong};
    use std::io::Write;
    use std::os::unix::io::AsRawFd;

    const I2C_SLAVE_FORCE: c_ulong = 0x0706;
    const I2C_RDWR: c_ulong = 0x0707;
    const I2C_M_RD: u16 = 0x0001;

    #[repr(C)]
    struct I2cMsg {
        addr: u16,
        flags: u16,
        len: u16,
        buf: *mut u8,
    }

    #[repr(C)]
    struct I2cRdwrIoctlData {
        msgs: *mut I2cMsg,
        nmsgs: u32,
    }

    extern "C" {
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }

    let read_reg = |fd: c_int, addr: u16, reg: u8| -> Result<u8, String> {
        let mut reg_buf = reg;
        let mut out_buf = 0u8;
        let mut msgs = [
            I2cMsg {
                addr,
                flags: 0,
                len: 1,
                buf: &mut reg_buf,
            },
            I2cMsg {
                addr,
                flags: I2C_M_RD,
                len: 1,
                buf: &mut out_buf,
            },
        ];
        let mut transfer = I2cRdwrIoctlData {
            msgs: msgs.as_mut_ptr(),
            nmsgs: 2,
        };
        let rc = unsafe { ioctl(fd, I2C_RDWR, &mut transfer) };
        if rc == 2 {
            Ok(out_buf)
        } else {
            Err(format!(
                "I2C_RDWR read reg 0x{reg:02x} failed (rc={rc}): {}",
                std::io::Error::last_os_error()
            ))
        }
    };

    let dev_path = format!("/dev/i2c-{}", pmic.bus);
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&dev_path)
        .map_err(|e| format!("open {dev_path}: {e}"))?;
    let fd = file.as_raw_fd();

    let rc = unsafe { ioctl(fd, I2C_SLAVE_FORCE, c_ulong::from(pmic.addr)) };
    if rc < 0 {
        return Err(format!(
            "I2C_SLAVE_FORCE 0x{:02x}: {}",
            pmic.addr,
            std::io::Error::last_os_error()
        ));
    }

    let current = read_reg(fd, pmic.addr, REG_BUTTON_TIMING)?;
    let target = short_press_target(current);
    if target == current {
        return Ok(ShortPressOutcome::AlreadySet(current));
    }

    file.write_all(&[REG_BUTTON_TIMING, target])
        .map_err(|e| format!("write reg 0x{REG_BUTTON_TIMING:02x}=0x{target:02x}: {e}"))?;

    let actual = read_reg(fd, pmic.addr, REG_BUTTON_TIMING)?;
    if actual != target {
        return Err(format!(
            "verify reg 0x{REG_BUTTON_TIMING:02x}: expected 0x{target:02x}, got 0x{actual:02x}"
        ));
    }

    Ok(ShortPressOutcome::Updated {
        before: current,
        after: actual,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_press_clears_only_onlevel_bits() {
        assert_eq!(short_press_target(0x00), 0x00);
        assert_eq!(short_press_target(0x01), 0x00);
        assert_eq!(short_press_target(0x03), 0x00);
        assert_eq!(short_press_target(0x2F), 0x2C);
        assert_eq!(short_press_target(0xFD), 0xFC);
    }

    #[test]
    fn finds_axp717_and_axp2202_at_0x34_only() {
        let dir = tempfile::tempdir().unwrap();
        let drv = dir.path().join(AXP_DRIVER_SUBPATH);
        fs::create_dir_all(drv.join("0-0035")).unwrap();
        fs::write(drv.join("0-0035/name"), "axp717\n").unwrap();
        assert_eq!(find_pmic_in(dir.path()), None);

        fs::create_dir_all(drv.join("1-0034")).unwrap();
        fs::write(drv.join("1-0034/name"), "axp717\n").unwrap();
        let found = find_pmic_in(dir.path()).unwrap();
        assert_eq!(found.bus, 1);
        assert_eq!(found.addr, 0x34);
        assert_eq!(found.part, "axp717");

        fs::write(drv.join("1-0034/name"), "axp2202\n").unwrap();
        let found2 = find_pmic_in(dir.path()).unwrap();
        assert_eq!(found2.part, "axp2202");

        fs::write(drv.join("1-0034/name"), "axp803\n").unwrap();
        assert_eq!(find_pmic_in(dir.path()), None);
    }

    #[test]
    fn opt_out_marker_disables_short_press() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!short_press_disabled(Some(dir.path())));
        let marker = dir.path().join(OPT_OUT_REL);
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, b"").unwrap();
        assert!(short_press_disabled(Some(dir.path())));
    }
}
