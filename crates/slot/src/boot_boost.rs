//! Pure decisions for the normal-boot full-face warm-up and the short
//! post-first-frame CPU Max boost window.

use std::time::{Duration, Instant};

/// Hard cap for the temporary Max window after the first UI frame.
pub const BOOT_BOOST_CAP: Duration = Duration::from_secs(3);

/// Deferred frames required before a Ready full face may end the boost early
/// (and before the deferred boot work is allowed to run on Fast-Resume).
pub const DEFER_FRAMES: u32 = 8;

/// Whether the device loop may spawn the full-face worker on this frame.
///
/// Normal boot starts it right after the first successful UI swap even while
/// the temporary Max boost is active.  Fast-Resume keeps the old deferral
/// (only once the boost window is no longer active) so the worker never
/// competes with the first game frame.
pub fn full_face_spawn_allowed(
    ui_frame: bool,
    fast_resume: bool,
    inserting: bool,
    boost_active: bool,
) -> bool {
    ui_frame && !inserting && (!fast_resume || !boost_active)
}

/// State of the temporary post-first-frame Max boost on one frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BootBoostState {
    /// No boost is being tracked (before the first UI frame, after it exited,
    /// or on a path that never entered it).
    Inactive,
    /// Still inside the 3 s cap and not ended early by a Ready full face.
    Active,
    /// Ended before the cap because the full face became Ready after the
    /// deferred-frame guard.
    ExitedReady,
    /// Ended because the 3 s hard cap elapsed.
    ExitedCap,
}

impl BootBoostState {
    /// Whether the loop should keep holding CPU at Max for the boost.
    pub fn settling(self) -> bool {
        matches!(self, Self::Active)
    }

    /// One-shot log phase for a boost exit, or `None` while unchanged.
    pub fn mark(self) -> Option<&'static str> {
        match self {
            Self::ExitedReady => Some("max boost exit: font ready"),
            Self::ExitedCap => Some("max boost exit: 3s cap"),
            Self::Inactive | Self::Active => None,
        }
    }
}

/// Decide the temporary boost state at `now`.  The 3 s cap is a hard bound:
/// a Ready font (or a failure/timeout that leaves `full_font_ready` false)
/// can never extend it, and late success after a cap exit sees `Inactive`
/// because the caller already cleared the deadline.
pub fn boot_boost_state(
    boost_until: Option<Instant>,
    now: Instant,
    full_font_ready: bool,
    frame_no: u32,
) -> BootBoostState {
    let Some(until) = boost_until else {
        return BootBoostState::Inactive;
    };
    if now >= until {
        return BootBoostState::ExitedCap;
    }
    if full_font_ready && frame_no >= DEFER_FRAMES {
        return BootBoostState::ExitedReady;
    }
    BootBoostState::Active
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_boot_spawns_after_the_first_ui_frame_even_while_boosted() {
        assert!(
            full_face_spawn_allowed(true, false, false, true),
            "the normal shelf must start the full-face worker while Max is still active"
        );
        assert!(!full_face_spawn_allowed(false, false, false, true));
        assert!(!full_face_spawn_allowed(true, false, true, true));
    }

    #[test]
    fn fast_resume_keeps_the_old_boost_deferral() {
        assert!(
            !full_face_spawn_allowed(true, true, false, true),
            "Fast-Resume must not spawn the full face while the boost is active"
        );
        assert!(full_face_spawn_allowed(true, true, false, false));
        assert!(!full_face_spawn_allowed(false, true, false, false));
        assert!(!full_face_spawn_allowed(true, true, true, false));
    }

    #[test]
    fn ready_ends_the_boost_early_only_after_the_deferred_frame_guard() {
        let now = Instant::now();
        let until = now + BOOT_BOOST_CAP;
        assert_eq!(
            boot_boost_state(Some(until), now, true, DEFER_FRAMES - 1),
            BootBoostState::Active,
            "Ready must still wait for the deferred frames"
        );
        assert_eq!(
            boot_boost_state(Some(until), now, true, DEFER_FRAMES),
            BootBoostState::ExitedReady
        );
        assert!(!BootBoostState::ExitedReady.settling());
        assert_eq!(
            BootBoostState::ExitedReady.mark(),
            Some("max boost exit: font ready")
        );
        assert_eq!(
            boot_boost_state(Some(until), now, false, 200),
            BootBoostState::Active
        );
    }

    #[test]
    fn the_three_second_cap_is_hard_and_a_late_ready_cannot_extend_it() {
        let now = Instant::now();
        let until = now + BOOT_BOOST_CAP;
        assert_eq!(
            boot_boost_state(Some(until), until - Duration::from_millis(1), false, 200),
            BootBoostState::Active
        );
        assert_eq!(
            boot_boost_state(Some(until), until, false, 200),
            BootBoostState::ExitedCap,
            "a failed/missing/timed-out worker must not extend the boost"
        );
        assert_eq!(
            boot_boost_state(Some(until), until, true, 200),
            BootBoostState::ExitedCap,
            "the cap wins at the deadline even if Ready arrived"
        );
        assert_eq!(
            BootBoostState::ExitedCap.mark(),
            Some("max boost exit: 3s cap")
        );
        assert_eq!(
            boot_boost_state(None, until + Duration::from_secs(10), true, 500),
            BootBoostState::Inactive,
            "a late Ready after the caller cleared the deadline stays inactive"
        );
    }
}
