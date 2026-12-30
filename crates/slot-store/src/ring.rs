use std::path::{Path, PathBuf};

use crate::atomic::{atomic_write, sync_dir};
use crate::core::Core;
use crate::stamp::{format_stamp, parse_stamp};
use crate::Platform;

pub const RING_MAX: usize = 10;

const STATE_EXT: &str = "state";
const THUMB_EXT: &str = "png";
const META_EXT: &str = "meta";
const RESUME: &str = "resume";
const REFUSED: &str = "resume-refused";

/// Sidecar metadata stored next to a savestate (`<stamp>.meta` or
/// `resume.meta`).  The only field today is the SHA-256 of the battery save
/// (SRAM) as it was when the state was captured; `None` means "no SRAM at
/// save time" (a game without a battery save), which is different from a
/// legacy state whose sidecar is missing entirely.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct StateMeta {
    #[serde(default)]
    pub sav_sha256: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StateEntry {
    pub stamp: String,
    pub state: PathBuf,
    pub thumb: PathBuf,
}

pub struct StateRing {
    dir: PathBuf,
}

/// 即时存档的目录：`States/<平台目录>/<核心>/<stem>/`（ring，不是单个文件）。
///
/// **只有一个入口，核心名必须由调用方给**：`slot_store::core_for` 允许用户为某张
/// 卡带换核心（core picker），换完核心后它的即时存档本来就落在
/// `States/<平台>/<新核心>/<stem>/`。如果这里偷偷用"平台默认核心"，换过核心的
/// 卡带会**找不到自己以前的即时存档**（读档列表突然变空、旧档变成孤儿文件）。
///
/// 也不提供"默认核心"的重载：同平台有多个核心时（SFC 的 snes9x / supafaust、
/// FC 的 fceumm / nestopia），"默认"与"实际"必然分叉，两个入口早晚有人挑错那个。
/// 调用方（`StateRing::new`、`arcade::save_paths`）显式把核心传进来。
pub fn state_dir(root: &Path, platform: Platform, core: Core, stem: &str) -> PathBuf {
    root.join("States")
        .join(platform.dir_name())
        .join(core.as_str())
        .join(stem)
}

impl StateRing {
    pub fn new(root: &Path, platform: Platform, core: Core, stem: &str) -> Self {
        StateRing {
            dir: state_dir(root, platform, core, stem),
        }
    }

    /// Where this ring writes, for the logs (a state that lands under another
    /// core's folder is invisible to the running game's list).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn push(&self, state: &[u8], thumb_png: &[u8], stamp: &str) -> std::io::Result<()> {
        self.push_with_meta(state, thumb_png, None, stamp)
    }

    /// Save a state together with its battery-save fingerprint sidecar.
    pub fn push_with_meta(
        &self,
        state: &[u8],
        thumb_png: &[u8],
        meta: Option<&StateMeta>,
        stamp: &str,
    ) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        atomic_write(&self.path(stamp, THUMB_EXT), thumb_png)?;
        atomic_write(&self.path(stamp, STATE_EXT), state)?;
        match meta {
            Some(meta) => self.write_meta(stamp, meta)?,
            None => {
                let _ = std::fs::remove_file(self.path(stamp, META_EXT));
            }
        }
        self.evict()
    }

    /// The fingerprint sidecar for an album state, if present and still
    /// belonging to the state file (an external copy/sync that replaced the
    /// `.state` without touching `.meta` invalidates the stale sidecar).
    pub fn read_meta(&self, stamp: &str) -> Option<StateMeta> {
        let meta_path = self.path(stamp, META_EXT);
        let state_path = self.path(stamp, STATE_EXT);
        if !meta_fresh(&state_path, &meta_path) {
            return None;
        }
        read_meta_file(&meta_path)
    }

    fn write_meta(&self, stem: &str, meta: &StateMeta) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(meta)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write(&self.path(stem, META_EXT), &bytes)
    }

    pub fn list(&self) -> std::io::Result<Vec<StateEntry>> {
        let dir = match std::fs::read_dir(&self.dir) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };

        let mut entries = Vec::new();
        for entry in dir {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some(STATE_EXT) {
                continue;
            }
            let Some(stamp) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_stamp(stamp) {
                continue;
            }
            entries.push(StateEntry {
                thumb: self.path(stamp, THUMB_EXT),
                state: self.path(stamp, STATE_EXT),
                stamp: stamp.to_string(),
            });
        }
        entries.sort_by(|a, b| b.stamp.cmp(&a.stamp));
        Ok(entries)
    }

    /// 给一个新即时存档挑时间戳：`max(now, 环里最新一条 + 1 秒)`，撞名继续 +1 秒。
    ///
    /// 相册和快速读档都按 stamp 字符串倒序取第一条当"最新"，所以新存的档必须排在
    /// **环里已有的每一条**后面——包括云同步拉回来、时间戳可能比本机时钟还靠前的
    /// 存档（比如另一台设备时钟偏快、或本机时钟回退过）。只从本机时间起算会被这种
    /// 未来档长期压在第 2 位，快速读档就永远读那份云端档、新档还会先被淘汰。
    ///
    /// `now` 是调用方的本地墙钟秒数（掌机用 `wall_secs()`，Web 用 UTC + 卡里记录的
    /// 时区偏移），两端口径一致，格式固定 `YYYY-MM-DD_HH-MM-SS`。
    pub fn next_stamp(&self, now: i64) -> String {
        // 读目录失败就当作没有已有档：存新档不该因为列不出旧档而失败。
        let taken: Vec<i64> = self
            .list()
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| parse_stamp(&entry.stamp))
            .collect();
        let mut secs = match taken.iter().copied().max() {
            Some(newest) => now.max(newest.saturating_add(1)),
            None => now,
        };
        while taken.contains(&secs) {
            secs = secs.saturating_add(1);
        }
        format_stamp(secs)
    }

    pub fn read(&self, stamp: &str) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
        let state = std::fs::read(self.stamped(stamp, STATE_EXT)?)?;
        let thumb = std::fs::read(self.path(stamp, THUMB_EXT)).unwrap_or_default();
        Ok((state, thumb))
    }

    pub fn remove(&self, stamp: &str) -> std::io::Result<()> {
        std::fs::remove_file(self.stamped(stamp, STATE_EXT)?)?;
        let _ = std::fs::remove_file(self.path(stamp, THUMB_EXT));
        let _ = std::fs::remove_file(self.path(stamp, META_EXT));
        Ok(())
    }

    pub fn write_resume(&self, state: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        atomic_write(&self.path(RESUME, STATE_EXT), state)
    }

    /// Save the battery-save fingerprint that belongs to `resume.state`.
    pub fn write_resume_meta(&self, meta: &StateMeta) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        self.write_meta(RESUME, meta)
    }

    pub fn read_resume_meta(&self) -> Option<StateMeta> {
        let meta_path = self.path(RESUME, META_EXT);
        let state_path = self.path(RESUME, STATE_EXT);
        if !meta_fresh(&state_path, &meta_path) {
            return None;
        }
        read_meta_file(&meta_path)
    }

    /// Where `resume.state` lives, for the legacy mtime comparison.
    pub fn resume_state_path(&self) -> PathBuf {
        self.path(RESUME, STATE_EXT)
    }

    /// Drop `resume.state` and everything beside it (thumbnail, sidecar).
    pub fn clear_resume(&self) -> std::io::Result<()> {
        let _ = std::fs::remove_file(self.path(RESUME, STATE_EXT));
        let _ = std::fs::remove_file(self.path(RESUME, THUMB_EXT));
        let _ = std::fs::remove_file(self.path(RESUME, META_EXT));
        Ok(())
    }

    /// Move `resume.state` (with its thumbnail and metadata) into the album
    /// under `stamp`.  Used when the battery save changed since the resume was
    /// saved: the old run is preserved rather than silently discarded.
    pub fn archive_resume(&self, stamp: &str) -> std::io::Result<Option<PathBuf>> {
        let from = self.path(RESUME, STATE_EXT);
        if !from.exists() {
            return Ok(None);
        }
        let to = self.stamped(stamp, STATE_EXT)?;
        std::fs::create_dir_all(&self.dir)?;
        std::fs::rename(&from, &to)?;
        sync_dir(&to);
        let thumb_from = self.path(RESUME, THUMB_EXT);
        if thumb_from.exists() {
            let _ = std::fs::rename(&thumb_from, self.path(stamp, THUMB_EXT));
        }
        let meta_from = self.path(RESUME, META_EXT);
        if meta_from.exists() {
            let _ = std::fs::rename(&meta_from, self.path(stamp, META_EXT));
        }
        let _ = self.evict();
        Ok(Some(to))
    }

    /// Save the thumbnail that belongs to `resume.state`.  The state reader
    /// deliberately ignores it, but the cover fallback treats it like any
    /// other state screenshot.
    pub fn write_resume_thumb(&self, thumb_png: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        atomic_write(&self.path(RESUME, THUMB_EXT), thumb_png)
    }

    pub fn read_resume(&self) -> std::io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.path(RESUME, STATE_EXT)) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn retire_resume(&self, stamp: &str) -> std::io::Result<Option<PathBuf>> {
        let from = self.path(RESUME, STATE_EXT);
        if !from.exists() {
            return Ok(None);
        }
        let to = self.free_refused(stamp);
        std::fs::rename(&from, &to)?;
        sync_dir(&to);
        let _ = std::fs::remove_file(self.path(RESUME, META_EXT));
        Ok(Some(to))
    }

    fn free_refused(&self, stamp: &str) -> PathBuf {
        let base = format!("{REFUSED}-{stamp}");
        let first = self.path(&base, STATE_EXT);
        if !first.exists() {
            return first;
        }
        (2u32..)
            .map(|n| self.path(&format!("{base}-{n}"), STATE_EXT))
            .find(|p| !p.exists())
            .unwrap_or(first)
    }

    fn evict(&self) -> std::io::Result<()> {
        for old in self.list()?.into_iter().skip(RING_MAX) {
            std::fs::remove_file(&old.state)?;
            let _ = std::fs::remove_file(&old.thumb);
            let _ = std::fs::remove_file(self.path(&old.stamp, META_EXT));
        }
        Ok(())
    }

    fn path(&self, stem: &str, ext: &str) -> PathBuf {
        self.dir.join(format!("{stem}.{ext}"))
    }

    fn stamped(&self, stamp: &str, ext: &str) -> std::io::Result<PathBuf> {
        if !is_stamp(stamp) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("not a state stamp: {stamp}"),
            ));
        }
        Ok(self.path(stamp, ext))
    }
}

fn read_meta_file(path: &Path) -> Option<StateMeta> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// A sidecar written after its state is fresh; if the `.state` was replaced
/// externally (cloud sync, file copy) without updating `.meta`, the state is
/// newer than its sidecar and the old fingerprint must not be trusted.
fn meta_fresh(state_path: &Path, meta_path: &Path) -> bool {
    let (Ok(state_meta), Ok(meta_meta)) =
        (std::fs::metadata(state_path), std::fs::metadata(meta_path))
    else {
        return false;
    };
    let (Ok(state_time), Ok(meta_time)) = (state_meta.modified(), meta_meta.modified()) else {
        return false;
    };
    match state_time.duration_since(meta_time) {
        Ok(gap) => gap.as_secs() <= 10,
        Err(_) => true,
    }
}

fn is_stamp(s: &str) -> bool {
    const SHAPE: &[u8] = b"0000-00-00_00-00-00";
    s.len() == SHAPE.len()
        && s.bytes().zip(SHAPE).all(|(c, shape)| match shape {
            b'0' => c.is_ascii_digit(),
            _ => c == *shape,
        })
}
