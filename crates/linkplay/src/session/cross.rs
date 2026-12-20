//! Cross-version link policy: may two *different* carts try a gpSP netpacket
//! link, and what should the session do about the stored trust verdict?
//!
//! The frontend owns the dialogs (`ask_cross`, `ask_cross_pending`,
//! `ask_cross_blocked`, attaching); this module owns the candidate rule and
//! the policy/verdict decision.

use std::time::{Duration, Instant};

use crate::proto::v1::GameStart;
use crate::sync::trust::{Outcome, PairId, Policy, Verdict};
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

/// Evidence collected while a cross-version pair is attached: when game data
/// first flowed, how long the pair ran and how many bytes crossed. A pair with
/// no evidence is a pair that never got past the menus.
#[derive(Clone, Debug)]
pub struct CrossEvidence {
    attached_at: Instant,
    first_data_ms: Option<u64>,
    last_bytes: (u64, u64),
}

/// Final evidence handed to the trust store when the cross-version pair ends.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CrossResult {
    pub outcome: Outcome,
    /// `rx + tx` bytes that crossed during the attempt.
    pub bytes: u64,
    /// Whole seconds attached.
    pub secs: u64,
    /// Milliseconds until the first game data (0 when none ever flowed).
    pub first_data_ms: u64,
}

impl CrossEvidence {
    /// Start the attempt clock at `now`.
    pub fn start(now: Instant) -> Self {
        CrossEvidence {
            attached_at: now,
            first_data_ms: None,
            last_bytes: (0, 0),
        }
    }

    /// Feed the latest `(rx, tx)` byte counters at `now`. Returns the time to
    /// first game data in milliseconds the one time data starts flowing.
    pub fn observe(&mut self, now: Instant, rx: u64, tx: u64) -> Option<u64> {
        self.last_bytes = (rx, tx);
        if self.first_data_ms.is_none() && rx.saturating_add(tx) > 0 {
            let ms = now.saturating_duration_since(self.attached_at).as_millis() as u64;
            self.first_data_ms = Some(ms);
            return Some(ms);
        }
        None
    }

    /// The last observed counters.
    pub fn last_bytes(&self) -> (u64, u64) {
        self.last_bytes
    }

    /// Whether any game byte has crossed so far.
    pub fn flowing(&self) -> bool {
        self.last_bytes.0.saturating_add(self.last_bytes.1) > 0
    }

    /// Build the final evidence record from the newest counters at `now`.
    /// Positive traffic is `Data`; silence under two seconds is `Network`
    /// (it never even connected properly); longer silence is `NoData`.
    pub fn finish(&self, now: Instant, rx: u64, tx: u64) -> CrossResult {
        let bytes = rx.saturating_add(tx);
        let secs = now.saturating_duration_since(self.attached_at).as_secs();
        let outcome = if bytes > 0 {
            Outcome::Data
        } else if secs < 2 {
            Outcome::Network
        } else {
            Outcome::NoData
        };
        CrossResult {
            outcome,
            bytes,
            secs,
            first_data_ms: self.first_data_ms.unwrap_or(0),
        }
    }

    /// How long the attempt has been attached.
    pub fn attached_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.attached_at)
    }
}
/// An admitted cross-version pair currently attached: the pair identity, both
/// game names and the evidence clock feeding the trust store on detach.
#[derive(Clone, Debug)]
pub struct CrossAttempt {
    pub pair: PairId,
    pub own: String,
    pub peer: String,
    pub evidence: CrossEvidence,
}

impl CrossAttempt {
    /// Start measuring a cross-version attempt at `now`.
    pub fn start(
        pair: PairId,
        own: impl Into<String>,
        peer: impl Into<String>,
        now: Instant,
    ) -> Self {
        CrossAttempt {
            pair,
            own: own.into(),
            peer: peer.into(),
            evidence: CrossEvidence::start(now),
        }
    }
}

/// A finished cross-version attempt: the pair identity, both game names and
/// the final evidence record for the trust store.
#[derive(Clone, Debug)]
pub struct FinishedCross {
    pub pair: PairId,
    pub own: String,
    pub peer: String,
    pub result: CrossResult,
}

impl crate::session::state::Session {
    /// End the current cross-version attempt at `now`. `counters` is the
    /// newest `(rx, tx)` byte counters from the emulator (or `None` to use the
    /// last observed ones). Takes `cross`, finishes its evidence clock and
    /// returns the record for the trust store, or `None` when no cross-version
    /// attempt is active.
    pub fn finish_cross_attempt(
        &mut self,
        now: Instant,
        counters: Option<(u64, u64)>,
    ) -> Option<FinishedCross> {
        let cross = self.cross.take()?;
        let (rx, tx) = counters.unwrap_or_else(|| cross.evidence.last_bytes());
        let result = cross.evidence.finish(now, rx, tx);
        Some(FinishedCross {
            pair: cross.pair,
            own: cross.own,
            peer: cross.peer,
            result,
        })
    }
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

    #[test]
    fn first_game_data_is_timed_once_and_later_traffic_keeps_the_moment() {
        let base = Instant::now();
        let mut evidence = CrossEvidence::start(base);
        assert!(!evidence.flowing());
        assert_eq!(
            evidence.observe(base + Duration::from_millis(250), 0, 0),
            None
        );
        assert!(!evidence.flowing());
        let first = evidence.observe(base + Duration::from_millis(400), 10, 20);
        assert_eq!(first, Some(400));
        assert!(evidence.flowing());
        assert_eq!(
            evidence.observe(base + Duration::from_millis(900), 5000, 20),
            None
        );
        assert_eq!(evidence.last_bytes(), (5000, 20));
        let result = evidence.finish(base + Duration::from_millis(5400), 5000, 20);
        assert_eq!(result.first_data_ms, 400);
        assert_eq!(result.bytes, 5020);
        assert_eq!(result.secs, 5);
        assert_eq!(result.outcome, Outcome::Data);
    }

    #[test]
    fn finishing_a_cross_attempt_takes_it_and_reports_the_trust_evidence() {
        use crate::session::state::Session;
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        // No attempt active: nothing to finish.
        assert!(session.finish_cross_attempt(t0, None).is_none());
        let mut own = game(0, 1, [1; 32]);
        own.name = "Ruby".into();
        let mut peer = game(0, 1, [2; 32]);
        peer.name = "Sapphire".into();
        let pair = session.begin_cross_attempt(&own, &peer, t0);
        // First data at 100 ms, observed through the session's attempt.
        assert_eq!(
            session
                .cross
                .as_mut()
                .unwrap()
                .evidence
                .observe(t0 + Duration::from_millis(100), 3, 4),
            Some(100)
        );
        // Finishing without fresh counters uses the last observed ones.
        let done = session
            .finish_cross_attempt(t0 + Duration::from_secs(2), None)
            .expect("attempt finished");
        assert_eq!(done.pair, pair);
        assert_eq!(done.own, "Ruby");
        assert_eq!(done.peer, "Sapphire");
        assert_eq!(done.result.outcome, Outcome::Data);
        assert_eq!(done.result.bytes, 7);
        assert_eq!(done.result.secs, 2);
        assert_eq!(done.result.first_data_ms, 100);
        assert!(session.cross.is_none(), "the attempt was taken");

        // Explicit newest counters: silence for under two seconds is Network,
        // and a byte count that only appears at the end is still Data.
        assert_eq!(session.begin_cross_attempt(&own, &peer, t0), pair);
        let silent = session.finish_cross_attempt(t0 + Duration::from_secs(1), Some((0, 0)));
        assert_eq!(silent.unwrap().result.outcome, Outcome::Network);
        session.begin_cross_attempt(&own, &peer, t0);
        let late = session
            .finish_cross_attempt(t0 + Duration::from_secs(1), Some((2, 5)))
            .unwrap();
        assert_eq!(late.result.outcome, Outcome::Data);
        assert_eq!(late.result.bytes, 7);
        assert_eq!(late.result.first_data_ms, 0);
    }

    #[test]
    fn a_cross_attempt_starts_its_evidence_clock_with_the_pair_and_names() {
        let now = Instant::now();
        let pair = PairId::new(&[1; 32], &[2; 32]);
        let mut attempt = CrossAttempt::start(pair, "Ruby", "Sapphire", now);
        assert_eq!(attempt.own, "Ruby");
        assert_eq!(attempt.peer, "Sapphire");
        assert_eq!(attempt.evidence.last_bytes(), (0, 0));
        assert_eq!(
            attempt
                .evidence
                .observe(now + Duration::from_millis(120), 4, 6),
            Some(120)
        );
        let result = attempt.evidence.finish(now + Duration::from_secs(1), 4, 6);
        assert_eq!(result.outcome, Outcome::Data);
        assert_eq!(result.bytes, 10);
    }

    #[test]
    fn silence_is_a_network_failure_when_short_and_no_data_when_long() {
        let base = Instant::now();
        let early = CrossEvidence::start(base).finish(base + Duration::from_millis(1900), 0, 0);
        assert_eq!(early.outcome, Outcome::Network);
        assert_eq!((early.bytes, early.secs, early.first_data_ms), (0, 1, 0));
        let late = CrossEvidence::start(base).finish(base + Duration::from_secs(2), 0, 0);
        assert_eq!(late.outcome, Outcome::NoData);
        assert_eq!((late.bytes, late.secs, late.first_data_ms), (0, 2, 0));
        // A pair that received bytes only at the end still counts as Data even
        // though first_data_ms was never recorded by an observe call.
        let silent = CrossEvidence::start(base);
        let result = silent.finish(base + Duration::from_secs(1), 0, 7);
        assert_eq!(result.outcome, Outcome::Data);
        assert_eq!((result.bytes, result.first_data_ms), (7, 0));
        assert_eq!(
            silent.attached_for(base + Duration::from_millis(300)),
            Duration::from_millis(300)
        );
    }
}
