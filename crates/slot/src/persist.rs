use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use slot_store::{
    atomic_write, read_slot_state, write_slot_state, Core, Platform, StateMeta, StateRing,
};

/// Legacy states (written before fingerprint sidecars existed) only have file
/// modification times to go on.  A battery save changed more than this many
/// seconds after the state was written is treated as newer; the grace window
/// keeps a cloud download that writes state and save back to back from looking
/// like an edit.
const LEGACY_SAV_GRACE: Duration = Duration::from_secs(10);

pub trait Snapshot {
    fn state(&self) -> Option<Vec<u8>>;
    fn save_ram(&self) -> Option<Vec<u8>>;
    fn thumb(&self) -> Option<Vec<u8>>;
    fn load(&self, state: Vec<u8>);

    fn resume_trusted(&self) -> bool {
        true
    }

    fn save_ram_trusted(&self) -> bool {
        true
    }
}

pub fn flush(
    root: &Path,
    platform: Platform,
    core: Core,
    stem: &str,
    state: Option<&[u8]>,
    sav: Option<&[u8]>,
) -> std::io::Result<()> {
    flush_with_thumb(root, platform, core, stem, state, sav, None)
}

/// Write `resume.state` together with the frame thumbnail captured for it.
/// An empty thumbnail is ignored; older callers still use [`flush`].
pub fn flush_with_thumb(
    root: &Path,
    platform: Platform,
    core: Core,
    stem: &str,
    state: Option<&[u8]>,
    sav: Option<&[u8]>,
    thumb: Option<&[u8]>,
) -> std::io::Result<()> {
    if core.uses_libretro_state() {
        if let Some(state) = state {
            let ring = StateRing::new(root, platform, core, stem);
            ring.write_resume(state)?;
            if let Some(thumb) = thumb.filter(|bytes| !bytes.is_empty()) {
                ring.write_resume_thumb(thumb)?;
            }
            // 把这份 resume 保存时的电池存档指纹一起写下来；下次开机用来
            // 发现「离开游戏后电池存档被改过（例如 Poketool 传送）」。
            let sav_sha256 = if core.uses_libretro_save_ram() {
                sav.map(sav_sha256)
            } else {
                None
            };
            ring.write_resume_meta(&StateMeta { sav_sha256 })?;
        }
    }
    if core.uses_libretro_save_ram() {
        if let Some(sav) = sav {
            write_sav(root, platform, stem, sav)?;
        }
    }
    Ok(())
}

pub fn eject(
    root: &Path,
    platform: Platform,
    core: Core,
    stem: &str,
    state: Option<&[u8]>,
    sav: Option<&[u8]>,
) -> std::io::Result<()> {
    eject_with_thumb(root, platform, core, stem, state, sav, None)
}

pub fn eject_with_thumb(
    root: &Path,
    platform: Platform,
    core: Core,
    stem: &str,
    state: Option<&[u8]>,
    sav: Option<&[u8]>,
    thumb: Option<&[u8]>,
) -> std::io::Result<()> {
    flush_with_thumb(root, platform, core, stem, state, sav, thumb)?;
    let mut slot = read_slot_state(root);
    slot.cart = None;
    slot.cart_platform = None;
    write_slot_state(root, &slot)
}

pub fn write_sav(root: &Path, platform: Platform, stem: &str, sav: &[u8]) -> std::io::Result<bool> {
    if platform == Platform::Ons {
        return Ok(false);
    }
    let path = sav_path(root, platform, stem);
    if let Some(old) = read_sav(root, platform, stem) {
        if old == sav {
            return Ok(false);
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    atomic_write(&path, sav)?;
    Ok(true)
}

pub fn read_sav(root: &Path, platform: Platform, stem: &str) -> Option<Vec<u8>> {
    if platform == Platform::Ons {
        return None;
    }
    std::fs::read(sav_path(root, platform, stem))
        .or_else(|_| {
            std::fs::read(
                crate::root::saves_dir(root)
                    .join(platform.dir_name())
                    .join(format!("{stem}.srm")),
            )
        })
        .ok()
}

pub fn read_resume(root: &Path, platform: Platform, core: Core, stem: &str) -> Option<Vec<u8>> {
    if !core.uses_libretro_state() {
        return None;
    }
    StateRing::new(root, platform, core, stem)
        .read_resume()
        .ok()
        .flatten()
}

/// SHA-256 hex digest used as the battery-save fingerprint.
pub fn sav_sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn current_sav_digest(root: &Path, platform: Platform, stem: &str) -> Option<String> {
    read_sav(root, platform, stem).map(|bytes| sav_sha256(&bytes))
}

fn sav_file_mtime(
    root: &Path,
    platform: Platform,
    stem: &str,
) -> Option<std::time::SystemTime> {
    let sav = sav_path(root, platform, stem);
    let srm = crate::root::saves_dir(root)
        .join(platform.dir_name())
        .join(format!("{stem}.srm"));
    let path = if sav.exists() {
        sav
    } else if srm.exists() {
        srm
    } else {
        return None;
    };
    std::fs::metadata(path).ok()?.modified().ok()
}

fn legacy_sav_newer(state_path: &Path, root: &Path, platform: Platform, stem: &str) -> bool {
    let (Ok(state_meta), Some(sav_time)) = (
        std::fs::metadata(state_path),
        sav_file_mtime(root, platform, stem),
    ) else {
        return false;
    };
    let Ok(state_time) = state_meta.modified() else {
        return false;
    };
    sav_time
        .duration_since(state_time)
        .is_ok_and(|gap| gap > LEGACY_SAV_GRACE)
}

/// Whether an album state was captured against a different battery save than
/// the one currently on the card.  States with a sidecar are checked by
/// SHA-256; legacy states fall back to `sav` being clearly newer than the
/// `.state` file.
pub fn state_battery_differs(
    root: &Path,
    platform: Platform,
    core: Core,
    stem: &str,
    stamp: &str,
    state_path: &Path,
) -> bool {
    if !core.uses_libretro_save_ram() {
        return false;
    }
    let ring = StateRing::new(root, platform, core, stem);
    if let Some(meta) = ring.read_meta(stamp) {
        return meta.sav_sha256 != current_sav_digest(root, platform, stem);
    }
    legacy_sav_newer(state_path, root, platform, stem)
}

/// Whether `resume.state` belongs to the battery save currently on the card.
/// `sav` is the SRAM just read from disk (the same bytes the freshly opened
/// core will load).  A missing sidecar falls back to the modification time
/// check so older cards are still protected without breaking synced resumes.
pub fn resume_battery_differs(
    root: &Path,
    platform: Platform,
    core: Core,
    stem: &str,
    sav: Option<&[u8]>,
) -> bool {
    if !core.uses_libretro_save_ram() {
        return false;
    }
    let ring = StateRing::new(root, platform, core, stem);
    if let Some(meta) = ring.read_resume_meta() {
        return meta.sav_sha256 != sav.map(sav_sha256);
    }
    legacy_sav_newer(
        &ring.resume_state_path(),
        root,
        platform,
        stem,
    )
}

/// Back up the current battery save to
/// `Saves/<platform>/Backups/<stem>-<YYYY-MM-DD_HH-MM-SS>.sav` before a manual
/// load of an older savestate overwrites it.  Returns the backup path, or
/// `None` when the game has no battery save yet.
pub fn backup_sav(
    root: &Path,
    platform: Platform,
    stem: &str,
    wall_secs: i64,
) -> std::io::Result<Option<PathBuf>> {
    if platform == Platform::Ons {
        return Ok(None);
    }
    let sav = sav_path(root, platform, stem);
    let srm = crate::root::saves_dir(root)
        .join(platform.dir_name())
        .join(format!("{stem}.srm"));
    let source = if sav.exists() {
        sav
    } else if srm.exists() {
        srm
    } else {
        return Ok(None);
    };
    let dir = crate::root::saves_dir(root)
        .join(platform.dir_name())
        .join("Backups");
    std::fs::create_dir_all(&dir)?;
    let stamp = slot_store::format_stamp(wall_secs);
    let mut dest = dir.join(format!("{stem}-{stamp}.sav"));
    let mut n = 2u32;
    while dest.exists() {
        dest = dir.join(format!("{stem}-{stamp}-{n}.sav"));
        n += 1;
    }
    match std::fs::copy(&source, &dest) {
        Ok(_) => Ok(Some(dest)),
        Err(e) => {
            let _ = std::fs::remove_file(&dest);
            Err(e)
        }
    }
}

pub(crate) fn sav_path(root: &Path, platform: Platform, stem: &str) -> PathBuf {
    crate::root::saves_dir(root)
        .join(platform.dir_name())
        .join(format!("{stem}.sav"))
}

#[cfg(test)]
mod battery_fingerprint_tests {
    use super::*;

    #[test]
    fn resume_guard_catches_a_changed_battery_save() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        flush(
            root,
            Platform::Gba,
            Core::Mgba,
            "Emerald",
            Some(b"resume-state"),
            Some(b"battery-1"),
        )
        .unwrap();
        assert!(!resume_battery_differs(
            root,
            Platform::Gba,
            Core::Mgba,
            "Emerald",
            Some(b"battery-1"),
        ));
        assert!(resume_battery_differs(
            root,
            Platform::Gba,
            Core::Mgba,
            "Emerald",
            Some(b"battery-2"),
        ));
    }

    #[test]
    fn album_state_guard_catches_a_changed_battery_save() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let ring = StateRing::new(root, Platform::Gba, Core::Mgba, "Emerald");
        let stamp = "2026-08-09_00-00-01";
        ring.push_with_meta(
            b"state",
            b"png",
            Some(&StateMeta {
                sav_sha256: Some(sav_sha256(b"battery-1")),
            }),
            stamp,
        )
        .unwrap();
        write_sav(root, Platform::Gba, "Emerald", b"battery-1").unwrap();
        let state = ring.dir().join(format!("{stamp}.state"));
        assert!(!state_battery_differs(
            root,
            Platform::Gba,
            Core::Mgba,
            "Emerald",
            stamp,
            &state,
        ));
        write_sav(root, Platform::Gba, "Emerald", b"battery-2").unwrap();
        assert!(state_battery_differs(
            root,
            Platform::Gba,
            Core::Mgba,
            "Emerald",
            stamp,
            &state,
        ));
    }

    #[test]
    fn manual_old_state_load_backs_up_the_current_save() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        write_sav(root, Platform::Gba, "Emerald", b"battery-1").unwrap();
        let first = backup_sav(root, Platform::Gba, "Emerald", 1_780_000_000)
            .unwrap()
            .expect("backup written");
        assert_eq!(std::fs::read(&first).unwrap(), b"battery-1");
        let second = backup_sav(root, Platform::Gba, "Emerald", 1_780_000_000)
            .unwrap()
            .expect("second backup written");
        assert_ne!(first, second);
        assert!(second.to_string_lossy().ends_with("-2.sav"));
        assert_eq!(read_sav(root, Platform::Gba, "Emerald").unwrap(), b"battery-1");
    }
}
