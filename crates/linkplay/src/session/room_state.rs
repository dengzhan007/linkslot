//! Room-assembly bookkeeping owned by the link session.
//!
//! While a four-pad room is being assembled the session tracks: what game the
//! host last announced into the room, whether a joiner's one-shot READY went
//! out, whether the host sent `ROOM_START` (or a late-join frame is pending),
//! when the host first had a peer to collect (for the 750 ms start grace), when
//! the room summary was last logged, and the last name/ready flag seen per
//! seat (so repeated NAME/READY packets are silent).

use std::time::Instant;

use crate::room::MAX_SEATS;

/// Mutable room-assembly bookkeeping shared by host and joiner paths.
#[derive(Clone, Debug)]
pub struct RoomBook {
    /// The last game identity announced into the room.
    pub announced: Option<([u8; 32], u8)>,
    /// This joiner already sent its one-shot READY on the current wire.
    pub ready_sent: bool,
    /// Host said `ROOM_START` (or a remote start was observed).
    pub remote_start: bool,
    /// Late-join frame announced by the host before SEAT.
    pub join_frame: Option<u64>,
    /// Host is holding the join for its A/B confirmation.
    pub join_pending: bool,
    /// When the host first had a connected peer to collect round.
    pub join_at: Option<Instant>,
    /// Last time the 4-player room summary was logged (rate limit).
    pub status_at: Option<Instant>,
    /// Last name seen per seat (`None` = never heard).
    pub seen_name: Vec<Option<String>>,
    /// Last ready flag seen per seat.
    pub seen_ready: Vec<bool>,
}

impl Default for RoomBook {
    fn default() -> Self {
        RoomBook::new()
    }
}

impl RoomBook {
    pub fn new() -> Self {
        RoomBook {
            announced: None,
            ready_sent: false,
            remote_start: false,
            join_frame: None,
            join_pending: false,
            join_at: None,
            status_at: None,
            seen_name: vec![None; MAX_SEATS as usize],
            seen_ready: vec![false; MAX_SEATS as usize],
        }
    }

    /// Record the name seen for `seat`. Returns `true` when it changed (first
    /// name or a rename) — the only time the session logs/acts on it.
    pub fn note_name(&mut self, seat: u8, name: &str) -> bool {
        let slot = seat as usize;
        let changed = self.seen_name.get(slot).and_then(|v| v.as_deref()) != Some(name);
        if changed {
            if let Some(entry) = self.seen_name.get_mut(slot) {
                *entry = Some(name.to_string());
            }
        }
        changed
    }

    /// Record the ready flag seen for `seat`. Returns `true` when it changed.
    pub fn note_ready(&mut self, seat: u8, ready: bool) -> bool {
        let slot = seat as usize;
        let changed = self.seen_ready.get(slot).copied() != Some(ready);
        if changed {
            if let Some(entry) = self.seen_ready.get_mut(slot) {
                *entry = ready;
            }
        }
        changed
    }

    /// The room runtime stopped: forget every seat's seen name and ready flag.
    pub fn reset_seen(&mut self) {
        for name in self.seen_name.iter_mut() {
            *name = None;
        }
        for ready in self.seen_ready.iter_mut() {
            *ready = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_room_book_is_empty_with_one_slot_per_seat() {
        let book = RoomBook::new();
        assert!(book.announced.is_none());
        assert!(!book.ready_sent && !book.remote_start);
        assert!(book.join_frame.is_none() && !book.join_pending);
        assert!(book.join_at.is_none() && book.status_at.is_none());
        assert_eq!(book.seen_name.len(), MAX_SEATS as usize);
        assert_eq!(book.seen_ready.len(), MAX_SEATS as usize);
        assert!(book.seen_name.iter().all(Option::is_none));
        assert!(book.seen_ready.iter().all(|ready| !*ready));
    }

    #[test]
    fn repeated_names_and_ready_flags_are_silent_but_changes_are_reported() {
        let mut book = RoomBook::new();
        // First name from seat 2 is a change; the repeat is not.
        assert!(book.note_name(2, "Alice"));
        assert!(!book.note_name(2, "Alice"));
        // Rename is a change again.
        assert!(book.note_name(2, "Alicia"));
        assert!(!book.note_name(2, "Alicia"));
        // Other seats are tracked independently.
        assert!(book.note_name(1, "Alice"));
        assert!(book.note_ready(2, true));
        assert!(!book.note_ready(2, true));
        assert!(book.note_ready(2, false));
        assert!(book.note_ready(1, true));
        // A seat starts as not-ready, so a false READY is silent; flipping to
        // true is the change the host acts on (and back again).
        assert!(!book.note_ready(3, false));
        assert!(book.note_ready(3, true));
        assert!(!book.note_ready(3, true));
        assert!(book.note_ready(3, false));
    }

    #[test]
    fn reset_seen_forgets_names_and_readiness_for_every_seat() {
        let mut book = RoomBook::new();
        assert!(book.note_name(1, "Alice"));
        assert!(book.note_ready(1, true));
        assert!(book.note_name(4, "Dan"));
        assert!(book.note_ready(4, true));
        book.reset_seen();
        assert!(book.seen_name.iter().all(Option::is_none));
        assert!(book.seen_ready.iter().all(|ready| !*ready));
        // The next packet of the same values is treated as new again.
        assert!(book.note_name(1, "Alice"));
        assert!(book.note_ready(1, true));
        // Other bookkeeping is untouched by reset_seen.
        book.remote_start = true;
        book.join_at = Some(Instant::now());
        book.reset_seen();
        assert!(book.remote_start);
        assert!(book.join_at.is_some());
    }

    #[test]
    fn an_out_of_range_seat_never_panics_and_reports_changes() {
        let mut book = RoomBook::new();
        assert!(book.note_name(9, "Ghost"));
        assert!(book.note_name(9, "Ghost"));
        assert!(book.note_ready(9, true));
        assert!(book.note_ready(9, true));
        assert_eq!(book.seen_name.len(), MAX_SEATS as usize);
    }
}
