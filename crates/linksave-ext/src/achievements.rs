//! Global achievement unlocks (`linkSlot/Achievements/unlocks.json`).
//!
//! Phase 1 achievements are global ("played 10 hours", "owns 100 carts"), so
//! they are not tied to a sync unit: one small file on the card and one copy in
//! the cloud root. The merge is a pure union: unlock ids are only ever added,
//! `at` keeps the earliest timestamp and `updated_at` the newest. Every failure
//! is a warning; achievements never change the save-sync result.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::client::{get_op, write_ops, Client, Entry};
use crate::error::{fs_error, LinkError, Result};
use crate::fsutil as store;
use crate::report::Reporter;

pub const SCHEMA: u32 = 1;
/// 云端文件在同步期间可能被另一台设备改写；重新读取并重新合并的次数。
pub const LOCAL_REL: &str = "linkSlot/Achievements/unlocks.json";
pub const CLOUD_FILE: &str = "achievements.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unlocks {
    #[serde(default)]
    pub schema: u32,
    /// Achievement id -> UTC seconds of the earliest unlock.
    #[serde(default)]
    pub unlocks: BTreeMap<String, u64>,
    #[serde(default)]
    pub updated_at: u64,
}

impl Unlocks {
    pub fn parse(bytes: &[u8]) -> Option<Unlocks> {
        serde_json::from_slice(bytes).ok()
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| LinkError::fs(format!("unlocks.json 生成失败：{err}")))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn is_empty(&self) -> bool {
        self.unlocks.is_empty() && self.updated_at == 0
    }
}

pub fn local_path(root: &Path) -> PathBuf {
    root.join(LOCAL_REL)
}

/// Read the local file; missing/corrupt/unknown schema reads as empty.
pub fn read_local(root: &Path) -> Unlocks {
    let Ok(bytes) = std::fs::read(local_path(root)) else {
        return Unlocks::default();
    };
    match Unlocks::parse(&bytes) {
        Some(unlocks) if unlocks.schema <= SCHEMA => unlocks,
        _ => Unlocks::default(),
    }
}

pub fn write_local(root: &Path, unlocks: &Unlocks) -> Result<()> {
    let path = local_path(root);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|err| fs_error(format!("无法创建目录 {}", dir.display()), err))?;
    }
    store::atomic_write(&path, &unlocks.to_bytes()?)
}

fn cloud_bytes(unlocks: &Unlocks) -> Result<Vec<u8>> {
    let cloud = Unlocks {
        schema: SCHEMA,
        unlocks: unlocks.unlocks.clone(),
        updated_at: unlocks.updated_at,
    };
    cloud.to_bytes()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged {
    pub local: Unlocks,
    pub cloud: Unlocks,
    pub local_changed: bool,
    pub cloud_changed: bool,
}

/// Union merge: ids are only added, `at` keeps the earliest unlock time and
/// `updated_at` the newest value.
pub fn merge(local: &Unlocks, cloud: &Unlocks) -> Merged {
    let mut unlocks = local.unlocks.clone();
    for (id, at) in &cloud.unlocks {
        unlocks
            .entry(id.clone())
            .and_modify(|current| *current = (*current).min(*at))
            .or_insert(*at);
    }
    let updated_at = local.updated_at.max(cloud.updated_at);
    let merged = Unlocks {
        schema: SCHEMA,
        unlocks,
        updated_at,
    };
    // An empty pair must stay a no-op (no zeroed file is ever created).
    let touched = !merged.unlocks.is_empty() || merged.updated_at != 0;
    Merged {
        local: merged.clone(),
        cloud: merged.clone(),
        local_changed: touched
            && (local.unlocks != merged.unlocks
                || local.updated_at != merged.updated_at
                || local.schema != SCHEMA),
        cloud_changed: touched
            && (cloud.unlocks != merged.unlocks
                || cloud.updated_at != merged.updated_at
                || cloud.schema != SCHEMA),
    }
}

// ---------------------------------------------------------------------------
// Phase 2: per-game unlocks
// ---------------------------------------------------------------------------

/// Per-game unlock files written by the device:
/// `linkSlot/Achievements/games/<platform>/<sha256>.json`.
pub const GAMES_REL: &str = "linkSlot/Achievements/games";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameUnlocks {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub unlocks: BTreeMap<String, u64>,
    #[serde(default)]
    pub updated_at: u64,
}

impl GameUnlocks {
    pub fn parse(bytes: &[u8]) -> Option<GameUnlocks> {
        serde_json::from_slice(bytes).ok()
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| LinkError::fs(format!("游戏成就文件生成失败：{err}")))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn is_empty(&self) -> bool {
        self.unlocks.is_empty() && self.updated_at == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MergedGame {
    local: GameUnlocks,
    cloud: GameUnlocks,
    local_changed: bool,
    cloud_changed: bool,
}

fn merge_game(local: &GameUnlocks, cloud: &GameUnlocks) -> MergedGame {
    let mut unlocks = local.unlocks.clone();
    for (id, at) in &cloud.unlocks {
        unlocks
            .entry(id.clone())
            .and_modify(|current| *current = (*current).min(*at))
            .or_insert(*at);
    }
    let merged = GameUnlocks {
        schema: SCHEMA,
        platform: local.platform.clone(),
        sha256: local.sha256.clone(),
        unlocks,
        updated_at: local.updated_at.max(cloud.updated_at),
    };
    let touched = !merged.unlocks.is_empty() || merged.updated_at != 0;
    MergedGame {
        local: merged.clone(),
        cloud: merged.clone(),
        local_changed: touched
            && (local.unlocks != merged.unlocks
                || local.updated_at != merged.updated_at
                || local.schema != SCHEMA),
        cloud_changed: touched
            && (cloud.unlocks != merged.unlocks
                || cloud.updated_at != merged.updated_at
                || cloud.schema != SCHEMA),
    }
}

fn game_files(root: &Path) -> Vec<(String, String, PathBuf)> {
    let base = root.join(GAMES_REL);
    let Ok(platforms) = std::fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for platform in platforms.flatten() {
        if !platform
            .file_type()
            .map(|kind| kind.is_dir())
            .unwrap_or(false)
        {
            continue;
        }
        let Some(platform_name) = platform.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(platform.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(sha) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            files.push((platform_name.clone(), sha.to_string(), path));
        }
    }
    files
}

fn write_game(path: &Path, unlocks: &GameUnlocks) -> Result<()> {
    store::atomic_write(path, &unlocks.to_bytes()?)
}

fn record_cloud_merged(
    root: &Path,
    platform: &str,
    sha: &str,
    ids: &BTreeSet<String>,
) -> Result<()> {
    let path = root.join(CLOUD_MERGED_FILE);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| LinkError::fs(format!("创建云端成就提示目录失败：{error}")))?;
    }
    let mut doc: serde_json::Value = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| serde_json::json!({"schema": 1, "entries": []}));
    doc["schema"] = serde_json::json!(1);
    if !doc
        .get("entries")
        .map(|value| value.is_array())
        .unwrap_or(false)
    {
        doc["entries"] = serde_json::json!([]);
    }
    let entries = doc["entries"].as_array_mut().expect("entries array");
    let matching = entries.iter_mut().find(|entry| {
        entry.get("platform").and_then(|value| value.as_str()) == Some(platform)
            && entry.get("sha256").and_then(|value| value.as_str()) == Some(sha)
    });
    if let Some(entry) = matching {
        if !entry
            .get("ids")
            .map(|value| value.is_array())
            .unwrap_or(false)
        {
            entry["ids"] = serde_json::json!([]);
        }
        let list = entry["ids"].as_array_mut().expect("ids array");
        for id in ids {
            if !list.iter().any(|value| value.as_str() == Some(id)) {
                list.push(serde_json::json!(id));
            }
        }
    } else {
        entries.push(serde_json::json!({
            "platform": platform,
            "sha256": sha,
            "ids": ids.iter().collect::<Vec<_>>(),
        }));
    }
    let bytes = serde_json::to_vec_pretty(&doc)
        .map_err(|error| LinkError::fs(format!("成就提示序列化失败：{error}")))?;
    store::atomic_write(&path, &bytes)
}

// ---------------------------------------------------------------------------
// Cloud I/O (through `linksave remote batch`)
// ---------------------------------------------------------------------------

/// Global + per-game unlock sync, called after the save sync.
pub fn sync(cloud: &Client, root: &Path, rep: &mut Reporter) {
    if let Err(error) = try_sync(cloud, root, rep) {
        rep.warn(format!("成就同步失败（不影响存档结果）：{error}"));
    }
}

fn try_sync(cloud: &Client, root: &Path, rep: &mut Reporter) -> Result<()> {
    let games = game_files(root);

    // One network round for every read: the global file plus one per game.
    let mut ops = Vec::with_capacity(games.len() + 1);
    ops.push(get_op(CLOUD_FILE));
    for (platform, sha, _) in &games {
        ops.push(get_op(&format!("{platform}/{sha}/{CLOUD_FILE}")));
    }
    let mut replies = cloud.call(&ops)?;
    let global_reply = replies.remove(0);

    // Post-sync runs in the background after the save-sync screen is released.
    // The player may already be in a game, writing playtime/unlocks through
    // the same local lock. Read local files fresh only inside this short
    // commit section; never hold the lock across the network rounds above or
    // below. Cloud writes are built from this fresh merge; unlocks added after
    // it are kept locally and picked up by the next sync.
    let mut cloud_ops = None;
    {
        let _local = slot_state_lock::LocalStateLock::acquire(root)
            .map_err(|error| LinkError::fs(format!("获取本地成就同步锁失败：{error}")))?;
        let local_global = read_local(root);
        let mut puts: Vec<(String, Vec<u8>)> = Vec::new();
        let mut notices: Vec<(String, String, BTreeSet<String>)> = Vec::new();
        let mut game_local: Vec<(PathBuf, GameUnlocks)> = Vec::new();

        // --- global unlocks -----------------------------------------------
        if let Some(cloud_global) = parse_global(global_reply, rep) {
            if !(local_global.is_empty() && cloud_global.is_empty()) {
                let merged = merge(&local_global, &cloud_global);
                if merged.local_changed {
                    write_local(root, &merged.local)?;
                }
                if merged.cloud_changed {
                    puts.push((CLOUD_FILE.to_string(), cloud_bytes(&merged.cloud)?));
                }
            }
        }

        // --- per-game unlocks ---------------------------------------------
        for ((platform, sha, path), reply) in games.iter().zip(replies) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    rep.warn(format!("读取 {} 失败：{error}", path.display()));
                    continue;
                }
            };
            let local = match GameUnlocks::parse(&bytes) {
                Some(unlocks) if unlocks.schema <= SCHEMA => unlocks,
                Some(_) => {
                    rep.warn(format!("{platform}/{sha} 成就文件版本不支持，跳过"));
                    continue;
                }
                None => {
                    rep.warn(format!("{platform}/{sha} 成就文件损坏，跳过"));
                    continue;
                }
            };
            let cloud_copy = match parse_game(reply, platform, sha, &local, rep) {
                Some(unlocks) => unlocks,
                None => continue,
            };
            let mut new_ids = BTreeSet::new();
            collect_cloud_new(&local, &cloud_copy, &mut new_ids);
            let merged = merge_game(&local, &cloud_copy);
            if merged.local_changed {
                game_local.push((path.clone(), merged.local));
            }
            if merged.cloud_changed {
                puts.push((
                    format!("{platform}/{sha}/{CLOUD_FILE}"),
                    merged.cloud.to_bytes()?,
                ));
            }
            if !new_ids.is_empty() {
                notices.push((platform.clone(), sha.clone(), new_ids));
            }
        }

        // Every put names its full parent path (`platform/sha`). The remote
        // engine creates that directory chain before the file is uploaded, so
        // local-only games no longer fail with HTTP 409.
        if !puts.is_empty() {
            cloud_ops = Some(write_ops(&puts));
        }

        for (path, unlocks) in &game_local {
            write_game(path, unlocks)?;
        }
        for (platform, sha, ids) in &notices {
            if let Err(error) = record_cloud_merged(root, platform, sha, ids) {
                rep.warn(format!("写入云端成就提示失败（不影响结果）：{error}"));
            }
        }
    }

    // --- one network write round (local lock already released) -------------
    if let Some(ops) = cloud_ops {
        let replies = cloud.call(&ops)?;
        for (index, reply) in replies.iter().enumerate() {
            if !reply.ok {
                rep.warn(format!(
                    "云端写入第 {} 项失败：{}",
                    index + 1,
                    reply.message()
                ));
            }
        }
    }
    Ok(())
}

/// Decode the global cloud copy; `None` means "skip, do not overwrite".
fn parse_global(reply: Entry, rep: &mut Reporter) -> Option<Unlocks> {
    if !reply.ok {
        rep.warn(format!(
            "读取云端 achievements.json 失败：{}",
            reply.message()
        ));
        return None;
    }
    if reply.missing {
        return Some(Unlocks::default());
    }
    match Unlocks::parse(reply.body.as_deref().unwrap_or(&[])) {
        Some(unlocks) if unlocks.schema == SCHEMA => Some(unlocks),
        Some(_) => {
            rep.warn("云端 achievements.json 版本不支持，跳过成就同步（不覆盖云端数据）");
            None
        }
        None => {
            rep.warn("云端 achievements.json 已损坏，跳过成就同步（不覆盖云端数据）");
            None
        }
    }
}

/// Decode one game's cloud copy; `None` means "skip, do not overwrite".
fn parse_game(
    reply: Entry,
    platform: &str,
    sha: &str,
    local: &GameUnlocks,
    rep: &mut Reporter,
) -> Option<GameUnlocks> {
    if !reply.ok {
        rep.warn(format!(
            "读取云端 {platform}/{sha} 成就失败：{}",
            reply.message()
        ));
        return None;
    }
    if reply.missing {
        return Some(GameUnlocks {
            schema: SCHEMA,
            platform: local.platform.clone(),
            sha256: local.sha256.clone(),
            ..GameUnlocks::default()
        });
    }
    match GameUnlocks::parse(reply.body.as_deref().unwrap_or(&[])) {
        Some(unlocks) if unlocks.schema == SCHEMA => Some(unlocks),
        Some(_) => {
            rep.warn(format!(
                "云端 {platform}/{sha} 成就版本不支持，跳过（不覆盖）"
            ));
            None
        }
        None => {
            rep.warn(format!("云端 {platform}/{sha} 成就已损坏，跳过（不覆盖）"));
            None
        }
    }
}

/// 云端已有、本机尚无的成就 id：同步完成后由掌机提示「云端成就」。
const CLOUD_MERGED_FILE: &str = "linkSlot/Achievements/cloud-merged.json";
fn collect_cloud_new(local: &GameUnlocks, cloud: &GameUnlocks, out: &mut BTreeSet<String>) {
    for id in cloud.unlocks.keys() {
        if !local.unlocks.contains_key(id) {
            out.insert(id.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_global_merge_is_a_union_of_both_sides() {
        let mut local = Unlocks {
            schema: SCHEMA,
            ..Unlocks::default()
        };
        local.unlocks.insert("native:a".to_string(), 100);
        let mut cloud = Unlocks {
            schema: SCHEMA,
            ..Unlocks::default()
        };
        cloud.unlocks.insert("native:b".to_string(), 50);
        let merged = merge(&local, &cloud);
        assert!(merged.local.unlocks.contains_key("native:b"));
        assert!(merged.cloud.unlocks.contains_key("native:a"));
        assert!(merged.cloud_changed);
    }
}
