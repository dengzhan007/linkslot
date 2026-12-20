//! Diagnostics hooks for LinkPlay.
//!
//! LinkPlay never opens a log file itself. The host installs a sink (for
//! example the frontend's card log) and LinkPlay forwards transport-level
//! debug/warn lines to it. Without a sink, debug lines are dropped and
//! warnings still reach stderr — the historical behaviour of the link
//! transport when no card root was configured.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Severity of a diagnostic line. Only two levels are produced by the
/// transport: verbose debug detail and warnings.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Level {
    Debug,
    Warn,
}

/// Host log sink: `(level, message)`.
pub type Sink = fn(Level, &str);

/// Host hook answering "where should a shell script put its debug trace for
/// this card root?" — `None` when debug logging is disabled.
pub type TraceFile = fn(&Path) -> Option<PathBuf>;

static SINK: OnceLock<Sink> = OnceLock::new();
static TRACE: OnceLock<TraceFile> = OnceLock::new();

/// Install the host's log sink. Only the first call wins.
pub fn install(sink: Sink) {
    let _ = SINK.set(sink);
}

/// Install the host's debug-trace-path hook. Only the first call wins.
pub fn install_trace(hook: TraceFile) {
    let _ = TRACE.set(hook);
}

/// Verbose diagnostic line (shown only when the host enables debug logging).
pub fn debug(message: impl AsRef<str>) {
    if let Some(sink) = SINK.get() {
        sink(Level::Debug, message.as_ref());
    }
}

/// Warning: always reported (stderr without a sink).
pub fn warn(message: impl AsRef<str>) {
    let message = message.as_ref();
    if let Some(sink) = SINK.get() {
        sink(Level::Warn, message);
    } else {
        eprintln!("slot: link: {message}");
    }
}

/// Debug trace path for the radio script, when the host enables debug logs.
pub fn trace_file(root: &Path) -> Option<PathBuf> {
    match TRACE.get() {
        Some(hook) => hook(root),
        None => {
            let _ = root;
            None
        }
    }
}
