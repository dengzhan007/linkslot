//! `linkSlot/Config/core-options.txt`: 与核心有关的模拟器选项。
//!
//! 目前只有一项：fceumm 的「去掉每扫描线 8 个精灵限制」（FC 的闪烁 hack）。
//! 它单独放一个小文件，而不是塞进 `slot.state` 或 `config.toml`：
//!
//! * `slot.state` 由掌机进程在内存里持有并会异步回写，Web 页直接改它会被
//!   掌机的下一笔写覆盖（时钟的注释里记着同一个坑）；
//! * `config.toml` 里躺着 WebDAV / WiFi 的注释和密码，为一个画面开关重写
//!   整个文件不值得冒险。
//!
//! 文件缺失、缺键、值读不懂，一律当作 **off**：那是 fceumm 出厂默认，也是
//! 真机的行为（每行 8 个精灵是硬件限制，不是模拟器 bug）。
//!
//! 格式是一行一个 `键 = 值`，`#` 开头为注释；写入时保留不认识的键，只更新
//! 自己那一项。

use std::path::Path;

/// Relative to the card root.
pub const FILE_REL: &str = "linkSlot/Config/core-options.txt";
/// fceumm: `disabled | enabled`.
pub const FC_NO_SPRITE_LIMIT_KEY: &str = "fc_no_sprite_limit";

fn path(root: &Path) -> std::path::PathBuf {
    root.join(FILE_REL)
}

fn entries(root: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(path(root)) else {
        return Vec::new();
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        out.push((key.to_string(), value.trim().to_string()));
    }
    out
}

fn truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "on" | "true" | "1" | "yes" | "enabled"
    )
}

/// The saved switch, or `false` when the file does not say otherwise.
pub fn fc_no_sprite_limit(root: &Path) -> bool {
    entries(root)
        .iter()
        .find(|(key, _)| key == FC_NO_SPRITE_LIMIT_KEY)
        .is_some_and(|(_, value)| truthy(value))
}

/// Writes the switch, keeping every other key the file already holds.
pub fn set_fc_no_sprite_limit(root: &Path, on: bool) -> Result<(), String> {
    let mut all = entries(root);
    let text = if on { "on" } else { "off" };
    match all.iter_mut().find(|(key, _)| key == FC_NO_SPRITE_LIMIT_KEY) {
        Some((_, value)) => *value = text.to_string(),
        None => all.push((FC_NO_SPRITE_LIMIT_KEY.to_string(), text.to_string())),
    }
    let mut body = String::from(
        "# linkSlot 核心选项：由 Web 设置页写入，进入游戏时读取。\n\
         # fc_no_sprite_limit：去掉 fceumm 每扫描线 8 个精灵的硬件限制（on/off）。\n",
    );
    for (key, value) in all {
        body.push_str(&format!("{key} = {value}\n"));
    }
    let file = path(root);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("无法创建 Config 目录：{error}"))?;
    }
    crate::atomic_write(&file, body.as_bytes())
        .map_err(|error| format!("无法写入 {FILE_REL}：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn a_missing_file_means_the_hardware_accurate_default() {
        let dir = tempdir().unwrap();
        assert!(!fc_no_sprite_limit(dir.path()));
    }

    #[test]
    fn the_switch_reads_back_and_leaves_no_temp_file() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        set_fc_no_sprite_limit(root, true).unwrap();
        assert!(fc_no_sprite_limit(root));
        set_fc_no_sprite_limit(root, false).unwrap();
        assert!(!fc_no_sprite_limit(root));
        let leftovers: Vec<_> = std::fs::read_dir(root.join("linkSlot/Config"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "core-options.txt")
            .collect();
        assert!(leftovers.is_empty(), "left behind {leftovers:?}");
    }

    #[test]
    fn every_spelling_the_page_or_a_hand_edit_might_use_resolves() {
        let dir = tempdir().unwrap();
        let file = dir.path().join(FILE_REL);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for (body, want) in [
            ("fc_no_sprite_limit = on\n", true),
            ("fc_no_sprite_limit=ON\n", true),
            ("fc_no_sprite_limit = true\n", true),
            ("fc_no_sprite_limit = 1\n", true),
            ("fc_no_sprite_limit = enabled\n", true),
            ("fc_no_sprite_limit = off\n", false),
            ("fc_no_sprite_limit = false\n", false),
            ("fc_no_sprite_limit = 0\n", false),
            ("fc_no_sprite_limit = disabled\n", false),
            ("fc_no_sprite_limit = maybe\n", false),
            ("# fc_no_sprite_limit = on\n", false),
            ("\u{feff}fc_no_sprite_limit = on\r\n", true),
            ("other = on\n", false),
        ] {
            std::fs::write(&file, body).unwrap();
            assert_eq!(fc_no_sprite_limit(dir.path()), want, "{body:?}");
        }
    }

    #[test]
    fn writing_keeps_keys_it_does_not_own() {
        let dir = tempdir().unwrap();
        let file = dir.path().join(FILE_REL);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "future_key = keep\nfc_no_sprite_limit = off\n").unwrap();
        set_fc_no_sprite_limit(dir.path(), true).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("future_key = keep"), "{text}");
        assert!(text.contains("fc_no_sprite_limit = on"), "{text}");
        assert!(fc_no_sprite_limit(dir.path()));
    }

    #[test]
    fn an_unwritable_card_reports_an_error_instead_of_panicking() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        // A *file* named `linkSlot` makes `create_dir_all` fail everywhere,
        // which is the portable stand-in for a read-only card.
        std::fs::write(root.join("linkSlot"), b"not a directory").unwrap();
        let error = set_fc_no_sprite_limit(root, true).unwrap_err();
        assert!(error.contains("Config"), "{error}");
        assert!(!fc_no_sprite_limit(root));
    }
}
