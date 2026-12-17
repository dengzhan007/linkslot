//! Pre-attach room frame buffer.
//!
//! During room assembly the session reads each seat wire itself. Cable frames
//! (HELLO, state chunks, the first pads) that arrive before the room runtime
//! takes over are held per seat and put back in front of the wire at attach
//! (via the frontend's `ReplayLink`), so the runtime sees them in order.
//!
//! A pre-attach window is normally a handful of frames; only a wire left
//! unread for a long time reaches the cap. Replaying a long stale window would
//! only deliver out-of-date pads, so the buffer drops everything and lets the
//! room's wait watchdog handle the failed prime.

/// Total buffered cable frames across all seats before the buffer is dropped.
pub const ROOM_BUFFER_FRAMES: usize = 1024;

/// Per-seat cable frames held while a room is being assembled.
#[derive(Clone, Debug, Default)]
pub struct RoomReplayBuffer {
    seats: Vec<(u8, Vec<Vec<u8>>)>,
}

impl RoomReplayBuffer {
    pub fn new() -> Self {
        RoomReplayBuffer::default()
    }

    /// Drop every buffered frame (the room attached, restarted or ended).
    pub fn clear(&mut self) {
        self.seats.clear();
    }

    /// Total frames currently buffered across all seats.
    pub fn total_frames(&self) -> usize {
        self.seats.iter().map(|(_, frames)| frames.len()).sum()
    }

    /// Whether nothing is buffered.
    pub fn is_empty(&self) -> bool {
        self.seats.is_empty()
    }

    /// Buffer one cable frame for `seat`, preserving arrival order.
    /// Returns `false` when the total cap was already reached: the whole buffer
    /// (including `frame`) was dropped and the caller should warn.
    pub fn push(&mut self, seat: u8, frame: Vec<u8>) -> bool {
        if self.total_frames() >= ROOM_BUFFER_FRAMES {
            self.clear();
            return false;
        }
        if let Some((_, frames)) = self.seats.iter_mut().find(|(s, _)| *s == seat) {
            frames.push(frame);
        } else {
            self.seats.push((seat, vec![frame]));
        }
        true
    }

    /// Take all frames buffered for `seat`, in arrival order; other seats keep
    /// theirs.
    pub fn take(&mut self, seat: u8) -> Vec<Vec<u8>> {
        let at = self.seats.iter().position(|(s, _)| *s == seat);
        at.map_or_else(Vec::new, |at| self.seats.remove(at).1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_kept_per_seat_in_arrival_order() {
        let mut buffer = RoomReplayBuffer::new();
        assert!(buffer.is_empty());
        assert!(buffer.push(2, b"a".to_vec()));
        assert!(buffer.push(1, b"x".to_vec()));
        assert!(buffer.push(2, b"b".to_vec()));
        assert_eq!(buffer.total_frames(), 3);
        // Taking seat 2 removes only its frames, in order.
        assert_eq!(buffer.take(2), vec![b"a".to_vec(), b"b".to_vec()]);
        assert_eq!(buffer.total_frames(), 1);
        assert!(buffer.take(2).is_empty(), "nothing left for that seat");
        assert_eq!(buffer.take(1), vec![b"x".to_vec()]);
        assert!(buffer.is_empty());
    }

    #[test]
    fn the_cap_drops_everything_and_reports_overflow() {
        let mut buffer = RoomReplayBuffer::new();
        assert!(buffer.push(1, b"f".to_vec()));
        assert!(buffer.push(2, b"g".to_vec()));
        // Fill the remaining capacity: every push below the cap is stored.
        for _ in 2..ROOM_BUFFER_FRAMES {
            assert!(buffer.push(1, Vec::new()));
        }
        assert_eq!(buffer.total_frames(), ROOM_BUFFER_FRAMES);
        assert!(!buffer.push(3, b"overflow".to_vec()));
        assert!(buffer.is_empty(), "overflow drops the whole stale window");
        assert!(buffer.take(1).is_empty());
        // The buffer is usable again after the drop.
        assert!(buffer.push(3, b"fresh".to_vec()));
        assert_eq!(buffer.take(3), vec![b"fresh".to_vec()]);
    }

    #[test]
    fn clear_forgets_all_seats() {
        let mut buffer = RoomReplayBuffer::new();
        assert!(buffer.push(1, b"a".to_vec()));
        assert!(buffer.push(2, b"b".to_vec()));
        buffer.clear();
        assert!(buffer.is_empty());
        assert!(buffer.take(1).is_empty());
        assert_eq!(buffer.total_frames(), 0);
    }
}
