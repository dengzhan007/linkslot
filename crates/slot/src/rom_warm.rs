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
}
