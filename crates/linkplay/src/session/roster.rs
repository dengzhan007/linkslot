//! Room broadcast throttles: the device `NAME` and the host `ROSTER`.
//!
//! While a room is being assembled the frontend's session glue writes these
//! packets directly on each seat wire. Sending them only when the value changed
//! avoids flooding every seat page; this module remembers the last values.

use crate::proto::v1::{name_packet, roster_packet, RoomRosterEntry};

/// Remembers the last `NAME` packet and `ROSTER` entries sent on the room wires.
#[derive(Clone, Debug, Default)]
pub struct RoomBroadcasts {
    roster: Option<Vec<RoomRosterEntry>>,
    name: Option<Vec<u8>>,
}

impl RoomBroadcasts {
    pub fn new() -> Self {
        RoomBroadcasts::default()
    }

    /// Forget the last roster (a seat joined/left, or the assembly restarted).
    pub fn reset_roster(&mut self) {
        self.roster = None;
    }

    /// Forget the last device name packet.
    pub fn reset_name(&mut self) {
        self.name = None;
    }

    /// Forget both (a room runtime was torn down).
    pub fn reset(&mut self) {
        self.reset_roster();
        self.reset_name();
    }

    /// The `NAME` packet to send for `device`, or `None` when the same name was
    /// already sent. Marks the packet as sent on `Some`.
    pub fn name_packet(&mut self, device: &str) -> Option<Vec<u8>> {
        let packet = name_packet(device);
        if self.name.as_ref() == Some(&packet) {
            return None;
        }
        self.name = Some(packet.clone());
        Some(packet)
    }

    /// The `ROSTER` packet to send for `entries`, or `None` when the same list
    /// was already sent. Marks it as sent on `Some`.
    pub fn roster_packet(&mut self, entries: Vec<RoomRosterEntry>) -> Option<Vec<u8>> {
        if self.roster.as_ref() == Some(&entries) {
            return None;
        }
        let packet = roster_packet(&entries);
        self.roster = Some(entries);
        Some(packet)
    }
}

/// Build one roster entry from the app's view of a peer seat: display name,
/// the loaded game's name when present, else the loading game name, else empty.
pub fn peer_roster_entry(
    seat: u8,
    ready: bool,
    name: Option<&str>,
    game: Option<&str>,
    loading_game: Option<&str>,
) -> RoomRosterEntry {
    RoomRosterEntry {
        seat,
        ready,
        name: name.unwrap_or_default().to_string(),
        game: game.or(loading_game).unwrap_or_default().to_string(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn entry(seat: u8, ready: bool, name: &str, game: &str) -> RoomRosterEntry {
        RoomRosterEntry {
            seat,
            ready,
            name: name.into(),
            game: game.into(),
        }
    }

    #[test]
    fn a_device_name_is_sent_only_when_it_changes() {
        let mut broadcasts = RoomBroadcasts::new();
        let first = broadcasts.name_packet("LivingRoom").expect("first name");
        assert_eq!(
            crate::proto::v1::decode_name(&first).as_deref(),
            Some("LivingRoom")
        );
        assert!(broadcasts.name_packet("LivingRoom").is_none());
        let renamed = broadcasts.name_packet("Bedroom").expect("renamed");
        assert_eq!(
            crate::proto::v1::decode_name(&renamed).as_deref(),
            Some("Bedroom")
        );
        broadcasts.reset_name();
        assert!(
            broadcasts.name_packet("Bedroom").is_some(),
            "re-sent after reset"
        );
        broadcasts.reset();
        assert!(broadcasts.name_packet("Bedroom").is_some());
    }

    #[test]
    fn a_roster_is_sent_only_when_it_changes() {
        let mut broadcasts = RoomBroadcasts::new();
        let initial = vec![
            entry(1, false, "Alice", "Contra"),
            entry(2, false, "Bob", "Contra"),
        ];
        let packet = broadcasts
            .roster_packet(initial.clone())
            .expect("first roster");
        assert_eq!(
            crate::proto::v1::decode_roster(&packet),
            Some(initial.clone())
        );
        assert!(broadcasts.roster_packet(initial.clone()).is_none());

        // Ready flag or a name change makes the roster new again.
        let mut ready = initial.clone();
        ready[0].ready = true;
        let packet = broadcasts
            .roster_packet(ready.clone())
            .expect("ready change");
        assert_eq!(
            crate::proto::v1::decode_roster(&packet),
            Some(ready.clone())
        );

        let mut renamed = ready.clone();
        renamed[1].name = "Robert".into();
        assert!(broadcasts.roster_packet(renamed.clone()).is_some());

        // A seat leaving changes the roster; the same list again is silent.
        let smaller = vec![renamed[0].clone()];
        assert!(broadcasts.roster_packet(smaller.clone()).is_some());
        assert!(broadcasts.roster_packet(smaller.clone()).is_none());

        broadcasts.reset_roster();
        assert!(
            broadcasts.roster_packet(smaller).is_some(),
            "re-sent after a seat event"
        );
    }

    #[test]
    fn the_name_and_the_roster_are_tracked_independently() {
        let mut broadcasts = RoomBroadcasts::new();
        assert!(broadcasts.name_packet("P1").is_some());
        assert!(broadcasts
            .roster_packet(vec![entry(1, true, "P1", "G")])
            .is_some());
        broadcasts.reset_name();
        assert!(broadcasts.name_packet("P1").is_some());
        assert!(
            broadcasts
                .roster_packet(vec![entry(1, true, "P1", "G")])
                .is_none(),
            "resetting the name must not resend the roster"
        );
    }

    #[test]
    fn peer_roster_entries_fall_back_from_loaded_game_to_loading_name() {
        let loaded = peer_roster_entry(2, true, Some("Bob"), Some("Contra"), Some("Old"));
        assert_eq!(
            loaded,
            RoomRosterEntry {
                seat: 2,
                ready: true,
                name: "Bob".into(),
                game: "Contra".into(),
            }
        );
        let loading = peer_roster_entry(3, false, None, None, Some("Sapphire"));
        assert_eq!(
            loading,
            RoomRosterEntry {
                seat: 3,
                ready: false,
                name: String::new(),
                game: "Sapphire".into(),
            }
        );
        let empty = peer_roster_entry(1, false, Some(""), None, None);
        assert_eq!(empty.name, "");
        assert_eq!(empty.game, "");
        // A loaded game with an empty name still wins over the loading name,
        // matching the frontend's Option::or_else behaviour.
        let blank = peer_roster_entry(1, true, Some("P1"), Some(""), Some("Loading"));
        assert_eq!(blank.game, "");
    }
}
