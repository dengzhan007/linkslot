//! One-click import of linkSlot collection packs dropped in `linkSlot/import/`.
//!
//! The drop folder mirrors the game library: `linkSlot/import/<platform>/` and
//! any nested folders below it.  A pack in `.../GBA/动作游戏/` imports its games
//! into `Games/GBA/动作游戏/` (or keeps its own nested layout when the package
//! already carries that folder).  A pack is deleted only after it imported
//! completely; a bad pack, a platform mismatch or an existing different file
//! keeps the source where it is.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use slot_store::Platform;

use crate::collection;

/// Card-relative drop folder.
pub const IMPORT_DIR: &str = "linkSlot/import";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundPack {
    pub path: PathBuf,
    pub platform: Platform,
    /// Destination folder below `Games/<platform>/`; `None` at the top.
    pub base: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub total: usize,
    pub imported: usize,
    pub skipped: usize,
    pub deleted: usize,
    /// One readable line per pack that failed (kept on the card).
    pub failed: Vec<String>,
    /// Existing different files; the source pack is kept.
    pub conflicts: Vec<String>,
}

/// Make sure `linkSlot/import/` exists.  Called at boot and before a scan.
pub fn ensure_dir(root: &Path) -> std::io::Result<()> {
    fs::create_dir_all(root.join(IMPORT_DIR))
}

/// Every `.zip` under a platform folder, deepest-first ordering irrelevant but
/// stable so the progress lines do not jump around.
pub fn scan(root: &Path) -> Result<Vec<FoundPack>, String> {
    let dir = root.join(IMPORT_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut packs = Vec::new();
    let entries = fs::read_dir(&dir).map_err(|error| format!("读取 {} 失败：{error}", dir.display()))?;
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if !file_type.is_dir() {
            continue;
        }
        let Some(platform) = platform_of(&entry.file_name().to_string_lossy()) else {
            continue;
        };
        walk(&entry.path(), platform, "", &mut packs)?;
    }
    packs.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(packs)
}

fn platform_of(name: &str) -> Option<Platform> {
    let name = name.trim();
    Platform::ALL
        .into_iter()
        .find(|platform| platform.dir_name().eq_ignore_ascii_case(name))
}

fn walk(
    dir: &Path,
    platform: Platform,
    base: &str,
    out: &mut Vec<FoundPack>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|error| format!("读取 {} 失败：{error}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            let next = if base.is_empty() {
                name
            } else {
                format!("{base}/{name}")
            };
            walk(&entry.path(), platform, &next, out)?;
        } else if file_type.is_file() && name.to_ascii_lowercase().ends_with(".zip") {
            out.push(FoundPack {
                path: entry.path(),
                platform,
                base: (platform.supports_collection_folders() && !base.is_empty())
                    .then(|| base.to_string()),
            });
        }
    }
    Ok(())
}

/// Import every pack in turn, deleting each source on a clean success.
pub fn run(
    root: &Path,
    packs: &[FoundPack],
    status: &Arc<Mutex<collection::Status>>,
    cancel: &Arc<AtomicBool>,
) -> Report {
    let mut report = Report {
        total: packs.len(),
        ..Report::default()
    };
    if let Ok(mut status) = status.lock() {
        status.running = true;
        status.finished = false;
        status.cancelled = false;
        status.total = packs.len();
        status.done = 0;
    }
    for (index, pack) in packs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.failed.push("已取消".to_string());
            break;
        }
        let label = pack_label(root, &pack.path);
        if let Ok(mut status) = status.lock() {
            status.stage = format!("{}/{}", index + 1, packs.len());
            status.platform = pack.platform.dir_name().to_string();
            status.file = Some(label.clone());
        }
        let outcome = collection::import_zip_into(
            root,
            &pack.path,
            false,
            status,
            cancel,
            pack.base.as_deref(),
            Some(pack.platform),
        );
        match outcome {
            Ok(outcome) => {
                report.imported += outcome.imported;
                report.skipped += outcome.skipped;
                if outcome.conflicts.is_empty() {
                    match fs::remove_file(&pack.path) {
                        Ok(()) => {
                            report.deleted += 1;
                            prune_empty_dirs(root, &pack.path);
                        }
                        Err(error) => report
                            .failed
                            .push(format!("{label}：导入成功但删除失败：{error}")),
                    }
                } else {
                    report.conflicts.extend(
                        outcome
                            .conflicts
                            .iter()
                            .map(|path| format!("{label}：{path}")),
                    );
                }
            }
            Err(error) => report.failed.push(format!("{label}：{error}")),
        }
        if let Ok(mut status) = status.lock() {
            status.done = index + 1;
        }
    }
    if let Ok(mut status) = status.lock() {
        status.running = false;
        status.finished = true;
        status.cancelled = cancel.load(Ordering::Relaxed);
    }
    report
}

fn pack_label(root: &Path, path: &Path) -> String {
    path.strip_prefix(root.join(IMPORT_DIR))
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Remove now-empty folders between the deleted pack and `linkSlot/import/`.
fn prune_empty_dirs(root: &Path, deleted: &Path) {
    let root_dir = root.join(IMPORT_DIR);
    let mut dir = deleted.parent();
    while let Some(parent) = dir {
        if parent == root_dir || !parent.starts_with(&root_dir) {
            break;
        }
        if fs::remove_dir(parent).is_err() {
            break;
        }
        dir = parent.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn scan_reads_platform_folders_and_keeps_nested_bases() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(&root.join("linkSlot/import/GBA/a.zip"), b"a");
        write(&root.join("linkSlot/import/gba/动作游戏/b.zip"), b"b");
        write(&root.join("linkSlot/import/FC/deep/er/c.ZIP"), b"c");
        write(&root.join("linkSlot/import/unknown/d.zip"), b"d");
        write(&root.join("linkSlot/import/loose.zip"), b"e");

        let packs = scan(root).unwrap();
        assert_eq!(packs.len(), 3);
        assert!(packs.iter().any(|pack| pack.platform == Platform::Gba && pack.base.is_none()));
        assert!(packs.iter().any(|pack| pack.platform == Platform::Gba
            && pack.base.as_deref() == Some("动作游戏")));
        assert!(packs.iter().any(|pack| pack.platform == Platform::Fc
            && pack.base.as_deref() == Some("deep/er")));
    }

    #[test]
    fn an_empty_or_missing_drop_folder_scans_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(scan(dir.path()).unwrap().is_empty());
        ensure_dir(dir.path()).unwrap();
        assert!(dir.path().join(IMPORT_DIR).is_dir());
        assert!(scan(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn run_imports_into_the_dropped_folder_and_deletes_the_pack() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("Games/GBA")).unwrap();
        fs::create_dir_all(source.path().join("BoxFronts/GBA")).unwrap();
        fs::write(source.path().join("Games/GBA/Test.gba"), b"rom").unwrap();
        fs::write(source.path().join("BoxFronts/GBA/Test.png"), b"box front").unwrap();
        let status = Arc::new(Mutex::new(collection::Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = collection::export_game(
            source.path(),
            "Games/GBA/Test.gba",
            &status,
            &cancel,
        )
        .unwrap();

        let card = tempfile::tempdir().unwrap();
        let drop_dir = card.path().join(IMPORT_DIR).join("GBA/动作游戏");
        fs::create_dir_all(&drop_dir).unwrap();
        let pack = drop_dir.join("Test.zip");
        fs::copy(&zip, &pack).unwrap();

        let packs = scan(card.path()).unwrap();
        assert_eq!(packs.len(), 1);
        let report = run(card.path(), &packs, &status, &cancel);
        assert_eq!(report.total, 1);
        assert_eq!(report.deleted, 1);
        // One ROM plus its square box front.
        assert_eq!(report.imported, 2);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(card.path().join("Games/GBA/动作游戏/Test.gba").is_file());
        assert_eq!(
            fs::read(card.path().join("BoxFronts/GBA/Test.png")).unwrap(),
            b"box front",
            "the dropped pack lost its box front"
        );
        assert!(!pack.exists(), "the source pack was not deleted");
        assert!(!card.path().join(IMPORT_DIR).join("GBA").exists());
    }

    #[test]
    fn prune_removes_empty_parents_but_not_the_drop_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let pack = root.join("linkSlot/import/GBA/动作游戏/pack.zip");
        write(&pack, b"x");
        fs::remove_file(&pack).unwrap();
        prune_empty_dirs(root, &pack);
        assert!(root.join(IMPORT_DIR).is_dir());
        assert!(!root.join("linkSlot/import/GBA").exists());
    }
}
