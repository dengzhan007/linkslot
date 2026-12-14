use std::path::Path;

use slot_model::Platform;

use crate::{atomic::atomic_write, ini, performance::game_key, DpadGuardMode};

/// 单游戏十字键防串键覆盖（`linkSlot/Config/dpad_guard.txt`，扁平 `key=value`）。
pub const DPAD_GUARD_FILE: &str = "linkSlot/Config/dpad_guard.txt";

/// 读取单游戏防串键覆盖。返回 `None` 表示未设置（跟随全局默认）。
pub fn dpad_guard_game_override(
    root: &Path,
    platform: Platform,
    stem: &str,
) -> Option<DpadGuardMode> {
    ini::value(root, DPAD_GUARD_FILE, &game_key(platform, stem))
        .and_then(|v| DpadGuardMode::parse(&v))
}

/// 写/删单游戏防串键覆盖。`Some(mode)` 写入，`None` 删除该行（恢复「默认」跟随全局）。
pub fn set_dpad_guard_game_override(
    root: &Path,
    platform: Platform,
    stem: &str,
    mode: Option<DpadGuardMode>,
) -> std::io::Result<()> {
    let path = root.join(DPAD_GUARD_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let out = ini::set(
        &text,
        &game_key(platform, stem),
        mode.map(DpadGuardMode::as_str),
    )
    .map_err(|e| std::io::Error::new(e.kind(), format!("{DPAD_GUARD_FILE} {e}")))?;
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

/// 两层优先级解析：单游戏覆盖 > 全局默认。
pub fn resolve_dpad_guard(
    global: DpadGuardMode,
    game: Option<DpadGuardMode>,
) -> DpadGuardMode {
    game.unwrap_or(global)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_override_roundtrip_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        set_dpad_guard_game_override(
            root,
            Platform::Fc,
            "Contra",
            Some(DpadGuardMode::DebounceStrong),
        )
        .unwrap();
        assert_eq!(
            dpad_guard_game_override(root, Platform::Fc, "Contra"),
            Some(DpadGuardMode::DebounceStrong)
        );
        assert_eq!(dpad_guard_game_override(root, Platform::Fc, "Mario"), None);
        assert_eq!(
            resolve_dpad_guard(
                DpadGuardMode::Off,
                dpad_guard_game_override(root, Platform::Fc, "Contra")
            ),
            DpadGuardMode::DebounceStrong
        );
        // 恢复默认后删行，空文件自动清理。
        set_dpad_guard_game_override(root, Platform::Fc, "Contra", None).unwrap();
        assert_eq!(dpad_guard_game_override(root, Platform::Fc, "Contra"), None);
        assert!(!root.join(DPAD_GUARD_FILE).exists());
    }
}
