//! Display debugfs (`/sys/kernel/debug/dispdbg`) driver interface.
//!
//! A command is issued by writing the command-specific payload files
//! (`name`, `command`), then `param`, and finally `start = 1`.

use crate::hw::{HwError, HwResult};
use std::fs;
use std::path::Path;

/// Write one dispdbg command inside `dir`: payload files (`name`, `command`),
/// then `param`, then `start = 1` last.  This matches the reference driver
/// sequence and the contract in the design document.
pub fn write_command(dir: &Path, payload: &[(&str, &str)], param: &str) -> HwResult<()> {
    let write = |file: &str, value: &str| -> HwResult<()> {
        let path = dir.join(file);
        fs::write(&path, value).map_err(|err| HwError::new(format!("{}: {err}", path.display())))
    };
    for (file, value) in payload {
        write(file, value)?;
    }
    write("param", param)?;
    write("start", "1")
}

#[cfg(target_os = "linux")]
pub fn ready(dir: &str) -> bool {
    let base = Path::new(dir);
    ["param", "name", "command", "start"]
        .iter()
        .all(|file| crate::hw::fbdev::path_writable(&base.join(file).to_string_lossy()))
}

#[cfg(target_os = "linux")]
pub fn switch_hdmi(dir: &str) -> HwResult<()> {
    write_command(
        Path::new(dir),
        &[("name", "disp0"), ("command", "switch")],
        crate::profile::DISP_SWITCH_HDMI,
    )
}

#[cfg(target_os = "linux")]
pub fn switch_lcd(dir: &str) -> HwResult<()> {
    write_command(
        Path::new(dir),
        &[("name", "disp0"), ("command", "switch")],
        crate::profile::DISP_SWITCH_LCD,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "linkdock-dispdbg-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_switch_command_writes_payload_then_param_then_start() {
        let dir = temp_dir("switch");
        write_command(
            &dir,
            &[("name", "disp0"), ("command", "switch")],
            crate::profile::DISP_SWITCH_HDMI,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("param")).unwrap(),
            "4 10 0 0 0x4 0x101 0 0 0 8"
        );
        assert_eq!(fs::read_to_string(dir.join("name")).unwrap(), "disp0");
        assert_eq!(fs::read_to_string(dir.join("command")).unwrap(), "switch");
        assert_eq!(fs::read_to_string(dir.join("start")).unwrap(), "1");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn payload_is_written_before_param_and_start_last() {
        let dir = temp_dir("order");
        // Make `param` unwritable (a directory) so that write fails after the
        // payload files, and `start` must never be written.
        fs::create_dir(dir.join("param")).unwrap();
        let err = write_command(
            &dir,
            &[("name", "disp0"), ("command", "switch")],
            crate::profile::DISP_SWITCH_HDMI,
        )
        .unwrap_err();
        assert!(err.0.contains("param"), "{err}");
        assert_eq!(fs::read_to_string(dir.join("name")).unwrap(), "disp0");
        assert_eq!(fs::read_to_string(dir.join("command")).unwrap(), "switch");
        assert!(!dir.join("start").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn param_is_written_before_start() {
        let dir = temp_dir("order_start");
        // Make `start` unwritable (a directory) so the final write fails.
        fs::create_dir(dir.join("start")).unwrap();
        let err = write_command(
            &dir,
            &[("name", "disp0"), ("command", "switch")],
            crate::profile::DISP_SWITCH_HDMI,
        )
        .unwrap_err();
        assert!(err.0.contains("start"), "{err}");
        // `param` was already written before the failure on `start`.
        assert_eq!(
            fs::read_to_string(dir.join("param")).unwrap(),
            "4 10 0 0 0x4 0x101 0 0 0 8"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_debugfs_dir_is_an_error() {
        let dir = temp_dir("missing");
        let gone = dir.join("nope");
        assert!(write_command(&gone, &[], "1 0").is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backlight_command_uses_setbl() {
        let dir = temp_dir("setbl");
        write_command(&dir, &[("name", "lcd0"), ("command", "setbl")], "180").unwrap();
        assert_eq!(fs::read_to_string(dir.join("name")).unwrap(), "lcd0");
        assert_eq!(fs::read_to_string(dir.join("command")).unwrap(), "setbl");
        assert_eq!(fs::read_to_string(dir.join("param")).unwrap(), "180");
        assert_eq!(fs::read_to_string(dir.join("start")).unwrap(), "1");
        fs::remove_dir_all(dir).unwrap();
    }
}
