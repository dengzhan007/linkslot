//! Backlight detection and value normalization.
//!
//! Detection order matches the design: the sysfs backlight class first (a
//! directory directly under `/sys/class/backlight` that provides both
//! `brightness` and `max_brightness`), otherwise the dispdbg `setbl` path when
//! `/sys/kernel/debug/dispdbg/param` exists (raw value assumed `"255"`).

use crate::hw::{BacklightHandle, HwError, HwResult};
use std::fs;
use std::path::Path;

/// Scan the backlight class directory for the first usable device.
pub fn detect_class(class_dir: &Path) -> Option<BacklightHandle> {
    let mut entries: Vec<_> = fs::read_dir(class_dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for dir in entries {
        let brightness = dir.join("brightness");
        let max_brightness = dir.join("max_brightness");
        if !brightness.is_file() || !max_brightness.is_file() {
            continue;
        }
        let raw = match fs::read_to_string(&brightness) {
            Ok(text) => text.trim().to_string(),
            Err(_) => continue,
        };
        let path = brightness.to_string_lossy().into_owned();
        let dir_label = dir.to_string_lossy().replace('\\', "/");
        let label = format!("class:{dir_label}");
        return Some(BacklightHandle {
            kind: "class".into(),
            path: Some(path),
            label,
            raw,
        });
    }
    None
}

/// Detect the active backlight control: class first, then dispdbg.
pub fn detect(class_dir: &Path, dispdbg_dir: &Path) -> Option<BacklightHandle> {
    if let Some(handle) = detect_class(class_dir) {
        return Some(handle);
    }
    if dispdbg_dir.join("param").is_file() {
        return Some(BacklightHandle {
            kind: "dispdbg".into(),
            path: None,
            label: "dispdbg:lcd0".into(),
            raw: "255".into(),
        });
    }
    None
}

/// Current raw value of a backlight handle (dispdbg has no readable value).
pub fn read_value(handle: &BacklightHandle) -> Option<String> {
    let path = handle.path.as_ref()?;
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

/// Normalize a saved raw value for writing back.
///
/// * class backend: parse as an unsigned integer; clamp to `max_brightness`
///   when the sysfs value is readable and positive.  An unparsable value
///   falls back to half of the maximum (or `128` when no maximum is known).
/// * dispdbg backend: raw is passed through trimmed (known `"255"`).
pub fn normalize_value(
    handle: &BacklightHandle,
    raw: &str,
    max_brightness: Option<&str>,
) -> String {
    let trimmed = raw.trim();
    if handle.kind == "dispdbg" {
        return if trimmed.is_empty() {
            "255".into()
        } else {
            trimmed.into()
        };
    }
    let max = max_brightness
        .and_then(|text| text.trim().parse::<u32>().ok())
        .filter(|max| *max > 0);
    let level = trimmed.parse::<u32>().unwrap_or(match max {
        Some(max) => max / 2,
        None => 128,
    });
    match max {
        Some(max) => level.min(max).to_string(),
        None => level.to_string(),
    }
}

/// Write a normalized level through the detected backend.
pub fn write_value(handle: &BacklightHandle, dispdbg_dir: &Path, value: &str) -> HwResult<()> {
    match handle.kind.as_str() {
        "class" => {
            let path = handle
                .path
                .as_ref()
                .ok_or_else(|| HwError::new("class backlight handle without a path"))?;
            fs::write(path, value).map_err(|err| HwError::new(format!("{path}: {err}")))
        }
        "dispdbg" => crate::hw::dispdbg::write_command(
            dispdbg_dir,
            &[("name", "lcd0"), ("command", "setbl")],
            value,
        ),
        other => Err(HwError::new(format!("unknown backlight kind {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "linkdock-backlight-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_class_device(root: &Path, name: &str, brightness: &str, max: &str) {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("brightness"), brightness).unwrap();
        fs::write(dir.join("max_brightness"), max).unwrap();
    }

    #[test]
    fn class_device_is_preferred_and_sorted() {
        let root = temp_dir("class");
        let class = root.join("backlight");
        fs::create_dir_all(&class).unwrap();
        // Sorted first, but incomplete (no max_brightness): skipped.
        let broken = class.join("aaa");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("brightness"), "10").unwrap();
        make_class_device(&class, "backlight-lcd0", "180\n", "255\n");
        make_class_device(&class, "zzz", "20", "100");

        let handle = detect(&class, &root.join("dispdbg")).unwrap();
        assert_eq!(handle.kind, "class");
        assert_eq!(handle.raw, "180");
        assert!(handle.path.as_deref().unwrap().ends_with("brightness"));
        assert!(handle.label.starts_with("class:"));
        assert!(handle.label.ends_with("backlight-lcd0"));
        assert_eq!(read_value(&handle).as_deref(), Some("180"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dispdbg_is_used_when_no_class_device_exists() {
        let root = temp_dir("dispdbg");
        let class = root.join("backlight");
        let dispdbg = root.join("dispdbg");
        fs::create_dir_all(&class).unwrap();
        fs::create_dir_all(&dispdbg).unwrap();
        fs::write(dispdbg.join("param"), "").unwrap();

        let handle = detect(&class, &dispdbg).unwrap();
        assert_eq!(handle.kind, "dispdbg");
        assert_eq!(handle.label, "dispdbg:lcd0");
        assert_eq!(handle.raw, "255");
        assert_eq!(handle.path, None);
        assert_eq!(read_value(&handle), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn no_backlight_no_handle() {
        let root = temp_dir("none");
        let class = root.join("backlight");
        fs::create_dir_all(&class).unwrap();
        assert_eq!(detect(&class, &root.join("missing")), None);
        assert_eq!(detect(&root.join("missing"), &root.join("missing2")), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn normalize_clamps_to_max_and_handles_bad_values() {
        let class = BacklightHandle {
            kind: "class".into(),
            path: Some("/x".into()),
            label: "class:/x".into(),
            raw: "180".into(),
        };
        assert_eq!(normalize_value(&class, "180", Some("255")), "180");
        assert_eq!(normalize_value(&class, " 300 ", Some("255\n")), "255");
        assert_eq!(normalize_value(&class, "garbage", Some("100")), "50");
        assert_eq!(normalize_value(&class, "garbage", None), "128");
        assert_eq!(normalize_value(&class, "7", Some("0")), "7");

        let dispdbg = BacklightHandle {
            kind: "dispdbg".into(),
            path: None,
            label: "dispdbg:lcd0".into(),
            raw: "255".into(),
        };
        assert_eq!(normalize_value(&dispdbg, "255", None), "255");
        assert_eq!(normalize_value(&dispdbg, "  120 ", None), "120");
        assert_eq!(normalize_value(&dispdbg, "", None), "255");
    }

    #[test]
    fn write_value_class_writes_the_brightness_file() {
        let root = temp_dir("write-class");
        let class = root.join("backlight");
        make_class_device(&class, "lcd0", "180", "255");
        let handle = detect(&class, &root.join("missing")).unwrap();
        write_value(&handle, &root.join("missing"), "210").unwrap();
        assert_eq!(
            fs::read_to_string(handle.path.as_ref().unwrap()).unwrap(),
            "210"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn write_value_dispdbg_issues_setbl() {
        let root = temp_dir("write-dispdbg");
        let dispdbg = root.join("dispdbg");
        fs::create_dir_all(&dispdbg).unwrap();
        fs::write(dispdbg.join("param"), "").unwrap();
        let handle = detect(&root.join("missing"), &dispdbg).unwrap();
        write_value(&handle, &dispdbg, "180").unwrap();
        assert_eq!(fs::read_to_string(dispdbg.join("param")).unwrap(), "180");
        assert_eq!(fs::read_to_string(dispdbg.join("name")).unwrap(), "lcd0");
        assert_eq!(
            fs::read_to_string(dispdbg.join("command")).unwrap(),
            "setbl"
        );
        assert_eq!(fs::read_to_string(dispdbg.join("start")).unwrap(), "1");
        fs::remove_dir_all(root).unwrap();
    }
}
