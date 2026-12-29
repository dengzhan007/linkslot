//! Targeted diagnostics for the in-game MENU gesture.
//!
//! The release-gated menu can fail in several places that look identical on
//! screen (the menu simply does not appear). These lines form one ordered chain
//! from the raw evdev edge through gesture decoding and session filtering to
//! App state and the actual menu draw.
//!
//! Disabled by default: in normal play these chains flood `slot.log` (and cost
//! string formatting / pixel hashing on menu frames). Set `SLOT_MENU_DIAG=1`
//! in the environment to opt in when investigating MENU behavior.

use std::ffi::OsStr;
use std::sync::atomic::{AtomicU64, Ordering};

use slot_input::{Action, Btn, RawEvent};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Whether MENU diagnostic tracing is enabled (`SLOT_MENU_DIAG`, default off).
pub fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| parse_enabled(std::env::var_os("SLOT_MENU_DIAG").as_deref()))
}

fn parse_enabled(raw: Option<&OsStr>) -> bool {
    let Some(raw) = raw else {
        return false;
    };
    let value = raw.to_string_lossy();
    let value = value.trim();
    !value.is_empty()
        && !value.eq_ignore_ascii_case("0")
        && !value.eq_ignore_ascii_case("false")
        && !value.eq_ignore_ascii_case("off")
}

pub fn is_menu_action(action: Action) -> bool {
    matches!(
        action,
        Action::QuickMenu | Action::MenuUp | Action::GameMenu | Action::Eject
    )
}

pub fn is_menu_raw(event: RawEvent) -> bool {
    matches!(event, RawEvent::Down(Btn::Menu) | RawEvent::Up(Btn::Menu))
}

/// Append one line to stderr, which the launcher already redirects to slot.log.
/// `seq` gives cross-thread ordering; `t` is milliseconds since frontend start.
pub fn log(stage: &str, detail: impl AsRef<str>) {
    if !enabled() {
        return;
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    eprintln!(
        "slot: menu-diag: seq={seq} t={:.1}ms stage={stage} {}",
        crate::boot_time::ms(),
        detail.as_ref()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_diagnostics_only_classify_menu_events() {
        assert!(is_menu_action(Action::QuickMenu));
        assert!(is_menu_action(Action::MenuUp));
        assert!(is_menu_action(Action::GameMenu));
        assert!(is_menu_action(Action::Eject));
        assert!(!is_menu_action(Action::GbaDown(Btn::A)));
        assert!(is_menu_raw(RawEvent::Down(Btn::Menu)));
        assert!(is_menu_raw(RawEvent::Up(Btn::Menu)));
        assert!(!is_menu_raw(RawEvent::Down(Btn::Start)));
    }

    #[test]
    fn menu_diagnostics_are_opt_in_via_env_value() {
        assert!(!parse_enabled(None));
        assert!(!parse_enabled(Some(OsStr::new(""))));
        assert!(!parse_enabled(Some(OsStr::new("0"))));
        assert!(!parse_enabled(Some(OsStr::new("false"))));
        assert!(!parse_enabled(Some(OsStr::new("OFF"))));
        assert!(parse_enabled(Some(OsStr::new("1"))));
        assert!(parse_enabled(Some(OsStr::new("true"))));
        assert!(parse_enabled(Some(OsStr::new("yes"))));
    }
}
