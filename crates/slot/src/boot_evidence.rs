//! BaseOS-owned boot evidence, collected only when the user exports logs.
//!
//! Nothing here runs on the startup path. The exporter reads the persistent
//! BaseOS boot log, the BaseOS handoff markers and the kernel ring buffer as
//! they exist in the running boot, so the archive can explain the time before
//! linkSlot's launcher starts without adding work to that boot.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Only used to label the standalone evidence. Inside the linkSlot zip these
/// entries live under `baseos/`.
pub const ARCHIVE_DIR: &str = "baseos";

struct HostPaths {
    release: PathBuf,
    frontend_exec: PathBuf,
    clock_handoff: PathBuf,
    cmdline: PathBuf,
    boot_id: PathBuf,
    uptime: PathBuf,
    card_boot_log: PathBuf,
    tmp_boot_log: PathBuf,
    data_boot_log: PathBuf,
}

impl HostPaths {
    fn device(card_root: &Path) -> Self {
        Self {
            release: PathBuf::from("/etc/baseos-release"),
            frontend_exec: PathBuf::from("/run/boot-frontend-exec"),
            clock_handoff: PathBuf::from("/run/boot-clock-handoff"),
            cmdline: PathBuf::from("/proc/cmdline"),
            boot_id: PathBuf::from("/proc/sys/kernel/random/boot_id"),
            uptime: PathBuf::from("/proc/uptime"),
            card_boot_log: card_root.join("baseos-boot.log"),
            tmp_boot_log: PathBuf::from("/tmp/baseos-boot.log"),
            data_boot_log: PathBuf::from("/data/baseos-boot.log"),
        }
    }
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn read_bytes(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    (!bytes.is_empty()).then_some(bytes)
}

fn kernel_log() -> Option<Vec<u8>> {
    let output = Command::new("dmesg").output().ok()?;
    if output.status.success() && !output.stdout.is_empty() {
        Some(output.stdout)
    } else {
        None
    }
}

/// Collect BaseOS evidence for a real device export. A host without
/// `/etc/baseos-release` (developer PC or CI) returns no entries, keeping the
/// existing archive shape on non-BaseOS systems.
pub fn capture(card_root: &Path, max_file: usize, max_total: usize) -> Vec<(String, Vec<u8>)> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let paths = HostPaths::device(card_root);
    if !paths.release.is_file() {
        return Vec::new();
    }
    capture_with(&paths, max_file, max_total, kernel_log())
}

fn capture_with(
    paths: &HostPaths,
    max_file: usize,
    max_total: usize,
    dmesg: Option<Vec<u8>>,
) -> Vec<(String, Vec<u8>)> {
    let release_text = read_text(&paths.release);
    let mut out = String::new();
    out.push_str("# linkSlot BaseOS boot evidence\n");
    out.push_str("# Captured at export time; /run handoff values describe the current boot.\n");
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    out.push_str(&format!("captured_unix_ms={unix_ms}\n"));
    push_field(&mut out, "captured_uptime_s", read_text(&paths.uptime));
    push_field(&mut out, "boot_id", read_text(&paths.boot_id));
    push_field(&mut out, "kernel_cmdline", read_text(&paths.cmdline));
    if let Some(text) = release_text.as_deref() {
        let info = slot_device::DeviceInfo::from_release_text(text);
        out.push_str(&format!(
            "baseos_version={}\n",
            info.baseos_version().unwrap_or("unknown")
        ));
        out.push_str(&format!("baseos_target={}\n", info.target()));
        out.push_str(&format!("baseos_model={}\n", info.model()));
    } else {
        out.push_str("baseos_version=unknown\n");
    }
    for (key, path) in [
        ("boot_frontend_exec", &paths.frontend_exec),
        ("boot_clock_handoff", &paths.clock_handoff),
    ] {
        match read_text(path) {
            Some(value) => out.push_str(&format!("{key}={value}\n")),
            None => out.push_str(&format!("{key}=unavailable ({})\n", path.display())),
        }
    }
    // The small runtime snapshot is always included first. It is the index
    // that explains which of the larger optional attachments were captured.
    let dmesg = dmesg.filter(|bytes| !bytes.is_empty());
    let runtime_base = out.len() + "dmesg_captured=false\n".len();
    let include_dmesg = dmesg
        .as_ref()
        .is_some_and(|bytes| bytes.len() <= max_file && runtime_base + bytes.len() <= max_total);
    out.push_str(&format!("dmesg_captured={include_dmesg}\n"));
    let runtime = out.into_bytes();
    let mut total = runtime.len();
    let mut files: Vec<(String, Vec<u8>)> = vec![(format!("{ARCHIVE_DIR}/runtime.txt"), runtime)];
    let mut add = |name: &str, bytes: Vec<u8>| {
        if bytes.is_empty() || bytes.len() > max_file || total + bytes.len() > max_total {
            return false;
        }
        total += bytes.len();
        files.push((format!("{ARCHIVE_DIR}/{name}"), bytes));
        true
    };
    if include_dmesg {
        if let Some(bytes) = dmesg {
            let added = add("dmesg.log", bytes);
            debug_assert!(added);
        }
    }
    if let Some(text) = release_text.as_deref() {
        add("baseos-release.txt", text.as_bytes().to_vec());
    }
    if let Some(bytes) = read_bytes(&paths.card_boot_log) {
        add("baseos-boot.log", bytes);
    }
    // Upstream BaseOS keeps an early log in /data or /tmp when the card log is
    // not writable yet. Include either fallback only if it still has content.
    if let Some(bytes) = read_bytes(&paths.data_boot_log) {
        add("baseos-boot.data.log", bytes);
    }
    if let Some(bytes) = read_bytes(&paths.tmp_boot_log) {
        add("baseos-boot.tmp.log", bytes);
    }
    files
}

fn push_field(out: &mut String, key: &str, value: Option<String>) {
    match value {
        Some(value) => out.push_str(&format!("{key}={value}\n")),
        None => out.push_str(&format!("{key}=unavailable\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path) -> HostPaths {
        HostPaths {
            release: root.join("etc/baseos-release"),
            frontend_exec: root.join("run/boot-frontend-exec"),
            clock_handoff: root.join("run/boot-clock-handoff"),
            cmdline: root.join("proc/cmdline"),
            boot_id: root.join("proc/boot_id"),
            uptime: root.join("proc/uptime"),
            card_boot_log: root.join("card/baseos-boot.log"),
            tmp_boot_log: root.join("tmp/baseos-boot.log"),
            data_boot_log: root.join("data/baseos-boot.log"),
        }
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn captures_baseos_logs_markers_and_kernel_ring() {
        let dir = tempfile::tempdir().unwrap();
        let paths = fixture(dir.path());
        write(
            &paths.release,
            "BASEOS=1\nBASEOS_VERSION=1.7.2\nBASEOS_TARGET=rg34xx\nBASEOS_MODEL=RG34XX\n",
        );
        write(&paths.frontend_exec, "1.47\n");
        write(&paths.clock_handoff, "1.47 0.780 1.240 2.020\n");
        write(&paths.cmdline, "console=ttyS0 root=/dev/mmcblk0p3\n");
        write(&paths.boot_id, "1234-abcd\n");
        write(&paths.uptime, "42.10 10.00\n");
        write(&paths.card_boot_log, "0.90 BaseOS boot time: 0.90 s\n");
        write(&paths.tmp_boot_log, "0.30 rcS early\n");
        let files = capture_with(
            &paths,
            1024 * 1024,
            4 * 1024 * 1024,
            Some(b"[    0.000000] Booting Linux\n".to_vec()),
        );
        let mut names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec![
                "baseos/baseos-boot.log",
                "baseos/baseos-boot.tmp.log",
                "baseos/baseos-release.txt",
                "baseos/dmesg.log",
                "baseos/runtime.txt",
            ]
        );
        let find = |wanted: &str| -> String {
            String::from_utf8(
                files
                    .iter()
                    .find(|(name, _)| name == wanted)
                    .unwrap()
                    .1
                    .clone(),
            )
            .unwrap()
        };
        assert_eq!(
            find("baseos/baseos-boot.log"),
            "0.90 BaseOS boot time: 0.90 s\n"
        );
        assert_eq!(find("baseos/dmesg.log"), "[    0.000000] Booting Linux\n");
        let runtime = find("baseos/runtime.txt");
        for wanted in [
            "baseos_version=1.7.2\n",
            "baseos_target=rg34xx\n",
            "boot_id=1234-abcd\n",
            "boot_frontend_exec=1.47\n",
            "boot_clock_handoff=1.47 0.780 1.240 2.020\n",
            "dmesg_captured=true\n",
        ] {
            assert!(
                runtime.contains(wanted),
                "missing {wanted:?} in:\n{runtime}"
            );
        }
    }

    #[test]
    fn missing_baseos_markers_are_reported_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let paths = fixture(dir.path());
        write(
            &paths.release,
            "BASEOS_VERSION=1.7.2\nBASEOS_TARGET=rg34xx\n",
        );
        let files = capture_with(&paths, 1024 * 1024, 4 * 1024 * 1024, None);
        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            vec!["baseos/runtime.txt", "baseos/baseos-release.txt"]
        );
        let runtime = String::from_utf8(files[0].1.clone()).unwrap();
        assert!(runtime.contains("boot_frontend_exec=unavailable"));
        assert!(runtime.contains("boot_clock_handoff=unavailable"));
        assert!(runtime.contains("dmesg_captured=false"));
    }

    #[test]
    fn oversized_evidence_is_skipped_within_the_export_budget() {
        let dir = tempfile::tempdir().unwrap();
        let paths = fixture(dir.path());
        write(&paths.release, "BASEOS_VERSION=1.7.2\n");
        write(&paths.card_boot_log, &"a".repeat(129));
        let files = capture_with(&paths, 128, 1024, Some(vec![b'x'; 200]));
        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            vec!["baseos/runtime.txt", "baseos/baseos-release.txt"]
        );
        let runtime = String::from_utf8(files[0].1.clone()).unwrap();
        assert!(runtime.contains("dmesg_captured=false"));
    }
}
