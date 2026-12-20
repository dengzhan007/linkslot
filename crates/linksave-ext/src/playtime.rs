//! Local/cloud play-time merge (`playtime.json`).
//!
//! `playtime.json` sits in the local unit directory
//! (`States/<platform>/<emulator>/<game>/playtime.json`) and at the *game*
//! level in the cloud (`<platform>/<rom sha256>/playtime.json`, next to
//! `state/` and `sav/`). It is deliberately **not** part of `meta.json`: it
//! never enters the file whitelist, the SHA-256 diff plan, the deletion
//! propagation, the conflict backups or the version arbitration. The save
//! transfer always runs first; `push`/`pull`/`sync` then merge playtime in a
//! best-effort step. Any playtime problem is a warning and never changes the
//! save outcome.
//!
//! Local schema (Slot increments `seconds` while the game runs):
//! `{"schema":1,"seconds":120,"total_seconds":400,"devices":{"dev-a":280,"dev-b":120}}`
//!
//! The cloud copy stores only `{"schema":1,"devices":{...},"total_seconds":400}`;
//! a `seconds` field there is ignored when reading. Merging takes the cloud
//! device table as the base, keeps `max(cloud[device], local.seconds)` for the
//! current device and writes `total_seconds` as the sum over all devices.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::client::Client;
use crate::error::{fs_error, LinkError, Result};
use crate::fsutil as store;
use crate::report::Reporter;
use crate::Target;

pub const SCHEMA: u32 = 2;
pub const PLAYTIME: &str = "playtime.json";

/// Content of one `playtime.json`. Every field is defaulted so partial files
/// (for example one written only by Slot) can still be read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playtime {
    #[serde(default)]
    pub schema: u32,
    /// This device's own counter; meaningless on the cloud copy.
    #[serde(default)]
    pub seconds: u64,
    #[serde(default)]
    pub total_seconds: u64,
    /// Per-device counters keyed by `config::device_id`.
    #[serde(default)]
    pub devices: BTreeMap<String, u64>,
    /// This device's launch count for this unit.
    #[serde(default)]
    pub plays: u64,
    /// Per-device launch counts, merged like `devices`.
    #[serde(default)]
    pub plays_devices: BTreeMap<String, u64>,
    /// Sum of `plays_devices`.
    #[serde(default)]
    pub total_plays: u64,
    /// UTC seconds of the newest launch across devices; 0 = never recorded.
    #[serde(default)]
    pub last_played_at: u64,
}

impl Playtime {
    /// Parse `playtime.json`; `None` for malformed JSON. The schema is checked
    /// by the caller ([`read_local`] is lenient, the cloud side is strict).
    pub fn parse(bytes: &[u8]) -> Option<Playtime> {
        serde_json::from_slice(bytes).ok()
    }

    /// Serialize the full local file (all four fields).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| LinkError::fs(format!("playtime.json 生成失败：{err}")))?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

/// The cloud copy only records the merged device tables and their sums.
#[derive(Serialize)]
struct CloudPlaytime<'a> {
    schema: u32,
    devices: &'a BTreeMap<String, u64>,
    total_seconds: u64,
    plays_devices: &'a BTreeMap<String, u64>,
    total_plays: u64,
    last_played_at: u64,
}

/// Serialize the cloud shape: merged tables plus their sums, no local counters.
pub fn cloud_bytes(playtime: &Playtime) -> Result<Vec<u8>> {
    let cloud = CloudPlaytime {
        schema: SCHEMA,
        devices: &playtime.devices,
        total_seconds: playtime.total_seconds,
        plays_devices: &playtime.plays_devices,
        total_plays: playtime.total_plays,
        last_played_at: playtime.last_played_at,
    };
    let mut bytes = serde_json::to_vec_pretty(&cloud)
        .map_err(|err| LinkError::fs(format!("playtime.json 生成失败：{err}")))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// One merge of a local counter with the cloud device table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged {
    /// Local file content to write back: `seconds` is this device's counter.
    pub local: Playtime,
    /// Cloud file content (`seconds` is always zero and is not serialized).
    pub cloud: Playtime,
    pub local_changed: bool,
    pub cloud_changed: bool,
}

/// Merge one device's local counter into the cloud device table.
///
/// - `devices` starts as a copy of the cloud table (the cloud is authoritative
///   for every other device);
/// - `devices[device_id] = max(cloud[device_id], local.seconds)`, so a zeroed
///   or reset local file never lowers the cloud value;
/// - `total_seconds` is the sum over all device counters;
/// - the local copy gets `seconds = devices[device_id]` so the next merge starts
///   from the merged value.
pub fn merge(local: &Playtime, cloud: &Playtime, device_id: &str) -> Merged {
    let mut devices = cloud.devices.clone();
    let seconds = local
        .seconds
        .max(cloud.devices.get(device_id).copied().unwrap_or(0));
    devices.insert(device_id.to_string(), seconds);
    let total_seconds = devices
        .values()
        .fold(0u64, |total, seconds| total.saturating_add(*seconds));

    let mut plays_devices = cloud.plays_devices.clone();
    let cloud_plays = cloud.plays_devices.get(device_id).copied().unwrap_or(0);
    let plays = local.plays.max(cloud_plays);
    // Do not add a zero entry for a device that never played this unit: it
    // would make every plain save sync rewrite the cloud file.
    if plays > 0 || cloud.plays_devices.contains_key(device_id) {
        plays_devices.insert(device_id.to_string(), plays);
    }
    let total_plays = plays_devices
        .values()
        .fold(0u64, |total, plays| total.saturating_add(*plays));
    let last_played_at = local.last_played_at.max(cloud.last_played_at);

    let local_out = Playtime {
        schema: SCHEMA,
        seconds,
        total_seconds,
        devices: devices.clone(),
        plays,
        plays_devices: plays_devices.clone(),
        total_plays,
        last_played_at,
    };
    let cloud_out = Playtime {
        schema: SCHEMA,
        seconds: 0,
        total_seconds,
        devices,
        plays: 0,
        plays_devices,
        total_plays,
        last_played_at,
    };
    let local_changed = local_out.seconds != local.seconds
        || local_out.total_seconds != local.total_seconds
        || local_out.devices != local.devices
        || local_out.plays != local.plays
        || local_out.plays_devices != local.plays_devices
        || local_out.total_plays != local.total_plays
        || local_out.last_played_at != local.last_played_at;
    let cloud_changed = cloud_out.total_seconds != cloud.total_seconds
        || cloud_out.devices != cloud.devices
        || cloud_out.plays_devices != cloud.plays_devices
        || cloud_out.total_plays != cloud.total_plays
        || cloud_out.last_played_at != cloud.last_played_at;
    Merged {
        local: local_out,
        cloud: cloud_out,
        local_changed,
        cloud_changed,
    }
}

/// Whether any side actually recorded play time. A card/cloud pair with no
/// counters at all is left untouched so a plain save sync never creates a
/// zeroed `playtime.json` (nor a cloud file) out of nowhere.
fn has_any_playtime(local: &Playtime, cloud: &Playtime) -> bool {
    local.seconds > 0
        || local.total_seconds > 0
        || !local.devices.is_empty()
        || local.plays > 0
        || local.total_plays > 0
        || !local.plays_devices.is_empty()
        || local.last_played_at > 0
        || cloud.total_seconds > 0
        || !cloud.devices.is_empty()
        || cloud.total_plays > 0
        || !cloud.plays_devices.is_empty()
        || cloud.last_played_at > 0
}

// ---------------------------------------------------------------------------
// Cloud I/O (through `linksave remote batch`)
// ---------------------------------------------------------------------------

/// `<unit dir>/playtime.json` on the card.
pub fn local_path(target: &Target) -> PathBuf {
    target.state_dir.join(PLAYTIME)
}

/// Read the local playtime file. A missing, unreadable or malformed file is
/// treated as "no local counter" (`0`) so a bad file can never abort a sync.
pub fn read_local(target: &Target, rep: &mut Reporter) -> Playtime {
    let path = local_path(target);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Playtime::default(),
        Err(err) => {
            rep.warn(format!(
                "无法读取本地 playtime.json（{}）：{err}",
                path.display()
            ));
            return Playtime::default();
        }
    };
    match Playtime::parse(&bytes) {
        Some(playtime) if playtime.schema <= SCHEMA => playtime,
        Some(_) => {
            rep.warn("本地 playtime.json 版本不支持，按 0 处理");
            Playtime::default()
        }
        None => {
            rep.warn("本地 playtime.json 已损坏，按 0 处理");
            Playtime::default()
        }
    }
}

/// Atomically write the local playtime file (creating the unit directory when
/// needed).
pub fn write_local(target: &Target, playtime: &Playtime) -> Result<()> {
    let path = local_path(target);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|err| fs_error(format!("无法创建目录 {}", dir.display()), err))?;
    }
    store::atomic_write(&path, &playtime.to_bytes()?)
}

/// `<platform>/<rom sha256>/playtime.json` below the remote root.
fn remote_path(target: &Target) -> String {
    format!("{}/{}", target.game_dir, PLAYTIME)
}

/// Merge and synchronize `playtime.json` for a unit after a successful save
/// transfer. Best-effort: every failure is only a warning.
pub fn sync(cloud: &Client, target: &Target, rep: &mut Reporter) {
    if let Err(err) = try_sync(cloud, target, rep) {
        rep.warn(format!("游戏时长同步失败（不影响存档结果）：{err}"));
    }
}

fn try_sync(cloud: &Client, target: &Target, rep: &mut Reporter) -> Result<()> {
    let remote = remote_path(target);

    let cloud_copy = match cloud.get(&remote)? {
        None => Playtime::default(),
        Some(bytes) => match Playtime::parse(&bytes) {
            // v1 is accepted (its counter fields read as zero) and rewritten
            // as v2; a newer schema is never overwritten.
            Some(playtime) if playtime.schema == 1 || playtime.schema == SCHEMA => playtime,
            Some(_) => {
                rep.warn("云端 playtime.json 版本不支持，跳过游戏时长同步（不覆盖云端数据）");
                return Ok(());
            }
            None => {
                rep.warn("云端 playtime.json 已损坏，跳过游戏时长同步（不覆盖云端数据）");
                return Ok(());
            }
        },
    };

    // The local playtime counter is also written by the game. Read it fresh
    // under the shared local lock right before merging/writing; the lock is
    // released before uploading, so a network round never stalls gameplay
    // flushes. Background post-sync can therefore safely overlap a game.
    let upload = {
        let _local = slot_state_lock::LocalStateLock::acquire(cloud.root())
            .map_err(|error| LinkError::fs(format!("获取本地游戏时长同步锁失败：{error}")))?;
        let local = read_local(target, rep);
        if !has_any_playtime(&local, &cloud_copy) {
            return Ok(());
        }
        let merged = merge(&local, &cloud_copy, &target.device_id);
        if merged.local_changed {
            write_local(target, &merged.local)?;
        }
        if merged.cloud_changed {
            Some(cloud_bytes(&merged.cloud)?)
        } else {
            None
        }
    };

    if let Some(bytes) = upload {
        cloud.put_with_parents(&remote, &bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playtime(seconds: u64, devices: &[(&str, u64)]) -> Playtime {
        Playtime {
            schema: SCHEMA,
            seconds,
            devices: devices
                .iter()
                .map(|(device, seconds)| ((*device).to_string(), *seconds))
                .collect(),
            ..Playtime::default()
        }
    }

    #[test]
    fn merge_takes_the_max_per_device_and_sums_the_total() {
        let local = playtime(120, &[("a", 120)]);
        let cloud = playtime(0, &[("a", 90), ("b", 300)]);
        let merged = merge(&local, &cloud, "a");
        assert_eq!(merged.cloud.devices.get("a"), Some(&120));
        assert_eq!(merged.cloud.devices.get("b"), Some(&300));
        assert_eq!(merged.cloud.total_seconds, 420);
        assert_eq!(merged.local.total_seconds, 420);
        assert!(merged.cloud_changed);
    }

    #[test]
    fn an_empty_pair_has_nothing_to_merge() {
        let empty = Playtime::default();
        assert!(!has_any_playtime(&empty, &empty));
        let local = playtime(120, &[("a", 120)]);
        assert!(has_any_playtime(&local, &empty));
    }
}
