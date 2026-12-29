//! Exit codes and minimal log reporter for PaperPlane host mode.

use std::io::Write;

/// Exit code when entry preconditions are not met.
pub const EXIT_PRECONDITION: i32 = 2;
/// Exit code when restoring handheld session state failed.
pub const EXIT_RESTORE_FAILED: i32 = 6;
/// Exit code when another host-mode session holds the lock.
pub const EXIT_BUSY: i32 = 7;

/// Where host-mode progress logs go.
pub trait Reporter {
    fn log(&mut self, message: &str);
}

/// Production reporter: human log lines `linkdock: ...` to stderr.
pub struct CliReporter;

impl CliReporter {
    pub fn new() -> Self {
        CliReporter
    }
}

impl Default for CliReporter {
    fn default() -> Self {
        Self::new()
    }
}

impl Reporter for CliReporter {
    fn log(&mut self, message: &str) {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "linkdock: {message}");
    }
}
