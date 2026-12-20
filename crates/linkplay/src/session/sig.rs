//! State-signature history and engine session-frame classification for the
//! pair worker.
//!
//! A two-machine link swaps its save-state signature every two seconds so the
//! two ends can catch a silent divergence. `SigHistory` keeps the last few
//! signatures we sent, so a peer's signature for the same frame can be
//! compared when it arrives.

use std::collections::VecDeque;

use crate::proto::v1::*;

/// How many recent state signatures are kept for peer comparison.
pub const SIG_HISTORY: usize = 8;

/// The newest `SIG_HISTORY` `(frame, signature)` pairs this side sent.
#[derive(Clone, Debug, Default)]
pub struct SigHistory {
    entries: VecDeque<(u64, u64)>,
}

impl SigHistory {
    pub fn new() -> Self {
        SigHistory {
            entries: VecDeque::with_capacity(SIG_HISTORY),
        }
    }

    /// Record the signature for `frame`, evicting the oldest once more than
    /// `SIG_HISTORY` entries are kept.
    pub fn record(&mut self, frame: u64, signature: u64) {
        self.entries.push_back((frame, signature));
        while self.entries.len() > SIG_HISTORY {
            self.entries.pop_front();
        }
    }

    /// Compare a peer signature for `frame` with our own recorded one:
    /// `Some(ours)` only when we know that frame and the signatures differ.
    pub fn conflict(&self, frame: u64, peer: u64) -> Option<u64> {
        self.entries
            .iter()
            .find(|(known, _)| *known == frame)
            .map(|(_, ours)| *ours)
            .filter(|ours| *ours != peer)
    }

    /// Number of signatures currently remembered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing was recorded yet.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What one session frame surfaced by the pair engine while attached means.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EngineFrame {
    /// The host asks both ends to re-arm.
    Resync,
    /// A save-state signature for `at` from the peer (`peer` value).
    Sig { at: u64, peer: u64 },
    /// Session-window control traffic (`GAME_START`, `PING`, `PONG`, refusal,
    /// clock sync, `GAME_END`): deliver it to the frontend control classifier.
    Control,
    /// Anything else (or a malformed signature): nothing to do.
    Other,
}

/// Classify one engine session frame in the worker's dispatch order.
pub fn classify_engine_frame(frame: &[u8]) -> EngineFrame {
    if is_resync(frame) {
        EngineFrame::Resync
    } else if is_sig(frame) {
        match decode_sig(frame) {
            Some((at, peer)) => EngineFrame::Sig { at, peer },
            None => EngineFrame::Other,
        }
    } else if is_control(frame) {
        EngineFrame::Control
    } else {
        EngineFrame::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_state_mismatch_counts_as_desync() {
        let mut history = SigHistory::new();
        assert!(history.is_empty());
        history.record(120, 0xaaaa);
        history.record(240, 0xbbbb);
        assert_eq!(history.len(), 2);
        assert_eq!(history.conflict(240, 0xbbbb), None, "same signature");
        assert_eq!(history.conflict(240, 0xcccc), Some(0xbbbb), "mismatch");
        assert_eq!(history.conflict(999, 0xcccc), None, "unknown frame");
    }

    #[test]
    fn the_history_keeps_only_the_newest_eight_signatures() {
        let mut history = SigHistory::new();
        for frame in 1..=10u64 {
            history.record(frame, frame * 10);
        }
        assert_eq!(history.len(), SIG_HISTORY);
        // Frames 1 and 2 were evicted; 3..=10 remain.
        assert_eq!(history.conflict(1, 0), None);
        assert_eq!(history.conflict(2, 0), None);
        assert_eq!(history.conflict(3, 0), Some(30));
        assert_eq!(history.conflict(10, 0), Some(100));
        assert_eq!(history.conflict(10, 100), None);
    }

    #[test]
    fn engine_session_frames_are_classified_in_dispatch_order() {
        use crate::proto::v1::{
            encode, game_start_packet, ping_packet, resync_packet, sig_packet, GameStart,
        };
        let game = GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        };
        assert_eq!(classify_engine_frame(&resync_packet()), EngineFrame::Resync);
        assert_eq!(
            classify_engine_frame(&sig_packet(5, 77)),
            EngineFrame::Sig { at: 5, peer: 77 }
        );
        assert_eq!(
            classify_engine_frame(&game_start_packet(&game)),
            EngineFrame::Control
        );
        assert_eq!(classify_engine_frame(&ping_packet()), EngineFrame::Control);
        // Cable masks and unknown bytes are ignored by the post-attach pump.
        assert_eq!(classify_engine_frame(&encode(1, 2)), EngineFrame::Other);
        assert_eq!(classify_engine_frame(&[]), EngineFrame::Other);
    }
}
