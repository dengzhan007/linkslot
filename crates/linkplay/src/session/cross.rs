//! Cross-version link policy: may two *different* carts try a gpSP netpacket
//! link, and what should the session do about the stored trust verdict?
//!
//! The frontend owns the dialogs (`ask_cross`, `ask_cross_pending`,
//! `ask_cross_blocked`, attaching); this module owns the candidate rule and
//! the policy/verdict decision.

use crate::proto::v1::GameStart;
use crate::sync::trust::{Policy, Verdict};
use crate::types::LinkKind;

/// What the session should do with the cross-version pair right now.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CrossDecision {
    /// Policy is off (or nothing to do for this pair): fall through to the
    /// ordinary same-cart rules.
    Skip,
    /// Policy auto and the pair is blocked: keep the same-cart rules, note once.
    BlockedSilently,
    /// Try the cross-version link now.
    Attach,
    /// The user is already being asked; keep waiting.
    AlreadyAsking,
    /// Show the "last time it did not work" blocked dialog.
    AskBlocked,
    /// Show the pending-verdict dialog.
    AskPending,
    /// Ask the usual first-time question.
    AskNew,
}

/// Decide from the trust policy, the stored verdict for this pair (if any) and
/// whether a question is already on screen.
pub fn decide_cross(policy: Policy, verdict: Option<Verdict>, ask_pending: bool) -> CrossDecision {
    match policy {
        Policy::Off => CrossDecision::Skip,
        Policy::Auto => {
            if verdict == Some(Verdict::Blocked) {
                CrossDecision::BlockedSilently
            } else {
                CrossDecision::Attach
            }
        }
        Policy::Ask => {
            if ask_pending {
                CrossDecision::AlreadyAsking
            } else {
                match verdict {
                    Some(Verdict::Allowed) => CrossDecision::Attach,
                    Some(Verdict::Blocked) => CrossDecision::AskBlocked,
                    Some(Verdict::Pending) => CrossDecision::AskPending,
                    None => CrossDecision::AskNew,
                }
            }
        }
    }
}

/// Whether two different carts may use the gpSP netpacket link:
/// GBA + gpSP + a cable link kind, same platform and core, different ROM.
pub fn cross_candidate(
    platform_is_gba: bool,
    core_is_gpsp: bool,
    kind: LinkKind,
    own: &GameStart,
    peer: &GameStart,
) -> bool {
    platform_is_gba
        && core_is_gpsp
        && kind == LinkKind::Cable
        && own.platform == peer.platform
        && own.core == peer.core
        && own.rom != peer.rom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_never_touches_cross_version() {
        for verdict in [
            None,
            Some(Verdict::Allowed),
            Some(Verdict::Blocked),
            Some(Verdict::Pending),
        ] {
            assert_eq!(
                decide_cross(Policy::Off, verdict, false),
                CrossDecision::Skip
            );
            assert_eq!(
                decide_cross(Policy::Off, verdict, true),
                CrossDecision::Skip
            );
        }
    }

    #[test]
    fn auto_attempts_everything_except_a_blocked_pair() {
        assert_eq!(
            decide_cross(Policy::Auto, None, false),
            CrossDecision::Attach
        );
        assert_eq!(
            decide_cross(Policy::Auto, Some(Verdict::Pending), false),
            CrossDecision::Attach
        );
        assert_eq!(
            decide_cross(Policy::Auto, Some(Verdict::Allowed), false),
            CrossDecision::Attach
        );
        assert_eq!(
            decide_cross(Policy::Auto, Some(Verdict::Blocked), false),
            CrossDecision::BlockedSilently
        );
        // Auto never asks, even if a stale question flag is set.
        assert_eq!(
            decide_cross(Policy::Auto, Some(Verdict::Blocked), true),
            CrossDecision::BlockedSilently
        );
    }

    #[test]
    fn ask_waits_for_an_open_question_then_uses_the_verdict() {
        assert_eq!(
            decide_cross(Policy::Ask, Some(Verdict::Blocked), true),
            CrossDecision::AlreadyAsking
        );
        assert_eq!(
            decide_cross(Policy::Ask, None, true),
            CrossDecision::AlreadyAsking
        );
        assert_eq!(
            decide_cross(Policy::Ask, Some(Verdict::Allowed), false),
            CrossDecision::Attach
        );
        assert_eq!(
            decide_cross(Policy::Ask, Some(Verdict::Blocked), false),
            CrossDecision::AskBlocked
        );
        assert_eq!(
            decide_cross(Policy::Ask, Some(Verdict::Pending), false),
            CrossDecision::AskPending
        );
        assert_eq!(
            decide_cross(Policy::Ask, None, false),
            CrossDecision::AskNew
        );
    }

    fn game(platform: u8, core: u8, rom: [u8; 32]) -> GameStart {
        GameStart {
            platform,
            core,
            rom,
            name: "G".into(),
        }
    }

    #[test]
    fn only_two_different_gba_gpsp_carts_on_a_cable_are_candidates() {
        let own = game(0, 1, [1; 32]);
        let peer = game(0, 1, [2; 32]);
        assert!(cross_candidate(true, true, LinkKind::Cable, &own, &peer));
        // Same ROM is ordinary same-cart play, not a cross-version candidate.
        assert!(!cross_candidate(true, true, LinkKind::Cable, &own, &own));
        // Wrong platform/core/kind or mismatched machines/cores are not candidates.
        assert!(!cross_candidate(false, true, LinkKind::Cable, &own, &peer));
        assert!(!cross_candidate(true, false, LinkKind::Cable, &own, &peer));
        assert!(!cross_candidate(
            true,
            true,
            LinkKind::Wireless,
            &own,
            &peer
        ));
        let other_platform = game(1, 1, [2; 32]);
        assert!(!cross_candidate(
            true,
            true,
            LinkKind::Cable,
            &own,
            &other_platform
        ));
        let other_core = game(0, 2, [2; 32]);
        assert!(!cross_candidate(
            true,
            true,
            LinkKind::Cable,
            &own,
            &other_core
        ));
    }
}
