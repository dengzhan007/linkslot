//! Host-mode settings edited in the Web UI and read by `linkslot --host`.
//!
//! Kept separate from `web.toml` so the host process only depends on its own
//! small file; a missing file or missing key always falls back to defaults.

use std::path::Path;

pub const FILE_REL: &str = "linkSlot/Config/host.toml";
pub const DEFAULT_SHOW_FPS: bool = false;

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Whether the host-mode gameplay overlay should show the emulator FPS.
pub fn show_fps(root: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join(FILE_REL)) else {
        return DEFAULT_SHOW_FPS;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "show_fps" {
            return parse_bool(value).unwrap_or(DEFAULT_SHOW_FPS);
        }
    }
    DEFAULT_SHOW_FPS
}

/// Persist the host-mode FPS overlay switch for the next `--host` launch.
pub fn write_show_fps(root: &Path, on: bool) -> Result<(), String> {
    let path = root.join(FILE_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建主机模式设置目录：{error}"))?;
    }
    let body = format!(
        "# linkSlot 主机模式设置\n# 游戏运行时在画面右上角显示模拟器实际帧率（默认关闭）\nshow_fps = {on}\n"
    );
    slot_store::atomic_write(&path, body.as_bytes())
        .map_err(|error| format!("无法写入主机模式设置：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_file_or_key_defaults_off() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        assert!(!show_fps(root));
        std::fs::create_dir_all(root.join("linkSlot/Config")).unwrap();
        std::fs::write(root.join(FILE_REL), "# comment\nshow_fps = maybe\n").unwrap();
        assert!(!show_fps(root));
        std::fs::write(root.join(FILE_REL), "other = true\n").unwrap();
        assert!(!show_fps(root));
    }

    #[test]
    fn reads_boolean_spellings_and_round_trips() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("linkSlot/Config")).unwrap();
        for raw in ["true", "1", "yes", "on", "TRUE"] {
            std::fs::write(root.join(FILE_REL), format!("show_fps = {raw}\n")).unwrap();
            assert!(show_fps(root), "expected {raw:?} to mean true");
        }
        for raw in ["false", "0", "no", "off"] {
            std::fs::write(root.join(FILE_REL), format!("show_fps = {raw}\n")).unwrap();
            assert!(!show_fps(root), "expected {raw:?} to mean false");
        }
        write_show_fps(root, true).unwrap();
        assert!(show_fps(root));
        write_show_fps(root, false).unwrap();
        assert!(!show_fps(root));
        assert!(root.join(FILE_REL).is_file());
    }
}
