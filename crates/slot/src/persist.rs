use std::path::{Path, PathBuf};

use slot_store::{atomic_write, read_slot_state, write_slot_state, Core, Platform, StateRing};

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

pub(crate) fn sav_path(root: &Path, platform: Platform, stem: &str) -> PathBuf {
    crate::root::saves_dir(root)
        .join(platform.dir_name())
        .join(format!("{stem}.sav"))
}
