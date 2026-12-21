//! Loads the card's full face after boot without blocking the boot path.
//!
//! The frontend boots with the embedded 2.1 MB subset (ASCII + GB2312 + every
//! character the sources and translations can draw).  The full 7.4 MB face
//! ships on the card and is parsed on a low-priority worker once the first
//! frame is up; every face rebuilt afterwards uses it, so rare titles keep
//! their glyphs without paying the parse on the boot path.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const CARD_FACE: &str = "System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf";

/// Watches a worker that parses the full face from the card.
pub struct FullFace {
    done: Arc<AtomicBool>,
}

impl FullFace {
    /// Start parsing `<root>/System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf`
    /// on a worker.  Never blocks; a missing or bad file leaves the embedded
    /// subset in place and logs once.
    pub fn spawn(root: &Path) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let path = root.join(CARD_FACE);
        // A card without the optional full face is a supported configuration
        // (the embedded subset covers the UI); only a real read failure of an
        // existing file is worth an error-level stderr line.
        let log_root = root.to_path_buf();
        let debug = crate::diag::enabled(root, crate::linkcfg::LogLevel::Debug);
        let spawned = std::thread::Builder::new()
            .name("slot-full-font".into())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                }
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        if slot_ui::install_full_font(bytes) {
                            flag.store(true, Ordering::Release);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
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
                        eprintln!("slot: font: full face: {}: {error}", path.display())
                    }
                }
            });
        if spawned.is_err() {
            eprintln!("slot: font: full face: could not start the loader");
        }
        Self { done }
    }

    /// True once, when the worker installed the full face; call once a frame
    /// and rebuild the text faces when it returns true.
    pub fn take_done(&self) -> bool {
        self.done.swap(false, Ordering::AcqRel)
    }
}
