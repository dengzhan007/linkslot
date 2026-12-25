use std::fs;
use std::path::{Path, PathBuf};

use slot_model::CpuPerformanceMode;

/// H700 policy0 的 cpufreq sysfs 目录。
pub const CPUFREQ_POLICY: &str = "devices/system/cpu/cpufreq/policy0";
/// PaperPlane H700 Panfrost GPU devfreq sysfs 目录。
pub const PAPERPLANE_GPU_DEVFREQ: &str = "class/devfreq/1800000.gpu";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrequencyPlan {
    pub min_khz: u32,
    pub max_khz: u32,
    pub governor: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuFrequencyPlan {
    pub min_hz: u32,
    pub max_hz: u32,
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

/// PaperPlane H700 Panfrost GPU 目标频点区间（Hz）与 governor 优先顺序。
/// 实机可用频点：420 / 456 / 504 / 552 / 600 / 696 MHz。
/// 仅在 Eco（主菜单静止）使用 simple_ondemand 420–552 MHz 省电降温；
/// 任何游戏档（Balanced/Performance/Max）直接锁定 performance 696 MHz，
/// 避免 H700 主线 Panfrost 游戏中途切频触发 `ccu_helper_wait_for_lock` 告警与掉帧卡音。
pub fn gpu_target_range(mode: CpuPerformanceMode) -> (u32, u32, &'static [&'static str]) {
    match mode {
        CpuPerformanceMode::Eco => (420_000_000, 552_000_000, &["simple_ondemand", "performance"]),
        CpuPerformanceMode::Balanced => {
            (696_000_000, 696_000_000, &["performance", "simple_ondemand"])
        }
        CpuPerformanceMode::Performance => {
            (696_000_000, 696_000_000, &["performance", "simple_ondemand"])
        }
        CpuPerformanceMode::Max => (696_000_000, 696_000_000, &["performance", "simple_ondemand"]),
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

/// 用探测到的 GPU devfreq 合法频点/governor 生成写入计划。
pub fn gpu_plan(
    mode: CpuPerformanceMode,
    available_freqs: &[u32],
    available_governors: &[String],
) -> GpuFrequencyPlan {
    let (lo, hi, preferred) = gpu_target_range(mode);
    let mut min_hz = align_frequency(lo, available_freqs);
    let mut max_hz = align_frequency(hi, available_freqs);
    if max_hz < min_hz {
        let mid = align_frequency((lo + hi) / 2, available_freqs);
        min_hz = mid;
        max_hz = mid;
    }
    let governor = choose_governor(preferred, available_governors)
        .unwrap_or("simple_ondemand")
        .to_string();
    GpuFrequencyPlan {
        min_hz,
        max_hz,
        governor,
    }
}

/// cpufreq 与 PaperPlane GPU devfreq 状态：探测合法频点/governor，写入去重。
pub struct CpuFreq {
    dir: PathBuf,
    gpu_dir: PathBuf,
    freqs: Vec<u32>,
    governors: Vec<String>,
    gpu_freqs: Vec<u32>,
    gpu_governors: Vec<String>,
    paperplane: bool,
    applied: Option<CpuPerformanceMode>,
    gpu_applied: Option<GpuFrequencyPlan>,
}

impl CpuFreq {
    pub fn probe(sysfs: &Path) -> Self {
        Self::probe_with_platform(sysfs, slot_device::paperplane::is_paperplane())
    }

    fn probe_with_platform(sysfs: &Path, paperplane: bool) -> Self {
        let dir = sysfs.join(CPUFREQ_POLICY);
        let gpu_dir = sysfs.join(PAPERPLANE_GPU_DEVFREQ);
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
            gpu_dir,
            freqs,
            governors,
            gpu_freqs: Vec::new(),
            gpu_governors: Vec::new(),
            paperplane,
            applied: None,
            gpu_applied: None,
        }
    }

    fn probe_gpu_if_needed(&mut self) -> bool {
        if !self.gpu_freqs.is_empty() {
            return true;
        }
        let Ok(raw_freqs) = fs::read_to_string(self.gpu_dir.join("available_frequencies")) else {
            return false;
        };
        let freqs: Vec<u32> = raw_freqs
            .split_whitespace()
            .filter_map(|v| v.parse::<u32>().ok())
            .collect();
        if freqs.is_empty() {
            return false;
        }
        let governors = fs::read_to_string(self.gpu_dir.join("available_governors"))
            .map(|s| s.split_whitespace().map(str::to_string).collect())
            .unwrap_or_default();
        self.gpu_freqs = freqs;
        self.gpu_governors = governors;
        true
    }

    fn set_gpu(&mut self, mode: CpuPerformanceMode) {
        if !self.paperplane {
            return;
        }
        // On PaperPlane H700, Panfrost's devfreq node (`1800000.gpu`) appears
        // after `modprobe panfrost`, so probe lazily until it exists.
        if !self.probe_gpu_if_needed() {
            return;
        }
        let gp = gpu_plan(mode, &self.gpu_freqs, &self.gpu_governors);
        if self.gpu_applied.as_ref() == Some(&gp) {
            return;
        }
        let write = |name: &str, value: u32| {
            let _ = fs::write(self.gpu_dir.join(name), format!("{value}\n"));
        };
        let _ = fs::write(self.gpu_dir.join("governor"), format!("{}\n", gp.governor));
        // devfreq uses 0 to mean "uncapped"; only raise max_freq first when an
        // active non-zero cap is below the new min_freq.
        let current_max = fs::read_to_string(self.gpu_dir.join("max_freq"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&v| v > 0)
            .or_else(|| self.gpu_applied.as_ref().map(|old| old.max_hz));
        let raise_max_first = match current_max {
            Some(cur_max) => gp.min_hz > cur_max,
            None => false,
        };
        if raise_max_first {
            write("max_freq", gp.max_hz);
            write("min_freq", gp.min_hz);
        } else {
            write("min_freq", gp.min_hz);
            write("max_freq", gp.max_hz);
        }
        self.gpu_applied = Some(gp);
    }

    pub fn set(&mut self, mode: CpuPerformanceMode) {
        self.set_gpu(mode);
        // PaperPlaneOS uses Mesa Panfrost + KMS/GBM instead of BaseOS's
        // closed-source Mali blob, which adds CPU command-submission overhead.
        // Step each tier up by one on PaperPlane so the shelf stays smooth
        // (Eco -> Balanced 600–1008 MHz), light/medium cores do not peg at
        // 1008 MHz (Balanced -> Performance 1008–1200 MHz), and heavy cores
        // like mGBA / FBNeo run at full clock without ondemand lag
        // (Performance -> Max 1512 MHz).
        let effective = if self.paperplane {
            match mode {
                CpuPerformanceMode::Eco => CpuPerformanceMode::Balanced,
                CpuPerformanceMode::Balanced => CpuPerformanceMode::Performance,
                CpuPerformanceMode::Performance => CpuPerformanceMode::Max,
                CpuPerformanceMode::Max => CpuPerformanceMode::Max,
            }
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
    fn gpu_plans_follow_shelf_and_game_tiers() {
        let freqs = [
            420_000_000,
            456_000_000,
            504_000_000,
            552_000_000,
            600_000_000,
            696_000_000,
        ];
        let govs = governors(&["simple_ondemand", "performance"]);
        assert_eq!(
            gpu_plan(CpuPerformanceMode::Eco, &freqs, &govs),
            GpuFrequencyPlan {
                min_hz: 420_000_000,
                max_hz: 552_000_000,
                governor: "simple_ondemand".to_string(),
            }
        );
        for mode in [
            CpuPerformanceMode::Balanced,
            CpuPerformanceMode::Performance,
            CpuPerformanceMode::Max,
        ] {
            assert_eq!(
                gpu_plan(mode, &freqs, &govs),
                GpuFrequencyPlan {
                    min_hz: 696_000_000,
                    max_hz: 696_000_000,
                    governor: "performance".to_string(),
                }
            );
        }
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
        let mut cpu = CpuFreq::probe_with_platform(dir.path(), false);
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

    #[test]
    fn paperplane_gpu_devfreq_lazy_probe_and_tier_switch() {
        let dir = tempfile::tempdir().unwrap();
        let policy = dir.path().join(CPUFREQ_POLICY);
        fs::create_dir_all(&policy).unwrap();
        fs::write(
            policy.join("scaling_available_frequencies"),
            "480000 600000 1008000 1200000 1512000",
        )
        .unwrap();
        fs::write(
            policy.join("scaling_available_governors"),
            "ondemand performance",
        )
        .unwrap();

        let mut cpu = CpuFreq::probe_with_platform(dir.path(), true);
        // Panfrost not loaded yet: no panic, CPU still applied (Eco -> Balanced).
        cpu.set(CpuPerformanceMode::Eco);
        assert_eq!(
            fs::read_to_string(policy.join("scaling_max_freq")).unwrap(),
            "1008000"
        );

        // Simulate `modprobe panfrost` creating the devfreq sysfs node later.
        let gpu = dir.path().join(PAPERPLANE_GPU_DEVFREQ);
        fs::create_dir_all(&gpu).unwrap();
        fs::write(
            gpu.join("available_frequencies"),
            "420000000 456000000 504000000 552000000 600000000 696000000",
        )
        .unwrap();
        fs::write(
            gpu.join("available_governors"),
            "simple_ondemand performance",
        )
        .unwrap();
        fs::write(gpu.join("max_freq"), "0\n").unwrap();

        cpu.set(CpuPerformanceMode::Eco);
        assert_eq!(
            fs::read_to_string(gpu.join("governor")).unwrap().trim(),
            "simple_ondemand"
        );
        assert_eq!(
            fs::read_to_string(gpu.join("min_freq")).unwrap().trim(),
            "420000000"
        );
        assert_eq!(
            fs::read_to_string(gpu.join("max_freq")).unwrap().trim(),
            "552000000"
        );

        // Dedup: repeated Eco call does not rewrite.
        fs::write(gpu.join("max_freq"), "1\n").unwrap();
        cpu.set(CpuPerformanceMode::Eco);
        assert_eq!(
            fs::read_to_string(gpu.join("max_freq")).unwrap().trim(),
            "1"
        );

        // Balanced in-game: GPU locks at performance 696 MHz, CPU steps up to Performance (1008–1200 MHz).
        cpu.set(CpuPerformanceMode::Balanced);
        assert_eq!(
            fs::read_to_string(gpu.join("governor")).unwrap().trim(),
            "performance"
        );
        assert_eq!(
            fs::read_to_string(gpu.join("min_freq")).unwrap().trim(),
            "696000000"
        );
        assert_eq!(
            fs::read_to_string(gpu.join("max_freq")).unwrap().trim(),
            "696000000"
        );
        assert_eq!(
            fs::read_to_string(policy.join("scaling_min_freq")).unwrap(),
            "1008000"
        );
        assert_eq!(
            fs::read_to_string(policy.join("scaling_max_freq")).unwrap(),
            "1200000"
        );

        // Dedup across Balanced -> Performance -> Max: GPU plan is identical so no sysfs rewrite.
        fs::write(gpu.join("max_freq"), "1\n").unwrap();
        cpu.set(CpuPerformanceMode::Performance);
        assert_eq!(
            fs::read_to_string(gpu.join("max_freq")).unwrap().trim(),
            "1"
        );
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
