//! Capability probe for the LinkSave engine installed on this card.
//!
//! Every cloud call passes `--profile linkslot --data-dir linkSlot`.  LinkSave
//! 0.0.3 understands both; the older 0.0.2 engine rejects unknown arguments, so
//! the UI should say what to do instead of surfacing a bare `未知参数`.  The
//! engine is asked once per process (`version --json`) and the answer is cached.
//!
//! A binary that cannot be found or run yields `None` on purpose: the real sync
//! then reports its own error, which is more useful than a guess.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Deserialize;

use crate::web::util::run_with_timeout;

/// How long one capability probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// The subset of `linksave version --json` this frontend needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caps {
    pub version: String,
    pub protocol: u32,
    pub features: Vec<String>,
}

impl Caps {
    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|item| item == feature)
    }

    /// True for engines that understand this card's `--profile`/`--data-dir`.
    pub fn modern(&self) -> bool {
        self.has("profile") && self.has("data-dir")
    }
}

#[derive(Deserialize)]
struct VersionLine {
    #[serde(default)]
    version: String,
    #[serde(default)]
    protocol: u32,
    #[serde(default)]
    features: Vec<String>,
}

/// Probe state for one card root; `None` means "probed, no usable answer".
type CapState = Option<Caps>;

fn cache() -> &'static Mutex<HashMap<PathBuf, CapState>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CapState>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `version --json` of this card's engine, cached per root for the process.
pub fn caps(root: &Path) -> Option<Caps> {
    if let Ok(map) = cache().lock() {
        if let Some(hit) = map.get(root) {
            return hit.clone();
        }
    }
    let probed = probe(root);
    if let Ok(mut map) = cache().lock() {
        map.insert(root.to_path_buf(), probed.clone());
    }
    probed
}

/// Warm the capability cache off the render thread (boot, or the moment the
/// sync picker opens).  Idempotent and never blocks on a slow engine twice.
pub fn warm(root: &Path) {
    let _ = caps(root);
}

/// Version gate that never blocks: only a *cached* verdict can fail the run.
///
/// The sync itself starts on the render thread, so it must not spend up to two
/// seconds probing.  [`warm`] fills the cache earlier; an uncached card falls
/// through to the engine, whose own error is still more useful than a guess.
pub fn incompatible_cached(root: &Path) -> Option<String> {
    let caps = cache().lock().ok()?.get(root)?.clone()?;
    incompatible_note(&caps)
}

/// The message shown when the card still has an engine from before the split.
pub fn incompatible(root: &Path) -> Option<String> {
    incompatible_note(&caps(root)?)
}

fn incompatible_note(caps: &Caps) -> Option<String> {
    if caps.modern() {
        return None;
    }
    let version = if caps.version.is_empty() {
        "未知版本".to_string()
    } else {
        format!("版本 {}", caps.version)
    };
    Some(format!(
        "同步引擎过旧（{version}）：本版需要 LinkSave ≥ 0.0.3，请重装整包后再同步"
    ))
}

fn probe(root: &Path) -> Option<Caps> {
    // The desktop build also probes the engine beside the frontend; on the
    // device only the card's own binaries exist, so the binding is unmutated.
    #[allow(unused_mut)]
    let mut candidates: Vec<PathBuf> = binaries(root);
    #[cfg(not(feature = "device"))]
    if let Some(cli) = crate::sync_job::host_cli() {
        candidates.push(cli);
    }
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        for mut command in commands(&path) {
            command.arg("version").arg("--json");
            let Ok(output) = run_with_timeout(command, PROBE_TIMEOUT) else {
                continue;
            };
            if output.timed_out {
                continue;
            }
            if let Some(caps) = parse(&output.stdout) {
                return Some(caps);
            }
        }
    }
    None
}

fn binaries(root: &Path) -> Vec<PathBuf> {
    let dir = root.join("System/linkSlot/bin");
    vec![dir.join("linksave"), dir.join("linkslot_sync")]
}

/// Ways to run a card binary: directly, through the aarch64 loader (FAT32 cards
/// have no executable bit) and through `/bin/sh` (test fixtures are scripts).
fn commands(path: &Path) -> Vec<Command> {
    // On a non-Unix host (the desktop build under test) only the direct spawn
    // exists, so the binding is legitimately left unmutated there.
    #[allow(unused_mut)]
    let mut all = vec![Command::new(path)];
    #[cfg(all(unix, target_arch = "aarch64"))]
    {
        let mut loader = Command::new("/lib/ld-linux-aarch64.so.1");
        loader.arg(path);
        all.push(loader);
    }
    #[cfg(unix)]
    {
        let mut shell = Command::new("/bin/sh");
        shell.arg(path);
        all.push(shell);
    }
    all
}

fn parse(stdout: &str) -> Option<Caps> {
    let line = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with('{'))?;
    let value: VersionLine = serde_json::from_str(line).ok()?;
    if value.protocol == 0 {
        return None;
    }
    Some(Caps {
        version: value.version,
        protocol: value.protocol,
        features: value.features,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_line_reports_profile_support() {
        let caps = parse(
            r#"{"schema":"linksave/v1","protocol":1,"event":"result","action":"version","ok":true,"result":"ok","error":"none","version":"0.0.3","features":["sync","profile","data-dir"]}"#,
        )
        .expect("parsed");
        assert_eq!(caps.version, "0.0.3");
        assert_eq!(caps.protocol, 1);
        assert!(caps.modern());
    }

    #[test]
    fn the_pre_split_engine_is_reported_as_too_old() {
        let caps = parse(
            r#"{"action":"version","protocol":1,"version":"0.0.2","features":["sync","status","resolve"]}"#,
        )
        .expect("parsed");
        assert!(!caps.modern());
    }

    #[test]
    fn a_missing_or_broken_answer_is_not_a_verdict() {
        assert!(parse("").is_none());
        assert!(parse("linksave 0.0.3").is_none());
        assert!(parse(r#"{"protocol":0}"#).is_none());
    }
}
