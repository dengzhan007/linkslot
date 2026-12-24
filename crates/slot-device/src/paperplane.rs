//! PaperPlane platform helpers.
//!
//! PaperPlane is the alternative base system linkSlot can run on: a mainline
//! Linux kernel, a read-only root and a FAT32 `GAMES` partition mounted at
//! `/mnt/games`.  A PaperPlane frontend is started by `/lib/paperplane/boot.sh`
//! as `/frontend/<name>/start.sh` with `PAPERPLANE_*` variables in its
//! environment; it must not call `poweroff`/`reboot` itself but write
//! `poweroff`/`reboot` to the file named by `PAPERPLANE_REQUEST` and exit.
//!
//! Everything here is deliberately side-effect free except for the explicit
//! file helpers, so the parsing and detection rules can be unit-tested on the
//! host.

use std::path::{Path, PathBuf};

use crate::DeviceInfo;

pub const ENV_PLATFORM: &str = "SLOT_PLATFORM";
pub const ENV_REQUEST: &str = "PAPERPLANE_REQUEST";
pub const ENV_RUN: &str = "PAPERPLANE_RUN";
pub const ENV_BUILD_ID: &str = "PAPERPLANE_BUILD_ID";
pub const ENV_DEVICE: &str = "SLOT_DEVICE";

pub const PLATFORM_WORD: &str = "paperplane";
pub const DEVICE_FACTS_PATH: &str = "/etc/paperplane-device";

/// True when this process runs inside a PaperPlane frontend session.
///
/// `SLOT_PLATFORM=paperplane` is exported by our `start.sh`; the
/// `PAPERPLANE_*` variables are set by PaperPlane's own `/init` and boot
/// script, so either signal is enough.  BaseOS never sets any of them.
pub fn is_paperplane() -> bool {
    detect(
        std::env::var(ENV_PLATFORM).ok().as_deref(),
        std::env::var(ENV_RUN).ok().as_deref(),
        std::env::var(ENV_BUILD_ID).ok().as_deref(),
    )
}

/// Pure form of [`is_paperplane`] for tests.
pub fn detect(platform: Option<&str>, run: Option<&str>, build_id: Option<&str>) -> bool {
    if platform.is_some_and(|v| v.trim().eq_ignore_ascii_case(PLATFORM_WORD)) {
        return true;
    }
    let non_empty = |v: Option<&str>| v.is_some_and(|s| !s.trim().is_empty());
    non_empty(run) || non_empty(build_id)
}

/// The PaperPlane image build id (`PAPERPLANE_BUILD_ID`), when present.
pub fn build_id() -> Option<String> {
    std::env::var(ENV_BUILD_ID)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Exit status PaperPlane treats as "this frontend cannot start here, do not
/// retry": after it prints the text of `FRONTEND_REASON` on the failure screen
/// instead of looping three times.
pub const CANNOT_START: i32 = 78;

/// The file a frontend writes `poweroff` / `reboot` to.
pub fn request_path() -> Option<PathBuf> {
    std::env::var_os(ENV_REQUEST)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// PaperPlane's `FRONTEND_REASON` file (`$PAPERPLANE_RUN/frontend_reason`).
pub fn reason_path() -> Option<PathBuf> {
    std::env::var_os(ENV_RUN)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|dir| dir.join("frontend_reason"))
}

/// Write why the frontend cannot start.  PaperPlane's `boot.sh` reads this
/// file when the frontend exits with 78 and shows the line to the user, so
/// keep it to a single short line.
pub fn write_reason(path: &Path, reason: &str) -> Result<(), String> {
    let line: String = reason
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    let line = line.trim();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    std::fs::write(path, format!("{}\n", line)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Persist a cannot-start reason on the card and flush the tail of `slot.log`.
///
/// GAMES is vfat mounted without `sync`: the diagnostics printed right before
/// a failure (KMS steps, the reason line) are still dirty in the page cache
/// when PaperPlane shows its failure screen, and a power cut right after the
/// screen loses them — `slot.log` then ends at the last fsync (the library
/// scan's), hiding the failure.  `sync_all` on the stderr log inode (the same
/// file launch.sh redirects fd 2 to) and the reason file makes them durable.
pub fn record_failure(root: &Path, reason: &str) {
    use std::io::Write;
    let dir = root.join("linkSlot/Logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("cannot-start.log"))
    {
        let _ = writeln!(file, "{stamp} cannot start: {reason}");
        let _ = file.sync_all();
    }
    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("slot.log"))
    {
        let _ = file.sync_all();
    }
}

/// Leave with PaperPlane's "cannot start" contract: write the reason (when
/// `PAPERPLANE_RUN` is known) and exit 78.  Outside PaperPlane it is a plain
/// failure exit with the message on stderr.
pub fn cannot_start(reason: &str) -> ! {
    if is_paperplane() {
        eprintln!("slot: cannot start: {reason}");
        if let Some(path) = reason_path() {
            let _ = write_reason(&path, reason);
        }
        if let Some(root) = std::env::var_os("SLOT_ROOT") {
            record_failure(Path::new(&root), reason);
        }
        std::process::exit(CANNOT_START);
    }
    eprintln!("slot: {reason}");
    std::process::exit(1)
}

/// The platform word reported to the Web UI: `"paperplane"` or `"baseos"`.
pub fn platform_name() -> &'static str {
    if is_paperplane() {
        PLATFORM_WORD
    } else {
        "baseos"
    }
}

/// Write a request (`poweroff`, `reboot`, ...) to PaperPlane's request file.
///
/// The system reads the file once the frontend exits and performs the action
/// itself (it unmounts `GAMES` and stops the radios first), so the frontend
/// must not run `poweroff`/`reboot`.  The file is synced before returning so
/// the request survives an immediate exit.
pub fn write_request(path: &Path, command: &str) -> Result<(), String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("empty PaperPlane request".into());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    std::fs::write(path, format!("{command}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.sync_all();
    }
    Ok(())
}


/// Write `/proc/uptime`'s first token to `$PAPERPLANE_RUN/menu_first_draw` so
/// PaperPlane's boot record and A/B `bootctl_step()` observe the first UI frame.
pub fn mark_menu_first_draw() {
    let Some(run_dir) = std::env::var_os(ENV_RUN)
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
    else {
        return;
    };
    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().map(str::to_string))
        .unwrap_or_else(|| "0".into());
    let _ = std::fs::write(run_dir.join("menu_first_draw"), format!("{uptime}\n"));
}
/// Map a PaperPlane `PP_DEVICE_NAME` to linkSlot's `BASEOS_TARGET` style
/// target ("rg34xx", "rg34xxsp", "rgsp", ...).
///
/// PaperPlane names are human strings such as `Anbernic RG34XX SP`; the
/// comparison ignores case and every non-alphanumeric character so
/// `Anbernic RG34XX SP`, `RG34XX SP` and `rg34xxsp` all land on `rg34xxsp`.
pub fn target_from_name(name: &str) -> Option<&'static str> {
    let mut key = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            key.push(ch.to_ascii_lowercase());
        }
    }
    let key = key.strip_prefix("anbernic").unwrap_or(&key);
    TARGETS
        .iter()
        .find(|(needle, _)| *needle == key)
        .map(|(_, target)| *target)
}

/// The human model name for a target, matching PaperPlane's `PP_DEVICE_NAME`.
pub fn model_for_target(target: &str) -> Option<&'static str> {
    TARGETS
        .iter()
        .find(|(_, t)| *t == target)
        .map(|(_, _)| match target {
            "rg34xx" => "Anbernic RG34XX",
            "rg34xxsp" => "Anbernic RG34XX SP",
            "rgsp" => "Anbernic RG SP",
            "rg40xxh" => "Anbernic RG40XXH",
            "rg40xxv" => "Anbernic RG40XXV",
            "rg28xx" => "Anbernic RG28XX",
            "rg35xxplus" => "Anbernic RG35XX Plus",
            "rg35xxh" => "Anbernic RG35XX H",
            "rg35xxsp" => "Anbernic RG35XX SP",
            "rg35xxpro" => "Anbernic RG35XX Pro",
            "rgcubexx" => "Anbernic RG CubeXX",
            _ => "Anbernic H700",
        })
}

/// Normalise a target word from `SLOT_DEVICE` (which may be a PaperPlane
/// device folder name such as `rg34xx-sp` or a linkSlot target).
pub fn normalize_target(word: &str) -> Option<&'static str> {
    let key = word
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect::<String>();
    TARGETS
        .iter()
        .find(|(needle, _)| *needle == key)
        .map(|(_, target)| *target)
}

/// Parse `/etc/paperplane-device` (PaperPlane's `PP_*='value'` facts file) and
/// return `(target, model)` when it identifies a known H700 device.
pub fn device_from_facts(text: &str) -> Option<(String, String)> {
    let name = facts_value(text, "PP_DEVICE_NAME")?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let target = target_from_name(name).unwrap_or("device");
    Some((target.to_string(), name.to_string()))
}

/// Build a [`DeviceInfo`] from the facts file; `None` when the text holds no
/// usable device name.
pub fn device_info_from_facts(text: &str, build_id: Option<&str>) -> Option<DeviceInfo> {
    let (target, model) = device_from_facts(text)?;
    let mut info = DeviceInfo::new(target, model);
    info.set_paperplane_build(build_id.map(str::to_string));
    Some(info)
}

/// Read one `KEY='value'` entry from the facts text.  PaperPlane always
/// single-quotes values (`PP_DEVICE_NAME='Anbernic RG34XX'`); unquoted values
/// are accepted too for robustness.
pub fn facts_value(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim();
        let unquoted = value
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .or_else(|| value.strip_prefix('"').and_then(|v| v.strip_suffix('"')))
            .unwrap_or(value);
        return Some(unquoted.to_string());
    }
    None
}

/// (normalised name, linkSlot target).  Keep in sync with PaperPlane's
/// `devices/<name>/device.json` and `slot-host/src/profile.rs`.
const TARGETS: &[(&str, &str)] = &[
    ("rg34xx", "rg34xx"),
    ("rg34xxsp", "rg34xxsp"),
    ("rgsp", "rgsp"),
    ("rg40xxh", "rg40xxh"),
    ("rg40xxv", "rg40xxv"),
    ("rg28xx", "rg28xx"),
    ("rg35xxplus", "rg35xxplus"),
    ("rg35xxh", "rg35xxh"),
    ("rg35xxsp", "rg35xxsp"),
    ("rg35xxpro", "rg35xxpro"),
    ("rgcubexx", "rgcubexx"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_paperplane_from_any_of_its_environment_words() {
        assert!(!detect(None, None, None));
        assert!(!detect(Some("baseos"), Some(""), Some("  ")));
        assert!(detect(Some("paperplane"), None, None));
        assert!(detect(Some(" PaperPlane "), None, None));
        assert!(detect(None, Some("/run/paperplane"), None));
        assert!(detect(None, None, Some("ab12cd34")));
    }

    #[test]
    fn writes_the_request_file_with_a_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run/frontend_request");
        write_request(&path, "poweroff").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "poweroff\n");
        write_request(&path, "reboot").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "reboot\n");
        assert!(write_request(&path, "  ").is_err());
    }

    #[test]
    fn paperplane_device_names_map_to_linkslot_targets() {
        assert_eq!(target_from_name("Anbernic RG34XX"), Some("rg34xx"));
        assert_eq!(target_from_name("Anbernic RG34XX SP"), Some("rg34xxsp"));
        assert_eq!(target_from_name("Anbernic RG SP"), Some("rgsp"));
        assert_eq!(target_from_name("Anbernic RG40XXH"), Some("rg40xxh"));
        assert_eq!(target_from_name("Anbernic RG40XXV"), Some("rg40xxv"));
        assert_eq!(target_from_name("Anbernic RG28XX"), Some("rg28xx"));
        assert_eq!(target_from_name("Anbernic RG35XX Plus"), Some("rg35xxplus"));
        assert_eq!(target_from_name("Anbernic RG35XX H"), Some("rg35xxh"));
        assert_eq!(target_from_name("Anbernic RG35XX SP"), Some("rg35xxsp"));
        assert_eq!(target_from_name("Anbernic RG35XX Pro"), Some("rg35xxpro"));
        assert_eq!(target_from_name("Anbernic RG CubeXX"), Some("rgcubexx"));
        assert_eq!(target_from_name("rg34xx-sp"), Some("rg34xxsp"));
        assert_eq!(target_from_name("RG34XX"), Some("rg34xx"));
        assert_eq!(target_from_name("Anbernic RG353V"), None);
        assert_eq!(target_from_name(""), None);
    }

    #[test]
    fn facts_file_is_parsed_from_paperplanes_quoted_lines() {
        let text = "\
PP_CAP_LID='1'
PP_CAP_WIFI='1'
PP_DEVICE_NAME='Anbernic RG34XX'
PP_INPUT_JOYPAD='gpio-keys-gamepad'
";
        let info = device_info_from_facts(text, Some("bld123")).unwrap();
        assert_eq!(info.target(), "rg34xx");
        assert_eq!(info.model(), "Anbernic RG34XX");
        assert_eq!(info.paperplane_build(), Some("bld123"));
        assert_eq!(info.baseos_version(), None);
        assert_eq!(
            facts_value(text, "PP_INPUT_JOYPAD").as_deref(),
            Some("gpio-keys-gamepad")
        );
        // Unrelated keys must not match a prefix of another key.
        assert_eq!(
            facts_value("PP_DEVICE_NAME_EXTRA='x'\n", "PP_DEVICE_NAME"),
            None
        );
        assert!(device_info_from_facts("PP_CAP_WIFI='1'\n", None).is_none());
    }

    #[test]
    fn model_names_and_normalisation_round_trip() {
        for (_, target) in TARGETS {
            let model = model_for_target(target).unwrap();
            assert_eq!(normalize_target(target), Some(*target), "{target}");
            assert_eq!(target_from_name(model), Some(*target), "{model}");
        }
        assert_eq!(normalize_target("rg34xx-sp"), Some("rg34xxsp"));
        assert_eq!(normalize_target("bogus"), None);
    }
    #[test]
    fn record_failure_writes_the_reason_and_keeps_the_slot_log_intact() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("linkSlot/Logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("slot.log"), b"slot: earlier\n").unwrap();
        record_failure(dir.path(), "display: boom");
        let reason = std::fs::read_to_string(logs.join("cannot-start.log")).unwrap();
        assert!(reason.contains("cannot start: display: boom"), "{reason}");
        assert_eq!(
            std::fs::read_to_string(logs.join("slot.log")).unwrap(),
            "slot: earlier\n"
        );
        record_failure(&dir.path().join("fresh"), "again");
        let fresh = dir.path().join("fresh/linkSlot/Logs/cannot-start.log");
        assert!(std::fs::read_to_string(fresh).unwrap().contains("again"));
    }

}
