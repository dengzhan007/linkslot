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
const FAST_ROM_PREFETCH_ENV: &str = "SLOT_FAST_ROM_PREFETCH";
const FAST_ROM_CHUNK_ENV: &str = "SLOT_FAST_ROM_PREFETCH_CHUNK_KB";
const FAST_ROM_NICE_ENV: &str = "SLOT_FAST_ROM_PREFETCH_NICE";
const FAST_ROM_IOPRIO_ENV: &str = "SLOT_FAST_ROM_PREFETCH_IOPRIO";

/// Opt-in Fast-Resume page-cache warm experiment. The default is `Off`.
///
/// DE-006 measured that a full-speed warm started right after the cache scan
/// cut mGBA `core.load` from ~2.0 s to ~0.44 s, but delayed App state reads
/// by ~1.07 s and made the first game frame ~108 ms slower overall. These
/// modes and rate/priority knobs let one build test gentler timings without
/// rebuilding; nothing runs unless `SLOT_FAST_ROM_PREFETCH` selects a mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastRomPrefetch {
    Off,
    AfterScanStream,
    AfterScanFadvise,
    BeforeCoreStream,
    BeforeCoreFadvise,
    AfterLaunchStream,
    AfterLaunchFadvise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastRomTrigger {
    AfterScan,
    BeforeCore,
    AfterLaunch,
}

impl FastRomPrefetch {
    pub fn from_env() -> Self {
        let value = std::env::var(FAST_ROM_PREFETCH_ENV).unwrap_or_default();
        parse_fast_rom_mode(&value)
    }

    pub fn trigger(self) -> Option<FastRomTrigger> {
        match self {
            Self::Off => None,
            Self::AfterScanStream | Self::AfterScanFadvise => Some(FastRomTrigger::AfterScan),
            Self::BeforeCoreStream | Self::BeforeCoreFadvise => Some(FastRomTrigger::BeforeCore),
            Self::AfterLaunchStream | Self::AfterLaunchFadvise => {
                Some(FastRomTrigger::AfterLaunch)
            }
        }
    }

    fn is_fadvise(self) -> bool {
        matches!(
            self,
            Self::AfterScanFadvise | Self::BeforeCoreFadvise | Self::AfterLaunchFadvise
        )
    }
}

fn parse_fast_rom_mode(value: &str) -> FastRomPrefetch {
    match value.trim().to_ascii_lowercase().as_str() {
        "after-scan" | "after-scan-stream" => FastRomPrefetch::AfterScanStream,
        "after-scan-fadvise" => FastRomPrefetch::AfterScanFadvise,
        "before-core" | "before-core-stream" => FastRomPrefetch::BeforeCoreStream,
        "before-core-fadvise" => FastRomPrefetch::BeforeCoreFadvise,
        "after-launch" | "after-launch-stream" => FastRomPrefetch::AfterLaunchStream,
        "after-launch-fadvise" => FastRomPrefetch::AfterLaunchFadvise,
        _ => FastRomPrefetch::Off,
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(default)
}

/// Linux `ioprio_set(2)` encoding: class in the top three bits of the word,
/// data (best-effort level) in the low bits. `None` = leave inherited policy.
fn parse_ioprio(name: &str) -> Option<i32> {
    let value = std::env::var(name).ok()?;
    let value = value.trim().to_ascii_lowercase();
    match value.as_str() {
        "idle" => Some(3 << 13),
        _ => value.strip_prefix("be").and_then(|level| {
            level
                .parse::<i32>()
                .ok()
                .filter(|level| (0..=7).contains(level))
                .map(|level| (2 << 13) | level)
        }),
    }
}

/// Called at the selected Fast-Resume boot hook. Returns immediately when the
/// mode belongs to another hook or the target is not a regular ROM-sized file.
pub fn trigger_fast_resume_prefetch(mode: FastRomPrefetch, trigger: FastRomTrigger, rom: &Path) {
    if mode.trigger() != Some(trigger) {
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
    let chunk_kb = env_u64(FAST_ROM_CHUNK_ENV, 256).clamp(4, 1024);
    let chunk_bytes = (chunk_kb * 1024) as usize;
    let nice = env_u64(FAST_ROM_NICE_ENV, 10).min(19) as i32;
    let ioprio = parse_ioprio(FAST_ROM_IOPRIO_ENV);
    let fadvise = mode.is_fadvise();
    let _ = thread::Builder::new()
        .name("slot-fast-rom-warm".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            {
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, nice);
                }
                if let Some(prio) = ioprio {
                    let rc = unsafe { libc::syscall(libc::SYS_ioprio_set, 1, 0, prio) };
                    crate::boot_time::note(
                        "fast rom warm",
                        format!("ioprio_set({prio}) rc={rc}"),
                    );
                }
            }
            #[cfg(not(target_os = "linux"))]
            let _ = (nice, ioprio);
            crate::boot_time::mark("fast rom warm start");
            let started = Instant::now();
            if fadvise {
                #[cfg(target_os = "linux")]
                {
                    use std::os::unix::io::AsRawFd;
                    match File::open(&path) {
                        Ok(file) => {
                            let rc = unsafe {
                                libc::posix_fadvise(
                                    file.as_raw_fd(),
                                    0,
                                    0,
                                    libc::POSIX_FADV_WILLNEED,
                                )
                            };
                            crate::boot_time::mark("fast rom warm done");
                            crate::boot_time::note(
                                "fast rom warm",
                                format!(
                                    "mode={mode:?} op=fadvise rc={rc} elapsed={:.1} ms",
                                    started.elapsed().as_secs_f64() * 1e3
                                ),
                            );
                        }
                        Err(error) => {
                            crate::boot_time::note(
                                "fast rom warm",
                                format!("mode={mode:?} op=fadvise open_error={error}"),
                            );
                        }
                    }
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = (&path, started);
                    crate::boot_time::note(
                        "fast rom warm",
                        format!("mode={mode:?} op=fadvise unsupported"),
                    );
                }
                return;
            }
            let mut buf = vec![0u8; chunk_bytes];
            let (read, complete) = stream_file_into_cache(&path, &mut buf);
            crate::boot_time::mark("fast rom warm done");
            crate::boot_time::note(
                "fast rom warm",
                format!(
                    "mode={mode:?} op=stream read {read}/{expected} bytes complete={complete} chunk_kb={chunk_kb} nice={nice} ioprio={ioprio:?} in {:.1} ms",
                    started.elapsed().as_secs_f64() * 1e3
                ),
            );
        });
}

/// Build the one-slot sparse Fast-Resume ROM image after gameplay has settled.
/// Runs on its own low-priority worker, never blocks the game loop, and leaves
/// only an atomically renamed cache file when complete.
pub fn spawn_fast_rom_sparse_cache_build(cache: PathBuf, rom: PathBuf) {
    if !slot_retro::fastrom::cache_enabled() {
        return;
    }
    let _ = thread::Builder::new()
        .name("slot-fastrom-cache".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 19);
            }
            crate::boot_time::mark("fastrom cache build start");
            let started = Instant::now();
            match slot_retro::fastrom::build_cache(&cache, &rom) {
                Ok(slot_retro::fastrom::BuildOutcome::Built(stats)) => {
                    crate::boot_time::note(
                        "fastrom cache",
                        format!(
                            "built {} stored={} bytes pages={}/{} in {:.1} ms",
                            rom.display(),
                            stats.stored_bytes,
                            stats.nonzero_pages,
                            stats.total_pages,
                            started.elapsed().as_secs_f64() * 1e3
                        ),
                    );
                }
                Ok(slot_retro::fastrom::BuildOutcome::AlreadyCached) => {
                    crate::boot_time::note(
                        "fastrom cache",
                        format!("already cached {}", rom.display()),
                    );
                }
                Ok(slot_retro::fastrom::BuildOutcome::Skipped) => {
                    crate::boot_time::note(
                        "fastrom cache",
                        format!("skipped {}", rom.display()),
                    );
                }
                Err(error) => {
                    crate::boot_time::note(
                        "fastrom cache",
                        format!("failed {}: {error}", rom.display()),
                    );
                }
            }
            crate::boot_time::mark("fastrom cache build done");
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

    #[test]
    fn fast_resume_prefetch_modes_are_explicit_and_default_off() {
        assert_eq!(parse_fast_rom_mode(""), FastRomPrefetch::Off);
        assert_eq!(parse_fast_rom_mode("off"), FastRomPrefetch::Off);
        assert_eq!(parse_fast_rom_mode("0"), FastRomPrefetch::Off);
        assert_eq!(
            parse_fast_rom_mode("before-core"),
            FastRomPrefetch::BeforeCoreStream
        );
        assert_eq!(
            parse_fast_rom_mode("after-launch-fadvise"),
            FastRomPrefetch::AfterLaunchFadvise
        );
        assert_eq!(
            FastRomPrefetch::AfterScanStream.trigger(),
            Some(FastRomTrigger::AfterScan)
        );
        assert_eq!(FastRomPrefetch::Off.trigger(), None);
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
