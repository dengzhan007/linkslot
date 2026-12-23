//! Post-first-frame reconciliation for a cache-first library snapshot.
//!
//! The boot worker may return `library.cache` immediately without walking the
//! card.  Once the full UI is on screen the main loop calls [`poll`]; the
//! first call starts one low-priority validation worker.  It runs the normal
//! signature-checking `scan_cached`, ensures metadata rows for newly found
//! carts, and publishes only a changed list.  Nothing is applied from this
//! module: `App` decides when rebuilding its shelf is safe.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use slot_store::Cart;

/// Let the first frame, immediate input and cart-face setup get ahead before
/// touching the vfat directory tree again.  This runs on a worker thread only.
const VALIDATION_DELAY: Duration = Duration::from_millis(800);

struct Followup {
    root: PathBuf,
    initial: Vec<Cart>,
    rx: Option<Receiver<Result<Vec<Cart>, String>>>,
}

static FOLLOWUP: OnceLock<Mutex<Option<Followup>>> = OnceLock::new();

#[derive(Debug)]
pub enum Poll {
    Pending,
    Unchanged,
    Updated(Vec<Cart>),
    Failed,
}

/// Arm reconciliation for a snapshot which was served without a signature
/// check.  A later call replaces any older state from this process.
pub fn arm(root: PathBuf, snapshot: Vec<Cart>) {
    let cell = FOLLOWUP.get_or_init(|| Mutex::new(None));
    *cell.lock().unwrap_or_else(|error| error.into_inner()) = Some(Followup {
        root,
        initial: snapshot,
        rx: None,
    });
}

pub fn poll(root: &Path) -> Poll {
    poll_after(root, VALIDATION_DELAY)
}

fn poll_after(root: &Path, delay: Duration) -> Poll {
    let cell = FOLLOWUP.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().unwrap_or_else(|error| error.into_inner());
    let Some(state) = guard.as_mut() else {
        return Poll::Pending;
    };
    if state.root != root {
        return Poll::Pending;
    }
    if state.rx.is_none() {
        let (tx, rx) = mpsc::channel();
        let scan_root = state.root.clone();
        let spawned = std::thread::Builder::new()
            .name("slot-lib-verify".into())
            .spawn(move || {
                if !delay.is_zero() {
                    std::thread::sleep(delay);
                }
                let result = slot_store::scan_cached(&scan_root)
                    .map_err(|error| error.to_string())
                    .map(|mut carts| {
                        // Mirror the normal cold-boot post-scan steps for carts
                        // added while the device was off: assign initial shell
                        // colours and make sure their metadata rows exist.
                        if let Err(error) =
                            slot_store::cart_color::assign_missing(&scan_root, &mut carts)
                        {
                            eprintln!("slot: library refresh: initial cart colours: {error}");
                        }
                        let _ = slot_store::cart_meta::ensure_all(&scan_root, &carts);
                        carts
                    });
                let _ = tx.send(result);
            });
        if spawned.is_err() {
            eprintln!("slot: library refresh: background validation thread failed to start");
            *guard = None;
            return Poll::Failed;
        }
        state.rx = Some(rx);
        return Poll::Pending;
    }
    let outcome = state
        .rx
        .as_ref()
        .expect("receiver installed above")
        .try_recv();
    match outcome {
        Err(TryRecvError::Empty) => Poll::Pending,
        Err(TryRecvError::Disconnected) => {
            eprintln!("slot: library refresh: background validation ended without a result");
            *guard = None;
            Poll::Failed
        }
        Ok(Err(error)) => {
            eprintln!("slot: library refresh: background validation failed: {error}");
            *guard = None;
            Poll::Failed
        }
        Ok(Ok(carts)) => {
            let state = guard.take().expect("state present");
            if carts == state.initial {
                Poll::Unchanged
            } else {
                eprintln!(
                    "slot: library refresh: cache-first shelf verified with changes ({} -> {} carts)",
                    state.initial.len(),
                    carts.len()
                );
                Poll::Updated(carts)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    // The reconcile slot is process-wide in production (one frontend process);
    // tests in this module must not arm different roots at the same time.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn rom(dir: &Path, name: &str) {
        let path = dir.join("Games/GBA").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0u8; 0x100]).unwrap();
    }

    fn wait(root: &Path) -> Poll {
        for _ in 0..300 {
            match poll_after(root, Duration::ZERO) {
                Poll::Pending => std::thread::sleep(Duration::from_millis(10)),
                other => return other,
            }
        }
        panic!("background validation did not finish");
    }

    #[test]
    fn stale_snapshot_is_verified_and_reports_added_rom() {
        let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().unwrap();
        rom(dir.path(), "one.gba");
        let snapshot = slot_store::scan_cached(dir.path()).unwrap();
        assert_eq!(snapshot.len(), 1);
        rom(dir.path(), "two.gba");
        arm(dir.path().to_path_buf(), snapshot);
        match wait(dir.path()) {
            Poll::Updated(carts) => {
                assert_eq!(carts.len(), 2);
                assert!(carts.iter().any(|cart| cart.stem == "two"));
            }
            other => panic!("expected updated carts, got {other:?}"),
        }
        // The worker saved the fresh cache; validating again is a no-op.
        let fresh = slot_store::scan_cached(dir.path()).unwrap();
        assert_eq!(fresh.len(), 2);
        arm(dir.path().to_path_buf(), fresh);
        assert!(matches!(wait(dir.path()), Poll::Unchanged));
        assert!(matches!(
            poll_after(dir.path(), Duration::ZERO),
            Poll::Pending
        ));
    }

    #[test]
    fn different_root_is_not_consumed() {
        let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Games")).unwrap();
        arm(dir.path().to_path_buf(), Vec::new());
        assert!(matches!(
            poll_after(other.path(), Duration::ZERO),
            Poll::Pending
        ));
        assert!(matches!(
            wait(dir.path()),
            Poll::Unchanged | Poll::Updated(_)
        ));
    }
}
