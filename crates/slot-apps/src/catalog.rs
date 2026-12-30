//! 卡上目录约定与应用清单扫描。
//!
//! 扫描只读 `linkSlot/apps/*/app.json`（外加一次入口与封面的 `stat`），
//! 不读封面内容、不遍历 `bin/`。`linkSlot/apps` 不存在时是一次 `stat` 的
//! 空结果，不增加开机成本。

use std::path::{Path, PathBuf};

use crate::manifest::{validate_id, AppManifest, MANIFEST_FILE, MAX_MANIFEST_BYTES};

pub const APPS_DIR: &str = "linkSlot/apps";
pub const APPS_DATA_DIR: &str = "linkSlot/apps-data";
pub const INCOMING_SUBDIR: &str = ".incoming";
pub const LOG_FILE_NAME: &str = "app.log";

pub fn apps_root(root: &Path) -> PathBuf {
    root.join(APPS_DIR)
}

pub fn app_dir(root: &Path, id: &str) -> PathBuf {
    apps_root(root).join(id)
}

pub fn data_root(root: &Path) -> PathBuf {
    root.join(APPS_DATA_DIR)
}

pub fn app_data_dir(root: &Path, id: &str) -> PathBuf {
    data_root(root).join(id)
}

/// Web 上传 `.lsa` 的落盘临时区（在 `linkSlot/apps/` 下，但以 `.` 开头，
/// 扫描时会跳过）。
pub fn incoming_dir(root: &Path) -> PathBuf {
    apps_root(root).join(INCOMING_SUBDIR)
}

pub fn saves_dir(root: &Path, id: &str) -> PathBuf {
    app_data_dir(root, id).join("saves")
}

pub fn logs_dir(root: &Path, id: &str) -> PathBuf {
    app_data_dir(root, id).join("logs")
}

pub fn home_dir(root: &Path, id: &str) -> PathBuf {
    app_data_dir(root, id).join("home")
}

pub fn log_file(root: &Path, id: &str) -> PathBuf {
    logs_dir(root, id).join(LOG_FILE_NAME)
}

/// 一个校验通过、可以出现在货架上的应用条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    /// `linkSlot/apps/<id>/`
    pub dir: PathBuf,
    /// `linkSlot/apps-data/<id>/`
    pub data_dir: PathBuf,
    /// 入口程序的绝对路径（扫描时已确认是文件；启动前还要 [`resolve_program`]）
    pub program: PathBuf,
    pub manifest: AppManifest,
    /// 清单声明的配置页（`web/...`）；没有声明就是 `None`。
    pub config_page: Option<PathBuf>,
    /// 实际存在的封面（清单声明或默认 `cover.png`），没有就是 `None`（首字占位）
    pub cover: Option<PathBuf>,
    /// `linkSlot/apps-data/<id>/` 是否存在（卸载时保留的存档）
    pub has_data: bool,
    /// `min_app_version` 是否满足当前 linkSlot 版本；不满足时货架不展示/不启动
    pub compatible: bool,
}

/// 清单损坏 / 入口缺失的目录：货架跳过，Web 列出并允许删除。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenApp {
    pub id: String,
    pub dir: PathBuf,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub apps: Vec<AppEntry>,
    pub broken: Vec<BrokenApp>,
}

impl Catalog {
    /// 货架是否有可展示的应用（坏条目不算）。
    pub fn is_empty(&self) -> bool {
        !self.apps.iter().any(|app| app.compatible)
    }

    pub fn get(&self, id: &str) -> Option<&AppEntry> {
        self.apps.iter().find(|app| app.id == id)
    }

    /// 货架上可以启动的应用，按 id 排序（扫描已排好）。
    pub fn launchable(&self) -> impl Iterator<Item = &AppEntry> {
        self.apps.iter().filter(|app| app.compatible)
    }
}

/// 扫描 `root/linkSlot/apps/`。目录不存在返回空清单。
pub fn scan(root: &Path, current_version: &str) -> Catalog {
    let mut catalog = Catalog::default();
    let apps = apps_root(root);
    let Ok(reader) = std::fs::read_dir(&apps) else {
        return catalog;
    };
    for entry in reader.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // `.tmp-*` / `.old-*` / `.incoming` 等都是隐藏目录，不是应用。
        if name.starts_with('.') {
            continue;
        }
        if validate_id(name).is_err() {
            continue;
        }
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        match load_entry(root, &dir, name, current_version) {
            Ok(app) => catalog.apps.push(app),
            Err(error) => catalog.broken.push(BrokenApp {
                id: name.to_string(),
                dir,
                error,
            }),
        }
    }
    catalog.apps.sort_by(|a, b| a.id.cmp(&b.id));
    catalog.broken.sort_by(|a, b| a.id.cmp(&b.id));
    catalog
}

/// 读取单个已安装应用；不存在 / 损坏都返回中文原因。
pub fn load(root: &Path, id: &str, current_version: &str) -> Result<AppEntry, String> {
    validate_id(id)?;
    let dir = app_dir(root, id);
    if !dir.is_dir() {
        return Err(format!("应用未安装：{id}"));
    }
    load_entry(root, &dir, id, current_version)
}

fn load_entry(
    root: &Path,
    dir: &Path,
    id: &str,
    current_version: &str,
) -> Result<AppEntry, String> {
    let manifest_path = dir.join(MANIFEST_FILE);
    let meta = std::fs::metadata(&manifest_path)
        .map_err(|_| format!("缺少 {MANIFEST_FILE}"))?;
    if !meta.is_file() {
        return Err(format!("{MANIFEST_FILE} 不是普通文件"));
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "{MANIFEST_FILE} 超过 {} KiB 限制",
            MAX_MANIFEST_BYTES / 1024
        ));
    }
    let bytes = std::fs::read(&manifest_path).map_err(|e| format!("读取 {MANIFEST_FILE} 失败：{e}"))?;
    let manifest = AppManifest::parse(&bytes)?;
    if manifest.id != id {
        return Err(format!(
            "清单 id（{}）与目录名（{id}）不一致",
            manifest.id
        ));
    }

    let program = dir.join(&manifest.entry.program);
    if !program.is_file() {
        return Err(format!("入口程序不存在：{}", manifest.entry.program));
    }

    let cover = if manifest.declares_cover() {
        let path = dir.join(manifest.cover_rel());
        if !path.is_file() {
            return Err(format!("封面文件不存在：{}", manifest.cover_rel()));
        }
        Some(path)
    } else {
        let path = dir.join(manifest.cover_rel());
        path.is_file().then_some(path)
    };

    let config_page = match manifest.config_page_rel() {
        Some(rel) => {
            let path = dir.join(rel);
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|_| format!("配置页不存在：{rel}"))?;
            if !meta.is_file() {
                return Err(format!("配置页不是普通文件：{rel}"));
            }
            Some(path)
        }
        None => None,
    };

    let data_dir = app_data_dir(root, id);
    let has_data = data_dir.is_dir();
    let compatible = !manifest.needs_newer_app(current_version);

    Ok(AppEntry {
        id: id.to_string(),
        dir: dir.to_path_buf(),
        data_dir,
        program,
        manifest,
        config_page,
        cover,
        has_data,
        compatible,
    })
}

/// 启动前的入口复核：canonicalize 后必须仍落在应用目录内，且仍是文件。
pub fn resolve_program(entry: &AppEntry) -> Result<PathBuf, String> {
    let dir = entry
        .dir
        .canonicalize()
        .map_err(|e| format!("无法解析应用目录：{e}"))?;
    let program = entry
        .program
        .canonicalize()
        .map_err(|e| format!("无法解析入口程序：{e}"))?;
    if !program.starts_with(&dir) {
        return Err("入口程序越出应用目录".into());
    }
    if !program.is_file() {
        return Err("入口程序不是普通文件".into());
    }
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_app(root: &Path, id: &str, manifest: &str, program: &str) {
        let dir = app_dir(root, id);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("app.json"), manifest).unwrap();
        if !program.is_empty() {
            fs::write(dir.join(program), b"\x7fELF fake").unwrap();
        }
    }

    fn manifest(id: &str, extra: &str) -> String {
        format!(
            r#"{{"schema":1,"id":"{id}","name":"App {id}","version":"1.0.0","entry":{{"program":"bin/run"}}{extra}}}"#
        )
    }

    #[test]
    fn missing_apps_dir_scans_empty() {
        let root = tempfile::tempdir().unwrap();
        let catalog = scan(root.path(), "1.5.0");
        assert!(catalog.is_empty());
        assert!(catalog.apps.is_empty());
        assert!(catalog.broken.is_empty());
    }

    #[test]
    fn scans_and_sorts_valid_apps_and_skips_hidden_dirs() {
        let root = tempfile::tempdir().unwrap();
        write_app(root.path(), "zeta", &manifest("zeta", ""), "bin/run");
        write_app(root.path(), "alpha", &manifest("alpha", r#","cover":"cover.png""#), "bin/run");
        fs::write(app_dir(root.path(), "alpha").join("cover.png"), b"png").unwrap();
        // 隐藏目录与非法 id 不算应用，也不算损坏。
        fs::create_dir_all(apps_root(root.path()).join(".tmp-123")).unwrap();
        fs::create_dir_all(apps_root(root.path()).join("Not-An-Id")).unwrap();

        let catalog = scan(root.path(), "1.5.0");
        assert_eq!(catalog.apps.len(), 2);
        assert_eq!(catalog.apps[0].id, "alpha");
        assert_eq!(catalog.apps[1].id, "zeta");
        assert!(catalog.broken.is_empty());
        assert!(catalog.apps[0].cover.is_some());
        assert!(catalog.apps[1].cover.is_none());
        assert!(catalog.apps.iter().all(|app| app.compatible));
        assert!(!catalog.is_empty());
    }

    #[test]
    fn broken_apps_are_listed_separately() {
        let root = tempfile::tempdir().unwrap();
        // 清单 id 与目录名不一致。
        write_app(root.path(), "mismatch", &manifest("other", ""), "bin/run");
        // 入口缺失。
        write_app(root.path(), "nobin", &manifest("nobin", ""), "");
        // 坏 JSON。
        write_app(root.path(), "badjson", "{", "bin/run");
        let catalog = scan(root.path(), "1.5.0");
        assert!(catalog.apps.is_empty());
        assert_eq!(
            catalog.broken.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
            vec!["badjson", "mismatch", "nobin"]
        );
        assert!(catalog.broken[1].error.contains("不一致"));
        assert!(catalog.broken[2].error.contains("入口程序不存在"));
    }

    #[test]
    fn min_app_version_marks_incompatible() {
        let root = tempfile::tempdir().unwrap();
        let text = manifest("future", r#","min_app_version":"9.0.0""#);
        write_app(root.path(), "future", &text, "bin/run");
        let catalog = scan(root.path(), "1.5.0");
        assert_eq!(catalog.apps.len(), 1);
        assert!(!catalog.apps[0].compatible);
        assert!(catalog.is_empty());
        assert_eq!(catalog.launchable().count(), 0);
    }

    #[test]
    fn data_dir_presence_is_detected() {
        let root = tempfile::tempdir().unwrap();
        write_app(root.path(), "demo", &manifest("demo", ""), "bin/run");
        assert!(!scan(root.path(), "1.5.0").get("demo").unwrap().has_data);
        fs::create_dir_all(app_data_dir(root.path(), "demo")).unwrap();
        assert!(scan(root.path(), "1.5.0").get("demo").unwrap().has_data);
    }

    #[test]
    fn config_page_must_exist_and_be_regular_file() {
        let root = tempfile::tempdir().unwrap();
        write_app(root.path(), "demo", &manifest("demo", ""), "bin/run");
        assert!(scan(root.path(), "1.5.0").get("demo").unwrap().config_page.is_none());

        write_app(
            root.path(),
            "missing",
            &manifest("missing", r#","config_page":"web/config.html""#),
            "bin/run",
        );
        write_app(
            root.path(),
            "ready",
            &manifest("ready", r#","config_page":"web/config.html""#),
            "bin/run",
        );
        let pages = app_dir(root.path(), "ready").join("web");
        fs::create_dir_all(&pages).unwrap();
        fs::write(pages.join("config.html"), b"<html></html>").unwrap();

        let catalog = scan(root.path(), "1.5.0");
        assert_eq!(
            catalog.apps.iter().map(|app| app.id.as_str()).collect::<Vec<_>>(),
            vec!["demo", "ready"]
        );
        assert_eq!(
            catalog.get("ready").unwrap().config_page,
            Some(pages.join("config.html"))
        );
        assert_eq!(catalog.broken.len(), 1);
        assert_eq!(catalog.broken[0].id, "missing");
        assert!(catalog.broken[0].error.contains("配置页不存在"));
    }

    #[test]
    fn load_rejects_bad_ids_and_missing_apps() {
        let root = tempfile::tempdir().unwrap();
        assert!(load(root.path(), "../x", "1.5.0").is_err());
        assert!(load(root.path(), "nope", "1.5.0").is_err());
    }

    #[test]
    fn resolve_program_stays_inside_app_dir() {
        let root = tempfile::tempdir().unwrap();
        write_app(root.path(), "demo", &manifest("demo", ""), "bin/run");
        let entry = load(root.path(), "demo", "1.5.0").unwrap();
        let program = resolve_program(&entry).unwrap();
        assert!(program.ends_with("run"));
        // 入口被替换成指向目录外的 symlink 时会失败或被 canonicalize 拒绝。
        let broken = AppEntry {
            program: entry.dir.join("bin").join("missing"),
            ..entry
        };
        assert!(resolve_program(&broken).is_err());
    }
}