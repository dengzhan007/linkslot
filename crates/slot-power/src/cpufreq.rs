use std::fs;
use std::path::{Path, PathBuf};

use slot_model::CpuPerformanceMode;

/// H700 policy0 的 cpufreq sysfs 目录。
pub const CPUFREQ_POLICY: &str = "devices/system/cpu/cpufreq/policy0";
const PAPERPLANE_GPU_GOVERNOR: &str = "class/devfreq/1800000.gpu/governor";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrequencyPlan {
    pub min_khz: u32,
    pub max_khz: u32,
    pub governor: String,
}

/// 档位的目标区间与 governor 优先顺序。
pub fn target_range(mode: CpuPerformanceMode) -> (u32, u32, &'static [&'static str]) {
    match mode {
        CpuPerformanceMode::Eco => (480_000, 792_000, &["ondemand", "schedutil"]),
        CpuPerformanceMode::Balanced => (600_000, 1_008_000, &["ondemand", "schedutil"]),
        CpuPerformanceMode::Performance => (1_008_000, 1_200_000, &["ondemand", "schedutil"]),
        CpuPerformanceMode::Max => (1_512_000, 1_512_000, &["performance"]),
    }
}

/// 就近对齐到内核合法频点；平局取较低值（对 min 更保守）。
pub fn align_frequency(target: u32, available: &[u32]) -> u32 {
    if available.is_empty() {
        return target;
    }
    let mut best = available[0];
    let mut best_delta = best.abs_diff(target);
    for &freq in &available[1..] {
        let delta = freq.abs_diff(target);
        if delta < best_delta || (delta == best_delta && freq < best) {
            best = freq;
            best_delta = delta;
        }
    }
    best
}

/// 选择内核支持的 governor：按档位优先顺序取第一个存在的；都没有则沿用第一个可用项。
pub fn choose_governor<'a>(preferred: &[&str], available: &'a [String]) -> Option<&'a str> {
    for want in preferred {
        if let Some(found) = available.iter().find(|g| g.as_str() == *want) {
            return Some(found.as_str());
        }
    }
    available.first().map(String::as_str)
}

/// 用启动时读到的合法频点/governor 生成实际写入计划。
pub fn plan(
    mode: CpuPerformanceMode,
    available_freqs: &[u32],
    available_governors: &[String],
) -> FrequencyPlan {
    let (lo, hi, preferred) = target_range(mode);
    let mut min_khz = align_frequency(lo, available_freqs);
    let mut max_khz = align_frequency(hi, available_freqs);
    if max_khz < min_khz {
        let mid = align_frequency((lo + hi) / 2, available_freqs);
        min_khz = mid;
        max_khz = mid;
    }
    let governor = choose_governor(preferred, available_governors)
        .unwrap_or("ondemand")
        .to_string();
    FrequencyPlan {
        min_khz,
        max_khz,
        governor,
    }
}

/// cpufreq 状态：启动时探测一次合法频点/governor，写入去重。
pub struct CpuFreq {
    dir: PathBuf,
    gpu_gov: PathBuf,
    freqs: Vec<u32>,
    governors: Vec<String>,
    paperplane: bool,
    gpu_boosted: bool,
    applied: Option<CpuPerformanceMode>,
}

impl CpuFreq {
    pub fn probe(sysfs: &Path) -> Self {
        let dir = sysfs.join(CPUFREQ_POLICY);
        let gpu_gov = sysfs.join(PAPERPLANE_GPU_GOVERNOR);
        let freqs = fs::read_to_string(dir.join("scaling_available_frequencies"))
            .map(|s| {
                s.split_whitespace()
                    .filter_map(|v| v.parse::<u32>().ok())
                    .collect()
            })
            .unwrap_or_default();
        let governors = fs::read_to_string(dir.join("scaling_available_governors"))
            .map(|s| s.split_whitespace().map(str::to_string).collect())
            .unwrap_or_default();
        CpuFreq {
            dir,
            gpu_gov,
            freqs,
            governors,
            paperplane: slot_device::paperplane::is_paperplane(),
            gpu_boosted: false,
            applied: None,
        }
    }

    pub fn set(&mut self, mode: CpuPerformanceMode) {
        // On PaperPlane H700, Panfrost's devfreq device (`1800000.gpu`) appears
        // after `modprobe panfrost` and defaults to `simple_ondemand` (420 MHz
        // floor). Switch it to `performance` (696 MHz) once available so active
        // GPU frames finish well before vblank (runtime PM still suspends the
        // GPU when idle).
        if self.paperplane && !self.gpu_boosted && fs::write(&self.gpu_gov, "performance\n").is_ok()
        {
            self.gpu_boosted = true;
        }
        // PaperPlaneOS uses Mesa Panfrost instead of the closed-source Mali
        // blob; capping the shelf or light cores at Eco (792 MHz) starves
        // Panfrost command submission and drops shelf animation frames.
        // Raise the floor to Balanced (600–1008 MHz ondemand) on PaperPlane.
        let effective = if self.paperplane && mode == CpuPerformanceMode::Eco {
            CpuPerformanceMode::Balanced
        } else {
            mode
        };
        if self.applied == Some(effective) {
            return;
        }
        let fp = plan(effective, &self.freqs, &self.governors);
        let write = |name: &str, value: u32| {
            let _ = fs::write(self.dir.join(name), value.to_string());
        };
        // governor 先落；随后按升/降频顺序写上下限，避免 min > max 时内核返回 EINVAL。
        let _ = fs::write(self.dir.join("scaling_governor"), &fp.governor);
        // 读取当前内核 scaling_max_freq，判断写入顺序：
        // 若新下限 > 当前上限，必须先抬上限再抬下限；否则先降下限再改上限，
        // 避免首次调用（如开机默认 min=1008MHz 降到 Eco max=792MHz）触发 EINVAL。
        let current_max = fs::read_to_string(self.dir.join("scaling_max_freq"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .or_else(|| {
                self.applied
                    .map(|old| plan(old, &self.freqs, &self.governors).max_khz)
            });
        let raise_max_first = match current_max {
            Some(cur_max) => fp.min_khz > cur_max,
            None => false,
        };
        if raise_max_first {
            write("scaling_max_freq", fp.max_khz);
            write("scaling_min_freq", fp.min_khz);
        } else {
            write("scaling_min_freq", fp.min_khz);
            write("scaling_max_freq", fp.max_khz);
        }
        self.applied = Some(effective);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn governors(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn align_to_nearest_available_frequency() {
        let available = [400_000, 600_000, 816_000, 1_008_000, 1_200_000, 1_512_000];
        assert_eq!(align_frequency(480_000, &available), 400_000);
        assert_eq!(align_frequency(792_000, &available), 816_000);
        assert_eq!(align_frequency(1_512_000, &available), 1_512_000);
        assert_eq!(align_frequency(500_000, &[]), 500_000);
    }

    #[test]
    fn plans_follow_mode_targets() {
        let freqs = [400_000, 600_000, 816_000, 1_008_000, 1_200_000, 1_512_000];
        let govs = governors(&["ondemand", "schedutil", "performance"]);
        assert_eq!(
            plan(CpuPerformanceMode::Eco, &freqs, &govs),
            FrequencyPlan {
                min_khz: 400_000,
                max_khz: 816_000,
                governor: "ondemand".to_string()
            }
        );
        assert_eq!(
            plan(CpuPerformanceMode::Max, &freqs, &govs),
            FrequencyPlan {
                min_khz: 1_512_000,
                max_khz: 1_512_000,
                governor: "performance".to_string()
            }
        );
    }

    #[test]
    fn governor_fallback() {
        let govs = governors(&["schedutil", "performance"]);
        assert_eq!(
            choose_governor(&["ondemand", "schedutil"], &govs),
            Some("schedutil")
        );
        assert_eq!(choose_governor(&["ondemand"], &govs), Some("schedutil"));
        assert_eq!(choose_governor(&["ondemand"], &[]), None);
    }

    #[test]
    fn write_order_and_dedup() {
        let dir = tempfile::tempdir().unwrap();
        let policy = dir.path().join(CPUFREQ_POLICY);
        fs::create_dir_all(&policy).unwrap();
        fs::write(
            policy.join("scaling_available_frequencies"),
            "600000 1008000 1512000",
        )
        .unwrap();
        fs::write(
            policy.join("scaling_available_governors"),
            "ondemand schedutil performance",
        )
        .unwrap();
        let mut cpu = CpuFreq::probe(dir.path());
        cpu.set(CpuPerformanceMode::Balanced);
        // 去重：改文件内容后重复设置不应被覆盖。
        fs::write(policy.join("scaling_max_freq"), "1").unwrap();
        cpu.set(CpuPerformanceMode::Balanced);
        assert_eq!(
            fs::read_to_string(policy.join("scaling_max_freq")).unwrap(),
            "1"
        );
        cpu.set(CpuPerformanceMode::Max);
        assert_eq!(
            fs::read_to_string(policy.join("scaling_governor")).unwrap(),
            "performance"
        );
        assert_eq!(
            fs::read_to_string(policy.join("scaling_min_freq")).unwrap(),
            "1512000"
        );
    }
}
