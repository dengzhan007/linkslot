//! Web game-library collection export/import.
//!
//! A collection is a ZIP with a small manifest plus the unmodified ROMs and
//! matching `Labels/<platform>/` sidecars.  Export streams directly to disk
//! and the Web layer downloads the resulting file; import accepts that same
//! package without touching saves or other platforms.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use slot_store::cart_meta::{self, CartMeta};
use slot_store::Platform;

pub const MANIFEST: &str = "linkSlot-collection.json";
/// 单卷上限：卡多是 FAT32，单个文件最大 4 GiB（再大就是 EFBIG），留出余量后
/// 按 3.2 GB 分卷。整包不超过它时仍然只写一个 ZIP。
pub const VOLUME_LIMIT: u64 = 3_200_000_000;
pub const UPLOAD_TEMP: &str = "Imports/.collection-upload.zip";

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub running: bool,
    pub finished: bool,
    pub cancelled: bool,
    pub kind: String,
    pub platform: String,
    pub stage: String,
    pub total: usize,
    pub done: usize,
    pub imported: usize,
    pub skipped: usize,
    pub duplicates: usize,
    pub verified: usize,
    pub bytes: u64,
    /// 本次导出的所有分卷（单卷时只有一个）；导入相关的任务留空。
    pub files: Vec<String>,
    pub file: Option<String>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ImportOutcome {
    pub imported: usize,
    pub skipped: usize,
    /// Existing files with different content that were left alone; the caller
    /// must keep the source pack when this is not empty.
    pub conflicts: Vec<String>,
}

pub struct Upload {
    pub path: PathBuf,
    pub offset: u64,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    platform: String,
    created: u64,
    games: Vec<String>,
    /// Full SHA-256 per `Games/...` ZIP entry (manifest v2).  Older packages
    /// omit it; their hashes are still computed from the actual ROM bytes.
    #[serde(default)]
    hashes: HashMap<String, String>,
    /// Present for a single-game package.  Platform export leaves it out.
    #[serde(default)]
    metadata: Option<CartMeta>,
    /// 分卷编号 / 分卷总数；单卷导出不写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    part: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parts: Option<u32>,
}

pub fn platform(raw: &str) -> Option<Platform> {
    Platform::ALL
        .into_iter()
        .find(|platform| platform.dir_name().eq_ignore_ascii_case(raw.trim()))
}

pub fn export_platform(
    root: &Path,
    platform: Platform,
    status: &Arc<Mutex<Status>>,
    cancel: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    export_platform_with_limit(root, platform, status, cancel, VOLUME_LIMIT)
}

/// [`export_platform`] with an explicit volume size, so tests can force a split.
pub fn export_platform_with_limit(
    root: &Path,
    platform: Platform,
    status: &Arc<Mutex<Status>>,
    cancel: &Arc<AtomicBool>,
    limit: u64,
) -> Result<PathBuf, String> {
    let games_dir = root.join("Games").join(platform.dir_name());
    if !games_dir.is_dir() {
        return Err(format!("没有 Games/{} 目录", platform.dir_name()));
    }
    let mut roms = Vec::new();
    walk(&games_dir, platform, &mut roms);
    roms.sort();
    if roms.is_empty() {
        return Err(format!("Games/{} 里没有 ROM", platform.dir_name()));
    }

    if let Ok(mut status) = status.lock() {
        status.stage = "计算 ROM SHA-256".to_string();
    }
    let mut hashes = HashMap::new();
    for rom in &roms {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".to_string());
        }
        let Ok(relative) = rom.strip_prefix(&games_dir) else {
            continue;
        };
        let rel = relative.to_string_lossy().replace('\\', "/");
        let digest =
            crate::rom_id::sha256_file(rom).map_err(|error| format!("计算 SHA-256 失败：{error}"))?;
        hashes.insert(format!("Games/{}/{rel}", platform.dir_name()), digest);
    }

    // ZIP entry name, source path.  The manifest goes first.  Each game's
    // artwork follows its ROM, so volumes split for a huge platform export
    // keep the square box art and front faces next to the game they belong to.
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut games = Vec::new();
    let mut seen_assets = HashSet::new();
    let achievements = AchievementIndex::scan(root, platform);
    for rom in &roms {
        let Ok(relative) = rom.strip_prefix(&games_dir) else {
            continue;
        };
        let rel = relative.to_string_lossy().replace('\\', "/");
        let rom_name = format!("Games/{}/{rel}", platform.dir_name());
        games.push(rel.clone());
        files.push((rom_name.clone(), rom.clone()));
        let Some(stem) = rom.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        for extension in ["png", "txt", "mp4"] {
            let dir = root.join(cart_meta::asset_dir(extension)).join(platform.dir_name());
            let asset = dir.join(format!("{stem}.{extension}"));
            if asset.is_file() {
                let name = format!(
                    "{}/{}/{stem}.{extension}",
                    cart_meta::asset_dir(extension),
                    platform.dir_name()
                );
                if seen_assets.insert(name.clone()) {
                    files.push((name, asset));
                }
            }
        }
        // The square box front (if this game has one) belongs to the same
        // game as its label and follows it in the archive and across volumes.
        for asset in slot_store::box_fronts::existing(root, platform, stem) {
            let Ok(relative) = asset.strip_prefix(root) else {
                continue;
            };
            let name = relative.to_string_lossy().replace('\\', "/");
            if seen_assets.insert(name.clone()) {
                files.push((name, asset));
            }
        }
        // Front faces are part of a game's presentation, not user progress.
        // Carry every front variant and its editable project for this cart.
        let fronts_dir = slot_store::fronts::face_dir(root, platform, stem);
        let mut front_files = Vec::new();
        walk_files(&fronts_dir, &mut front_files);
        front_files.sort();
        for path in front_files {
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !matches!(extension.as_str(), "png" | "json") {
                continue;
            }
            if let Ok(relative) = path.strip_prefix(root) {
                let name = relative.to_string_lossy().replace('\\', "/");
                if seen_assets.insert(name.clone()) {
                    files.push((name, path));
                }
            }
        }
        if let Some(digest) = hashes.get(&rom_name) {
            achievements.take_for_game(stem, digest, &mut files, &mut seen_assets);
        }
    }
    // Definitions for games that are not on this card still belong to the
    // platform's achievement data; keep them in the export as well.
    achievements.take_remaining(&mut files, &mut seen_assets);

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let exports = root.join("Exports");
    fs::create_dir_all(&exports).map_err(|error| format!("创建 Exports 失败：{error}"))?;
    let stem = format!(
        "linkslot-{}-{stamp}",
        platform.dir_name().to_ascii_lowercase()
    );

    // One archive when it fits; numbered volumes otherwise.  A full GBA set is
    // tens of GiB, and FAT32 refuses a single file over 4 GiB.
    let sizes: Vec<u64> = files
        .iter()
        .map(|(_, path)| fs::metadata(path).map(|meta| meta.len()).unwrap_or(0))
        .collect();
    let volumes = split_volumes(&sizes, limit.max(1));
    let parts = volumes.len() as u32;
    let platform_name = platform.dir_name().to_string();
    if let Ok(mut status) = status.lock() {
        status.total = files.len() + volumes.len();
        status.done = 0;
        status.bytes = 0;
        status.stage = if parts == 1 {
            "导出 ROM 与游戏信息".to_string()
        } else {
            format!("导出 ROM 与游戏信息（共 {parts} 卷）")
        };
    }

    let mut written: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<(), String> {
        for (index, range) in volumes.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消".to_string());
            }
            if parts > 1 {
                if let Ok(mut status) = status.lock() {
                    status.stage = format!("导出第 {}/{} 卷", index + 1, parts);
                }
            }
            let manifest = Manifest {
                format: "linkslot-collection".to_string(),
                version: 2,
                platform: platform_name.clone(),
                created: stamp,
                games: files[range.clone()]
                    .iter()
                    .map(|(name, _)| name.clone())
                    .filter(|name| name.starts_with("Games/"))
                    .collect(),
                hashes: files[range.clone()]
                    .iter()
                    .filter_map(|(name, _)| hashes.get(name).map(|hash| (name.clone(), hash.clone())))
                    .collect(),
                metadata: None,
                part: (parts > 1).then_some(index as u32 + 1),
                parts: (parts > 1).then_some(parts),
            };
            let manifest = serde_json::to_vec_pretty(&manifest)
                .map_err(|error| format!("生成合集清单失败：{error}"))?;
            let name = if parts == 1 {
                format!("{stem}.zip")
            } else {
                format!("{stem}-{}.zip", index + 1)
            };
            let target = exports.join(&name);
            let temp = target.with_extension("zip.part");
            let write = write_volume(&temp, &manifest, &files[range.clone()], &sizes[range.clone()], status, cancel);
            if let Err(error) = write {
                let _ = fs::remove_file(&temp);
                return Err(error);
            }
            fs::rename(&temp, &target).map_err(|error| format!("保存合集失败：{error}"))?;
            written.push(target);
        }
        Ok(())
    })();
    if let Err(error) = result {
        // A half-written set is worse than none: drop the volumes from this run.
        for path in &written {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    let relative: Vec<String> = written
        .iter()
        .map(|path| {
            path.strip_prefix(root)
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default()
        })
        .collect();
    if let Ok(mut status) = status.lock() {
        status.file = relative.first().cloned();
        status.files = relative;
    }
    Ok(written.pop().unwrap_or_else(|| exports.join(format!("{stem}.zip"))))
}

/// Greedily group `sizes` into volumes no larger than `limit`, keeping order.
/// Every volume holds at least one file, so a single oversized entry still
/// becomes its own volume instead of looping forever.
fn split_volumes(sizes: &[u64], limit: u64) -> Vec<std::ops::Range<usize>> {
    if sizes.is_empty() {
        return Vec::new();
    }
    let mut volumes = Vec::new();
    let mut start = 0usize;
    let mut run = 0u64;
    for (index, size) in sizes.iter().enumerate() {
        if index > start && run.saturating_add(*size) > limit {
            volumes.push(start..index);
            start = index;
            run = 0;
        }
        run = run.saturating_add(*size);
    }
    volumes.push(start..sizes.len());
    volumes
}

/// Write one volume: the manifest, then every file in `range`.
fn write_volume(
    temp: &Path,
    manifest: &[u8],
    files: &[(String, PathBuf)],
    sizes: &[u64],
    status: &Arc<Mutex<Status>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let file = fs::File::create(temp).map_err(|error| format!("创建合集失败：{error}"))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    zip.start_file(MANIFEST, options)
        .map_err(|error| format!("写入合集清单失败：{error}"))?;
    zip.write_all(manifest)
        .map_err(|error| format!("写入合集清单失败：{error}"))?;
    bump(status, |status| status.done += 1);
    for (slot, (name, path)) in files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".to_string());
        }
        let mut source =
            fs::File::open(path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        zip.start_file(name.clone(), options)
            .map_err(|error| format!("写入 {name} 失败：{error}"))?;
        let size = std::io::copy(&mut source, &mut zip).map_err(|error| {
            format!(
                "写入 {} 失败：{error}（卡空间不足，或文件系统单文件上限已到）",
                path.display()
            )
        })?;
        if size != sizes[slot] {
            // The file changed under us (a save, a re-scan).  Not fatal.
            eprintln!(
                "slot: collection: {} was {} bytes, copied {size}",
                path.display(),
                sizes[slot]
            );
        }
        bump(status, |status| {
            status.done += 1;
            status.bytes += size;
        });
    }
    zip.finish().map_err(|error| format!("完成合集失败：{error}"))?;
    Ok(())
}

fn walk(dir: &Path, platform: Platform, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, platform, out);
        } else if platform.accepts(&path) {
            out.push(path);
        }
    }
}

/// Export one ROM together with its square box front, front faces, cover,
/// intro, video, guide, cheats and metadata.  Saves and save states stay on the
/// card: a game pack is a way to move the game, not a backup of someone's
/// progress.
///
/// The ZIP uses the same collection manifest as a platform export, so the
/// existing import UI can accept either one.
pub fn export_game(
    root: &Path,
    rom: &str,
    status: &Arc<Mutex<Status>>,
    cancel: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let rom_rel = rom.trim().replace('\\', "/");
    let rom_path = Path::new(&rom_rel);
    if rom_rel.is_empty()
        || rom_path.is_absolute()
        || !rom_rel.starts_with("Games/")
        || rom_path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err("ROM 路径无效".to_string());
    }
    let carts = slot_store::scan(root).map_err(|error| format!("扫描 ROM 失败：{error}"))?;
    let cart = carts
        .into_iter()
        .find(|cart| cart_meta::relative(root, &cart.rom) == rom_rel)
        .ok_or_else(|| "找不到要导出的 ROM".to_string())?;
    let platform = cart.platform;
    if let Ok(mut status) = status.lock() {
        status.platform = platform.dir_name().to_string();
        status.stage = "导出单个游戏".to_string();
    }
    let mut metadata = cart_meta::read(root, platform, &cart.rom, &cart.stem)
        .unwrap_or_else(|| CartMeta::from_cart(root, &cart));
    metadata.platform = platform.dir_name().to_string();
    metadata.rom = rom_rel.clone();

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut seen = HashSet::new();
    add_pack_file(
        &mut files,
        &mut seen,
        rom_rel.clone(),
        cart.rom.clone(),
    );

    for (extension, slot) in [
        ("png", &mut metadata.cover),
        ("txt", &mut metadata.intro),
        ("mp4", &mut metadata.video),
    ] {
        let source = match extension {
            "png" => cart_meta::cover_path(root, &cart),
            "txt" => cart_meta::intro_path(root, &cart),
            _ => cart_meta::video_path(root, &cart),
        };
        let Some(source) = source else {
            *slot = None;
            continue;
        };
        let dir = root
            .join(cart_meta::asset_dir(extension))
            .join(platform.dir_name());
        let name = if let Ok(relative) = source.strip_prefix(&dir) {
            let mut name = format!("{}/{}", cart_meta::asset_dir(extension), platform.dir_name());
            name.push('/');
            name.push_str(&relative.to_string_lossy().replace('\\', "/"));
            name
        } else {
            format!(
                "{}/{}/{}.{}",
                cart_meta::asset_dir(extension),
                platform.dir_name(),
                cart.stem,
                extension
            )
        };
        add_pack_file(&mut files, &mut seen, name.clone(), source);
        *slot = Some(name);
    }

    let guides = root.join("Guides").join(platform.dir_name());
    if let Some(path) = cart_meta::guide_path(root, &cart) {
        let name = if let Ok(relative) = path.strip_prefix(&guides) {
            let mut name = format!("Guides/{}/", platform.dir_name());
            name.push_str(&relative.to_string_lossy().replace('\\', "/"));
            name
        } else {
            format!(
                "Guides/{}/{}.{}",
                platform.dir_name(),
                cart.stem,
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or("txt")
            )
        };
        add_pack_file(&mut files, &mut seen, name.clone(), path);
        metadata.guide = Some(name);
    } else if metadata.guide.is_some() {
        metadata.guide = None;
    }

    let cheats = root.join("Cheats").join(platform.dir_name());
    let mut cheat_files = Vec::new();
    walk_files(&cheats, &mut cheat_files);
    for path in cheat_files {
        let is_cheat = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("cht"));
        if !is_cheat
            || path.file_stem().and_then(|stem| stem.to_str()) != Some(cart.stem.as_str())
        {
            continue;
        }
        if let Ok(relative) = path.strip_prefix(root) {
            add_pack_file(
                &mut files,
                &mut seen,
                relative.to_string_lossy().replace('\\', "/"),
                path,
            );
        }
    }
    if let Some(path) = metadata.cheat_path(root) {
        let name = if let Ok(relative) = path.strip_prefix(&cheats) {
            let mut name = format!("Cheats/{}/", platform.dir_name());
            name.push_str(&relative.to_string_lossy().replace('\\', "/"));
            name
        } else {
            format!(
                "Cheats/{}/custom/{}.cht",
                platform.dir_name(),
                cart.stem
            )
        };
        add_pack_file(&mut files, &mut seen, name.clone(), path);
        metadata.cheat = Some(name);
    } else if metadata.cheat.is_some() {
        metadata.cheat = None;
    }

    // A front face travels with the game.  Include both the flattened PNG and
    // the optional editable project, including the current selection stored in
    // `metadata.front_face`.
    let fronts = slot_store::fronts::face_dir(root, platform, &cart.stem);
    let mut front_files = Vec::new();
    walk_files(&fronts, &mut front_files);
    for path in front_files {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(extension.as_str(), "png" | "json") {
            continue;
        }
        if let Ok(relative) = path.strip_prefix(root) {
            add_pack_file(
                &mut files,
                &mut seen,
                relative.to_string_lossy().replace('\\', "/"),
                path,
            );
        }
    }

    // The square box front travels with the game just like its label.
    for asset in slot_store::box_fronts::existing(root, platform, &cart.stem) {
        if let Ok(relative) = asset.strip_prefix(root) {
            add_pack_file(
                &mut files,
                &mut seen,
                relative.to_string_lossy().replace('\\', "/"),
                asset,
            );
        }
    }

    // Achievements for this game ride along with it: matching definition
    // JSON plus the badge folder keyed by the ROM's SHA-256.
    let digest = crate::rom_id::sha256_file(&cart.rom)
        .map_err(|error| format!("计算 ROM SHA-256 失败：{error}"))?;
    AchievementIndex::scan(root, platform).take_for_game(
        &cart.stem,
        &digest,
        &mut files,
        &mut seen,
    );

    files.sort_by(|left, right| left.0.cmp(&right.0));
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    metadata.sha256 = Some(digest.clone());
    let mut hashes = HashMap::new();
    hashes.insert(rom_rel.clone(), digest);
    let manifest = Manifest {
        format: "linkslot-collection".to_string(),
        version: 2,
        platform: platform.dir_name().to_string(),
        created: stamp,
        games: vec![rom_rel],
        hashes,
        metadata: Some(metadata),
        part: None,
        parts: None,
    };
    let manifest = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("生成游戏清单失败：{error}"))?;
    let exports = root.join("Exports");
    fs::create_dir_all(&exports).map_err(|error| format!("创建 Exports 失败：{error}"))?;
    let target = exports.join(format!("{}.zip", safe_file_name(&cart.stem)));
    let temp = target.with_extension("zip.part");
    if let Ok(mut status) = status.lock() {
        status.total = files.len() + 1;
        status.done = 0;
        status.bytes = 0;
    }
    let result = (|| -> Result<(), String> {
        let file = fs::File::create(&temp).map_err(|error| format!("创建游戏包失败：{error}"))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file(MANIFEST, options)
            .map_err(|error| format!("写入游戏清单失败：{error}"))?;
        zip.write_all(&manifest)
            .map_err(|error| format!("写入游戏清单失败：{error}"))?;
        bump(status, |status| status.done += 1);
        for (name, path) in &files {
            if cancel.load(Ordering::Relaxed) {
                let _ = fs::remove_file(&temp);
                return Err("已取消".to_string());
            }
            let mut source =
                fs::File::open(path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
            zip.start_file(name.clone(), options)
                .map_err(|error| format!("写入 {name} 失败：{error}"))?;
            let size = std::io::copy(&mut source, &mut zip)
                .map_err(|error| format!("复制 {} 失败：{error}", path.display()))?;
            bump(status, |status| {
                status.done += 1;
                status.bytes += size;
            });
        }
        zip.finish()
            .map_err(|error| format!("完成游戏包失败：{error}"))?;
        fs::rename(&temp, &target).map_err(|error| format!("保存游戏包失败：{error}"))?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    let relative = target
        .strip_prefix(root)
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    if let Ok(mut status) = status.lock() {
        status.file = Some(relative);
    }
    Ok(target)
}

fn add_pack_file(
    files: &mut Vec<(String, PathBuf)>,
    seen: &mut HashSet<String>,
    name: String,
    source: PathBuf,
) {
    if source.is_file() && seen.insert(name.clone()) {
        files.push((name, source));
    }
}

fn walk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            walk_files(&path, out);
        } else if kind.is_file() {
            out.push(path);
        }
    }
}

/// Achievement definitions and badges for one platform, indexed so each game
/// export carries only its own files while a platform export carries all.
struct AchievementIndex {
    defs: Vec<AchievementDefFile>,
    badges: Vec<AchievementBadgeFile>,
}

struct AchievementDefFile {
    archive: String,
    path: PathBuf,
    stem: String,
    /// Lower-case ROM SHA-256 from the definition; `None` for old/malformed
    /// entries without a usable hash.
    sha: Option<String>,
}

struct AchievementBadgeFile {
    archive: String,
    path: PathBuf,
    /// Lower-case SHA-256 taken from the badge folder name.
    sha: String,
}

impl AchievementIndex {
    fn scan(root: &Path, platform: Platform) -> Self {
        let dir = platform.dir_name();
        let base = root.join("linkSlot/Achievements");

        let mut defs = Vec::new();
        if let Ok(entries) = fs::read_dir(base.join("defs").join(dir)) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !plain_file(&path) {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !achievement_def_filename_ok(name) {
                    continue;
                }
                let Some(stem) = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_string)
                else {
                    continue;
                };
                let sha = fs::read(&path)
                    .ok()
                    .and_then(|bytes| {
                        serde_json::from_slice::<crate::cheevos::GameDefinition>(&bytes).ok()
                    })
                    .map(|definition| definition.game.sha256.trim().to_ascii_lowercase())
                    .filter(|sha| crate::rom_id::is_sha256(sha));
                defs.push(AchievementDefFile {
                    archive: format!("linkSlot/Achievements/defs/{dir}/{name}"),
                    path,
                    stem,
                    sha,
                });
            }
        }
        defs.sort_by(|left, right| left.archive.cmp(&right.archive));

        let mut badges = Vec::new();
        let mut folders = Vec::new();
        if let Ok(entries) = fs::read_dir(base.join("badges").join(dir)) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !plain_dir(&path) {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if name.len() == 64 && name.chars().all(|ch| ch.is_ascii_hexdigit()) {
                    folders.push((name.to_string(), path));
                }
            }
        }
        folders.sort_by(|left, right| left.0.cmp(&right.0));
        for (folder_name, folder_path) in folders {
            let Ok(entries) = fs::read_dir(&folder_path) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !plain_file(&path) {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !achievement_badge_filename_ok(name) {
                    continue;
                }
                badges.push(AchievementBadgeFile {
                    archive: format!(
                        "linkSlot/Achievements/badges/{dir}/{folder_name}/{name}"
                    ),
                    path,
                    sha: folder_name.to_ascii_lowercase(),
                });
            }
        }
        badges.sort_by(|left, right| left.archive.cmp(&right.archive));
        Self { defs, badges }
    }

    fn take_for_game(
        &self,
        stem: &str,
        rom_sha: &str,
        files: &mut Vec<(String, PathBuf)>,
        seen: &mut HashSet<String>,
    ) {
        let sha = rom_sha.trim().to_ascii_lowercase();
        let sha_ok = crate::rom_id::is_sha256(&sha);
        let mut badge_shas = Vec::new();
        if sha_ok {
            badge_shas.push(sha.clone());
        }
        for def in &self.defs {
            let by_sha = sha_ok && def.sha.as_deref() == Some(sha.as_str());
            // Same rule as `load_for_game`: a stem-named definition with a
            // different SHA belongs to a different dump of the same-named ROM.
            let by_stem = def.stem == stem
                && (def.sha.is_none() || def.sha.as_deref() == Some(sha.as_str()));
            if !by_sha && !by_stem {
                continue;
            }
            add_pack_file(files, seen, def.archive.clone(), def.path.clone());
            if let Some(def_sha) = &def.sha {
                if !badge_shas.iter().any(|known| known.eq_ignore_ascii_case(def_sha)) {
                    badge_shas.push(def_sha.clone());
                }
            }
        }
        for badge in &self.badges {
            if badge_shas.iter().any(|known| known.eq_ignore_ascii_case(&badge.sha)) {
                add_pack_file(files, seen, badge.archive.clone(), badge.path.clone());
            }
        }
    }

    fn take_remaining(&self, files: &mut Vec<(String, PathBuf)>, seen: &mut HashSet<String>) {
        for def in &self.defs {
            add_pack_file(files, seen, def.archive.clone(), def.path.clone());
        }
        for badge in &self.badges {
            add_pack_file(files, seen, badge.archive.clone(), badge.path.clone());
        }
    }
}

fn achievement_def_filename_ok(name: &str) -> bool {
    name.ends_with(".json") && name.len() > 5
}

fn achievement_badge_filename_ok(name: &str) -> bool {
    name.strip_suffix(".png").is_some_and(|id| {
        !id.is_empty() && id.len() <= 10 && id.chars().all(|ch| ch.is_ascii_digit())
    })
}

fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.file_type().is_file())
}

fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.file_type().is_dir())
}

/// A file name that keeps the game's own name, including Chinese, and only
/// replaces what a FAT card cannot store.
fn safe_file_name(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push('_'),
            ch if (ch as u32) < 0x20 => out.push('_'),
            _ => out.push(ch),
        }
    }
    let trimmed = out.trim().trim_matches('.').trim();
    let trimmed = if trimmed.chars().count() > 60 {
        trimmed.chars().take(60).collect::<String>()
    } else {
        trimmed.to_string()
    };
    if trimmed.is_empty() {
        "game".to_string()
    } else {
        trimmed
    }
}

fn entry_sha256(
    archive: &mut zip::ZipArchive<fs::File>,
    index: usize,
    name: &str,
) -> Result<(String, u64), String> {
    let entry = archive
        .by_index(index)
        .map_err(|error| format!("读取 {name} 失败：{error}"))?;
    let size = entry.size();
    let digest = crate::rom_id::sha256_reader(entry)
        .map_err(|error| format!("计算 {name} SHA-256 失败：{error}"))?;
    Ok((digest, size))
}

/// Find a local ROM with this content.  The normal path is one indexed row;
/// the fallback hashes only same-size rows whose background SHA is not ready.
fn duplicate_content(
    root: &Path,
    platform: Platform,
    digest: &str,
    size: u64,
) -> Result<Option<CartMeta>, String> {
    if let Some(meta) = cart_meta::read_by_sha(root, platform, digest) {
        if cart_meta::stamp_matches(root, &meta) {
            return Ok(Some(meta));
        }
        let path = root.join(&meta.rom);
        if let Ok(actual) = crate::rom_id::sha256_file(&path) {
            if let (Some(size), Some(mtime)) = (meta.size, meta.mtime) {
                let _ = cart_meta::set_sha256(root, &path, &actual, size, mtime);
            }
            if actual.eq_ignore_ascii_case(digest) {
                return Ok(Some(meta));
            }
        }
    }
    for candidate in cart_meta::candidates_by_size(root, platform, size) {
        let path = root.join(&candidate.rom);
        let Ok(actual) = crate::rom_id::sha256_file(&path) else {
            continue;
        };
        if let (Some(candidate_size), Some(candidate_mtime)) = (candidate.size, candidate.mtime) {
            let _ = cart_meta::set_sha256(
                root,
                &path,
                &actual,
                candidate_size,
                candidate_mtime,
            );
        }
        if actual.eq_ignore_ascii_case(digest) {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn entry_stem(relative: &Path) -> Option<String> {
    relative
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_string)
}

/// Split a `linkSlot/Fronts/<platform>/<stem>/<rest>` entry into its package
/// stem and the path inside that face directory.  Non-front entries and wrong
/// platform paths return None.
fn parse_front_import_entry(relative: &Path, platform: Platform) -> Option<(String, String)> {
    let text = relative.to_string_lossy().replace('\\', "/");
    let parts: Vec<&str> = text.split('/').collect();
    if parts.len() < 5
        || parts[0] != "linkSlot"
        || !parts[1].eq_ignore_ascii_case("Fronts")
        || !parts[2].eq_ignore_ascii_case(platform.dir_name())
    {
        return None;
    }
    let rest = parts[4..].join("/");
    if rest.is_empty() || rest == "." || rest == ".." || rest.contains("/../") || rest.starts_with("../") {
        return None;
    }
    Some((parts[3].to_string(), rest))
}

struct FrontImportEntry {
    index: usize,
    name: String,
    target_stem: String,
    existing_rom: PathBuf,
    rest: String,
}

struct FrontImportGroup {
    target_stem: String,
    existing_rom: PathBuf,
    entries: Vec<FrontImportEntry>,
}

fn read_zip_entry_bytes(
    archive: &mut zip::ZipArchive<fs::File>,
    index: usize,
    name: &str,
) -> Result<Vec<u8>, String> {
    let mut entry = archive
        .by_index(index)
        .map_err(|error| format!("读取 {name} 失败：{error}"))?;
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .map_err(|error| format!("解压 {name} 失败：{error}"))?;
    Ok(bytes)
}

fn copy_zip_entry_to(
    archive: &mut zip::ZipArchive<fs::File>,
    index: usize,
    name: &str,
    target: &Path,
) -> Result<u64, String> {
    let mut entry = archive
        .by_index(index)
        .map_err(|error| format!("读取 {name} 失败：{error}"))?;
    let temp = target.with_extension(format!(
        "{}.part",
        target.extension().and_then(|ext| ext.to_str()).unwrap_or("tmp")
    ));
    let result = (|| -> Result<u64, String> {
        let mut output =
            fs::File::create(&temp).map_err(|error| format!("创建 {name} 失败：{error}"))?;
        let size = std::io::copy(&mut entry, &mut output)
            .map_err(|error| format!("解压 {name} 失败：{error}"))?;
        output
            .sync_all()
            .map_err(|error| format!("同步 {name} 失败：{error}"))?;
        if target.exists() {
            fs::remove_file(&target).map_err(|error| format!("替换 {name} 失败：{error}"))?;
        }
        fs::rename(&temp, &target).map_err(|error| format!("保存 {name} 失败：{error}"))?;
        Ok(size)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Merge front files from a package whose ROM content already exists on the
/// card.  Existing faces stay untouched; new faces are appended (up to the
/// same 5-face cap as linkSlot's own front editor), and a package renamed
/// before import is redirected to the existing card's stem so the front still
/// attaches to the right game.
fn import_duplicate_fronts(
    root: &Path,
    platform: Platform,
    archive: &mut zip::ZipArchive<fs::File>,
    deferred: Vec<FrontImportEntry>,
    status: &Arc<Mutex<Status>>,
) -> Result<(usize, usize), String> {
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let mut groups: Vec<FrontImportGroup> = Vec::new();
    for entry in deferred {
        if let Some(group) = groups
            .iter_mut()
            .find(|group| group.target_stem == entry.target_stem)
        {
            group.entries.push(entry);
        } else {
            groups.push(FrontImportGroup {
                target_stem: entry.target_stem.clone(),
                existing_rom: entry.existing_rom.clone(),
                entries: vec![entry],
            });
        }
    }

    for group in groups {
        let dir = slot_store::fronts::face_dir(root, platform, &group.target_stem);
        let index_path = dir.join("index.json");
        let mut index_entry: Option<FrontImportEntry> = None;
        let mut file_entries: Vec<FrontImportEntry> = Vec::new();
        for entry in group.entries {
            if entry.rest == "index.json" && index_entry.is_none() {
                index_entry = Some(entry);
            } else {
                file_entries.push(entry);
            }
        }

        let mut incoming_manifest: Option<slot_store::fronts::FrontManifest> = None;
        let mut raw_index: Option<Vec<u8>> = None;
        if let Some(entry) = &index_entry {
            let raw = read_zip_entry_bytes(archive, entry.index, &entry.name)?;
            match serde_json::from_slice::<slot_store::fronts::FrontManifest>(&raw) {
                Ok(manifest) => incoming_manifest = Some(manifest),
                Err(_) => raw_index = Some(raw),
            }
        }

        // Copy face images and project JSONs that are missing locally.  Existing
        // files are preserved byte-for-byte (the duplicate import contract).
        for entry in &file_entries {
            let target = dir.join(&entry.rest);
            let target = crate::web::roms::checked_target(root, &target).map_err(|response| {
                format!(
                    "目标路径无效：{}",
                    String::from_utf8_lossy(&response.body)
                )
            })?;
            if target.exists() {
                skipped += 1;
                bump(status, |status| {
                    status.done += 1;
                    status.skipped += 1;
                });
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("创建前盖目录失败：{error}"))?;
            }
            let size = copy_zip_entry_to(archive, entry.index, &entry.name, &target)?;
            imported += 1;
            bump(status, |status| {
                status.done += 1;
                status.imported += 1;
                status.bytes += size;
            });
        }

        if let Some(mut incoming) = incoming_manifest {
            let local_exists = index_path.is_file();
            let mut local = if local_exists {
                fs::read(&index_path)
                    .ok()
                    .and_then(|raw| {
                        serde_json::from_slice::<slot_store::fronts::FrontManifest>(&raw).ok()
                    })
            } else {
                Some(slot_store::fronts::FrontManifest {
                    schema: 1,
                    platform: platform.dir_name().to_string(),
                    rom: group.existing_rom.to_string_lossy().replace('\\', "/"),
                    faces: Vec::new(),
                })
            };
            let Some(local_manifest) = local.as_mut() else {
                // An unreadable local index is left alone; copying new face
                // files above still keeps the old bytes intact.
                skipped += 1;
                bump(status, |status| {
                    status.done += 1;
                    status.skipped += 1;
                });
                continue;
            };
            let mut changed = !local_exists;
            let mut existing_ids: HashSet<String> = local_manifest
                .faces
                .iter()
                .map(|face| face.id.to_ascii_lowercase())
                .collect();
            let mut next_order = local_manifest
                .faces
                .iter()
                .map(|face| face.order)
                .max()
                .map_or(0, |order| order.saturating_add(1));
            incoming
                .faces
                .sort_by(|left, right| left.order.cmp(&right.order).then_with(|| left.id.cmp(&right.id)));
            for mut face in incoming.faces {
                if local_manifest.faces.len() >= slot_store::fronts::MAX_FRONTS {
                    break;
                }
                if !slot_store::fronts::valid_id(&face.id)
                    || !slot_store::fronts::valid_file(&face.file)
                {
                    continue;
                }
                let key = face.id.to_ascii_lowercase();
                if existing_ids.contains(&key) {
                    continue;
                }
                if !dir.join(&face.file).is_file() {
                    continue;
                }
                match face.project.as_deref() {
                    Some(project)
                        if slot_store::fronts::valid_project_file(project)
                            && dir.join(project).is_file() => {}
                    _ => {
                        face.project = None;
                        face.source = slot_store::fronts::FrontSource::Upload;
                    }
                }
                face.order = next_order;
                next_order = next_order.saturating_add(1);
                existing_ids.insert(key);
                local_manifest.faces.push(face);
                changed = true;
            }
            if changed {
                fs::create_dir_all(&dir)
                    .map_err(|error| format!("创建前盖目录失败：{error}"))?;
                slot_store::fronts::save(
                    root,
                    platform,
                    &group.target_stem,
                    &root.join(&group.existing_rom),
                    local_manifest,
                )
                .map_err(|error| format!("写入前盖清单失败：{error}"))?;
                imported += 1;
                bump(status, |status| {
                    status.done += 1;
                    status.imported += 1;
                });
            } else {
                skipped += 1;
                bump(status, |status| {
                    status.done += 1;
                    status.skipped += 1;
                });
            }
        } else if let Some(entry) = index_entry {
            // Unparseable index in the package: keep the old behavior and copy
            // it only when the target does not have one.
            let target = &index_path;
            let target = crate::web::roms::checked_target(root, target).map_err(|response| {
                format!(
                    "目标路径无效：{}",
                    String::from_utf8_lossy(&response.body)
                )
            })?;
            if target.exists() {
                skipped += 1;
                bump(status, |status| {
                    status.done += 1;
                    status.skipped += 1;
                });
            } else if let Some(raw) = raw_index {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|error| format!("创建前盖目录失败：{error}"))?;
                }
                let size = raw.len() as u64;
                slot_store::atomic_write(&target, &raw)
                    .map_err(|error| format!("保存 {} 失败：{error}", entry.name))?;
                imported += 1;
                bump(status, |status| {
                    status.done += 1;
                    status.imported += 1;
                    status.bytes += size;
                });
            }
        }
    }
    Ok((imported, skipped))
}

fn mentions_stem(relative: &Path, stems: &HashSet<String>) -> bool {
    relative.components().any(|component| {
        let part = component.as_os_str().to_string_lossy();
        let part = part.as_ref();
        stems.contains(part)
            || Path::new(part)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stems.contains(stem))
    })
}

/// Normalize a destination sub-folder under `Games/<platform>/`.
///
/// Returns `Ok(None)` for an empty path. Rejects `.`/`..`, control characters,
/// Windows-illegal characters, over-long segments and names with leading or
/// trailing whitespace / trailing dots so the path stays portable on FAT32.
pub fn normalize_import_base(raw: &str) -> Result<Option<String>, String> {
    let text = raw.replace('\\', "/");
    let text = text.trim().trim_matches('/').to_string();
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() > 1024 {
        return Err("导入子目录过长".to_string());
    }
    for part in text.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err("导入子目录无效".to_string());
        }
        if part.len() > 255 {
            return Err("导入子目录名称过长".to_string());
        }
        if part.trim() != part || part.ends_with('.') {
            return Err("导入子目录名称不能以空格或点结尾".to_string());
        }
        if part.chars().any(|ch| ch.is_control() || "<>:\"|?*".contains(ch)) {
            return Err("导入子目录名称包含非法字符".to_string());
        }
    }
    Ok(Some(text))
}

/// Read and validate the collection manifest from an opened ZIP archive.
fn read_collection_manifest(
    archive: &mut zip::ZipArchive<fs::File>,
) -> Result<Manifest, String> {
    let mut entry = archive
        .by_name(MANIFEST)
        .map_err(|_| format!("合集缺少 {MANIFEST}"))?;
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取合集清单失败：{error}"))?;
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|error| format!("合集清单损坏：{error}"))?;
    if manifest.format != "linkslot-collection" || !matches!(manifest.version, 1 | 2) {
        return Err("不支持的合集格式".to_string());
    }
    Ok(manifest)
}

/// Inspect a collection ZIP and return its declared platform.
pub fn inspect_zip_platform(zip_path: &Path) -> Result<Platform, String> {
    let file = fs::File::open(zip_path).map_err(|error| format!("打开合集失败：{error}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| format!("合集不是有效 ZIP：{error}"))?;
    let manifest = read_collection_manifest(&mut archive)?;
    platform(&manifest.platform).ok_or_else(|| "合集平台无效".to_string())
}

/// Derive a destination sub-folder from a browser relative path such as
/// `整合包/GBA/动作游戏/龙珠大冒险.zip`.
///
/// The last directory segment matching the platform directory is treated as
/// the platform root; everything after it becomes the base folder. If no such
/// segment exists, all directory segments are used. Unsupported platforms
/// always ignore folders and return `Ok(None)`.
pub fn base_from_relative_path(
    relative_path: &str,
    platform: Platform,
) -> Result<Option<String>, String> {
    if !platform.supports_collection_folders() {
        return Ok(None);
    }
    let normalized = relative_path.replace('\\', "/");
    let raw = normalized.trim_matches('/');
    if raw.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = raw.split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err("导入子目录无效".to_string());
    }
    let dirs = if parts.len() <= 1 {
        &[][..]
    } else {
        &parts[..parts.len() - 1]
    };
    let start = dirs
        .iter()
        .rposition(|part| part.eq_ignore_ascii_case(platform.dir_name()))
        .map(|index| index + 1)
        .unwrap_or(0);
    normalize_import_base(&dirs[start..].join("/"))
}

pub fn import_zip(
    root: &Path,
    zip_path: &Path,
    overwrite: bool,
    status: &Arc<Mutex<Status>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    import_zip_into(root, zip_path, overwrite, status, cancel, None, None).map(|_| ())
}

/// Import one collection ZIP.
///
/// `base` is a destination sub-folder under `Games/<platform>/` (for packs put
/// in `linkSlot/import/<platform>/<base>/`); it is applied only when the entry
/// is not already inside that folder, so an exported package that carries its
/// own sub-directory keeps its layout.  `expect` refuses a pack whose manifest
/// names a different platform than the import folder.
///
/// Sub-folders are only accepted for the six cartridge platforms
/// ([`Platform::supports_collection_folders`]); other platforms reject a
/// non-empty base instead of silently flattening.
pub fn import_zip_into(
    root: &Path,
    zip_path: &Path,
    overwrite: bool,
    status: &Arc<Mutex<Status>>,
    cancel: &Arc<AtomicBool>,
    base: Option<&str>,
    expect: Option<Platform>,
) -> Result<ImportOutcome, String> {
    let file = fs::File::open(zip_path).map_err(|error| format!("打开合集失败：{error}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| format!("合集不是有效 ZIP：{error}"))?;
    let manifest = read_collection_manifest(&mut archive)?;
    let platform = platform(&manifest.platform).ok_or_else(|| "合集平台无效".to_string())?;
    if let Some(expect) = expect {
        if expect != platform {
            return Err(format!(
                "整合包机种是 {}，与所在文件夹 {} 不一致",
                platform.dir_name(),
                expect.dir_name()
            ));
        }
    }
    let base = match base {
        Some(raw) => normalize_import_base(raw)?,
        None => None,
    };
    if base.is_some() && !platform.supports_collection_folders() {
        return Err(format!(
            "{} 机种不支持子文件夹导入（仅支持 GBA/GB/GBC/FC/SFC/MD）",
            platform.dir_name()
        ));
    }
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let mut conflicts: Vec<String> = Vec::new();
    if let Ok(mut status) = status.lock() {
        status.platform = platform.dir_name().to_string();
        status.stage = "解压合集".to_string();
    }

    let mut entries = Vec::new();
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let Some(relative) = allowed_entry(entry.name(), platform) else {
            continue;
        };
        let relative = rebase_entry(relative, platform, base.as_deref());
        let full_name = entry.name().replace('\\', "/");
        entries.push((index, relative, full_name));
    }

    // Hash every ROM before touching the card.  A duplicate is identified by
    // actual bytes, not by the path or by trusting the package manifest.
    let mut duplicate_roms = HashSet::new();
    let mut duplicate_stems = HashSet::new();
    // Existing ROMs whose file stem matches the package stem can receive the
    // package's missing sidecar materials.  Keyed by package stem.
    let mut merge_stems: HashMap<String, (CartMeta, String)> = HashMap::new();
    // Front covers are merged even when the package renamed the ROM: package
    // stem -> (existing card stem, existing ROM path relative to the root).
    let mut duplicate_fronts: HashMap<String, (String, PathBuf)> = HashMap::new();
    let mut written_hashes: HashMap<String, (String, u64)> = HashMap::new();
    let mut seen_hashes = HashSet::new();
    let mut verified = 0usize;
    for (index, relative, name) in &entries {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".to_string());
        }
        if !relative.starts_with("Games/") {
            continue;
        }
        let (digest, size) = entry_sha256(&mut archive, *index, name)?;
        if let Some(expected) = manifest.hashes.get(name) {
            if !crate::rom_id::is_sha256(expected) || !digest.eq_ignore_ascii_case(expected) {
                return Err(format!("ROM SHA-256 校验失败：{name}"));
            }
            verified += 1;
        }
        let already_seen = !seen_hashes.insert(digest.clone());
        let existing_meta = if already_seen {
            None
        } else {
            duplicate_content(root, platform, &digest, size)?
        };
        if already_seen || existing_meta.is_some() {
            duplicate_roms.insert(relative.clone());
            if let Some(stem) = entry_stem(relative) {
                duplicate_stems.insert(stem.clone());
                if let Some(meta) = existing_meta {
                    let existing_rom = meta.rom.replace('\\', "/");
                    if let Some(existing_stem) = entry_stem(Path::new(&existing_rom)) {
                        if !existing_stem.is_empty() {
                            duplicate_fronts.entry(stem.clone()).or_insert((
                                existing_stem.clone(),
                                PathBuf::from(&existing_rom),
                            ));
                        }
                        if existing_stem == stem {
                            merge_stems
                                .entry(stem)
                                .or_insert((meta, digest.clone()));
                        }
                    }
                }
            }
        } else {
            written_hashes.insert(relative.to_string_lossy().replace('\\', "/"), (digest, size));
        }
    }

    if let Ok(mut status) = status.lock() {
        status.total = entries.len();
        status.done = 0;
        status.bytes = 0;
        status.duplicates = duplicate_roms.len();
        status.verified = verified;
    }
    let merge_stem_set: HashSet<String> = merge_stems.keys().cloned().collect();
    let merge_digests: HashSet<String> = merge_stems
        .values()
        .map(|(_, digest)| digest.clone())
        .collect();
    let single_rom_merge = !merge_stems.is_empty()
        && entries
            .iter()
            .filter(|(_, relative, _)| relative.starts_with("Games/"))
            .count()
            == 1;
    let mut deferred_fronts: Vec<FrontImportEntry> = Vec::new();
    for (index, relative, name) in entries {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".to_string());
        }
        if let Some((package_stem, rest)) = parse_front_import_entry(&relative, platform) {
            if let Some((existing_stem, existing_rom)) = duplicate_fronts.get(&package_stem) {
                deferred_fronts.push(FrontImportEntry {
                    index,
                    name: name.clone(),
                    target_stem: existing_stem.clone(),
                    existing_rom: existing_rom.clone(),
                    rest,
                });
                continue;
            }
        }
        let is_merge_sidecar = !relative.starts_with("Games/")
            && (single_rom_merge
                || mentions_stem(&relative, &merge_stem_set)
                || relative.components().any(|component| {
                    merge_digests.contains(component.as_os_str().to_string_lossy().as_ref())
                }));
        // Achievement definitions/badges are not skipped with a duplicate
        // ROM: importing a pack into a library that already has the game
        // should still install its achievements.
        let is_achievement = relative.starts_with("linkSlot/Achievements/");
        if duplicate_roms.contains(&relative)
            || (!is_merge_sidecar
                && !is_achievement
                && !relative.starts_with("Games/")
                && mentions_stem(&relative, &duplicate_stems))
        {
            skipped += 1;
            bump(status, |status| {
                status.done += 1;
                status.skipped += 1;
            });
            continue;
        }
        let target = root.join(&relative);
        let target = crate::web::roms::checked_target(root, &target).map_err(|response| {
            format!(
                "目标路径无效：{}",
                String::from_utf8_lossy(&response.body)
            )
        })?;
        let target_exists = target.exists();
        if is_merge_sidecar && target_exists {
            // Same-SHA ROM already exists: keep existing materials untouched
            // and only fill in files that are still missing.
            written_hashes.remove(&relative.to_string_lossy().replace('\\', "/"));
            skipped += 1;
            bump(status, |status| {
                status.done += 1;
                status.skipped += 1;
            });
            continue;
        }
        if !is_merge_sidecar && target_exists && !overwrite {
            written_hashes.remove(&relative.to_string_lossy().replace('\\', "/"));
            conflicts.push(relative.to_string_lossy().replace('\\', "/"));
            skipped += 1;
            bump(status, |status| {
                status.done += 1;
                status.skipped += 1;
            });
            continue;
        }
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("读取 {name} 失败：{error}"))?;
        let temp = target.with_extension(format!(
            "{}.part",
            target.extension().and_then(|ext| ext.to_str()).unwrap_or("tmp")
        ));
        let result = (|| -> Result<u64, String> {
            let mut output =
                fs::File::create(&temp).map_err(|error| format!("创建 {name} 失败：{error}"))?;
            let size = std::io::copy(&mut entry, &mut output)
                .map_err(|error| format!("解压 {name} 失败：{error}"))?;
            output
                .sync_all()
                .map_err(|error| format!("同步 {name} 失败：{error}"))?;
            if target.exists() {
                fs::remove_file(&target)
                    .map_err(|error| format!("替换 {name} 失败：{error}"))?;
            }
            fs::rename(&temp, &target).map_err(|error| format!("保存 {name} 失败：{error}"))?;
            Ok(size)
        })();
        match result {
            Ok(size) => {
                imported += 1;
                bump(status, |status| {
                    status.done += 1;
                    status.imported += 1;
                    status.bytes += size;
                });
            }
            Err(error) => {
                let _ = fs::remove_file(&temp);
                return Err(error);
            }
        }
    }

    if !deferred_fronts.is_empty() {
        let (front_imported, front_skipped) =
            import_duplicate_fronts(root, platform, &mut archive, deferred_fronts, status)?;
        imported += front_imported;
        skipped += front_skipped;
    }

    let mut merge_metadata: HashMap<String, CartMeta> = HashMap::new();
    if let Some(mut metadata) = manifest.metadata {
        metadata.rom = rebase_entry(
            PathBuf::from(&metadata.rom),
            platform,
            base.as_deref(),
        )
        .to_string_lossy()
        .replace('\\', "/");
        let metadata_stem = entry_stem(Path::new(&metadata.rom));
        let duplicate = metadata_stem
            .as_ref()
            .is_some_and(|stem| duplicate_stems.contains(stem));
        let conflicted = conflicts.iter().any(|path| path == &metadata.rom);
        if duplicate {
            let merge_target = metadata_stem
                .as_deref()
                .filter(|stem| merge_stems.contains_key(*stem))
                .map(str::to_string);
            if let Some(stem) = merge_target {
                let digest = &merge_stems[&stem].1;
                if let Some(expected) = metadata.sha256.as_deref() {
                    if !digest.eq_ignore_ascii_case(expected) {
                        return Err("游戏元数据里的 ROM SHA-256 不匹配".to_string());
                    }
                }
                merge_metadata.insert(stem, metadata);
            } else {
                bump(status, |status| status.skipped += 1);
            }
        } else if conflicted {
            bump(status, |status| status.skipped += 1);
        } else {
            let rom = Path::new(&metadata.rom);
            let platform_prefix = format!("Games/{}/", platform.dir_name());
            if !metadata.rom.starts_with(&platform_prefix)
                || rom.is_absolute()
                || rom
                    .components()
                    .any(|component| matches!(component, std::path::Component::ParentDir))
            {
                return Err("游戏元数据里的 ROM 路径无效".to_string());
            }
            let target = root.join(&metadata.rom);
            let target = crate::web::roms::checked_target(root, &target).map_err(|response| {
                format!(
                    "游戏元数据路径无效：{}",
                    String::from_utf8_lossy(&response.body)
                )
            })?;
            if !target.is_file() {
                return Err("游戏包缺少元数据对应的 ROM".to_string());
            }
            let digest = crate::rom_id::sha256_file(&target)
                .map_err(|error| format!("计算 ROM SHA-256 失败：{error}"))?;
            if let Some(expected) = metadata.sha256.as_deref() {
                if !digest.eq_ignore_ascii_case(expected) {
                    return Err("游戏元数据里的 ROM SHA-256 不匹配".to_string());
                }
            }
            metadata.sha256 = Some(digest);
            if let Ok(file) = fs::metadata(&target) {
                metadata.size = Some(file.len());
                metadata.mtime = file
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|elapsed| elapsed.as_nanos() as u64);
            }
            metadata.platform = platform.dir_name().to_string();
            metadata.rom = metadata.rom.replace('\\', "/");
            cart_meta::write(root, platform, &target, &metadata)
                .map_err(|error| format!("写入游戏元数据失败：{error}"))?;
        }
    }
    for (stem, (existing, digest)) in &merge_stems {
        let merged = merge_duplicate_metadata(
            root,
            platform,
            existing,
            digest,
            merge_metadata.get(stem),
        );
        cart_meta::write(root, platform, &root.join(&merged.rom), &merged)
            .map_err(|error| format!("写入游戏元数据失败：{error}"))?;
    }

    // Ensure newly imported paths have their SHA in the database immediately,
    // even when the platform package had no metadata row.
    if !written_hashes.is_empty() {
        let carts = slot_store::scan_quiet(root)
            .map_err(|error| format!("扫描导入后的游戏库失败：{error}"))?;
        for cart in carts {
            let relative = cart_meta::relative(root, &cart.rom);
            let Some((digest, size)) = written_hashes.get(&relative) else {
                continue;
            };
            let _ = cart_meta::ensure(root, &cart);
            let mtime = fs::metadata(&cart.rom)
                .ok()
                .and_then(|file| file.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_nanos() as u64)
                .unwrap_or_default();
            let _ = cart_meta::set_sha256(root, &cart.rom, digest, *size, mtime);
        }
    }
    Ok(ImportOutcome {
        imported,
        skipped,
        conflicts,
    })
}

fn asset_exists(root: &Path, value: &str) -> bool {
    let path = Path::new(value);
    !path.is_absolute()
        && !path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
        && root.join(path).is_file()
}

fn relative_asset_if_exists(root: &Path, path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let relative = path.strip_prefix(root).ok()?;
    let text = relative.to_string_lossy().replace('\\', "/");
    (!text.is_empty()).then_some(text)
}

fn merge_asset_field(root: &Path, current: &mut Option<String>, incoming: Option<&String>) {
    let current_ok = current
        .as_deref()
        .is_some_and(|value| asset_exists(root, value));
    if current_ok {
        return;
    }
    if let Some(candidate) = incoming {
        if asset_exists(root, candidate) {
            *current = Some(candidate.clone());
        }
    }
}

/// Fill metadata fields that were previously empty with conventional files
/// discovered by the existing ROM's stem.  Existing valid references win.
fn fill_conventional_assets(root: &Path, platform: Platform, stem: &str, meta: &mut CartMeta) {
    let dir = platform.dir_name();
    if !meta.cover.as_deref().is_some_and(|value| asset_exists(root, value)) {
        if let Some(path) = relative_asset_if_exists(
            root,
            &root.join("Labels").join(dir).join(format!("{stem}.png")),
        ) {
            meta.cover = Some(path);
        }
    }
    let info = root.join("Info").join(dir);
    if !meta.intro.as_deref().is_some_and(|value| asset_exists(root, value)) {
        if let Some(path) =
            relative_asset_if_exists(root, &info.join(format!("{stem}.txt")))
        {
            meta.intro = Some(path);
        }
    }
    if !meta.video.as_deref().is_some_and(|value| asset_exists(root, value)) {
        if let Some(path) =
            relative_asset_if_exists(root, &info.join(format!("{stem}.mp4")))
        {
            meta.video = Some(path);
        }
    }
    if !meta.guide.as_deref().is_some_and(|value| asset_exists(root, value)) {
        let guides = root.join("Guides").join(dir);
        let found = relative_asset_if_exists(root, &guides.join(format!("{stem}.txt")))
            .or_else(|| relative_asset_if_exists(root, &guides.join(format!("{stem}.epub"))));
        if found.is_some() {
            meta.guide = found;
        }
    }
}

fn merge_duplicate_metadata(
    root: &Path,
    platform: Platform,
    existing: &CartMeta,
    digest: &str,
    incoming: Option<&CartMeta>,
) -> CartMeta {
    let rom_rel = existing.rom.replace('\\', "/");
    let stem = entry_stem(Path::new(&rom_rel)).unwrap_or_default();
    let mut merged = cart_meta::read(root, platform, &root.join(&rom_rel), &stem)
        .unwrap_or_else(|| existing.clone());
    if let Some(incoming) = incoming {
        merge_asset_field(root, &mut merged.cover, incoming.cover.as_ref());
        merge_asset_field(root, &mut merged.intro, incoming.intro.as_ref());
        merge_asset_field(root, &mut merged.video, incoming.video.as_ref());
        merge_asset_field(root, &mut merged.guide, incoming.guide.as_ref());
        merge_asset_field(root, &mut merged.cheat, incoming.cheat.as_ref());
        if merged
            .title
            .as_deref()
            .map_or(true, |value| value.trim().is_empty())
        {
            merged.title = incoming.title.clone();
        }
        if merged
            .code
            .as_deref()
            .map_or(true, |value| value.trim().is_empty())
        {
            merged.code = incoming.code.clone();
        }
        if merged.color.is_none() {
            merged.color = incoming.color.clone();
        }
        if merged.shell.is_none() {
            merged.shell = incoming.shell.clone();
        }
        if merged.core.is_none() {
            merged.core = incoming.core.clone();
        }
        for (key, value) in &incoming.extra {
            merged
                .extra
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
    }
    fill_conventional_assets(root, platform, &stem, &mut merged);
    merged.platform = platform.dir_name().to_string();
    merged.rom = rom_rel.clone();
    merged.sha256 = Some(digest.to_string());
    if let Ok(info) = fs::metadata(root.join(&rom_rel)) {
        merged.size = Some(info.len());
        merged.mtime = info
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_nanos() as u64);
    }
    merged
}

/// Put a `Games/<platform>/...` entry into the import sub-folder unless it is
/// already inside it.  Other libraries (Labels, Info, Saves…) keep the path the
/// package names; assets are looked up by stem, not by folder.
fn rebase_entry(relative: PathBuf, platform: Platform, base: Option<&str>) -> PathBuf {
    let Some(base) = base else {
        return relative;
    };
    if base.is_empty() {
        return relative;
    }
    let text = relative.to_string_lossy().replace('\\', "/");
    let parts: Vec<&str> = text.split('/').collect();
    if parts.len() < 3
        || parts[0] != "Games"
        || !parts[1].eq_ignore_ascii_case(platform.dir_name())
    {
        return relative;
    }
    let rest = parts[2..].join("/");
    if rest == base || rest.starts_with(&format!("{base}/")) {
        return relative;
    }
    PathBuf::from(format!("Games/{}/{base}/{rest}", platform.dir_name()))
}

/// 成就包随整合包导入，只接受与清单机种一致的定义 JSON 和徽章 PNG。
/// 目标路径按规范大小写重建，避免 Linux/大小写敏感的卡上落到错误目录。
fn allowed_achievement_entry(parts: &[&str], platform: Platform) -> Option<PathBuf> {
    if parts.iter().any(|part| {
        part.is_empty()
            || *part == "."
            || *part == ".."
            || part.contains(':')
            || part.chars().any(char::is_control)
    }) {
        return None;
    }
    let dir = platform.dir_name();
    if parts.len() >= 4 && !parts[3].eq_ignore_ascii_case(dir) {
        return None;
    }
    let kind = parts[2];
    if kind.eq_ignore_ascii_case("defs") {
        if parts.len() != 5 || !achievement_def_filename_ok(parts[4]) {
            return None;
        }
        return Some(PathBuf::from(format!(
            "linkSlot/Achievements/defs/{dir}/{}",
            parts[4]
        )));
    }
    if kind.eq_ignore_ascii_case("badges") {
        if parts.len() != 6 {
            return None;
        }
        let sha = parts[4];
        if sha.len() != 64 || !sha.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return None;
        }
        let name = parts[5];
        if !achievement_badge_filename_ok(name) {
            return None;
        }
        return Some(PathBuf::from(format!(
            "linkSlot/Achievements/badges/{dir}/{sha}/{name}"
        )));
    }
    None
}

fn allowed_entry(name: &str, platform: Platform) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    if name.contains('\0') || name.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = name.split('/').collect();
    if parts.len() < 3 {
        return None;
    }
    // 本前端私有区里的前盖工程 / 成就包：linkSlot/Fronts/<机种>/...、
    // linkSlot/Achievements/defs|badges/<机种>/...
    if parts[0] == "linkSlot" {
        if parts[1].eq_ignore_ascii_case("Achievements") {
            return allowed_achievement_entry(&parts, platform);
        }
        if parts.len() < 4 || !parts[1].eq_ignore_ascii_case("Fronts") {
            return None;
        }
        if !parts[2].eq_ignore_ascii_case(platform.dir_name()) {
            return None;
        }
        if parts
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
        {
            return None;
        }
        let extension = Path::new(&name)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        if !matches!(extension.to_ascii_lowercase().as_str(), "png" | "json") {
            return None;
        }
        return Some(PathBuf::from(&name));
    }
    if !matches!(
        parts[0],
        "Games"
            | "Labels"
            | "Info"
            | "Cheats"
            | "Saves"
            | "States"
            | "Guides"
            | "Fronts"
            | "BoxFronts"
    ) {
        return None;
    }
    if !parts[1].eq_ignore_ascii_case(platform.dir_name()) {
        return None;
    }
    if parts
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return None;
    }
    let path = PathBuf::from(&name);
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    match parts[0] {
        "Games" => {
            if !platform.accepts(&path) {
                return None;
            }
        }
        "Labels" => {
            if !matches!(extension, "png") {
                return None;
            }
        }
        "Info" => {
            if !matches!(extension, "txt" | "mp4") {
                return None;
            }
        }
        "Cheats" => {
            if parts.len() < 3 || !extension.eq_ignore_ascii_case("cht") {
                return None;
            }
        }
        "Saves" => {
            if parts.len() != 3 || !matches!(extension, "sav" | "srm") {
                return None;
            }
        }
        "States" => {
            if parts.len() < 5 {
                return None;
            }
        }
        "Guides" => {
            if !matches!(
                extension.to_ascii_lowercase().as_str(),
                "txt" | "epub"
            ) {
                return None;
            }
        }
        "Fronts" => {
            if parts.len() < 4
                || !matches!(extension.to_ascii_lowercase().as_str(), "png" | "json")
            {
                return None;
            }
        }
        "BoxFronts" => {
            if parts.len() < 3 || !slot_store::box_fronts::is_supported(&path) {
                return None;
            }
        }
        _ => return None,
    }
    Some(path)
}

fn bump(status: &Arc<Mutex<Status>>, update: impl FnOnce(&mut Status)) {
    if let Ok(mut status) = status.lock() {
        update(&mut status);
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn exports_and_imports_one_game_with_all_related_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Games/GBA/Sub")).unwrap();
        fs::create_dir_all(root.join("Labels/GBA")).unwrap();
        fs::create_dir_all(root.join("BoxFronts/GBA")).unwrap();
        fs::create_dir_all(root.join("Cheats/GBA/mgba")).unwrap();
        fs::create_dir_all(root.join("Saves/GBA")).unwrap();
        fs::create_dir_all(root.join("States/GBA/mgba/Test")).unwrap();
        fs::create_dir_all(root.join("Guides/GBA")).unwrap();
        fs::create_dir_all(root.join("linkSlot/Fronts/GBA/Test")).unwrap();
        fs::write(root.join("Games/GBA/Sub/Test.gba"), b"rom bytes").unwrap();
        fs::write(root.join("Labels/GBA/Test.png"), b"png bytes").unwrap();
        fs::write(root.join("BoxFronts/GBA/Test.png"), b"box front bytes").unwrap();
        fs::create_dir_all(root.join("Info/GBA")).unwrap();
        fs::write(root.join("Info/GBA/Test.txt"), "介绍".as_bytes()).unwrap();
        fs::write(root.join("Info/GBA/Test.mp4"), b"video").unwrap();
        fs::write(root.join("Guides/GBA/Test.epub"), b"epub bytes").unwrap();
        fs::write(root.join("Cheats/GBA/mgba/Test.cht"), b"cheat").unwrap();
        fs::write(root.join("Saves/GBA/Test.sav"), b"battery").unwrap();
        fs::write(root.join("States/GBA/mgba/Test/resume.state"), b"state").unwrap();
        fs::write(
            root.join("States/GBA/mgba/Test/playtime.json"),
            br#"{"schema":1,"seconds":12,"total_seconds":34}"#,
        )
        .unwrap();
        fs::write(root.join("linkSlot/Fronts/GBA/Test/index.json"), br#"{"schema":1,"faces":[]}"#).unwrap();
        fs::write(root.join("linkSlot/Fronts/GBA/Test/face.png"), b"front png").unwrap();
        fs::write(root.join("linkSlot/Fronts/GBA/Test/face.json"), b"front project").unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(
            root,
            "Games/GBA/Sub/Test.gba",
            &status,
            &cancel,
        )
        .unwrap();
        assert_eq!(
            zip.file_name().and_then(|name| name.to_str()),
            Some("Test.zip"),
            "the pack is not named after the game"
        );

        let manifest = {
            let file = fs::File::open(&zip).unwrap();
            let mut archive = zip::ZipArchive::new(file).unwrap();
            let mut entry = archive.by_name(MANIFEST).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        };
        assert_eq!(manifest["version"], 2);
        assert_eq!(
            manifest["hashes"]
                .as_object()
                .unwrap()
                .get("Games/GBA/Sub/Test.gba")
                .and_then(|value| value.as_str())
                .map(str::len),
            Some(64)
        );

        let imported = tempfile::tempdir().unwrap();
        let target = imported.path();
        import_zip(target, &zip, true, &status, &cancel).unwrap();
        assert_eq!(
            fs::read(target.join("Games/GBA/Sub/Test.gba")).unwrap(),
            b"rom bytes"
        );
        assert_eq!(
            fs::read(target.join("Labels/GBA/Test.png")).unwrap(),
            b"png bytes"
        );
        assert_eq!(
            fs::read(target.join("BoxFronts/GBA/Test.png")).unwrap(),
            b"box front bytes",
            "the game pack lost its square box front"
        );
        assert!(
            zip_entries(&zip)
                .iter()
                .any(|name| name == "BoxFronts/GBA/Test.png"),
            "the archive does not list the square box front"
        );
        assert_eq!(
            fs::read(target.join("Guides/GBA/Test.epub")).unwrap(),
            b"epub bytes"
        );
        assert_eq!(fs::read(target.join("Cheats/GBA/mgba/Test.cht")).unwrap(), b"cheat");
        assert_eq!(
            fs::read(target.join("linkSlot/Fronts/GBA/Test/face.png")).unwrap(),
            b"front png",
            "the game pack lost its front PNG"
        );
        assert_eq!(
            fs::read(target.join("linkSlot/Fronts/GBA/Test/face.json")).unwrap(),
            b"front project",
            "the game pack lost its editable front project"
        );
        assert!(
            zip_entries(&zip)
                .iter()
                .any(|name| name == "linkSlot/Fronts/GBA/Test/index.json"),
            "the archive does not list the front manifest"
        );
        assert!(
            !target.join("Saves/GBA/Test.sav").exists(),
            "the pack carried a battery save"
        );
        assert!(
            !target.join("States").exists(),
            "the pack carried save states"
        );
        assert!(
            !zip_entries(&zip).iter().any(|name| name.starts_with("Saves/")
                || name.starts_with("States/")),
            "the archive still lists saves"
        );
        let rom = target.join("Games/GBA/Sub/Test.gba");
        let meta = slot_store::cart_meta::read(target, Platform::Gba, &rom, "Test").unwrap();
        assert_eq!(meta.cover.as_deref(), Some("Labels/GBA/Test.png"));
        assert_eq!(meta.intro.as_deref(), Some("Info/GBA/Test.txt"));
        assert_eq!(meta.video.as_deref(), Some("Info/GBA/Test.mp4"));
        assert_eq!(meta.guide.as_deref(), Some("Guides/GBA/Test.epub"));
        assert!(meta.sha256.is_some(), "import did not persist SHA-256");

        let second = Arc::new(Mutex::new(Status::default()));
        import_zip(target, &zip, true, &second, &cancel).unwrap();
        let second = second.lock().unwrap();
        assert_eq!(second.duplicates, 1, "duplicate ROM was not detected");
        assert_eq!(second.imported, 0, "duplicate package rewrote files");
        assert_eq!(
            fs::read(target.join("Games/GBA/Sub/Test.gba")).unwrap(),
            b"rom bytes"
        );

        // Same bytes under a different local path must not create a second
        // card; its package stem "Test" and sidecars are skipped too.
        let other = tempfile::tempdir().unwrap();
        let other_root = other.path();
        fs::create_dir_all(other_root.join("Games/GBA")).unwrap();
        fs::write(other_root.join("Games/GBA/Other.gba"), b"rom bytes").unwrap();
        let carts = slot_store::scan_quiet(other_root).unwrap();
        let cart = carts.iter().find(|cart| cart.stem == "Other").unwrap();
        slot_store::cart_meta::ensure(other_root, cart).unwrap();
        let metadata = fs::metadata(&cart.rom).unwrap();
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap();
        slot_store::cart_meta::set_sha256(
            other_root,
            &cart.rom,
            &crate::rom_id::sha256_file(&cart.rom).unwrap(),
            metadata.len(),
            mtime,
        )
        .unwrap();
        let third = Arc::new(Mutex::new(Status::default()));
        import_zip(other_root, &zip, true, &third, &cancel).unwrap();
        assert_eq!(
            fs::read(other_root.join("Games/GBA/Other.gba")).unwrap(),
            b"rom bytes"
        );
        assert!(
            !other_root.join("Games/GBA/Sub/Test.gba").exists(),
            "same content under a different path was copied again"
        );
        assert!(
            !other_root.join("BoxFronts/GBA/Test.png").exists(),
            "a duplicate ROM brought a second copy of its box front"
        );
        assert_eq!(third.lock().unwrap().duplicates, 1);
    }

    #[test]
    fn a_duplicate_rom_receives_missing_materials_and_preserves_existing_ones() {
        let source = tempfile::tempdir().unwrap();
        let src = source.path();
        for dir in [
            "Games/GBA",
            "Labels/GBA",
            "Info/GBA",
            "Guides/GBA",
            "Cheats/GBA/mgba",
            "BoxFronts/GBA",
            "linkSlot/Fronts/GBA/Test",
        ] {
            fs::create_dir_all(src.join(dir)).unwrap();
        }
        fs::write(src.join("Games/GBA/Test.gba"), b"rom bytes").unwrap();
        fs::write(src.join("Labels/GBA/Test.png"), b"pack label").unwrap();
        fs::write(src.join("BoxFronts/GBA/Test.png"), b"pack box").unwrap();
        fs::write(src.join("Info/GBA/Test.txt"), b"pack intro").unwrap();
        fs::write(src.join("Info/GBA/Test.mp4"), b"pack video").unwrap();
        fs::write(src.join("Guides/GBA/Test.epub"), b"pack guide").unwrap();
        fs::write(src.join("Cheats/GBA/mgba/Test.cht"), b"pack cheat").unwrap();
        fs::write(src.join("linkSlot/Fronts/GBA/Test/index.json"), br#"{"schema":1,"faces":[]}"#).unwrap();
        fs::write(src.join("linkSlot/Fronts/GBA/Test/face.png"), b"pack front png").unwrap();
        fs::write(src.join("linkSlot/Fronts/GBA/Test/face.json"), b"pack front json").unwrap();
        let carts = slot_store::scan_quiet(src).unwrap();
        let cart = carts.iter().find(|cart| cart.stem == "Test").unwrap();
        slot_store::cart_meta::ensure(src, cart).unwrap();
        let mut source_meta =
            slot_store::cart_meta::read(src, Platform::Gba, &cart.rom, "Test").unwrap();
        source_meta.cover = Some("Labels/GBA/Test.png".into());
        source_meta.intro = Some("Info/GBA/Test.txt".into());
        source_meta.video = Some("Info/GBA/Test.mp4".into());
        source_meta.guide = Some("Guides/GBA/Test.epub".into());
        source_meta.cheat = Some("Cheats/GBA/mgba/Test.cht".into());
        source_meta.title = Some("包内标题".into());
        source_meta.extra.insert("shared".into(), "pack".into());
        source_meta.extra.insert("front_face".into(), "cartridge".into());
        slot_store::cart_meta::write(src, Platform::Gba, &cart.rom, &source_meta).unwrap();

        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(src, "Games/GBA/Test.gba", &status, &cancel).unwrap();

        let target = tempfile::tempdir().unwrap();
        let root = target.path();
        for dir in [
            "Games/GBA",
            "Labels/GBA",
            "Info/GBA",
            "linkSlot/Fronts/GBA/Test",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("Games/GBA/Test.gba"), b"rom bytes").unwrap();
        fs::write(root.join("Labels/GBA/Test.png"), b"local label").unwrap();
        fs::write(root.join("Info/GBA/Test.txt"), b"local intro").unwrap();
        fs::write(root.join("linkSlot/Fronts/GBA/Test/index.json"), b"local index").unwrap();
        let target_carts = slot_store::scan_quiet(root).unwrap();
        let target_cart = target_carts.iter().find(|cart| cart.stem == "Test").unwrap();
        slot_store::cart_meta::ensure(root, target_cart).unwrap();
        let mut target_meta =
            slot_store::cart_meta::read(root, Platform::Gba, &target_cart.rom, "Test").unwrap();
        target_meta.title = Some("本地标题".into());
        target_meta.cover = Some("Labels/GBA/Test.png".into());
        target_meta.intro = Some("Info/GBA/Test.txt".into());
        target_meta.video = None;
        target_meta.guide = None;
        target_meta.cheat = None;
        target_meta.extra.insert("shared".into(), "local".into());
        slot_store::cart_meta::write(root, Platform::Gba, &target_cart.rom, &target_meta).unwrap();

        let second = Arc::new(Mutex::new(Status::default()));
        // The zip tool always sends overwrite=true; existing materials must
        // still be skipped while missing ones are filled in.
        let outcome = import_zip_into(root, &zip, true, &second, &cancel, None, None).unwrap();
        assert_eq!(second.lock().unwrap().duplicates, 1);
        assert_eq!(outcome.imported, 6, "{outcome:?}");
        assert!(outcome.conflicts.is_empty(), "{outcome:?}");
        assert_eq!(fs::read(root.join("Games/GBA/Test.gba")).unwrap(), b"rom bytes");
        // Existing items are kept byte-for-byte, including custom favorites.
        assert_eq!(fs::read(root.join("Labels/GBA/Test.png")).unwrap(), b"local label");
        assert_eq!(fs::read(root.join("Info/GBA/Test.txt")).unwrap(), b"local intro");
        assert_eq!(
            fs::read(root.join("linkSlot/Fronts/GBA/Test/index.json")).unwrap(),
            b"local index"
        );
        // Missing items from the pack are added.
        assert_eq!(fs::read(root.join("BoxFronts/GBA/Test.png")).unwrap(), b"pack box");
        assert_eq!(fs::read(root.join("Info/GBA/Test.mp4")).unwrap(), b"pack video");
        assert_eq!(fs::read(root.join("Guides/GBA/Test.epub")).unwrap(), b"pack guide");
        assert_eq!(fs::read(root.join("Cheats/GBA/mgba/Test.cht")).unwrap(), b"pack cheat");
        assert_eq!(
            fs::read(root.join("linkSlot/Fronts/GBA/Test/face.png")).unwrap(),
            b"pack front png"
        );
        assert_eq!(
            fs::read(root.join("linkSlot/Fronts/GBA/Test/face.json")).unwrap(),
            b"pack front json"
        );

        let merged = slot_store::cart_meta::read(root, Platform::Gba, &target_cart.rom, "Test")
            .expect("merged metadata");
        assert_eq!(merged.title.as_deref(), Some("本地标题"));
        assert_eq!(merged.cover.as_deref(), Some("Labels/GBA/Test.png"));
        assert_eq!(merged.intro.as_deref(), Some("Info/GBA/Test.txt"));
        assert_eq!(merged.video.as_deref(), Some("Info/GBA/Test.mp4"));
        assert_eq!(merged.guide.as_deref(), Some("Guides/GBA/Test.epub"));
        assert_eq!(merged.cheat.as_deref(), Some("Cheats/GBA/mgba/Test.cht"));
        assert_eq!(
            merged.extra.get("shared").and_then(|value| value.as_str()),
            Some("local")
        );
        assert_eq!(
            merged.extra.get("front_face").and_then(|value| value.as_str()),
            Some("cartridge")
        );
        assert_eq!(
            merged.sha256.as_deref(),
            Some(crate::rom_id::sha256_hex(b"rom bytes").as_str())
        );

        // A second import is a complete no-op.
        let third = Arc::new(Mutex::new(Status::default()));
        let outcome = import_zip_into(root, &zip, true, &third, &cancel, None, None).unwrap();
        assert_eq!(outcome.imported, 0, "{outcome:?}");
        assert_eq!(third.lock().unwrap().duplicates, 1);
        assert_eq!(fs::read(root.join("Labels/GBA/Test.png")).unwrap(), b"local label");
        assert_eq!(fs::read(root.join("Info/GBA/Test.mp4")).unwrap(), b"pack video");
    }

    #[test]
    fn duplicate_import_merges_new_fronts_into_existing_front_manifest() {
        let source = tempfile::tempdir().unwrap();
        let src = source.path();
        fs::create_dir_all(src.join("Games/GBA")).unwrap();
        fs::write(src.join("Games/GBA/Game.gba"), b"rom bytes").unwrap();
        let source_fronts = src.join("linkSlot/Fronts/GBA/Game");
        fs::create_dir_all(&source_fronts).unwrap();
        fs::write(source_fronts.join("packface.png"), b"pack face png").unwrap();
        fs::write(source_fronts.join("packproj.png"), b"pack project png").unwrap();
        fs::write(source_fronts.join("packproj.json"), br#"{"schema":1}"#).unwrap();
        fs::write(
            source_fronts.join("index.json"),
            r#"{
  "schema": 1,
  "platform": "GBA",
  "rom": "Games/GBA/Game.gba",
  "faces": [
    {"id": "packface", "name": "包内前盖", "file": "packface.png", "model": "any", "order": 0, "created": 1, "source": "upload"},
    {"id": "packproj", "name": "工程前盖", "file": "packproj.png", "model": "any", "order": 1, "created": 2, "source": "project", "project": "packproj.json"}
  ]
}"#.as_bytes(),
        )
        .unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(src, "Games/GBA/Game.gba", &status, &cancel).unwrap();

        let target = tempfile::tempdir().unwrap();
        let root = target.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::write(root.join("Games/GBA/Game.gba"), b"rom bytes").unwrap();
        let local_fronts = root.join("linkSlot/Fronts/GBA/Game");
        fs::create_dir_all(&local_fronts).unwrap();
        fs::write(local_fronts.join("localface.png"), b"local face png").unwrap();
        fs::write(
            local_fronts.join("index.json"),
            r#"{"schema":1,"platform":"GBA","rom":"Games/GBA/Game.gba","faces":[{"id":"localface","name":"本地前盖","file":"localface.png","model":"any","order":0,"created":0,"source":"upload"}]}"#.as_bytes(),
        )
        .unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let cart = carts.iter().find(|cart| cart.stem == "Game").unwrap();
        slot_store::cart_meta::ensure(root, cart).unwrap();
        let digest = crate::rom_id::sha256_hex(b"rom bytes");
        let info = fs::metadata(&cart.rom).unwrap();
        let mtime = info
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or_default();
        slot_store::cart_meta::set_sha256(root, &cart.rom, &digest, info.len(), mtime).unwrap();
        let mut meta = slot_store::cart_meta::read(root, Platform::Gba, &cart.rom, "Game").unwrap();
        meta.extra.insert("front_face".into(), "localface".into());
        slot_store::cart_meta::write(root, Platform::Gba, &cart.rom, &meta).unwrap();

        let second = Arc::new(Mutex::new(Status::default()));
        let outcome = import_zip_into(root, &zip, true, &second, &cancel, None, None).unwrap();
        assert_eq!(second.lock().unwrap().duplicates, 1);
        assert_eq!(outcome.imported, 4, "{outcome:?}");
        let manifest = slot_store::fronts::load(root, Platform::Gba, "Game").unwrap();
        let ids: Vec<&str> = manifest.faces.iter().map(|face| face.id.as_str()).collect();
        assert_eq!(ids, vec!["localface", "packface", "packproj"], "{manifest:?}");
        let project = manifest
            .faces
            .iter()
            .find(|face| face.id == "packproj")
            .unwrap();
        assert_eq!(project.project.as_deref(), Some("packproj.json"));
        assert_eq!(project.source, slot_store::fronts::FrontSource::Project);
        assert_eq!(
            fs::read(local_fronts.join("localface.png")).unwrap(),
            b"local face png"
        );
        assert_eq!(
            fs::read(local_fronts.join("packface.png")).unwrap(),
            b"pack face png"
        );
        assert_eq!(
            fs::read(local_fronts.join("packproj.png")).unwrap(),
            b"pack project png"
        );
        assert_eq!(
            fs::read(local_fronts.join("packproj.json")).unwrap(),
            br#"{"schema":1}"#
        );
        let merged = slot_store::cart_meta::read(root, Platform::Gba, &cart.rom, "Game").unwrap();
        assert_eq!(
            merged.extra.get("front_face").and_then(|value| value.as_str()),
            Some("localface")
        );
    }

    #[test]
    fn duplicate_import_with_renamed_rom_merges_fronts_into_existing_stem() {
        let source = tempfile::tempdir().unwrap();
        let src = source.path();
        fs::create_dir_all(src.join("Games/GBA")).unwrap();
        fs::write(src.join("Games/GBA/口袋妖怪 - 叶绿.gba"), b"rom bytes").unwrap();
        let source_fronts = src.join("linkSlot/Fronts/GBA/口袋妖怪 - 叶绿");
        fs::create_dir_all(&source_fronts).unwrap();
        fs::write(source_fronts.join("renamedface.png"), b"renamed face png").unwrap();
        fs::write(
            source_fronts.join("index.json"),
            r#"{"schema":1,"platform":"GBA","rom":"Games/GBA/口袋妖怪 - 叶绿.gba","faces":[{"id":"renamedface","name":"改名前盖","file":"renamedface.png","model":"any","order":0,"created":1,"source":"upload"}]}"#.as_bytes(),
        )
        .unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(src, "Games/GBA/口袋妖怪 - 叶绿.gba", &status, &cancel).unwrap();

        let target = tempfile::tempdir().unwrap();
        let root = target.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::write(root.join("Games/GBA/宝可梦 - 叶绿.gba"), b"rom bytes").unwrap();
        let local_fronts = root.join("linkSlot/Fronts/GBA/宝可梦 - 叶绿");
        fs::create_dir_all(&local_fronts).unwrap();
        fs::write(local_fronts.join("oldface.png"), b"old face png").unwrap();
        fs::write(
            local_fronts.join("index.json"),
            r#"{"schema":1,"platform":"GBA","rom":"Games/GBA/宝可梦 - 叶绿.gba","faces":[{"id":"oldface","name":"本地前盖","file":"oldface.png","model":"any","order":0,"created":0,"source":"upload"}]}"#.as_bytes(),
        )
        .unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let cart = carts.iter().find(|cart| cart.stem == "宝可梦 - 叶绿").unwrap();
        slot_store::cart_meta::ensure(root, cart).unwrap();
        let digest = crate::rom_id::sha256_hex(b"rom bytes");
        let info = fs::metadata(&cart.rom).unwrap();
        let mtime = info
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or_default();
        slot_store::cart_meta::set_sha256(root, &cart.rom, &digest, info.len(), mtime).unwrap();
        let mut meta =
            slot_store::cart_meta::read(root, Platform::Gba, &cart.rom, "宝可梦 - 叶绿").unwrap();
        meta.extra.insert("front_face".into(), "oldface".into());
        slot_store::cart_meta::write(root, Platform::Gba, &cart.rom, &meta).unwrap();

        let second = Arc::new(Mutex::new(Status::default()));
        let outcome = import_zip_into(root, &zip, true, &second, &cancel, None, None).unwrap();
        assert_eq!(second.lock().unwrap().duplicates, 1);
        assert_eq!(outcome.imported, 2, "{outcome:?}");
        assert!(!root.join("Games/GBA/口袋妖怪 - 叶绿.gba").exists());
        assert!(!root.join("linkSlot/Fronts/GBA/口袋妖怪 - 叶绿").exists());
        let manifest = slot_store::fronts::load(root, Platform::Gba, "宝可梦 - 叶绿").unwrap();
        let ids: Vec<&str> = manifest.faces.iter().map(|face| face.id.as_str()).collect();
        assert_eq!(ids, vec!["oldface", "renamedface"], "{manifest:?}");
        assert_eq!(manifest.rom, "Games/GBA/宝可梦 - 叶绿.gba");
        assert_eq!(
            fs::read(local_fronts.join("renamedface.png")).unwrap(),
            b"renamed face png"
        );
        assert_eq!(
            fs::read(local_fronts.join("oldface.png")).unwrap(),
            b"old face png"
        );
        let merged =
            slot_store::cart_meta::read(root, Platform::Gba, &cart.rom, "宝可梦 - 叶绿").unwrap();
        assert_eq!(
            merged.extra.get("front_face").and_then(|value| value.as_str()),
            Some("oldface")
        );
    }

    #[test]
    fn a_duplicate_rom_in_another_folder_merges_sidecars_into_the_existing_cart() {
        let source = tempfile::tempdir().unwrap();
        let src = source.path();
        fs::create_dir_all(src.join("Games/GBA/Sub")).unwrap();
        fs::create_dir_all(src.join("Labels/GBA")).unwrap();
        fs::create_dir_all(src.join("Info/GBA")).unwrap();
        fs::write(src.join("Games/GBA/Sub/Test.gba"), b"rom bytes").unwrap();
        fs::write(src.join("Labels/GBA/Test.png"), b"pack label").unwrap();
        fs::write(src.join("Info/GBA/Test.txt"), b"pack intro").unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(src, "Games/GBA/Sub/Test.gba", &status, &cancel).unwrap();

        let target = tempfile::tempdir().unwrap();
        let root = target.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::write(root.join("Games/GBA/Test.gba"), b"rom bytes").unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let cart = carts.iter().find(|cart| cart.stem == "Test").unwrap();
        slot_store::cart_meta::ensure(root, cart).unwrap();
        let mut meta = slot_store::cart_meta::read(root, Platform::Gba, &cart.rom, "Test").unwrap();
        meta.title = Some("已有标题".into());
        slot_store::cart_meta::write(root, Platform::Gba, &cart.rom, &meta).unwrap();

        let second = Arc::new(Mutex::new(Status::default()));
        let outcome = import_zip_into(root, &zip, true, &second, &cancel, None, None).unwrap();
        assert_eq!(second.lock().unwrap().duplicates, 1);
        assert_eq!(outcome.imported, 2, "{outcome:?}");
        assert!(!root.join("Games/GBA/Sub/Test.gba").exists());
        assert_eq!(fs::read(root.join("Games/GBA/Test.gba")).unwrap(), b"rom bytes");
        assert_eq!(fs::read(root.join("Labels/GBA/Test.png")).unwrap(), b"pack label");
        assert_eq!(fs::read(root.join("Info/GBA/Test.txt")).unwrap(), b"pack intro");
        let merged = slot_store::cart_meta::read(root, Platform::Gba, &cart.rom, "Test").unwrap();
        assert_eq!(merged.title.as_deref(), Some("已有标题"));
        assert_eq!(merged.cover.as_deref(), Some("Labels/GBA/Test.png"));
        assert_eq!(merged.intro.as_deref(), Some("Info/GBA/Test.txt"));
        assert!(merged.sha256.is_some());
    }

    #[test]
    fn an_import_base_moves_flat_games_into_the_dropped_folder() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("Games/GBA")).unwrap();
        fs::write(source.path().join("Games/GBA/Test.gba"), b"rom").unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(
            source.path(),
            "Games/GBA/Test.gba",
            &status,
            &cancel,
        )
        .unwrap();

        let card = tempfile::tempdir().unwrap();
        let outcome = import_zip_into(
            card.path(),
            &zip,
            false,
            &status,
            &cancel,
            Some("动作游戏"),
            Some(Platform::Gba),
        )
        .unwrap();
        assert_eq!(outcome.imported, 1);
        assert_eq!(
            fs::read(card.path().join("Games/GBA/动作游戏/Test.gba")).unwrap(),
            b"rom"
        );

        // A different existing file is a conflict: the source pack stays.
        let conflict = tempfile::tempdir().unwrap();
        fs::create_dir_all(conflict.path().join("Games/GBA/动作游戏")).unwrap();
        fs::write(
            conflict.path().join("Games/GBA/动作游戏/Test.gba"),
            b"other",
        )
        .unwrap();
        let outcome = import_zip_into(
            conflict.path(),
            &zip,
            false,
            &status,
            &cancel,
            Some("动作游戏"),
            Some(Platform::Gba),
        )
        .unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(
            outcome.conflicts,
            vec!["Games/GBA/动作游戏/Test.gba".to_string()]
        );
        assert_eq!(
            fs::read(conflict.path().join("Games/GBA/动作游戏/Test.gba")).unwrap(),
            b"other"
        );

        // The drop folder cannot smuggle in another platform.
        let error = import_zip_into(
            card.path(),
            &zip,
            false,
            &status,
            &cancel,
            None,
            Some(Platform::Fc),
        )
        .unwrap_err();
        assert!(error.contains("不一致"), "{error}");
    }

    #[test]
    fn a_pack_that_already_carries_the_base_does_not_nest_twice() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("Games/GBA/动作游戏")).unwrap();
        fs::write(
            source.path().join("Games/GBA/动作游戏/Test.gba"),
            b"rom",
        )
        .unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(
            source.path(),
            "Games/GBA/动作游戏/Test.gba",
            &status,
            &cancel,
        )
        .unwrap();

        let card = tempfile::tempdir().unwrap();
        import_zip_into(
            card.path(),
            &zip,
            false,
            &status,
            &cancel,
            Some("动作游戏"),
            Some(Platform::Gba),
        )
        .unwrap();
        assert!(card.path().join("Games/GBA/动作游戏/Test.gba").is_file());
        assert!(!card
            .path()
            .join("Games/GBA/动作游戏/动作游戏/Test.gba")
            .exists());
    }

    fn mutate_manifest_hash(source: &Path, target: &Path) {
        let file = fs::File::open(source).unwrap();
        let mut source_zip = zip::ZipArchive::new(file).unwrap();
        let output = fs::File::create(target).unwrap();
        let mut output_zip = zip::ZipWriter::new(output);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for index in 0..source_zip.len() {
            let mut entry = source_zip.by_index(index).unwrap();
            let name = entry.name().to_string();
            output_zip.start_file(name.clone(), options).unwrap();
            if name == MANIFEST {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                let mut manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                if let Some(hash) = manifest["hashes"]
                    .as_object_mut()
                    .and_then(|hashes| hashes.values_mut().next())
                {
                    *hash = serde_json::Value::String("0".repeat(64));
                }
                output_zip
                    .write_all(serde_json::to_string(&manifest).unwrap().as_bytes())
                    .unwrap();
            } else {
                std::io::copy(&mut entry, &mut output_zip).unwrap();
            }
        }
        output_zip.finish().unwrap();
    }

    fn zip_entries(path: &Path) -> Vec<String> {
        let file = fs::File::open(path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        (0..archive.len())
            .filter_map(|index| archive.by_index(index).ok().map(|entry| entry.name().to_string()))
            .collect()
    }

    #[test]
    fn the_pack_keeps_the_games_chinese_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::write(root.join("Games/GBA/龙珠大冒险.gba"), b"rom bytes").unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(root, "Games/GBA/龙珠大冒险.gba", &status, &cancel).unwrap();
        assert_eq!(
            zip.file_name().and_then(|name| name.to_str()),
            Some("龙珠大冒险.zip")
        );
    }

    #[test]
    fn import_rejects_a_manifest_hash_mismatch_before_writing() {
        let source = tempfile::tempdir().unwrap();
        let source_root = source.path();
        fs::create_dir_all(source_root.join("Games/GBA")).unwrap();
        fs::write(source_root.join("Games/GBA/Game.gba"), b"rom bytes").unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(source_root, "Games/GBA/Game.gba", &status, &cancel).unwrap();
        let bad = source_root.join("bad.zip");
        mutate_manifest_hash(&zip, &bad);

        let target = tempfile::tempdir().unwrap();
        let result = import_zip(target.path(), &bad, true, &status, &cancel);
        assert!(result.is_err(), "mismatched hash was accepted");
        assert!(!target.path().join("Games/GBA/Game.gba").exists());
    }

    #[test]
    fn a_huge_export_is_split_into_volumes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        for stem in ["One", "Two", "Three", "Four"] {
            fs::write(root.join(format!("Games/GBA/{stem}.gba")), b"eightbyte").unwrap();
        }
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        // Four 9-byte ROMs and a 10-byte volume: one ROM per volume.
        let last = export_platform_with_limit(root, Platform::Gba, &status, &cancel, 10).unwrap();
        assert!(last.is_file());
        let files = status.lock().unwrap().files.clone();
        assert_eq!(files.len(), 4, "{files:?}");
        assert!(files[0].ends_with("-1.zip"), "{files:?}");
        assert!(files[3].ends_with("-4.zip"), "{files:?}");

        // Every volume stands on its own: importing it brings only its game.
        for (index, relative) in files.iter().enumerate() {
            let source = root.join(relative);
            let imported = tempfile::tempdir().unwrap();
            let target = imported.path();
            import_zip(target, &source, true, &status, &cancel).unwrap();
            let games: Vec<String> = ["One", "Two", "Three", "Four"]
                .into_iter()
                .filter(|stem| target.join(format!("Games/GBA/{stem}.gba")).is_file())
                .map(str::to_string)
                .collect();
            assert_eq!(games.len(), 1, "volume {index} carried {games:?}");
        }
    }

    #[test]
    fn split_volumes_keeps_order_and_never_drops_a_file() {
        assert!(split_volumes(&[], 10).is_empty());
        assert_eq!(split_volumes(&[4, 4], 10), vec![0..2]);
        assert_eq!(split_volumes(&[8, 8], 10), vec![0..1, 1..2]);
        // An entry bigger than the limit still gets its own volume.
        assert_eq!(split_volumes(&[2, 40, 2], 10), vec![0..1, 1..2, 2..3]);
        assert_eq!(split_volumes(&[1, 2, 3, 4], 4), vec![0..2, 2..3, 3..4]);
    }

    #[test]
    fn exports_then_imports_rom_labels_for_one_platform() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::create_dir_all(root.join("Labels/GBA")).unwrap();
        fs::create_dir_all(root.join("BoxFronts/GBA")).unwrap();
        fs::create_dir_all(root.join("Info/GBA")).unwrap();
        fs::create_dir_all(root.join("linkSlot/Fronts/GBA/Test")).unwrap();
        fs::write(root.join("Games/GBA/Test.gba"), b"rom bytes").unwrap();
        fs::write(root.join("Labels/GBA/Test.png"), b"png bytes").unwrap();
        fs::write(root.join("BoxFronts/GBA/Test.jpg"), b"box jpg").unwrap();
        fs::create_dir_all(root.join("Info/GBA")).unwrap();
        fs::write(root.join("Info/GBA/Test.txt"), "介绍".as_bytes()).unwrap();
        fs::write(root.join("Info/GBA/Test.mp4"), b"video").unwrap();
        fs::write(root.join("linkSlot/Fronts/GBA/Test/index.json"), b"{}").unwrap();
        fs::write(root.join("linkSlot/Fronts/GBA/Test/front.png"), b"front").unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_platform(root, Platform::Gba, &status, &cancel).unwrap();
        assert!(zip.is_file());

        let imported = tempfile::tempdir().unwrap();
        let target = imported.path();
        fs::create_dir_all(target.join("Games/GBA")).unwrap();
        import_zip(target, &zip, true, &status, &cancel).unwrap();
        assert_eq!(
            fs::read(target.join("Games/GBA/Test.gba")).unwrap(),
            b"rom bytes"
        );
        assert_eq!(
            fs::read(target.join("Labels/GBA/Test.png")).unwrap(),
            b"png bytes"
        );
        assert_eq!(
            fs::read(target.join("BoxFronts/GBA/Test.jpg")).unwrap(),
            b"box jpg",
            "the platform pack lost its hand-copied JPEG box front"
        );
        assert_eq!(
            fs::read_to_string(target.join("Info/GBA/Test.txt")).unwrap(),
            "介绍"
        );
        assert_eq!(
            fs::read(target.join("Info/GBA/Test.mp4")).unwrap(),
            b"video"
        );
        assert_eq!(
            fs::read(target.join("linkSlot/Fronts/GBA/Test/front.png")).unwrap(),
            b"front"
        );
    }

    #[test]
    fn a_split_platform_export_keeps_each_box_front_with_its_game() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::create_dir_all(root.join("BoxFronts/GBA")).unwrap();
        for (stem, rom, art) in [
            ("One", b"rom-one-01".as_slice(), b"box-one-1".as_slice()),
            ("Two", b"rom-two-02".as_slice(), b"box-two-2".as_slice()),
            ("Three", b"rom-three3".as_slice(), b"box-three".as_slice()),
        ] {
            fs::write(root.join(format!("Games/GBA/{stem}.gba")), rom).unwrap();
            fs::write(root.join(format!("BoxFronts/GBA/{stem}.png")), art).unwrap();
        }
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        // Each ROM (10 bytes) + its box front (9 bytes) fits one volume; the
        // next game does not, so a correct export emits one game per volume.
        export_platform_with_limit(root, Platform::Gba, &status, &cancel, 20).unwrap();
        let files = status.lock().unwrap().files.clone();
        assert_eq!(files.len(), 3, "{files:?}");

        for relative in files {
            let source = root.join(&relative);
            let imported = tempfile::tempdir().unwrap();
            let target = imported.path();
            import_zip(target, &source, true, &status, &cancel).unwrap();
            let present: Vec<&str> = ["One", "Two", "Three"]
                .into_iter()
                .filter(|stem| target.join(format!("Games/GBA/{stem}.gba")).is_file())
                .collect();
            assert_eq!(present.len(), 1, "{relative} carried {present:?}");
            let stem = present[0];
            assert!(
                target.join(format!("BoxFronts/GBA/{stem}.png")).is_file(),
                "{relative} lost the box front of {stem}"
            );
            for other in ["One", "Two", "Three"] {
                if other != stem {
                    assert!(
                        !target.join(format!("BoxFronts/GBA/{other}.png")).exists(),
                        "{relative} carried the box front of another game"
                    );
                }
            }
        }
    }

    #[test]
    fn a_game_pack_carries_its_achievements_and_imports_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::write(root.join("Games/GBA/Test.gba"), b"rom bytes").unwrap();
        let sha = crate::rom_id::sha256_hex(b"rom bytes");
        let other_sha = crate::rom_id::sha256_hex(b"other rom");
        let def_dir = root.join("linkSlot/Achievements/defs/GBA");
        let badge_dir = root.join("linkSlot/Achievements/badges/GBA").join(&sha);
        let other_badge_dir = root.join("linkSlot/Achievements/badges/GBA").join(&other_sha);
        let unlock_dir = root.join("linkSlot/Achievements/games/GBA");
        fs::create_dir_all(&def_dir).unwrap();
        fs::create_dir_all(&badge_dir).unwrap();
        fs::create_dir_all(&other_badge_dir).unwrap();
        fs::create_dir_all(&unlock_dir).unwrap();
        let definition = format!(
            r#"{{"schema":1,"game":{{"platform":"GBA","sha256":"{sha}"}},"achievements":[]}}"#
        );
        fs::write(def_dir.join("Test.json"), definition.as_bytes()).unwrap();
        fs::write(badge_dir.join("4266.png"), b"badge").unwrap();
        fs::write(
            def_dir.join("Other.json"),
            format!(
                r#"{{"schema":1,"game":{{"platform":"GBA","sha256":"{other_sha}"}},"achievements":[]}}"#
            )
            .as_bytes(),
        )
        .unwrap();
        fs::write(other_badge_dir.join("1.png"), b"other badge").unwrap();
        fs::write(unlock_dir.join(format!("{sha}.json")), b"unlocked").unwrap();

        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(root, "Games/GBA/Test.gba", &status, &cancel).unwrap();
        let entries = zip_entries(&zip);
        assert!(
            entries.contains(&"linkSlot/Achievements/defs/GBA/Test.json".to_string()),
            "{entries:?}"
        );
        assert!(
            entries.contains(&format!(
                "linkSlot/Achievements/badges/GBA/{sha}/4266.png"
            )),
            "{entries:?}"
        );
        assert!(
            !entries.iter().any(|name| name.contains("Other.json")
                || name.contains(&other_sha)
                || name.starts_with("linkSlot/Achievements/games/")),
            "unrelated achievements or unlock progress leaked into the pack: {entries:?}"
        );

        let imported = tempfile::tempdir().unwrap();
        let target = imported.path();
        import_zip(target, &zip, true, &status, &cancel).unwrap();
        assert_eq!(
            fs::read(target.join("linkSlot/Achievements/defs/GBA/Test.json")).unwrap(),
            definition.as_bytes()
        );
        assert_eq!(
            fs::read(target.join(format!(
                "linkSlot/Achievements/badges/GBA/{sha}/4266.png"
            )))
            .unwrap(),
            b"badge"
        );
        assert!(
            !target
                .join("linkSlot/Achievements/defs/GBA/Other.json")
                .exists()
        );

        // Re-importing into a library that already has the ROM (even when its
        // achievement files were removed) still restores the achievements.
        fs::remove_dir_all(target.join("linkSlot/Achievements")).unwrap();
        let second = Arc::new(Mutex::new(Status::default()));
        let outcome = import_zip_into(
            target,
            &zip,
            false,
            &second,
            &cancel,
            None,
            None,
        )
        .unwrap();
        assert_eq!(outcome.imported, 2, "{outcome:?}");
        assert_eq!(second.lock().unwrap().duplicates, 1);
        assert!(target.join("linkSlot/Achievements/defs/GBA/Test.json").is_file());
        assert!(target
            .join(format!("linkSlot/Achievements/badges/GBA/{sha}/4266.png"))
            .is_file());
    }

    #[test]
    fn a_platform_pack_carries_all_platform_achievements() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("Games/GBA")).unwrap();
        fs::create_dir_all(root.join("Games/FC")).unwrap();
        fs::write(root.join("Games/GBA/Test.gba"), b"rom bytes").unwrap();
        fs::write(root.join("Games/FC/Test.nes"), b"fc bytes").unwrap();
        let sha = crate::rom_id::sha256_hex(b"rom bytes");
        let orphan = crate::rom_id::sha256_hex(b"orphan");
        let fc_sha = crate::rom_id::sha256_hex(b"fc bytes");
        let base = root.join("linkSlot/Achievements");
        fs::create_dir_all(base.join("defs/GBA")).unwrap();
        fs::create_dir_all(base.join("defs/FC")).unwrap();
        fs::create_dir_all(base.join("badges/GBA").join(&sha)).unwrap();
        fs::create_dir_all(base.join("badges/GBA").join(&orphan)).unwrap();
        fs::create_dir_all(base.join("badges/FC").join(&fc_sha)).unwrap();
        fs::write(
            base.join("defs/GBA/Test.json"),
            format!(r#"{{"schema":1,"game":{{"platform":"GBA","sha256":"{sha}"}},"achievements":[]}}"#),
        )
        .unwrap();
        fs::write(
            base.join("defs/GBA/Bonus.json"),
            format!(r#"{{"schema":1,"game":{{"platform":"GBA","sha256":"{orphan}"}},"achievements":[]}}"#),
        )
        .unwrap();
        fs::write(
            base.join("defs/FC/Test.json"),
            format!(r#"{{"schema":1,"game":{{"platform":"FC","sha256":"{fc_sha}"}},"achievements":[]}}"#),
        )
        .unwrap();
        fs::write(base.join("badges/GBA").join(&sha).join("1.png"), b"gba badge").unwrap();
        fs::write(base.join("badges/GBA").join(&orphan).join("2.png"), b"orphan badge").unwrap();
        fs::write(base.join("badges/FC").join(&fc_sha).join("3.png"), b"fc badge").unwrap();

        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_platform(root, Platform::Gba, &status, &cancel).unwrap();
        let entries = zip_entries(&zip);
        for expected in [
            "linkSlot/Achievements/defs/GBA/Test.json".to_string(),
            "linkSlot/Achievements/defs/GBA/Bonus.json".to_string(),
            format!("linkSlot/Achievements/badges/GBA/{sha}/1.png"),
            format!("linkSlot/Achievements/badges/GBA/{orphan}/2.png"),
        ] {
            assert!(entries.contains(&expected), "missing {expected}: {entries:?}");
        }
        assert!(
            !entries.iter().any(|name| name.contains("/FC/")),
            "another platform's achievements leaked in: {entries:?}"
        );

        let imported = tempfile::tempdir().unwrap();
        import_zip(imported.path(), &zip, true, &status, &cancel).unwrap();
        assert!(imported
            .path()
            .join("linkSlot/Achievements/defs/GBA/Bonus.json")
            .is_file());
        assert!(imported
            .path()
            .join(format!("linkSlot/Achievements/badges/GBA/{orphan}/2.png"))
            .is_file());
        assert!(!imported.path().join("linkSlot/Achievements/defs/FC").exists());
    }

    #[test]
    fn import_only_accepts_achievements_for_the_pack_platform() {
        let sha = crate::rom_id::sha256_hex(b"rom");
        assert!(allowed_entry(
            "linkSlot/Achievements/defs/GBA/Test.json",
            Platform::Gba
        )
        .is_some());
        assert!(allowed_entry(
            &format!("linkSlot/Achievements/badges/GBA/{sha}/4266.png"),
            Platform::Gba
        )
        .is_some());
        // Casing of shared directory names is normalized to the canonical path.
        let normalized = allowed_entry(
            "linkSlot/achievements/DEFS/gba/Test.json",
            Platform::Gba,
        )
        .unwrap();
        assert_eq!(
            normalized,
            PathBuf::from("linkSlot/Achievements/defs/GBA/Test.json")
        );
        // Wrong platform, unlock records, traversal and non-whitelisted files.
        for name in [
            "linkSlot/Achievements/defs/FC/Test.json".to_string(),
            format!("linkSlot/Achievements/badges/FC/{sha}/4266.png"),
            "linkSlot/Achievements/games/GBA/deadbeef.json".to_string(),
            "linkSlot/Achievements/defs/GBA/../../escape.json".to_string(),
            "linkSlot/Achievements/defs/GBA/Test.txt".to_string(),
            format!("linkSlot/Achievements/badges/GBA/{sha}/badge.png"),
            format!("linkSlot/Achievements/badges/GBA/{}/1.png", "z".repeat(64)),
        ] {
            assert!(
                allowed_entry(&name, Platform::Gba).is_none(),
                "unsafe achievement entry was accepted: {name}"
            );
        }
    }

    #[test]
    fn import_base_normalization_and_relative_path_derivation() {
        assert_eq!(normalize_import_base("/").unwrap(), None);
        assert_eq!(
            normalize_import_base(" /动作游戏\\横版/ ").unwrap(),
            Some("动作游戏/横版".to_string())
        );
        for bad in [
            "../escape",
            "动作/../游戏",
            "动作//游戏",
            "动作/./游戏",
            "动作/游戏:1",
            "动作/游戏*",
            "动作/游戏?",
            "动作/ 游戏",
            "动作/游戏.",
            "动作/游戏<",
        ] {
            assert!(
                normalize_import_base(bad).is_err(),
                "unsafe base was accepted: {bad}"
            );
        }
        assert_eq!(
            base_from_relative_path("整合包/GBA/动作游戏/横版/龙珠.zip", Platform::Gba).unwrap(),
            Some("动作游戏/横版".to_string())
        );
        assert_eq!(
            base_from_relative_path("GBA/龙珠.zip", Platform::Gba).unwrap(),
            None
        );
        assert_eq!(
            base_from_relative_path("动作游戏/龙珠.zip", Platform::Gba).unwrap(),
            Some("动作游戏".to_string())
        );
        assert_eq!(
            base_from_relative_path("龙珠.zip", Platform::Gba).unwrap(),
            None
        );
        assert_eq!(
            base_from_relative_path("整合包/FC/动作游戏/龙珠.zip", Platform::Fc).unwrap(),
            Some("动作游戏".to_string())
        );
        // Unsupported platforms ignore folders so ONS/Arcade/NeoGeo stay flat.
        assert_eq!(
            base_from_relative_path("整合包/ONS/视觉小说/游戏.zip", Platform::Ons).unwrap(),
            None
        );
        assert!(base_from_relative_path("GBA/../escape/龙珠.zip", Platform::Gba).is_err());
    }

    #[test]
    fn nested_import_base_moves_rom_metadata_and_rejects_other_platforms() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("Games/GBA")).unwrap();
        fs::write(source.path().join("Games/GBA/Test.gba"), b"rom").unwrap();
        let status = Arc::new(Mutex::new(Status::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let zip = export_game(source.path(), "Games/GBA/Test.gba", &status, &cancel).unwrap();
        assert_eq!(inspect_zip_platform(&zip).unwrap(), Platform::Gba);

        let card = tempfile::tempdir().unwrap();
        let outcome = import_zip_into(
            card.path(),
            &zip,
            false,
            &status,
            &cancel,
            Some("动作游戏/横版"),
            Some(Platform::Gba),
        )
        .unwrap();
        assert_eq!(outcome.imported, 1);
        let rom = card.path().join("Games/GBA/动作游戏/横版/Test.gba");
        assert!(rom.is_file());
        let carts = slot_store::scan_quiet(card.path()).unwrap();
        let cart = carts.iter().find(|cart| cart.rom == rom).unwrap();
        let meta = cart_meta::read(card.path(), Platform::Gba, &cart.rom, &cart.stem).unwrap();
        assert_eq!(meta.rom, "Games/GBA/动作游戏/横版/Test.gba");

        // Unsupported platforms (ONS/Arcade/NeoGeo) refuse a non-empty base.
        let ons_dir = tempfile::tempdir().unwrap();
        let ons_zip = ons_dir.path().join("Demo.zip");
        {
            let mut output = fs::File::create(&ons_zip).unwrap();
            let mut writer = zip::ZipWriter::new(&mut output);
            let options = zip::write::SimpleFileOptions::default();
            let manifest = serde_json::json!({
                "format": "linkslot-collection",
                "version": 2,
                "platform": "ONS",
                "created": 0,
                "games": ["Games/ONS/Demo.zip"],
                "hashes": {},
            });
            writer.start_file(MANIFEST, options).unwrap();
            writer
                .write_all(serde_json::to_string(&manifest).unwrap().as_bytes())
                .unwrap();
            writer.start_file("Games/ONS/Demo.zip", options).unwrap();
            writer.write_all(b"ons-zip").unwrap();
            writer.finish().unwrap();
        }
        assert_eq!(inspect_zip_platform(&ons_zip).unwrap(), Platform::Ons);
        let ons_card = tempfile::tempdir().unwrap();
        let error = import_zip_into(
            ons_card.path(),
            &ons_zip,
            false,
            &status,
            &cancel,
            Some("视觉小说"),
            Some(Platform::Ons),
        )
        .unwrap_err();
        assert!(error.contains("不支持子文件夹导入"), "{error}");
        assert!(!ons_card.path().join("Games/ONS/视觉小说").exists());

        // Without a base the ONS pack still imports flat at Games/ONS/.
        import_zip_into(
            ons_card.path(),
            &ons_zip,
            false,
            &status,
            &cancel,
            None,
            Some(Platform::Ons),
        )
        .unwrap();
        assert!(ons_card.path().join("Games/ONS/Demo.zip").is_file());
    }
}
