//! Loads the card's full face after boot without blocking the boot path.
//!
//! The frontend boots with the narrow embedded subset (printable ASCII,
//! punctuation and every non-ASCII character in the translations and Rust
//! sources).  The full 7.4 MB face ships on the card and is parsed on a
//! low-priority worker once the first frame is up; every face rebuilt
//! afterwards uses it, so rare titles keep their glyphs without paying the
//! parse on the boot path.  The worker reports a terminal Ready/Failed state so
//! the UI can fall back to the embedded face when the file is missing, broken
//! or stalls instead of hiding dynamic titles forever.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CARD_FACE: &str = "System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf";

/// How long the UI waits after the full-face worker starts before revealing
/// titles with the embedded face instead of keeping the skeleton/placeholder.
/// The historical parse on the H700 is ~1.7 s; 4 s leaves room for SD reads
/// while still bounding a stuck/missing worker.
pub const FULL_FACE_UI_TIMEOUT: Duration = Duration::from_secs(4);

const STATE_LOADING: u8 = 0;
const STATE_READY: u8 = 1;
const STATE_FAILED: u8 = 2;

/// Watches a worker that parses the full face from the card.
pub struct FullFace {
    done: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    started: Instant,
}

impl FullFace {
    /// Start parsing `<root>/System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf`
    /// on a worker.  Never blocks; a missing or bad file leaves the embedded
    /// subset in place and marks the worker Failed so the UI can fall back.
    pub fn spawn(root: &Path) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(STATE_LOADING));
        let started = Instant::now();
        let flag = done.clone();
        let status = state.clone();
        let path = root.join(CARD_FACE);
        // A card without the optional full face is a supported configuration
        // (the embedded subset covers the fixed UI); only a real read failure
        // of an existing file is worth an error-level stderr line.
        let log_root = root.to_path_buf();
        let debug = crate::diag::enabled(root, crate::linkcfg::LogLevel::Debug);
        let spawned = std::thread::Builder::new()
            .name("slot-full-font".into())
            .spawn(move || {
                let worker_started = Instant::now();
                #[cfg(target_os = "linux")]
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                }
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        if slot_ui::install_full_font(bytes) {
                            status.store(STATE_READY, Ordering::Release);
                            flag.store(true, Ordering::Release);
                            eprintln!(
                                "slot: font: full face installed in {:.1} ms",
                                worker_started.elapsed().as_secs_f64() * 1000.0
                            );
                        } else {
                            // Rejection is logged by slot-ui; mark the worker so
                            // the boot UI does not wait for a result that will
                            // never arrive.
                            status.store(STATE_FAILED, Ordering::Release);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        status.store(STATE_FAILED, Ordering::Release);
                        if debug {
                            crate::diag::write(
                                &log_root,
                                crate::linkcfg::LogLevel::Debug,
                                "font",
                                format!("full face not present: {}", path.display()),
                            );
                        }
                    }
                    Err(error) => {
                        status.store(STATE_FAILED, Ordering::Release);
                        eprintln!("slot: font: full face: {}: {error}", path.display())
                    }
                }
            });
        if spawned.is_err() {
            state.store(STATE_FAILED, Ordering::Release);
            eprintln!("slot: font: full face: could not start the loader");
        }
        Self {
            done,
            state,
            started,
        }
    }

    /// True once, when the worker installed the full face; call once a frame
    /// and rebuild the text faces when it returns true.
    pub fn take_done(&self) -> bool {
        self.done.swap(false, Ordering::AcqRel)
    }

    /// True when the worker finished without installing the full face (missing
    /// file, read error, rejected font or failed thread start).
    pub fn failed(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_FAILED
    }

    /// True once the worker successfully installed the full face.
    pub fn ready(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_READY
    }

    /// When the worker was started; UI fallback timeouts count from here.
    pub fn started(&self) -> Instant {
        self.started
    }

    /// Whether this worker has been running longer than `timeout` at `now`.
    pub fn timed_out_at(&self, timeout: Duration, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= timeout
    }

    /// Whether this worker has been running longer than `timeout`.
    pub fn timed_out(&self, timeout: Duration) -> bool {
        self.started.elapsed() >= timeout
    }
}

/// One-shot decision produced by [`BootReveal::poll`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FullFaceUpdate {
    /// Still waiting, or the transition was already requested.
    None,
    /// The full face just became available (once per worker).
    Ready,
    /// The worker failed or timed out; reveal the embedded fallback (once).
    Fallback,
}

/// Shared boot-loop state for the full-face worker.  Keeps the Ready/Fallback
/// decisions idempotent so repeated frames never re-trigger a fade or log, and
/// still reports a late Ready after a timeout fallback so the UI can upgrade
/// from the embedded face to the full one.
pub struct BootReveal {
    timeout: Duration,
    full_font_ready: bool,
    fallback_started: bool,
}

impl BootReveal {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            full_font_ready: false,
            fallback_started: false,
        }
    }

    pub fn full_font_ready(&self) -> bool {
        self.full_font_ready
    }

    pub fn fallback_started(&self) -> bool {
        self.fallback_started
    }

    /// Poll the worker once per frame.  `face` is `None` until the boot loop
    /// satisfies its spawn condition (first UI frame + boost/settle guards):
    /// that is still Waiting, never a timeout.
    pub fn poll(&mut self, face: Option<&FullFace>, now: Instant) -> FullFaceUpdate {
        let Some(face) = face else {
            return FullFaceUpdate::None;
        };
        if !self.full_font_ready && face.take_done() {
            self.full_font_ready = true;
            return FullFaceUpdate::Ready;
        }
        if !self.full_font_ready
            && !self.fallback_started
            && (face.failed() || face.timed_out_at(self.timeout, now))
        {
            self.fallback_started = true;
            return FullFaceUpdate::Fallback;
        }
        FullFaceUpdate::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn wait_until(mut check: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if check() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn fake_face(started: Instant) -> (FullFace, Arc<AtomicBool>, Arc<AtomicU8>) {
        let done = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(STATE_LOADING));
        (
            FullFace {
                done: done.clone(),
                state: state.clone(),
                started,
            },
            done,
            state,
        )
    }

    #[test]
    fn a_missing_full_face_reports_failed_instead_of_loading_forever() {
        let dir = tempfile::tempdir().expect("tempdir");
        let face = FullFace::spawn(dir.path());
        assert!(
            wait_until(|| face.failed()),
            "missing file must settle as Failed"
        );
        assert!(!face.ready());
        assert!(!face.take_done());
    }

    #[test]
    fn a_bad_full_face_file_reports_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(CARD_FACE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![0u8; 64]).unwrap();
        let face = FullFace::spawn(dir.path());
        assert!(wait_until(|| face.failed()), "garbage font must fail");
        assert!(!face.take_done());
    }

    #[test]
    fn boot_reveal_reports_fallback_once_for_failure_and_repeated_polls() {
        let dir = tempfile::tempdir().expect("tempdir");
        let face = FullFace::spawn(dir.path());
        let mut reveal = BootReveal::new(Duration::from_secs(4));
        assert_eq!(reveal.poll(None, Instant::now()), FullFaceUpdate::None);
        assert!(!reveal.fallback_started());
        assert!(wait_until(|| reveal.poll(Some(&face), Instant::now()) == FullFaceUpdate::Fallback));
        assert!(reveal.fallback_started());
        for _ in 0..5 {
            assert_eq!(reveal.poll(Some(&face), Instant::now()), FullFaceUpdate::None);
        }
    }

    #[test]
    fn boot_reveal_falls_back_on_timeout_then_upgrades_on_late_ready() {
        let now = Instant::now();
        let started = now - Duration::from_secs(5);
        let (face, done, state) = fake_face(started);
        let mut reveal = BootReveal::new(Duration::from_secs(4));
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::Fallback);
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::None);

        // The worker finishes after the fallback already started.
        state.store(STATE_READY, Ordering::Release);
        done.store(true, Ordering::Release);
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::Ready);
        assert!(reveal.full_font_ready());
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::None);
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::None);
    }

    #[test]
    fn boot_reveal_does_not_timeout_before_the_worker_is_spawned() {
        let mut reveal = BootReveal::new(Duration::from_secs(4));
        let later = Instant::now() + Duration::from_secs(30);
        assert_eq!(reveal.poll(None, later), FullFaceUpdate::None);
        assert!(!reveal.fallback_started());
    }
}
