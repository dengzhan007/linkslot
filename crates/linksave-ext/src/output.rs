//! Result vocabulary shared with `linksave-ext`'s own output and mod hooks.

pub use crate::report::Reporter;

/// Outcome of one command or hook (mirrors LinkSave's `result` values).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    Ok,
    Noop,
    /// Some units transferred, at least one failed.
    Partial,
    Conflict,
    /// A manual mod asked the user to choose.
    Choice,
    Error,
}

impl ResultKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ResultKind::Ok => "ok",
            ResultKind::Noop => "noop",
            ResultKind::Partial => "partial",
            ResultKind::Conflict => "conflict",
            ResultKind::Choice => "choice",
            ResultKind::Error => "error",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Upload,
    Download,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Upload => "upload",
            Direction::Download => "download",
        }
    }

    pub fn parse(text: &str) -> Option<Direction> {
        match text.trim() {
            "upload" => Some(Direction::Upload),
            "download" => Some(Direction::Download),
            _ => None,
        }
    }
}

/// Result/version information available to `after_*` hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferInfo {
    pub direction: Direction,
    pub result: ResultKind,
    pub version: Option<u64>,
}
