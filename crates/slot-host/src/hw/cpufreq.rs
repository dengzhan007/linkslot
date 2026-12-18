//! CPU performance control for the host-mode session.
//!
//! linkSlot leaves the CPU on its shelf Eco policy (roughly 0.8 GHz max) when
//! it hands the display to linkdock.  The software 1280x720 renderer needs
//! more headroom, so linkdock raises the policy to its highest available
//! frequency for the duration of host mode and restores the original values
//! on every exit path.  The snapshot is meant to be persisted by the session
//! next to its state so a stale `linkdock leave` can recover it too.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// H700 policy0 cpufreq sysfs directory.
pub const CPUFREQ_POLICY_DIR: &str = "/sys/devices/system/cpu/cpufreq/policy0";
/// H700 maximum CPU frequency when the driver does not advertise a list.
pub const FALLBACK_MAX_KHZ: u32 = 1_512_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuPerfSnapshot {
    pub governor: String,
    pub min_freq: String,
    pub max_freq: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuBoost {
    pub snapshot: CpuPerfSnapshot,
    pub target_khz: u32,
    pub governor: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuPerf {
    dir: PathBuf,
}

impl CpuPerf {
    pub fn system() -> Self {
        Self::at(PathBuf::from(CPUFREQ_POLICY_DIR))
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        CpuPerf { dir: dir.into() }
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.dir.join(name))
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    fn write(&self, name: &str, value: &str) -> Result<(), String> {
        let path = self.dir.join(name);
        fs::write(&path, value).map_err(|err| format!("write {}={value}: {err}", path.display()))
    }

    fn target_khz(&self) -> u32 {
        let advertised = self.read("scaling_available_frequencies").and_then(|list| {
            list.split_whitespace()
                .filter_map(|value| value.parse::<u32>().ok())
                .max()
        });
        advertised
            .or_else(|| {
                self.read("cpuinfo_max_freq")
                    .and_then(|value| value.parse::<u32>().ok())
            })
            .unwrap_or(FALLBACK_MAX_KHZ)
    }

    fn boost_governor(&self, original: &str) -> String {
        match self.read("scaling_available_governors") {
            Some(list) if list.split_whitespace().any(|name| name == "performance") => {
                "performance".to_string()
            }
            Some(_) => original.to_string(),
            None => "performance".to_string(),
        }
    }

    /// Raise the policy to its highest available frequency.  Returns `Ok(None)`
    /// when the host has no cpufreq policy (non-H700 or test host); errors are
    /// real write failures after a partial change, with the snapshot already
    /// restored best-effort.
    pub fn boost(&self) -> Result<Option<CpuBoost>, String> {
        let (Some(governor), Some(min_freq), Some(max_freq)) = (
            self.read("scaling_governor"),
            self.read("scaling_min_freq"),
            self.read("scaling_max_freq"),
        ) else {
            return Ok(None);
        };
        let snapshot = CpuPerfSnapshot {
            governor,
            min_freq,
            max_freq,
        };
        let target_khz = self.target_khz();
        let target = target_khz.to_string();
        let new_governor = self.boost_governor(&snapshot.governor);
        let result = self
            .write("scaling_max_freq", &target)
            .and_then(|()| self.write("scaling_min_freq", &target))
            .and_then(|()| self.write("scaling_governor", &new_governor));
        match result {
            Ok(()) => Ok(Some(CpuBoost {
                snapshot,
                target_khz,
                governor: new_governor,
            })),
            Err(err) => {
                let rollback = self.restore(&snapshot);
                Err(match rollback {
                    Ok(()) => err,
                    Err(restore_err) => format!("{err}; rollback failed: {restore_err}"),
                })
            }
        }
    }

    /// Write the saved governor/frequency limits back.  Every field is
    /// attempted even if one write fails; the first error is returned.
    pub fn restore(&self, snapshot: &CpuPerfSnapshot) -> Result<(), String> {
        let mut errors = Vec::new();
        // Lower min before max, otherwise a restored max below the boosted
        // min would be rejected by the kernel.  Governor comes last.
        for (name, value) in [
            ("scaling_min_freq", snapshot.min_freq.as_str()),
            ("scaling_max_freq", snapshot.max_freq.as_str()),
            ("scaling_governor", snapshot.governor.as_str()),
        ] {
            if let Err(err) = self.write(name, value) {
                errors.push(err);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn fixture() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "linkdock-cpufreq-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        for (name, value) in [
            ("scaling_governor", "ondemand"),
            ("scaling_min_freq", "480000"),
            ("scaling_max_freq", "792000"),
            (
                "scaling_available_frequencies",
                "408000 792000 1008000 1512000",
            ),
            (
                "scaling_available_governors",
                "ondemand schedutil performance",
            ),
        ] {
            fs::write(dir.join(name), value).unwrap();
        }
        dir
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn boost_uses_max_available_frequency_and_restore_reverts_it() {
        let dir = fixture();
        let perf = CpuPerf::at(&dir);
        let boost = perf.boost().unwrap().expect("boost applies");
        assert_eq!(boost.target_khz, 1_512_000);
        assert_eq!(boost.governor, "performance");
        assert_eq!(
            boost.snapshot,
            CpuPerfSnapshot {
                governor: "ondemand".into(),
                min_freq: "480000".into(),
                max_freq: "792000".into(),
            }
        );
        assert_eq!(read(&dir, "scaling_max_freq"), "1512000");
        assert_eq!(read(&dir, "scaling_min_freq"), "1512000");
        assert_eq!(read(&dir, "scaling_governor"), "performance");

        perf.restore(&boost.snapshot).unwrap();
        assert_eq!(read(&dir, "scaling_governor"), "ondemand");
        assert_eq!(read(&dir, "scaling_min_freq"), "480000");
        assert_eq!(read(&dir, "scaling_max_freq"), "792000");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_performance_governor_frequency_limits_are_still_locked_high() {
        let dir = fixture();
        fs::write(
            dir.join("scaling_available_governors"),
            "ondemand schedutil",
        )
        .unwrap();
        let perf = CpuPerf::at(&dir);
        let boost = perf.boost().unwrap().expect("boost applies");
        assert_eq!(boost.governor, "ondemand");
        assert_eq!(read(&dir, "scaling_governor"), "ondemand");
        assert_eq!(read(&dir, "scaling_min_freq"), "1512000");
        assert_eq!(read(&dir, "scaling_max_freq"), "1512000");
        perf.restore(&boost.snapshot).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_policy_is_reported_as_unavailable_not_an_error() {
        let dir =
            std::env::temp_dir().join(format!("linkdock-cpufreq-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(CpuPerf::at(&dir).boost().unwrap(), None);
    }

    #[test]
    fn fallback_max_frequency_is_used_without_an_advertised_list() {
        let dir = fixture();
        fs::remove_file(dir.join("scaling_available_frequencies")).unwrap();
        fs::write(dir.join("cpuinfo_max_freq"), "1512000").unwrap();
        let boost = CpuPerf::at(&dir).boost().unwrap().expect("boost applies");
        assert_eq!(boost.target_khz, 1_512_000);
        let _ = fs::remove_dir_all(&dir);
    }
}
