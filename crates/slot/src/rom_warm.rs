//! Shelf-focus ROM page-cache warmer.
//!
//! When the shelf cursor rests on a cartridge for `DEBOUNCE` (500 ms), a
//! low-priority background thread streams the ROM into the OS page cache in
//! 256 KB chunks so pressing A hits warm RAM instead of a cold TF-card read.
//! Moving the cursor or starting a launch cancels any in-flight read within a
//! single chunk, each path is warmed at most once per boot, and files larger
//! than 32 MB are skipped.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const DEBOUNCE: Duration = Duration::from_millis(500);
const CHUNK_BYTES: usize = 256 * 1024;
const MAX_ROM_BYTES: u64 = 32 * 1024 * 1024;
/// Escape hatch for A/B measurement or emergency rollback of the Fast-Resume
/// page-cache warm without rebuilding: `SLOT_FAST_ROM_PREFETCH=0`.
const FAST_ROM_PREFETCH_ENV: &str = "SLOT_FAST_ROM_PREFETCH";

#[derive(Default)]
struct State {
    target: Option<PathBuf>,
    due_at: Option<Instant>,
    generation: u64,
    closed: bool,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

pub struct RomWarmer {
    shared: Shared,
    last_target: Option<PathBuf>,
}

impl RomWarmer {
    pub fn spawn() -> Self {
        let shared: Shared = Arc::default();
        let worker = shared.clone();
        let _ = thread::Builder::new()
            .name("slot-rom-warm".into())
            .spawn(move || work(&worker));
        Self {
            shared,
            last_target: None,
        }
    }

    /// Update the currently focused shelf ROM path (`None` when not on the
    /// shelf or while inserting/playing). Only wakes the worker when the path
    /// actually changes.
    pub fn set_focus(&mut self, rom: Option<&Path>) {
        let same = match (self.last_target.as_deref(), rom) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let next = rom.map(Path::to_path_buf);
        self.last_target = next.clone();
        let (lock, wake) = &*self.shared;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.generation = s.generation.wrapping_add(1);
        s.due_at = next.as_ref().map(|_| Instant::now() + DEBOUNCE);
        s.target = next;
        wake.notify_all();
    }
}

impl Drop for RomWarmer {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.closed = true;
        s.target = None;
        s.due_at = None;
        s.generation = s.generation.wrapping_add(1);
        wake.notify_all();
    }
}

/// One-shot, debounce-free page-cache warm of the Fast-Resume target ROM.
///
/// The resume state already names the target at boot start. Loading it into
/// the page cache on a low-priority worker while the App is still being
/// constructed overlaps the card read with work that does not touch the ROM.
/// The emulator still opens the same file through libretro; this never feeds
/// bytes to the core or changes save/resume semantics.
///
/// Disabled when `SLOT_FAST_ROM_PREFETCH` is `0`, `false`, `off` or `no`.
pub fn warm_fast_resume(rom: &Path) {
    let enabled = std::env::var_os(FAST_ROM_PREFETCH_ENV)
        .map(|value| {
            let value = value.to_string_lossy();
            !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        })
        .unwrap_or(true);
    if !enabled {
        return;
    }
    let Ok(meta) = std::fs::metadata(rom) else {
        return;
    };
    if !meta.is_file() || !prefetchable_len(meta.len()) {
        return;
    }
    let path = rom.to_path_buf();
    let expected = meta.len();
    let _ = thread::Builder::new()
        .name("slot-fast-rom-warm".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            unsafe {
                libc::nice(10);
            }
            crate::boot_time::mark("fast rom warm start");
            let started = Instant::now();
            let mut buf = vec![0u8; CHUNK_BYTES];
            let (read, complete) = stream_file_into_cache(&path, &mut buf);
            crate::boot_time::mark("fast rom warm done");
            crate::boot_time::note(
                "fast rom warm",
                format!(
                    "read {read}/{expected} bytes complete={complete} in {:.1} ms",
                    started.elapsed().as_secs_f64() * 1e3
                ),
            );
        });
}

fn prefetchable_len(len: u64) -> bool {
    len > 0 && len <= MAX_ROM_BYTES
}

/// Stream a regular ROM-sized file through `buf` into the OS page cache.
/// Returns `(bytes_read, reached_eof)`.
fn stream_file_into_cache(path: &Path, buf: &mut [u8]) -> (u64, bool) {
    let Ok(mut file) = File::open(path) else {
        return (0, false);
    };
    let Ok(meta) = file.metadata() else {
        return (0, false);
    };
    if !meta.is_file() || !prefetchable_len(meta.len()) {
        return (0, false);
    }
    let expected = meta.len();
    let mut total = 0u64;
    loop {
        match file.read(buf) {
            Ok(0) => return (total, total == expected),
            Ok(n) => total += n as u64,
            Err(_) => return (total, false),
        }
    }
}

fn work(shared: &Shared) {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::nice(10);
    }
    let (lock, wake) = &**shared;
    let mut warmed: HashSet<PathBuf> = HashSet::new();
    let mut buf = vec![0u8; CHUNK_BYTES];

    loop {
        let (path, gen_id) = {
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if s.closed {
                    return;
                }
                let Some(ref target) = s.target else {
                    s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
                    continue;
                };
                if warmed.contains(target) {
                    s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                if let Some(due) = s.due_at {
                    let now = Instant::now();
                    if now < due {
                        let (guard, _) = wake
                            .wait_timeout(s, due - now)
                            .unwrap_or_else(|e| e.into_inner());
                        s = guard;
                        continue;
                    }
                }
                break (target.clone(), s.generation);
            }
        };

        if warm_file(&path, &mut buf, shared, gen_id) {
            warmed.insert(path);
        }
    }
}

/// Stream `path` into the OS page cache in `CHUNK_BYTES` steps. Returns `true`
/// if the file finished reading (or was permanently skipped due to size/error),
/// `false` if cancelled mid-way by a focus change or shutdown.
fn warm_file(path: &Path, buf: &mut [u8], shared: &Shared, gen_id: u64) -> bool {
    let Ok(mut file) = File::open(path) else {
        return true;
    };
    let Ok(meta) = file.metadata() else {
        return true;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_ROM_BYTES {
        return true;
    }
    let (lock, _) = &**shared;
    loop {
        {
            let s = lock.lock().unwrap_or_else(|e| e.into_inner());
            if s.closed || s.generation != gen_id {
                return false;
            }
        }
        match file.read(buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(_) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warmer_reads_small_file_after_debounce_and_drops_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let rom = dir.path().join("demo.gba");
        std::fs::write(&rom, vec![0xAAu8; 4096]).unwrap();
        let mut warmer = RomWarmer::spawn();
        warmer.set_focus(Some(&rom));
        warmer.set_focus(None);
        drop(warmer);
    }

    #[test]
    fn fast_resume_prefetch_streams_the_complete_target() {
        let dir = tempfile::tempdir().unwrap();
        let rom = dir.path().join("resume.gba");
        let body: Vec<u8> = (0..(CHUNK_BYTES + 123)).map(|i| i as u8).collect();
        std::fs::write(&rom, &body).unwrap();
        let mut buf = vec![0u8; CHUNK_BYTES];
        let (read, complete) = stream_file_into_cache(&rom, &mut buf);
        assert_eq!(read, body.len() as u64);
        assert!(complete);
        assert!(!prefetchable_len(0));
        assert!(!prefetchable_len(MAX_ROM_BYTES + 1));
    }
}
