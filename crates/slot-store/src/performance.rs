use std::collections::BTreeMap;
use std::path::Path;

use slot_model::{default_performance_for, CpuPerformanceMode, MachineId, Platform};

use crate::{atomic::atomic_write, ini, SlotState};

/// 单游戏性能覆盖（`linkSlot/Config/performance.txt`，扁平 `key=value`）。
pub const PERFORMANCE_FILE: &str = "linkSlot/Config/performance.txt";

/// 单游戏覆盖的键：`<platform_key>/<rom_stem>`，如 `gba/Golden_Sun`。
pub fn game_key(platform: Platform, stem: &str) -> String {
    format!("{}/{}", platform.dir_name().to_ascii_lowercase(), stem)
}

/// 读取单游戏覆盖。返回 None 表示未设置（跟随平台）。
pub fn game_override(root: &Path, platform: Platform, stem: &str) -> Option<CpuPerformanceMode> {
    ini::value(root, PERFORMANCE_FILE, &game_key(platform, stem))
        .and_then(|v| CpuPerformanceMode::parse(&v))
}

/// 写/删单游戏覆盖。`Some(mode)` 写入，`None` 删除该行（恢复「跟随平台」）。
pub fn set_game_override(
    root: &Path,
    platform: Platform,
    stem: &str,
    mode: Option<CpuPerformanceMode>,
) -> std::io::Result<()> {
    let path = root.join(PERFORMANCE_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let out = ini::set(
        &text,
        &game_key(platform, stem),
        mode.map(CpuPerformanceMode::as_str),
    )
    .map_err(|e| std::io::Error::new(e.kind(), format!("{PERFORMANCE_FILE} {e}")))?;
    if out.is_empty() {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    atomic_write(&path, out.as_bytes())
}

/// 平台自定义默认写成稀疏 CSV：`gba:balanced,sfc:performance`。
pub fn perf_csv(table: &BTreeMap<MachineId, CpuPerformanceMode>) -> String {
    table
        .iter()
        .map(|(id, mode)| format!("{}:{}", id.0.to_ascii_lowercase(), mode.as_str()))
        .collect::<Vec<_>>()
        .join(",")
}

/// 解析平台 CSV；未知机种或非法档位整项跳过。
pub fn parse_perf_csv(value: &str) -> BTreeMap<MachineId, CpuPerformanceMode> {
    let mut table = BTreeMap::new();
    for item in value.split(',').filter(|s| !s.is_empty()) {
        let Some((dir, raw)) = item.split_once(':') else {
            continue;
        };
        let Some(machine) = slot_model::MACHINES
            .iter()
            .find(|m| m.dir.eq_ignore_ascii_case(dir))
        else {
            continue;
        };
        if let Some(mode) = CpuPerformanceMode::parse(raw) {
            table.insert(machine.id, mode);
        }
    }
    table
}

/// 三层优先级解析（纯函数，便于测试与热切换复用）：
/// 单游戏覆盖 > 平台自定义默认 > 按平台+核心的内置默认。
pub fn resolve_performance(
    platform: Platform,
    core_id: &str,
    platform_map: &BTreeMap<MachineId, CpuPerformanceMode>,
    game: Option<CpuPerformanceMode>,
) -> CpuPerformanceMode {
    game.or_else(|| {
        platform_map
            .iter()
            .find(|(id, _)| **id == platform.machine().id)
            .map(|(_, mode)| *mode)
    })
    .unwrap_or_else(|| default_performance_for(platform, core_id))
}

/// 从卡上状态 + 当前核心解析某游戏的生效档位。
pub fn effective_performance(
    root: &Path,
    state: &SlotState,
    platform: Platform,
    core_id: &str,
    stem: &str,
) -> CpuPerformanceMode {
    resolve_performance(
        platform,
        core_id,
        &state.perf_platform,
        game_override(root, platform, stem),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(entries: &[(&str, CpuPerformanceMode)]) -> BTreeMap<MachineId, CpuPerformanceMode> {
        entries
            .iter()
            .map(|(k, v)| (MachineId(Box::leak(k.to_string().into_boxed_str())), *v))
            .collect()
    }

    #[test]
    fn priority_game_over_platform_over_builtin() {
        use CpuPerformanceMode::*;
        // GBA + mgba 内置 = Performance；平台改成 Eco；单游戏再覆盖为 Max。
        let platform = map(&[("GBA", Eco)]);
        assert_eq!(
            resolve_performance(Platform::Gba, "mgba", &platform, None),
            Eco
        );
        assert_eq!(
            resolve_performance(Platform::Gba, "mgba", &platform, Some(Max)),
            Max
        );
        // 没有平台与单游戏设置时回退内置。
        assert_eq!(
            resolve_performance(Platform::Gba, "mgba", &BTreeMap::new(), None),
            Performance
        );
    }

    #[test]
    fn gba_core_switch_changes_builtin_default() {
        let builtin = BTreeMap::new();
        assert_eq!(
            resolve_performance(Platform::Gba, "mgba", &builtin, None),
            CpuPerformanceMode::Performance
        );
        assert_eq!(
            resolve_performance(Platform::Gba, "gpsp", &builtin, None),
            CpuPerformanceMode::Balanced
        );
        // 平台显式锁定后，切换核心不再改变档位。
        let locked = map(&[("GBA", CpuPerformanceMode::Eco)]);
        assert_eq!(
            resolve_performance(Platform::Gba, "mgba", &locked, None),
            CpuPerformanceMode::Eco
        );
        assert_eq!(
            resolve_performance(Platform::Gba, "gpsp", &locked, None),
            CpuPerformanceMode::Eco
        );
    }

    #[test]
    fn csv_roundtrip_and_bad_entries() {
        let table = map(&[
            ("GBA", CpuPerformanceMode::Balanced),
            ("SFC", CpuPerformanceMode::Performance),
        ]);
        let csv = perf_csv(&table);
        assert_eq!(csv, "gba:balanced,sfc:performance");
        assert_eq!(parse_perf_csv(&csv), table);
        let messy = parse_perf_csv("gba:max,nope:eco,sfc:bogus,gba:eco");
        assert_eq!(messy, map(&[("GBA", CpuPerformanceMode::Eco)]));
    }

    #[test]
    fn game_override_file_roundtrip_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        set_game_override(root, Platform::Gba, "Golden_Sun", Some(CpuPerformanceMode::Max))
            .unwrap();
        assert_eq!(
            game_override(root, Platform::Gba, "Golden_Sun"),
            Some(CpuPerformanceMode::Max)
        );
        assert_eq!(
            game_override(root, Platform::Gba, "Emerald"),
            None
        );
        // 恢复「跟随平台」删除该行；文件无内容时一并删除。
        set_game_override(root, Platform::Gba, "Golden_Sun", None).unwrap();
        assert_eq!(game_override(root, Platform::Gba, "Golden_Sun"), None);
        assert!(!root.join(PERFORMANCE_FILE).exists());
    }
}
