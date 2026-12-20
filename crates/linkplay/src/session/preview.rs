//! Still-picture preview seats.
//!
//! While the four-pad room page is still open, the host can send each newly
//! joined seat its current picture (`ROOM_PREVIEW`). Each seat only needs the
//! preview once per assembly; this tracks who already received it.

use std::collections::HashSet;

/// Seats that already received the host's preview state.
#[derive(Clone, Debug, Default)]
pub struct PreviewSeats {
    sent: HashSet<u8>,
}

impl PreviewSeats {
    pub fn new() -> Self {
        PreviewSeats::default()
    }

    /// The room restarted/ended: every seat needs the preview again.
    pub fn reset(&mut self) {
        self.sent.clear();
    }

    /// Whether `seat` already received the preview.
    pub fn contains(&self, seat: u8) -> bool {
        self.sent.contains(&seat)
    }

    /// Record that `seat` received the preview.
    pub fn mark_sent(&mut self, seat: u8) {
        self.sent.insert(seat);
    }

    /// How many seats received the preview.
    pub fn sent_count(&self) -> usize {
        self.sent.len()
    }

    /// Whether any of the given connected seats still needs the preview.
    pub fn any_unsent(&self, seats: impl IntoIterator<Item = u8>) -> bool {
        seats.into_iter().any(|seat| !self.sent.contains(&seat))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_connected_seat_needs_the_preview_once() {
        let mut sent = PreviewSeats::new();
        assert_eq!(sent.sent_count(), 0);
        assert!(sent.any_unsent([1, 2, 3]));
        sent.mark_sent(1);
        sent.mark_sent(1);
        assert_eq!(sent.sent_count(), 1, "marking twice does not duplicate");
        assert!(sent.contains(1));
        assert!(!sent.contains(2));
        assert!(sent.any_unsent([1, 2, 3]));
        sent.mark_sent(2);
        sent.mark_sent(3);
        assert!(!sent.any_unsent([1, 2, 3]));
        // A seat that joined later still needs it.
        assert!(sent.any_unsent([1, 2, 3, 4]));
        // No connected seats: nothing to request.
        assert!(!sent.any_unsent(Vec::new()));
        sent.reset();
        assert_eq!(sent.sent_count(), 0);
        assert!(sent.any_unsent([1, 2, 3]));
    }
}
