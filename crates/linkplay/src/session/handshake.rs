//! Handshake frame scanning for the session window.
//!
//! A freshly accepted peer's first frames are scanned for its mode announcement
//! (`LINK_MODE` from a joiner-facing host, `LINK_JOIN` from a host-facing
//! joiner). Frames that precede the announcement are kept in order so the later
//! replay (the pair cable or the room) still sees them.

use crate::proto::v1::*;
use crate::transport::Channel;

/// How many frames one poll reads before yielding to the rest of the session.
pub const HANDSHAKE_SCAN_BUDGET: usize = 8;

/// Read up to `*budget` frames from `wire` looking for the peer's `LINK_MODE`
/// (with its optional `GAME_START` tail). Frames before the announcement are
/// appended to `first`. Returns `(version, mode, capacity, peer_game)`.
pub fn scan_link_mode(
    wire: &mut dyn Channel,
    first: &mut Vec<Vec<u8>>,
    budget: &mut usize,
) -> Option<(u8, LinkMode, u8, Option<GameStart>)> {
    while *budget > 0 {
        match wire.try_recv() {
            Some(frame) => {
                *budget -= 1;
                if let Some(decoded) = decode_link_mode_game(&frame) {
                    return Some(decoded);
                }
                first.push(frame);
            }
            None => break,
        }
    }
    None
}

/// Read up to `*budget` frames from `wire` looking for the joiner's `LINK_JOIN`
/// (with its optional `GAME_START` tail). Returns `(version, flags, peer_game)`.
pub fn scan_link_join(
    wire: &mut dyn Channel,
    first: &mut Vec<Vec<u8>>,
    budget: &mut usize,
) -> Option<(u8, u8, Option<GameStart>)> {
    while *budget > 0 {
        match wire.try_recv() {
            Some(frame) => {
                *budget -= 1;
                if let Some(decoded) = decode_link_join_game(&frame) {
                    return Some(decoded);
                }
                first.push(frame);
            }
            None => break,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::loopback::LoopbackLink;

    fn game() -> GameStart {
        GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        }
    }

    #[test]
    fn mode_scan_buffers_preceding_frames_and_decodes_the_tail() {
        let mut wire = LoopbackLink::default();
        let hello = Hello {
            version: HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [0; 32],
            device: [0; HELLO_DEVICE],
        };
        wire.send(0, &hello_packet(hello));
        wire.send(0, b"early");
        wire.send(0, &link_mode_packet_with_game(LinkMode::Pair, 2, &game()));
        wire.send(0, b"after");
        let mut first = Vec::new();
        let mut budget = HANDSHAKE_SCAN_BUDGET;
        let decoded = scan_link_mode(&mut wire, &mut first, &mut budget);
        assert_eq!(
            decoded,
            Some((LINK_PROTOCOL_VERSION, LinkMode::Pair, 2, Some(game())))
        );
        assert_eq!(
            first.len(),
            2,
            "frames before the announcement are replayed"
        );
        assert_eq!(first[0].first(), Some(&KIND_HELLO));
        assert_eq!(first[1], b"early");
        assert_eq!(budget, HANDSHAKE_SCAN_BUDGET - 3);
        // Frames after the announcement stay on the wire for the next reader.
        assert_eq!(wire.try_recv().as_deref(), Some(&b"after"[..]));
    }

    #[test]
    fn a_wrong_version_or_missing_tail_is_returned_verbatim_for_the_caller_to_judge() {
        let mut wire = LoopbackLink::default();
        wire.send(0, &[KIND_LINK_MODE, 9, 0, 2]);
        let mut first = Vec::new();
        let mut budget = 8;
        assert_eq!(
            scan_link_mode(&mut wire, &mut first, &mut budget),
            Some((9, LinkMode::Pair, 2, None))
        );
        assert!(first.is_empty());

        let mut wire = LoopbackLink::default();
        wire.send(0, b"plain");
        let mut first = Vec::new();
        let mut budget = 8;
        assert_eq!(scan_link_mode(&mut wire, &mut first, &mut budget), None);
        assert_eq!(first, vec![b"plain".to_vec()]);
    }

    #[test]
    fn a_scan_stops_when_the_budget_runs_out_and_resumes_later() {
        let mut wire = LoopbackLink::default();
        for i in 0..5 {
            wire.send(0, &[KIND_HELLO, i]);
        }
        wire.send(0, &link_mode_packet(LinkMode::Room, 4));
        let mut first = Vec::new();
        let mut budget = 3;
        assert_eq!(scan_link_mode(&mut wire, &mut first, &mut budget), None);
        assert_eq!(budget, 0);
        assert_eq!(first.len(), 3);
        let mut budget = 8;
        assert_eq!(
            scan_link_mode(&mut wire, &mut first, &mut budget),
            Some((LINK_PROTOCOL_VERSION, LinkMode::Room, 4, None))
        );
        assert_eq!(first.len(), 5);
    }

    #[test]
    fn join_scan_decodes_flags_and_the_optional_game() {
        let mut wire = LoopbackLink::default();
        wire.send(0, b"before");
        wire.send(0, &link_join_packet_with_game(true, &game()));
        let mut first = Vec::new();
        let mut budget = 8;
        assert_eq!(
            scan_link_join(&mut wire, &mut first, &mut budget),
            Some((LINK_PROTOCOL_VERSION, LINK_JOIN_FOUR_PAD, Some(game())))
        );
        assert_eq!(first, vec![b"before".to_vec()]);

        let mut wire = LoopbackLink::default();
        wire.send(0, &link_join_packet(false));
        let mut first = Vec::new();
        let mut budget = 8;
        assert_eq!(
            scan_link_join(&mut wire, &mut first, &mut budget),
            Some((LINK_PROTOCOL_VERSION, 0, None))
        );
    }
}
