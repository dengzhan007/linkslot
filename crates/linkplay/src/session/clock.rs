//! Host clock sharing in the session window.
//!
//! The host shares its wall clock once per socket: the joiner applies the
//! offset so timestamps and clocks agree. `ClockShare` tracks whether the
//! current socket already carried a `TIME_SYNC` packet.

use crate::proto::v1::time_sync_packet;

/// Once-per-socket `TIME_SYNC` gate for the session window.
#[derive(Clone, Debug, Default)]
pub struct ClockShare {
    sent: bool,
}

impl ClockShare {
    pub fn new() -> Self {
        ClockShare::default()
    }

    /// A fresh socket / session window: the clock may be shared once again.
    pub fn reset(&mut self) {
        self.sent = false;
    }

    /// Whether this host still owes the peer its clock on this socket.
    /// Only the host (client id 0) shares; the joiner only applies.
    pub fn due(&self, is_host: bool) -> bool {
        is_host && !self.sent
    }

    /// Build the `TIME_SYNC` packet and mark the clock as shared.
    pub fn packet(&mut self, utc: i64, offset_min: i16) -> [u8; 11] {
        self.sent = true;
        time_sync_packet(utc, offset_min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::v1::decode_time_sync;

    #[test]
    fn only_the_host_shares_its_clock_and_only_once_per_socket() {
        let mut share = ClockShare::new();
        assert!(!share.due(false), "the joiner only applies the clock");
        assert!(share.due(true));
        let packet = share.packet(1_700_000_000, 480);
        assert_eq!(decode_time_sync(&packet), Some((1_700_000_000, 480)));
        assert!(!share.due(true), "already shared on this socket");
        assert!(!share.due(false));
        // A new socket starts over.
        share.reset();
        assert!(share.due(true));
    }

    #[test]
    fn a_west_of_utc_clock_round_trips_through_the_packet() {
        let mut share = ClockShare::new();
        let packet = share.packet(-12345, -300);
        assert_eq!(decode_time_sync(&packet), Some((-12345, -300)));
        assert!(!share.due(true));
    }
}
