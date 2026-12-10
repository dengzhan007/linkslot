//! Optional boot-time marks from the graphics backend.
//!
//! The device frontend owns the boot clock (`slot::boot_time`); `slot-gfx` must
//! not depend on it, so the surface installs a callback instead.  Hosts leave
//! it unset and pay one atomic load per step.

use std::sync::OnceLock;

static HOOK: OnceLock<fn(&str)> = OnceLock::new();

/// Point the fbdev bring-up at the frontend's boot logger.
pub fn set_boot_hook(hook: fn(&str)) {
    let _ = HOOK.set(hook);
}

#[cfg(unix)]
pub(crate) fn mark(step: &str) {
    if let Some(hook) = HOOK.get() {
        hook(step);
    }
}
