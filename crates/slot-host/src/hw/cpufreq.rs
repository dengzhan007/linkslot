//! CPU performance control for the host-mode session.
//!
//! linkSlot leaves the CPU on its shelf Eco policy (roughly 0.8 GHz max) when
//! it hands the display to host mode.  The software 1280x720 desktop renderer
//! needs a little more headroom than Eco but does not need the top 1.5 GHz
//! OPP: while the TV desktop is shown, keep the CPU in the Performance tier
//! (1008-1200 MHz with ondemand/schedutil).  Games follow linkSlot's resolved
//! performance setting (game override > platform default > core default) and
//! can change it from the in-game menu; host mode does not force Max.  The
//! previous hand-held policy is snapshotted and restored on every exit path;
//! the snapshot is persisted by the session next to its state so a stale
//! `linkdock leave` can recover it too.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// H700 policy0 cpufreq sysfs directory.
pub const CPUFREQ_POLICY_DIR: &str = "/sys/devices/system/cpu/cpufreq/policy0";
/// Host desktop tier: lower bound of the Performance range (same as
/// `slot-power`'s `CpuPerformanceMode::Performance`).
pub const HOST_DESKTOP_MIN_KHZ: u32 = 1_008_000;
/// Host desktop tier: upper bound of the Performance range.
pub const HOST_DESKTOP_MAX_KHZ: u32 = 1_200_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuPerfSnapshot {
    pub governor: String,
    pub min_freq: String,
    pub max_freq: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuBoost {
    pub snapshot: CpuPerfSnapshot,
    pub min_khz: u32,
    pub max_khz: u32,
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

    fn align_frequency(target: u32, available: &[u32]) -> u32 {
        let mut best = target;
        let mut best_delta = u32::MAX;
        for &freq in available {
            let delta = freq.abs_diff(target);
            if delta < best_delta || (delta == best_delta && freq < best) {
                best = freq;
                best_delta = delta;
            }
        }
        best
    }

    fn available_frequencies(&self) -> Vec<u32> {
        self.read("scaling_available_frequencies")
            .map(|list| {
                list.split_whitespace()
                    .filter_map(|value| value.parse::<u32>().ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn target_range(&self) -> (u32, u32) {
        let available = self.available_frequencies();
        if available.is_empty() {
            return (HOST_DESKTOP_MIN_KHZ, HOST_DESKTOP_MAX_KHZ);
        }
        // Never select an OPP above the desktop ceiling when a lower one is
        // advertised: if 1200 MHz is missing, cap at the highest OPP <= 1200
        // (e.g. 1008 MHz) instead of rounding up to the 1512 MHz Max OPP.
        let max_khz = available
            .iter()
            .copied()
            .filter(|freq| *freq <= HOST_DESKTOP_MAX_KHZ)
            .max()
            .unwrap_or_else(|| Self::align_frequency(HOST_DESKTOP_MAX_KHZ, &available));
        let min_khz = Self::align_frequency(HOST_DESKTOP_MIN_KHZ, &available).min(max_khz);
        (min_khz, max_khz)
    }

    fn desktop_governor(&self, original: &str) -> String {
        match self.read("scaling_available_governors") {
            Some(list) => {
                for want in ["ondemand", "schedutil"] {
                    if list.split_whitespace().any(|name| name == want) {
                        return want.to_string();
                    }
                }
                original.to_string()
            }
            None => original.to_string(),
        }
    }

    fn write_limits(&self, min: &str, max: &str) -> Result<(), String> {
        // Keep `min <= max` valid at every step: when the new minimum is
        // above the current maximum, raise max first; otherwise lower min
        // first before lowering max.
        let current_max = self
            .read("scaling_max_freq")
            .and_then(|value| value.parse::<u32>().ok());
        let raise_max_first = match (current_max, min.parse::<u32>().ok()) {
            (Some(current_max), Some(new_min)) => new_min > current_max,
            _ => false,
        };
        if raise_max_first {
            self.write("scaling_max_freq", max)
                .and_then(|()| self.write("scaling_min_freq", min))
        } else {
            self.write("scaling_min_freq", min)
                .and_then(|()| self.write("scaling_max_freq", max))
        }
    }

    /// Put the policy into the host desktop Performance tier (1008-1200 MHz,
    /// ondemand/schedutil).  Returns `Ok(None)` when the host has no cpufreq
    /// policy (non-H700 or test host); errors are real write failures after a
    /// partial change, with the snapshot already restored best-effort.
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
        let (min_khz, max_khz) = self.target_range();
        let min = min_khz.to_string();
        let max = max_khz.to_string();
        let new_governor = self.desktop_governor(&snapshot.governor);
        let result = self
            .write("scaling_governor", &new_governor)
            .and_then(|()| self.write_limits(&min, &max));
        match result {
            Ok(()) => Ok(Some(CpuBoost {
                snapshot,
                min_khz,
                max_khz,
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
        if let Err(err) = self.write_limits(&snapshot.min_freq, &snapshot.max_freq) {
            errors.push(err);
        }
        if let Err(err) = self.write("scaling_governor", snapshot.governor.as_str()) {
            errors.push(err);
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
                "408000 792000 1008000 1200000 1512000",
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
    fn boost_uses_desktop_performance_range_and_restore_reverts_it() {
        let dir = fixture();
        let perf = CpuPerf::at(&dir);
        let boost = perf.boost().unwrap().expect("boost applies");
        assert_eq!(boost.min_khz, 1_008_000);
        assert_eq!(boost.max_khz, 1_200_000);
        assert_eq!(boost.governor, "ondemand");
        assert_eq!(
            boost.snapshot,
            CpuPerfSnapshot {
                governor: "ondemand".into(),
                min_freq: "480000".into(),
                max_freq: "792000".into(),
            }
        );
        assert_eq!(read(&dir, "scaling_min_freq"), "1008000");
        assert_eq!(read(&dir, "scaling_max_freq"), "1200000");
        assert_eq!(read(&dir, "scaling_governor"), "ondemand");

        perf.restore(&boost.snapshot).unwrap();
        assert_eq!(read(&dir, "scaling_governor"), "ondemand");
        assert_eq!(read(&dir, "scaling_min_freq"), "480000");
        assert_eq!(read(&dir, "scaling_max_freq"), "792000");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn boost_prefers_schedutil_when_ondemand_is_missing() {
        let dir = fixture();
        fs::write(
            dir.join("scaling_available_governors"),
            "schedutil performance",
        )
        .unwrap();
        let perf = CpuPerf::at(&dir);
        let boost = perf.boost().unwrap().expect("boost applies");
        assert_eq!(boost.governor, "schedutil");
        assert_eq!(read(&dir, "scaling_governor"), "schedutil");
        assert_eq!(read(&dir, "scaling_min_freq"), "1008000");
        assert_eq!(read(&dir, "scaling_max_freq"), "1200000");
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
    fn desktop_range_is_used_without_an_advertised_list() {
        let dir = fixture();
        fs::remove_file(dir.join("scaling_available_frequencies")).unwrap();
        let boost = CpuPerf::at(&dir).boost().unwrap().expect("boost applies");
        assert_eq!(boost.min_khz, 1_008_000);
        assert_eq!(boost.max_khz, 1_200_000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_range_never_rounds_up_to_the_max_opp() {
        let dir = fixture();
        fs::write(
            dir.join("scaling_available_frequencies"),
            "408000 792000 1008000 1512000",
        )
        .unwrap();
        let boost = CpuPerf::at(&dir).boost().unwrap().expect("boost applies");
        assert_eq!(boost.min_khz, 1_008_000);
        assert_eq!(boost.max_khz, 1_008_000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_raises_max_before_raising_min() {
        let dir = fixture();
        fs::write(dir.join("scaling_min_freq"), "1008000").unwrap();
        fs::write(dir.join("scaling_max_freq"), "1200000").unwrap();
        fs::write(dir.join("scaling_governor"), "ondemand").unwrap();
        let perf = CpuPerf::at(&dir);
        let snapshot = CpuPerfSnapshot {
            governor: "performance".into(),
            min_freq: "1512000".into(),
            max_freq: "1512000".into(),
        };
        perf.restore(&snapshot).unwrap();
        assert_eq!(read(&dir, "scaling_min_freq"), "1512000");
        assert_eq!(read(&dir, "scaling_max_freq"), "1512000");
        assert_eq!(read(&dir, "scaling_governor"), "performance");
        let _ = fs::remove_dir_all(&dir);
    }
}
