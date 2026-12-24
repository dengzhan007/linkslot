//! Targeted diagnostics for the in-game MENU gesture.
//!
//! The release-gated menu can fail in several places that look identical on
//! screen (the menu simply does not appear). These lines form one ordered chain
//! from the raw evdev edge through gesture decoding and session filtering to
//! App state and the actual menu draw. They are emitted only for MENU-related
//! events, so ordinary gameplay pays no logging cost.

use std::sync::atomic::{AtomicU64, Ordering};

use slot_input::{Action, Btn, RawEvent};

static SEQ: AtomicU64 = AtomicU64::new(0);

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
}
