//! Global achievement unlocks (`linkSlot/Achievements/unlocks.json`).
//!
//! Phase 1 achievements are global ("played 10 hours", "owns 100 carts"), so
//! they are not tied to a sync unit: one small file on the card and one copy in
//! the cloud root. The merge is a pure union: unlock ids are only ever added,
//! `at` keeps the earliest timestamp and `updated_at` the newest. Every failure
//! is a warning; achievements never change the save-sync result.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::error::{fs_error, LinkError, Result};
use crate::output::Reporter;
use crate::store;
use crate::sync::Ctx;
use crate::webdav::DavClient;

pub const SCHEMA: u32 = 1;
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

/// Best-effort global unlock sync after a save sync. Never returns an error:
/// a failure is only a warning (offline, no config, WebDAV down, ...).
pub fn sync_global(ctx: &Ctx, config: &Config, rep: &mut Reporter) {
    if let Err(error) = try_sync(ctx, config, rep) {
        rep.warn(format!("成就同步失败（不影响存档结果）：{error}"));
    }
}

fn try_sync(ctx: &Ctx, config: &Config, rep: &mut Reporter) -> Result<()> {
    let local = read_local(&ctx.root);
    let client = DavClient::new(config, rep)?;
    let cloud = match client.get(rep, &[CLOUD_FILE])? {
        None => Unlocks::default(),
        Some(bytes) => match Unlocks::parse(&bytes) {
            Some(unlocks) if unlocks.schema == SCHEMA => unlocks,
            Some(_) => {
                rep.warn("云端 achievements.json 版本不支持，跳过成就同步（不覆盖云端数据）");
                return Ok(());
            }
            None => {
                rep.warn("云端 achievements.json 已损坏，跳过成就同步（不覆盖云端数据）");
                return Ok(());
            }
        },
    };
    if local.is_empty() && cloud.is_empty() {
        return Ok(());
    }
    let merged = merge(&local, &cloud);
    if merged.local_changed {
        write_local(&ctx.root, &merged.local)?;
    }
    if merged.cloud_changed {
        client.put(rep, &[CLOUD_FILE], &cloud_bytes(&merged.cloud)?)?;
    }
    Ok(())
}

/// Local status for `achievements status [--json]`.
pub fn status(root: &Path) -> Unlocks {
    read_local(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unlocks(entries: &[(&str, u64)], updated_at: u64) -> Unlocks {
        Unlocks {
            schema: SCHEMA,
            unlocks: entries
                .iter()
                .map(|(id, at)| ((*id).to_string(), *at))
                .collect(),
            updated_at,
        }
    }

    #[test]
    fn merge_is_a_union_and_keeps_the_earliest_time() {
        let local = unlocks(&[("native:a", 300), ("native:b", 100)], 400);
        let cloud = unlocks(&[("native:b", 200), ("native:c", 50)], 350);
        let merged = merge(&local, &cloud);
        assert_eq!(merged.local.unlocks.get("native:a"), Some(&300));
        assert_eq!(merged.local.unlocks.get("native:b"), Some(&100));
        assert_eq!(merged.local.unlocks.get("native:c"), Some(&50));
        assert_eq!(merged.local.updated_at, 400);
        assert_eq!(merged.cloud, merged.local);
        assert!(merged.local_changed);
        assert!(merged.cloud_changed);
    }

    #[test]
    fn merging_an_empty_pair_is_a_noop() {
        let empty = Unlocks::default();
        let merged = merge(&empty, &empty);
        assert!(!merged.local_changed);
        assert!(!merged.cloud_changed);
        assert!(merged.local.unlocks.is_empty());
    }

    #[test]
    fn an_already_merged_pair_is_not_rewritten() {
        let local = unlocks(&[("native:a", 100)], 100);
        let merged = merge(&local, &local);
        assert!(!merged.local_changed);
        assert!(!merged.cloud_changed);
    }

    fn temp_root() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "linkslot-achievements-{}",
            crate::util::unique_suffix()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn local_files_roundtrip_and_tolerate_corruption() {
        let root = temp_root();
        assert!(read_local(&root).is_empty());
        let value = unlocks(&[("native:a", 100)], 100);
        write_local(&root, &value).unwrap();
        assert_eq!(read_local(&root), value);
        std::fs::write(local_path(&root), b"not json").unwrap();
        assert!(read_local(&root).is_empty());
        let mut future = value.clone();
        future.schema = SCHEMA + 1;
        write_local(&root, &future).unwrap();
        assert!(read_local(&root).is_empty());
    }
}