//! Control channel between the tiny `slot-quickboot` helper and linkSlot.
//!
//! The helper owns fb0 until our first successful KMS swap.  After that swap
//! succeeds we publish `committed`; explicit startup failures publish
//! `failed`.  The control files live on `/run` tmpfs and every operation is
//! best-effort: a missing/old/corrupt helper must never affect boot success.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const PROTOCOL: &str = "1";

#[derive(Debug, Clone)]
pub struct QuickBoot {
    dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub fields: Vec<(String, String)>,
}

impl Report {
    pub fn parse(text: &str) -> Option<Self> {
        let fields: Vec<_> = text
            .lines()
            .next()?
            .split_whitespace()
            .filter_map(|field| field.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        if fields
            .iter()
            .any(|(key, value)| key == "v" && value == PROTOCOL)
        {
            Some(Report { fields })
        } else {
            None
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

impl QuickBoot {
    /// Only an already-created absolute tmpfs control directory counts.
    /// Never create directories from linkSlot on the boot critical path.
    pub fn at(dir: &Path) -> Option<Self> {
        (dir.is_absolute() && dir.is_dir()).then(|| Self {
            dir: dir.to_path_buf(),
        })
    }

    pub fn from_env() -> Option<Self> {
        let dir = std::env::var_os("SLOT_QUICKBOOT_DIR").map(PathBuf::from)?;
        Self::at(&dir)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn read(&self, name: &str) -> Option<Report> {
        Report::parse(&fs::read_to_string(self.dir.join(name)).ok()?)
    }

    pub fn ready(&self) -> Option<Report> {
        self.read("ready")
    }

    pub fn exit(&self) -> Option<Report> {
        self.read("exit")
    }

    /// Publish the first successful present.  `ui=1` means the complete
    /// bookshelf was drawn; a Fast-Resume game frame uses `ui=0`.
    pub fn commit_first_present(&self, ui: bool) -> io::Result<String> {
        let uptime = proc_uptime().unwrap_or(0.0);
        let text = format!(
            "v={PROTOCOL} pid={} uptime={uptime:.3} ui={}\n",
            std::process::id(),
            u8::from(ui)
        );
        write_atomic(&self.dir, "committed", &text)?;

        let mut note = match self.ready() {
            Some(ready) => {
                let first = ready.get("uptime").unwrap_or("?");
                let ms = ready.get("first_present_ms").unwrap_or("?");
                let started = ready.get("started_uptime").unwrap_or("?");
                format!(
                    "first_present_uptime={first}s first_present_ms={ms} started_uptime={started}s"
                )
            }
            None => "ready=missing".to_string(),
        };
        note.push_str(&format!(
            " committed_uptime={uptime:.3}s ui={} helper_exit={}",
            u8::from(ui),
            self.exit()
                .and_then(|report| report.get("reason").map(str::to_string))
                .unwrap_or_else(|| "pending".to_string())
        ));
        Ok(note)
    }
}

fn proc_uptime() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let text = fs::read_to_string("/proc/uptime").ok()?;
        return text.split_whitespace().next()?.parse::<f64>().ok();
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn write_atomic(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let path = dir.join(name);
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    fs::write(&tmp, text.as_bytes())?;
    let _ = fs::remove_file(&path);
    fs::rename(&tmp, &path)
}

fn short_reason(reason: &str) -> String {
    reason
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(160)
        .collect::<String>()
        .trim()
        .replace(' ', "_")
}

/// Called by `fatal()` before linkSlot exits so the helper releases fb0 and
/// PaperPlane's failure screen can replace the splash immediately.
pub fn notify_failed(reason: &str) {
    let Some(dir) = std::env::var_os("SLOT_QUICKBOOT_DIR").map(PathBuf::from) else {
        return;
    };
    if !dir.is_absolute() || !dir.is_dir() {
        return;
    }
    let reason = short_reason(reason);
    let uptime = proc_uptime().unwrap_or(0.0);
    let text = format!("v={PROTOCOL} reason={reason} uptime={uptime:.3}\n");
    let _ = write_atomic(&dir, "failed", &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_requires_protocol_one_and_reads_fields() {
        let report = Report::parse("v=1 pid=42 uptime=0.913 first_present_ms=27.5\n").unwrap();
        assert_eq!(report.get("v"), Some("1"));
        assert_eq!(report.get("pid"), Some("42"));
        assert_eq!(report.get("first_present_ms"), Some("27.5"));
        assert!(Report::parse("v=2 pid=42\n").is_none());
        assert!(Report::parse("pid=42\n").is_none());
    }

    #[test]
    fn commit_publishes_success_and_reads_helper_report() {
        let dir = tempfile::tempdir().unwrap();
        let qb = QuickBoot::at(dir.path()).unwrap();
        fs::write(
            dir.path().join("ready"),
            "v=1 pid=7 uptime=0.845 first_present_ms=19.2 started_uptime=0.826\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("exit"),
            "v=1 reason=committed uptime=1.900\n",
        )
        .unwrap();
        let note = qb.commit_first_present(true).unwrap();
        assert!(note.contains("first_present_uptime=0.845s"), "{note}");
        assert!(note.contains("first_present_ms=19.2"), "{note}");
        assert!(note.contains("ui=1"), "{note}");
        assert!(note.contains("helper_exit=committed"), "{note}");
        let committed = fs::read_to_string(dir.path().join("committed")).unwrap();
        let report = Report::parse(&committed).unwrap();
        assert_eq!(report.get("v"), Some("1"));
        let own_pid = std::process::id().to_string();
        assert_eq!(report.get("pid"), Some(own_pid.as_str()));
        assert_eq!(report.get("ui"), Some("1"));
    }

    #[test]
    fn missing_or_late_helper_is_only_diagnostic_and_fast_resume_sets_ui_zero() {
        let dir = tempfile::tempdir().unwrap();
        let qb = QuickBoot::at(dir.path()).unwrap();
        let note = qb.commit_first_present(false).unwrap();
        assert!(note.contains("ready=missing"), "{note}");
        assert!(note.contains("ui=0"), "{note}");
        assert!(note.contains("helper_exit=pending"), "{note}");
        fs::write(dir.path().join("exit"), "v=1 reason=late uptime=1.3\n").unwrap();
        let note = qb.commit_first_present(false).unwrap();
        assert!(note.contains("helper_exit=late"), "{note}");
    }

    #[test]
    fn relative_or_missing_control_dirs_are_not_created() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        assert!(QuickBoot::at(&missing).is_none());
        assert!(!missing.exists());
        assert!(QuickBoot::at(Path::new("relative/quickboot")).is_none());
    }

    #[test]
    fn failure_reason_is_single_line_ascii_field_safe() {
        assert_eq!(short_reason("swap: bad\nframe"), "swap:_bad_frame");
        assert_eq!(short_reason("compositor failed"), "compositor_failed");
        assert!(short_reason(&"x".repeat(500)).len() <= 160);
    }
}
