//! Frame gate for the pair worker.
//!
//! The lockstep engine can produce a frame on a handshake tick before the
//! present frame slot runs (paused handshake, speed pause). The gate holds
//! that frame for the first frame slot instead of dropping it, and forgets it
//! when the cable session ends or a new cable epoch begins.

use crate::engine::FrameInput;

/// Holds the one frame produced during handshake awaiting its frame slot.
#[derive(Clone, Debug)]
pub struct FrameGate {
    pending: Option<FrameInput>,
    epoch: u64,
}

impl Default for FrameGate {
    fn default() -> Self {
        FrameGate::new()
    }
}

impl FrameGate {
    pub fn new() -> Self {
        FrameGate {
            pending: None,
            epoch: 0,
        }
    }

    /// Observe the cable session: `cable_active` says whether a cable exists
    /// at all, `epoch` is the worker's cable counter. No cable, or a changed
    /// epoch, drops any pending frame and records the epoch.
    pub fn sync_session(&mut self, cable_active: bool, epoch: u64) {
        if !cable_active || epoch != self.epoch {
            self.pending = None;
            self.epoch = epoch;
        }
    }

    /// Whether a handshake tick may run: no frame is waiting for its slot.
    pub fn idle_for_handshake(&self) -> bool {
        self.pending.is_none()
    }

    /// Hold a frame produced on a handshake tick for the next frame slot.
    pub fn stage(&mut self, input: FrameInput) {
        self.pending = Some(input);
    }

    /// Take the frame waiting for this frame slot, if any.
    pub fn take(&mut self) -> Option<FrameInput> {
        self.pending.take()
    }

    /// Whether a frame is waiting for its slot.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The cable epoch currently recorded by the gate.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::ButtonMask;

    fn frame(number: u64, mask: u8) -> FrameInput {
        FrameInput {
            frame: number,
            pads: [
                ButtonMask(mask as u16),
                ButtonMask(0),
                ButtonMask(0),
                ButtonMask(0),
            ],
        }
    }

    #[test]
    fn a_staged_frame_is_handed_to_exactly_one_frame_slot() {
        let mut gate = FrameGate::new();
        assert!(gate.idle_for_handshake());
        assert!(!gate.has_pending());
        assert!(gate.take().is_none());
        gate.stage(frame(7, 0x01));
        assert!(
            !gate.idle_for_handshake(),
            "handshake must wait for the slot"
        );
        assert!(gate.has_pending());
        assert_eq!(gate.take(), Some(frame(7, 0x01)));
        assert!(gate.idle_for_handshake());
        assert!(gate.take().is_none(), "taken once, not repeated");
    }

    #[test]
    fn the_same_epoch_keeps_the_pending_frame_across_observations() {
        let mut gate = FrameGate::new();
        gate.stage(frame(3, 0x10));
        gate.sync_session(true, 0);
        assert_eq!(gate.take(), Some(frame(3, 0x10)));
    }

    #[test]
    fn a_new_epoch_or_a_missing_cable_drops_the_pending_frame() {
        let mut gate = FrameGate::new();
        gate.sync_session(true, 4);
        gate.stage(frame(9, 0xAA));
        // New cable session: the frame belongs to the old one.
        gate.sync_session(true, 5);
        assert!(gate.idle_for_handshake());
        assert!(gate.take().is_none());
        assert_eq!(gate.epoch(), 5);
        // Cable gone: never keep a frame for a session that ended.
        gate.stage(frame(10, 0xBB));
        gate.sync_session(false, 5);
        assert!(gate.take().is_none());
        // A staged frame survives a later sync with the same active epoch.
        gate.sync_session(true, 6);
        gate.stage(frame(11, 0xCC));
        gate.sync_session(true, 6);
        assert_eq!(gate.take(), Some(frame(11, 0xCC)));
    }
}
