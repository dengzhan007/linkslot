use std::collections::BTreeMap;
use std::path::Path;

use slot_model::Platform;

use crate::{atomic::atomic_write, ini, performance::game_key};

/// 单游戏云存档同步卡选择（`linkSlot/Config/sync_mod.txt`，扁平 `key=value`）。
///
/// 值为 `"cloud"` 表示内置云存档，否则为对应同步 mod 的 `mod_id`。
pub const SYNC_MOD_FILE: &str = "linkSlot/Config/sync_mod.txt";

/// 内置云存档的显式标记值。
pub const SYNC_MOD_CLOUD: &str = "cloud";

/// 生成单游戏查询键（与 `dpad_guard` / `performance` 一致）。
pub fn sync_mod_game_key(platform: Platform, stem: &str) -> String {
    game_key(platform, stem)
}

/// 一次性读取全卡单游戏同步卡覆盖映射，供货架 60fps 滚动零 I/O 查询。
pub fn read_sync_mod_overrides(root: &Path) -> BTreeMap<String, String> {
    let path = root.join(SYNC_MOD_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

/// 写入或清除单游戏的同步卡选择。`Some("cloud")` 表示内置云存档，`Some(mod_id)` 表示指定 mod，`None` 删除覆盖。
pub fn set_sync_mod_game_override(
    root: &Path,
    platform: Platform,
    stem: &str,
    value: Option<&str>,
) -> std::io::Result<()> {
    let path = root.join(SYNC_MOD_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let out = ini::set(&text, &game_key(platform, stem), value)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{SYNC_MOD_FILE} {e}")))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_game_sync_mod_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        set_sync_mod_game_override(root, Platform::Gba, "Pokemon", Some("gbastation")).unwrap();
        set_sync_mod_game_override(root, Platform::Fc, "Contra", Some(SYNC_MOD_CLOUD)).unwrap();

        let map = read_sync_mod_overrides(root);
        assert_eq!(
            map.get(&sync_mod_game_key(Platform::Gba, "Pokemon")).map(String::as_str),
            Some("gbastation")
        );
        assert_eq!(
            map.get(&sync_mod_game_key(Platform::Fc, "Contra")).map(String::as_str),
            Some(SYNC_MOD_CLOUD)
        );

        set_sync_mod_game_override(root, Platform::Gba, "Pokemon", None).unwrap();
        let map2 = read_sync_mod_overrides(root);
        assert!(!map2.contains_key(&sync_mod_game_key(Platform::Gba, "Pokemon")));
        assert_eq!(
            map2.get(&sync_mod_game_key(Platform::Fc, "Contra")).map(String::as_str),
            Some(SYNC_MOD_CLOUD)
        );
    }
}
