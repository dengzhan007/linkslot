//! Web-service settings that are independent of the CLI config.
//!
//! Only the upload ceiling is user-editable today.  Keeping it in its own
//! small file means changing it never rewrites `config.toml` (and therefore
//! never endangers the WebDAV/WiFi comments and secrets kept there).

use std::path::Path;

pub const FILE_REL: &str = "linkSlot/Config/web.toml";
pub const DEFAULT_UPLOAD_MB: u16 = 512;
pub const MIN_UPLOAD_MB: u16 = 1;
pub const MAX_UPLOAD_MB: u16 = 4096;
pub const DEFAULT_WALLPAPER_PARALLAX: bool = true;
pub const DEFAULT_WALLPAPER_VIGNETTE: bool = true;
pub const DEFAULT_FASTROM_CACHE: bool = true;
/// 应用配置页 Web 文件桥接的单个文件读写上限（MB）。
pub const DEFAULT_APP_FILE_MB: u16 = 16;
pub const MIN_APP_FILE_MB: u16 = 1;
pub const MAX_APP_FILE_MB: u16 = 256;
pub const FASTROM_CACHE_REL: &str = "linkSlot/Metadata/fastrom.cache";

pub use slot_web_proto::WallpaperEffects;

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub fn wallpaper_effects(root: &Path) -> WallpaperEffects {
    let mut effects = WallpaperEffects::default();
    let Ok(text) = std::fs::read_to_string(root.join(FILE_REL)) else {
        return effects;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "wallpaper_parallax" => {
                if let Some(v) = parse_bool(value) {
                    effects.parallax = v;
                }
            }
            "wallpaper_vignette" => {
                if let Some(v) = parse_bool(value) {
                    effects.vignette = v;
                }
            }
            _ => {}
        }
    }
    effects
}

/// Sparse Fast-Resume ROM cache switch. Missing key means the default (on),
/// so existing cards keep the measured acceleration after upgrading.
pub fn fastrom_cache(root: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join(FILE_REL)) else {
        return DEFAULT_FASTROM_CACHE;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "fastrom_cache" {
            if let Some(on) = parse_bool(value) {
                return on;
            }
        }
    }
    DEFAULT_FASTROM_CACHE
}

/// Remove the one-slot cache and any interrupted temporary file. Errors are
/// best-effort: turning the setting off must still succeed if a file is absent.
pub fn clear_fastrom_cache(root: &Path) {
    let cache = root.join(FASTROM_CACHE_REL);
    let _ = std::fs::remove_file(&cache);
    let _ = std::fs::remove_file(cache.with_extension("tmp"));
}

fn write_all(
    root: &Path,
    mb: u16,
    app_file_mb: u16,
    effects: WallpaperEffects,
    fastrom_cache: bool,
) -> Result<(), String> {
    let path = root.join(FILE_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建 Web 设置目录：{error}"))?;
    }
    let body = format!(
        "# linkSlot Web 服务设置\n# 单个上传请求的最大字节数（MB）。默认 {DEFAULT_UPLOAD_MB}。\nmax_upload_mb = {mb}\n# 应用配置页 Web 文件桥接的单个文件读写上限（MB）。默认 {DEFAULT_APP_FILE_MB}，范围 {MIN_APP_FILE_MB}–{MAX_APP_FILE_MB}。\napp_file_max_mb = {app_file_mb}\n# 壁纸随货架左右视差滚动（默认开启）\nwallpaper_parallax = {}\n# 壁纸固定居中光晕与两侧柔暗角（默认开启）\nwallpaper_vignette = {}\n# Fast-Resume 稀疏 ROM 缓存（默认开启）\nfastrom_cache = {}\n",
        effects.parallax, effects.vignette, fastrom_cache
    );
    slot_store::atomic_write(&path, body.as_bytes())
        .map_err(|error| format!("无法写入 Web 设置：{error}"))
}

pub fn write_wallpaper_effects(root: &Path, effects: WallpaperEffects) -> Result<(), String> {
    write_all(root, upload_mb(root), app_file_mb(root), effects, fastrom_cache(root))
}

pub fn upload_mb(root: &Path) -> u16 {
    let Ok(text) = std::fs::read_to_string(root.join(FILE_REL)) else {
        return DEFAULT_UPLOAD_MB;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "max_upload_mb" {
            continue;
        }
        if let Ok(value) = value.trim().parse::<u16>() {
            return value.clamp(MIN_UPLOAD_MB, MAX_UPLOAD_MB);
        }
    }
    DEFAULT_UPLOAD_MB
}

pub fn upload_bytes(root: &Path) -> usize {
    upload_mb(root) as usize * 1024 * 1024
}

pub fn write_upload_mb(root: &Path, mb: u16) -> Result<(), String> {
    if !(MIN_UPLOAD_MB..=MAX_UPLOAD_MB).contains(&mb) {
        return Err(format!(
            "上传上限必须在 {MIN_UPLOAD_MB}–{MAX_UPLOAD_MB} MB 之间"
        ));
    }
    write_all(root, mb, app_file_mb(root), wallpaper_effects(root), fastrom_cache(root))
}

/// 应用配置页 Web 文件桥接的单文件上限（MB）；缺省/非法值回退默认 16 MB 并钳制到范围。
pub fn app_file_mb(root: &Path) -> u16 {
    let Ok(text) = std::fs::read_to_string(root.join(FILE_REL)) else {
        return DEFAULT_APP_FILE_MB;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "app_file_max_mb" {
            continue;
        }
        if let Ok(value) = value.trim().parse::<u16>() {
            return value.clamp(MIN_APP_FILE_MB, MAX_APP_FILE_MB);
        }
    }
    DEFAULT_APP_FILE_MB
}

pub fn app_file_max_bytes(root: &Path) -> usize {
    app_file_mb(root) as usize * 1024 * 1024
}

pub fn write_app_file_mb(root: &Path, mb: u16) -> Result<(), String> {
    if !(MIN_APP_FILE_MB..=MAX_APP_FILE_MB).contains(&mb) {
        return Err(format!(
            "应用文件上限必须在 {MIN_APP_FILE_MB}–{MAX_APP_FILE_MB} MB 之间"
        ));
    }
    write_all(root, upload_mb(root), mb, wallpaper_effects(root), fastrom_cache(root))
}

pub fn write_fastrom_cache(root: &Path, on: bool) -> Result<(), String> {
    write_all(root, upload_mb(root), app_file_mb(root), wallpaper_effects(root), on)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_file_means_512_mb_and_values_are_clamped() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        assert_eq!(upload_mb(root), DEFAULT_UPLOAD_MB);
        std::fs::create_dir_all(root.join("linkSlot/Config")).unwrap();
        std::fs::write(root.join(FILE_REL), "max_upload_mb = 5000\n").unwrap();
        assert_eq!(upload_mb(root), MAX_UPLOAD_MB);
        std::fs::write(root.join(FILE_REL), "max_upload_mb = 7\n").unwrap();
        assert_eq!(upload_bytes(root), 7 * 1024 * 1024);
    }

    #[test]
    fn writes_only_the_known_key_and_rejects_out_of_range() {
        let dir = tempdir().unwrap();
        write_upload_mb(dir.path(), 48).unwrap();
        assert_eq!(upload_mb(dir.path()), 48);
        assert!(write_upload_mb(dir.path(), 0).is_err());
        assert!(write_upload_mb(dir.path(), MAX_UPLOAD_MB + 1).is_err());
    }

    #[test]
    fn app_file_limit_defaults_16_mb_can_be_configured_and_preserved() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        assert_eq!(app_file_mb(root), DEFAULT_APP_FILE_MB);
        assert_eq!(app_file_mb(root), 16);
        assert_eq!(app_file_max_bytes(root), 16 * 1024 * 1024);

        std::fs::create_dir_all(root.join("linkSlot/Config")).unwrap();
        std::fs::write(root.join(FILE_REL), "app_file_max_mb = 999\n").unwrap();
        assert_eq!(app_file_mb(root), MAX_APP_FILE_MB);
        std::fs::write(root.join(FILE_REL), "app_file_max_mb = 0\n").unwrap();
        assert_eq!(app_file_mb(root), MIN_APP_FILE_MB);
        std::fs::write(root.join(FILE_REL), "app_file_max_mb = nope\n").unwrap();
        assert_eq!(app_file_mb(root), DEFAULT_APP_FILE_MB);

        write_app_file_mb(root, 32).unwrap();
        assert_eq!(app_file_mb(root), 32);
        write_upload_mb(root, 48).unwrap();
        write_wallpaper_effects(
            root,
            WallpaperEffects {
                parallax: false,
                vignette: false,
            },
        )
        .unwrap();
        write_fastrom_cache(root, false).unwrap();
        assert_eq!(app_file_mb(root), 32, "other settings must preserve app_file_max_mb");
        assert_eq!(upload_mb(root), 48);
        assert!(write_app_file_mb(root, 0).is_err());
        assert!(write_app_file_mb(root, MAX_APP_FILE_MB + 1).is_err());
    }

    #[test]
    fn fastrom_cache_defaults_on_and_survives_other_setting_writes() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        assert_eq!(fastrom_cache(root), DEFAULT_FASTROM_CACHE);
        write_fastrom_cache(root, false).unwrap();
        assert!(!fastrom_cache(root));
        assert_eq!(upload_mb(root), DEFAULT_UPLOAD_MB);
        assert_eq!(wallpaper_effects(root).parallax, DEFAULT_WALLPAPER_PARALLAX);
        write_upload_mb(root, 64).unwrap();
        write_wallpaper_effects(
            root,
            WallpaperEffects {
                parallax: false,
                vignette: true,
            },
        )
        .unwrap();
        assert!(
            !fastrom_cache(root),
            "other Web settings must preserve the cache switch"
        );
        write_fastrom_cache(root, true).unwrap();
        assert!(fastrom_cache(root));
        assert_eq!(upload_mb(root), 64);
        assert!(!wallpaper_effects(root).parallax);
        let path = root.join(FASTROM_CACHE_REL);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"cache").unwrap();
        std::fs::write(path.with_extension("tmp"), b"partial").unwrap();
        clear_fastrom_cache(root);
        assert!(!path.exists());
        assert!(!path.with_extension("tmp").exists());
    }
}
