use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use slot_store::{write_slot_state, SlotState};

/// Coalesce rapid `persist_soon()` calls (such as `remember_shelf()` +
/// `remember_played()` right when the user inserts a cartridge) and defer the
/// SD-card `atomic_write` / `syncfs` until after the launch animation and cold
/// ROM/state reads have finished. `flush()` and `Drop` bypass the debounce so
/// shutdown and exit never lose state.
const DEBOUNCE: Duration = Duration::from_millis(2500);

#[derive(Default)]
struct Queue {
    next: Option<(PathBuf, SlotState)>,
    ready_at: Option<Instant>,
    flush_now: bool,
    busy: bool,
    closed: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

pub struct StateWriter {
    shared: Shared,
    threaded: bool,
    failing: Arc<AtomicBool>,
}

impl StateWriter {
    pub fn spawn() -> Self {
        let shared: Shared = Arc::default();
        let failing: Arc<AtomicBool> = Arc::default();
        let worker = shared.clone();
        let flag = failing.clone();
        let threaded = thread::Builder::new()
            .name("slot-state".into())
            .spawn(move || work(&worker, &flag))
            .is_ok();
        StateWriter {
            shared,
            threaded,
            failing,
        }
    }

    pub fn save(&self, root: &Path, state: &SlotState) {
        if !self.threaded {
            return write(root, state, &self.failing);
        }
        let (lock, wake) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.next = Some((root.to_path_buf(), state.clone()));
        q.ready_at = Some(Instant::now() + DEBOUNCE);
        wake.notify_all();
    }

    pub fn card_failing(&self) -> Arc<AtomicBool> {
        self.failing.clone()
    }

    pub fn flush(&self) {
        let (lock, wake) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.flush_now = true;
        wake.notify_all();
        while q.next.is_some() || q.busy {
            q = wake.wait(q).unwrap_or_else(|e| e.into_inner());
        }
        q.flush_now = false;
    }
}

impl Drop for StateWriter {
    fn drop(&mut self) {
        self.flush();
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        wake.notify_all();
    }
}

fn work(shared: &Shared, failing: &AtomicBool) {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::nice(10);
    }
    let (lock, wake) = &**shared;
    loop {
        let (root, state) = {
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if q.next.is_some() {
                    let due = q.flush_now
                        || q.closed
                        || q.ready_at.is_none_or(|t| Instant::now() >= t);
                    if due {
                        let job = q.next.take().unwrap();
                        q.ready_at = None;
                        q.busy = true;
                        break job;
                    }
                    let wait_for = q
                        .ready_at
                        .unwrap()
                        .saturating_duration_since(Instant::now());
                    let (guard, _) = wake
                        .wait_timeout(q, wait_for)
                        .unwrap_or_else(|e| e.into_inner());
                    q = guard;
                    continue;
                }
                if q.closed {
                    return;
                }
                q = wake.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        write(&root, &state, failing);
        lock.lock().unwrap_or_else(|e| e.into_inner()).busy = false;
        wake.notify_all();
    }
}

fn write(root: &Path, state: &SlotState, failing: &AtomicBool) {
    let written = write_slot_state(root, state);
    if let Err(e) = &written {
        eprintln!("slot: slot.state: {e}");
    }
    failing.store(written.is_err(), Ordering::Relaxed);
}
