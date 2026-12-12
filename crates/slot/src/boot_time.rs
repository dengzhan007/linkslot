use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

/// Boot marks are buffered until the first UI frame is on screen.
///
/// Every `eprintln!` is a small write to `slot.log` on the SD card.  During the
/// font/EGL/scan burst those writes block for tens to hundreds of milliseconds,
/// so the instrumentation was slowing down the very phase it measured (dev-008
/// showed the marks costing ~30–150 ms each).  The buffer is flushed once, in
/// order, right before the `first ui frame` line; later marks print directly.
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FLUSHED: AtomicBool = AtomicBool::new(false);
const FLUSH_PHASE: &str = "first ui frame";

/// Milliseconds since the frontend process started.  This is the number that
/// matters for app work, but it is not comparable with the launcher's lines.
pub fn ms() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
}

/// Seconds since kernel boot.  Printed with every mark so the frontend stages
/// can be lined up with the shell launcher's `slot-startup-r2.log` entries.
fn uptime_s() -> f64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = std::fs::read_to_string("/proc/uptime") {
            if let Some(value) = text.split_whitespace().next() {
                if let Ok(seconds) = value.parse::<f64>() {
                    return seconds;
                }
            }
        }
    }
    0.0
}

pub fn mark(phase: &str) {
    let line = format!(
        "slot: boot: {phase} at {:.1} ms (uptime {:.2}s)",
        ms(),
        uptime_s()
    );
    if FLUSHED.load(Ordering::Relaxed) {
        eprintln!("{line}");
        return;
    }
    let mut pending = PENDING.lock().unwrap_or_else(|error| error.into_inner());
    if FLUSHED.load(Ordering::Relaxed) {
        drop(pending);
        eprintln!("{line}");
        return;
    }
    pending.push(line);
    if phase == FLUSH_PHASE {
        FLUSHED.store(true, Ordering::Relaxed);
        let mut text = String::with_capacity(pending.len() * 64);
        for line in pending.iter() {
            text.push_str(line);
            text.push('\n');
        }
        pending.clear();
        drop(pending);
        eprint!("{text}");
    }
}

/// Stamp the running binary into the log once at start-up: the card's
/// version.json describes the package that was copied, not which build is
/// actually executing, and a report that only has the package version has
/// already cost one round of guessing.
pub fn mark_version() {
    eprintln!(
        "slot: version: linkslot {} ({})",
        env!("CARGO_PKG_VERSION"),
        option_env!("SLOT_GIT_HASH").unwrap_or("no git stamp")
    );
}
