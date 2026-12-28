//! One exclusive lock for the local files shared by the frontend and
//! `linksave-ext post-sync`: `playtime.json` and achievement unlock files.
//!
//! The lock is held only for local reads/writes that form one merge step,
//! never across a network round-trip.  It is an OS advisory file lock, so a
//! crashed process releases it automatically; the lock file itself stays on
//! the card and must never be removed while another process may use it.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// Relative to the card/host root (`SLOT_ROOT` on the device).
pub const LOCK_REL: &str = "linkSlot/Config/sync-local.lock";

/// Held for as long as one local read-modify-write of synced companion state
/// is in progress. Dropping the guard releases the lock.
#[derive(Debug)]
#[must_use = "the local state lock is released as soon as the guard is dropped"]
pub struct LocalStateLock {
    file: File,
}

impl LocalStateLock {
    /// Path of the shared lock file below `root`.
    pub fn path(root: &Path) -> PathBuf {
        root.join(LOCK_REL)
    }

    /// Block until this process owns the local companion-state lock.
    ///
    /// Callers must not hold it while waiting for the network. On a healthy
    /// card the critical sections are a few small file operations.
    pub fn acquire(root: &Path) -> io::Result<Self> {
        let path = Self::path(root);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Keep the same file across calls: unlinking a lock file would let a
        // waiter lock the old inode while a newcomer creates and locks a new one.
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)?;
        file.lock()?;
        Ok(Self { file })
    }
}

impl Drop for LocalStateLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("slot-state-lock-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_second_owner_waits_until_the_guard_is_dropped() {
        let root = temp_root();
        let first = LocalStateLock::acquire(&root).unwrap();
        let path = LocalStateLock::path(&root);
        assert!(path.is_file(), "the shared lock file must exist");

        let second = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        assert!(
            second.try_lock().is_err(),
            "a second handle must not enter while the first guard is alive"
        );
        drop(first);
        second
            .try_lock()
            .expect("dropping the guard releases the lock");
        let _ = second.unlock();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_guard_can_be_reacquired_after_release() {
        let root = temp_root();
        drop(LocalStateLock::acquire(&root).unwrap());
        drop(LocalStateLock::acquire(&root).unwrap());
        assert!(LocalStateLock::path(&root).is_file());
        let _ = fs::remove_dir_all(&root);
    }
}
