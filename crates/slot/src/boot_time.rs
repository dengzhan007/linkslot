use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static BOOT_ID: OnceLock<String> = OnceLock::new();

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

/// Milliseconds since kernel boot, formatted into every mark so the frontend
/// stages line up with the shell launcher's `slot-startup-r2.log` entries.
/// Uses CLOCK_BOOTTIME on Linux because `/proc/uptime` only exposes
/// centiseconds. Other hosts fall back to that file for development.
pub fn uptime_ms() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
        if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } == 0
            && ts.tv_sec >= 0
            && ts.tv_nsec >= 0
        {
            return Some(ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000);
        }
    }
    None
}

fn proc_uptime_s() -> f64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// Stable per-boot UUID shared with BaseOS logs and the launcher trace.
pub fn boot_id() -> &'static str {
    BOOT_ID
        .get_or_init(|| {
            std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
                .ok()
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "unknown".to_string())
        })
        .as_str()
}

fn emit(line: String) {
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
}

pub fn mark(phase: &str) {
    let uptime = match uptime_ms() {
        Some(value) => format!("{}.{:03}s", value / 1000, value % 1000),
        None => format!("{:.2}s", proc_uptime_s()),
    };
    let line = format!("slot: boot: {phase} at {:.1} ms (uptime {uptime})", ms());
    emit(line);
    if phase == FLUSH_PHASE {
        flush_pending();
    }
}

fn flush_pending() {
    let mut pending = PENDING.lock().unwrap_or_else(|error| error.into_inner());
    if FLUSHED.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut text = String::with_capacity(pending.iter().map(|l| l.len() + 1).sum());
    for line in pending.iter() {
        text.push_str(line);
        text.push('\n');
    }
    pending.clear();
    drop(pending);
    eprint!("{text}");
}

/// Buffered free-form diagnostic detail attached to the boot trace. It follows
/// the same no-SD-write-before-first-frame rule as `mark`.
pub fn note(category: &str, detail: impl AsRef<str>) {
    emit(format!("slot: boot-info: {category}: {}", detail.as_ref()));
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

/// Stamp the kernel/BaseOS identity next to the binary version so every slot
/// log can be matched to a boot_id and to the BaseOS-owned diagnostics.
pub fn mark_identity() {
    let info = slot_device::DeviceInfo::current();
    emit(format!("slot: boot-id: {}", boot_id()));
    match info.baseos_version() {
        Some(version) => emit(format!("slot: boot-baseos: {version} ({})", info.target())),
        None => emit(format!("slot: boot-baseos: unknown ({})", info.target())),
    }
}
