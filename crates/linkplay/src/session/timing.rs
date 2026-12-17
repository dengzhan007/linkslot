//! Session timing policy shared with the frontend's session glue.

use std::time::Duration;

/// Absolute cap for a pair that never arms (a corrupt transfer that keeps being
/// resent cannot hold the pair forever).
pub const PAIR_ARM_CAP: Duration = Duration::from_secs(30);

/// Whether a pair that has not armed yet should be given up: three seconds with
/// no state moving at all, or the absolute cap. A slow 60 KB/s link moving a
/// 1 MB GBA pair state stays alive here (~17 s); a fixed 3 s clock killed it
/// mid-transfer.
pub fn pair_arm_expired(total: Duration, stalled: Duration) -> bool {
    stalled >= Duration::from_secs(3) || total >= PAIR_ARM_CAP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moving_hand_over_survives_up_to_the_cap() {
        assert!(!pair_arm_expired(
            Duration::from_secs(17),
            Duration::from_millis(80)
        ));
        assert!(!pair_arm_expired(
            PAIR_ARM_CAP - Duration::from_millis(1),
            Duration::from_secs(2)
        ));
        assert!(pair_arm_expired(PAIR_ARM_CAP, Duration::from_millis(50)));
    }

    #[test]
    fn a_stalled_hand_over_expires_after_three_seconds() {
        assert!(!pair_arm_expired(
            Duration::from_secs(4),
            Duration::from_millis(2999)
        ));
        assert!(pair_arm_expired(
            Duration::from_secs(4),
            Duration::from_secs(3)
        ));
    }
}
