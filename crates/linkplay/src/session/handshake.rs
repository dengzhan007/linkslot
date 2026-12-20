//! Handshake frame scanning for the session window.
//!
//! A freshly accepted peer's first frames are scanned for its mode announcement
//! (`LINK_MODE` from a joiner-facing host, `LINK_JOIN` from a host-facing
//! joiner). Frames that precede the announcement are kept in order so the later
//! replay (the pair cable or the room) still sees them.

use std::time::Instant;

use crate::proto::v1::*;
use crate::transport::Channel;

/// A just-connected joiner's socket waiting for the host's `LINK_MODE`.
///
/// The session keeps the wire and any frames that arrived before the mode
/// announcement (`first`, replayed in order) until the announcement is read.
pub struct PendingMode {
    pub client_id: u16,
    pub transport: Box<dyn Channel>,
    pub first: Vec<Vec<u8>>,
    pub since: Instant,
}

impl PendingMode {
    pub fn new(client_id: u16, transport: Box<dyn Channel>, since: Instant) -> Self {
        PendingMode {
            client_id,
            transport,
            first: Vec::new(),
            since,
        }
    }
}

/// A room-mode socket (host announced `LINK_MODE` room) waiting for the host's
/// `SEAT` assignment; `first` holds frames that preceded the SEAT.
pub struct PendingSeat {
    pub transport: Box<dyn Channel>,
    pub first: Vec<Vec<u8>>,
    pub since: Instant,
}

impl PendingSeat {
    pub fn new(transport: Box<dyn Channel>, first: Vec<Vec<u8>>, since: Instant) -> Self {
        PendingSeat {
            transport,
            first,
            since,
        }
    }
}

/// A host-side accepted socket waiting for the joiner's `LINK_JOIN` before it
/// enters the pair cable (`seat == None`) or a room seat.
pub struct PendingJoin {
    pub seat: Option<u8>,
    pub client_id: u16,
    pub transport: Box<dyn Channel>,
    pub first: Vec<Vec<u8>>,
    pub since: Instant,
}

impl PendingJoin {
    pub fn new(
        seat: Option<u8>,
        client_id: u16,
        transport: Box<dyn Channel>,
        since: Instant,
    ) -> Self {
        PendingJoin {
            seat,
            client_id,
            transport,
            first: Vec::new(),
            since,
        }
    }
}

/// How many frames one poll reads before yielding to the rest of the session.
pub const HANDSHAKE_SCAN_BUDGET: usize = 8;

/// First meaningful frame on a joiner's fresh socket: either the host's mode
/// announcement or an explicit rejection sent before any `LINK_MODE`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkOpening {
    Mode((u8, LinkMode, u8, Option<GameStart>)),
    Rejected(u8),
}

/// Read up to `*budget` frames from `wire` looking for the host's `LINK_MODE`
/// or an early `ROOM_REJECT`. Frames before it are appended to `first`.
pub fn scan_link_opening(
    wire: &mut dyn Channel,
    first: &mut Vec<Vec<u8>>,
    budget: &mut usize,
) -> Option<LinkOpening> {
    while *budget > 0 {
        match wire.try_recv() {
            Some(frame) => {
                *budget -= 1;
                if let Some(reason) = decode_room_reject(&frame) {
                    return Some(LinkOpening::Rejected(reason));
                }
                if let Some(decoded) = decode_link_mode_game(&frame) {
                    return Some(LinkOpening::Mode(decoded));
                }
                first.push(frame);
            }
            None => break,
        }
    }
    None
}

/// Read up to `*budget` frames from `wire` looking for the peer's `LINK_MODE`
/// (with its optional `GAME_START` tail). Frames before the announcement are
/// appended to `first`. Returns `(version, mode, capacity, peer_game)`.
pub fn scan_link_mode(
    wire: &mut dyn Channel,
    first: &mut Vec<Vec<u8>>,
    budget: &mut usize,
) -> Option<(u8, LinkMode, u8, Option<GameStart>)> {
    match scan_link_opening(wire, first, budget)? {
        LinkOpening::Mode(decoded) => Some(decoded),
        LinkOpening::Rejected(reason) => {
            first.push(room_reject_packet(reason).to_vec());
            None
        }
    }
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

/// Judgement of a decoded `LINK_MODE` announcement against local state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModeDecision {
    /// The peer speaks another wire revision: refuse as incompatible.
    VersionMismatch,
    /// Pair-mode offer from a cable link, but the games disagree.
    GameMismatch,
    /// Same cart, different emulation core on a cable link.
    CoreMismatch,
    /// Host offers a pair cable.
    Pair,
    /// Host offers a four-pad room with `capacity` seats.
    Room { capacity: u8 },
    /// Room offer that this machine/game cannot join.
    RoomUnsupported { capacity: u8 },
}

/// Judge the host's `LINK_MODE` (joiner side). `cable_link` is whether this
/// side runs the lockstep cable for its game, `own` its current game identity
/// and `four_pad_capable` whether it could join a four-pad room at all.
pub fn decide_mode(
    decoded: (u8, LinkMode, u8, Option<GameStart>),
    cable_link: bool,
    own: Option<&GameStart>,
    four_pad_capable: bool,
) -> ModeDecision {
    let (version, mode, capacity, peer_game) = decoded;
    if version != LINK_PROTOCOL_VERSION {
        return ModeDecision::VersionMismatch;
    }
    match mode {
        LinkMode::Pair => {
            // The handshake carries the host's cart: refuse a different game
            // before this socket becomes a cable, not after its 1 MB state has
            // overwritten this game's save.
            if cable_link {
                if let (Some(own), Some(peer)) = (own, peer_game.as_ref()) {
                    if !own.agrees(peer) {
                        return if super::follow::same_cart_other_core(own, peer) {
                            ModeDecision::CoreMismatch
                        } else {
                            ModeDecision::GameMismatch
                        };
                    }
                }
            }
            ModeDecision::Pair
        }
        LinkMode::Room => {
            if capacity < 4 || !four_pad_capable {
                ModeDecision::RoomUnsupported { capacity }
            } else {
                ModeDecision::Room { capacity }
            }
        }
    }
}

/// Judgement of a joiner's `LINK_JOIN` announcement (host side).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinDecision {
    /// The joiner speaks another wire revision.
    VersionMismatch,
    /// Pair-mode joiner running a different game on a cable link.
    GameMismatch,
    /// Pair-mode joiner on the same cart but a different core.
    CoreMismatch,
    /// The joining seat did not announce four-pad capability.
    NotFourPad { seat: u8 },
    /// Verified room seat.
    Seat { seat: u8 },
    /// Verified pair joiner.
    Pair,
}

/// Judge the joiner's `LINK_JOIN`: version first, then (for a pair joiner on a
/// cable link) whether its game agrees with ours, then seat capability flags.
pub fn decide_join(
    decoded: (u8, u8, Option<GameStart>),
    seat: Option<u8>,
    cable_link: bool,
    own: Option<&GameStart>,
) -> JoinDecision {
    let (version, flags, peer_game) = decoded;
    if version != LINK_PROTOCOL_VERSION {
        return JoinDecision::VersionMismatch;
    }
    if seat.is_none() && cable_link {
        if let (Some(own), Some(peer)) = (own, peer_game.as_ref()) {
            if !own.agrees(peer) {
                return if super::follow::same_cart_other_core(own, peer) {
                    JoinDecision::CoreMismatch
                } else {
                    JoinDecision::GameMismatch
                };
            }
        }
    }
    match seat {
        Some(seat) => {
            if flags & LINK_JOIN_FOUR_PAD == 0 {
                JoinDecision::NotFourPad { seat }
            } else {
                JoinDecision::Seat { seat }
            }
        }
        None => JoinDecision::Pair,
    }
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
    fn pending_socket_holders_keep_the_wire_and_early_frames() {
        use crate::transport::loopback::LoopbackLink;
        let now = Instant::now();
        let mut mode = PendingMode::new(17, Box::new(LoopbackLink::default()), now);
        assert_eq!(mode.client_id, 17);
        assert!(mode.first.is_empty());
        assert_eq!(mode.since, now);
        // A frame can be buffered for replay on the pending mode.
        mode.first.push(b"early".to_vec());
        assert_eq!(mode.first.len(), 1);

        let mut seat = PendingSeat::new(
            Box::new(LoopbackLink::default()),
            vec![b"a".to_vec(), b"b".to_vec()],
            now,
        );
        assert_eq!(seat.first.len(), 2);
        // The held wire is usable for the SEAT wait.
        let mut budget = 8;
        assert!(
            crate::session::room_wire::scan_seat(seat.transport.as_mut(), &mut budget).is_empty()
        );
        seat.first.clear();

        let join = PendingJoin::new(Some(2), 5, Box::new(LoopbackLink::default()), now);
        assert_eq!(join.seat, Some(2));
        assert_eq!(join.client_id, 5);
        assert!(join.first.is_empty());
        let pair_join = PendingJoin::new(None, 9, Box::new(LoopbackLink::default()), now);
        assert_eq!(pair_join.seat, None);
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

    fn contra() -> GameStart {
        GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        }
    }

    fn other_game() -> GameStart {
        GameStart {
            rom: [8; 32],
            ..contra()
        }
    }

    #[test]
    fn mode_decision_checks_version_then_cable_pair_identity_then_room_fit() {
        let own = contra();
        // Version mismatch wins over everything.
        assert_eq!(
            decide_mode(
                (3, LinkMode::Pair, 2, Some(contra())),
                true,
                Some(&own),
                true
            ),
            ModeDecision::VersionMismatch
        );
        // Pair offer: same game is accepted, another game is refused on a cable.
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Pair, 2, Some(contra())),
                true,
                Some(&own),
                true
            ),
            ModeDecision::Pair
        );
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Pair, 2, Some(other_game())),
                true,
                Some(&own),
                true
            ),
            ModeDecision::GameMismatch
        );
        // Without a cable link (netpacket) the game identity is not judged here.
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Pair, 2, Some(other_game())),
                false,
                Some(&own),
                false
            ),
            ModeDecision::Pair
        );
        // Missing identities never trigger the mismatch refusal.
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Pair, 2, None),
                true,
                Some(&own),
                true
            ),
            ModeDecision::Pair
        );
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Pair, 2, Some(other_game())),
                true,
                None,
                true
            ),
            ModeDecision::Pair
        );
        // Room offers need four seats and a four-pad-capable local game.
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Room, 4, None),
                false,
                None,
                true
            ),
            ModeDecision::Room { capacity: 4 }
        );
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Room, 3, None),
                false,
                None,
                true
            ),
            ModeDecision::RoomUnsupported { capacity: 3 }
        );
        assert_eq!(
            decide_mode(
                (LINK_PROTOCOL_VERSION, LinkMode::Room, 4, None),
                false,
                None,
                false
            ),
            ModeDecision::RoomUnsupported { capacity: 4 }
        );
    }

    #[test]
    fn join_decision_checks_version_game_then_seat_flags() {
        let own = contra();
        let ok = (LINK_PROTOCOL_VERSION, 0u8, Some(other_game()));
        // Version mismatch.
        assert_eq!(
            decide_join((3, 1, Some(contra())), None, true, Some(&own)),
            JoinDecision::VersionMismatch
        );
        // Pair joiner with a different game on a cable & a matching one.
        assert_eq!(
            decide_join(ok.clone(), None, true, Some(&own)),
            JoinDecision::GameMismatch
        );
        assert_eq!(
            decide_join(
                (LINK_PROTOCOL_VERSION, 0, Some(contra())),
                None,
                true,
                Some(&own)
            ),
            JoinDecision::Pair
        );
        // Netpacket pair joiners or missing identities pass the pair gate.
        assert_eq!(
            decide_join(ok.clone(), None, false, Some(&own)),
            JoinDecision::Pair
        );
        assert_eq!(
            decide_join((LINK_PROTOCOL_VERSION, 0, None), None, true, Some(&own)),
            JoinDecision::Pair
        );
        // Seats require the four-pad flag; the game identity is not judged.
        assert_eq!(
            decide_join(
                (LINK_PROTOCOL_VERSION, 0, Some(other_game())),
                Some(2),
                true,
                Some(&own)
            ),
            JoinDecision::NotFourPad { seat: 2 }
        );
        assert_eq!(
            decide_join(
                (
                    LINK_PROTOCOL_VERSION,
                    LINK_JOIN_FOUR_PAD,
                    Some(other_game())
                ),
                Some(3),
                true,
                Some(&own)
            ),
            JoinDecision::Seat { seat: 3 }
        );
    }

    #[test]
    fn same_cart_on_another_core_is_a_core_mismatch_not_a_game_mismatch() {
        let own = contra();
        let other_core = GameStart {
            core: own.core + 1,
            ..contra()
        };
        assert_eq!(
            decide_mode(
                (
                    LINK_PROTOCOL_VERSION,
                    LinkMode::Pair,
                    2,
                    Some(other_core.clone())
                ),
                true,
                Some(&own),
                true
            ),
            ModeDecision::CoreMismatch
        );
        assert_eq!(
            decide_join(
                (LINK_PROTOCOL_VERSION, 0, Some(other_core.clone())),
                None,
                true,
                Some(&own)
            ),
            JoinDecision::CoreMismatch
        );
        // A different ROM is still a game mismatch, not a core mismatch.
        assert_eq!(
            decide_mode(
                (
                    LINK_PROTOCOL_VERSION,
                    LinkMode::Pair,
                    2,
                    Some(other_game())
                ),
                true,
                Some(&own),
                true
            ),
            ModeDecision::GameMismatch
        );
        assert_eq!(
            decide_join(
                (LINK_PROTOCOL_VERSION, 0, Some(other_game())),
                None,
                true,
                Some(&own)
            ),
            JoinDecision::GameMismatch
        );
    }

    #[test]
    fn an_early_room_reject_is_read_before_a_mode_announcement() {
        use crate::proto::v1::ROOM_REJECT_FULL;
        let mut wire = LoopbackLink::default();
        wire.send(0, &room_reject_packet(ROOM_REJECT_FULL));
        let mut first = Vec::new();
        let mut budget = 8;
        assert_eq!(
            scan_link_opening(&mut wire, &mut first, &mut budget),
            Some(LinkOpening::Rejected(ROOM_REJECT_FULL))
        );
        assert!(first.is_empty());

        // The old scanner keeps rejecting frames in `first` for replay.
        let mut wire = LoopbackLink::default();
        wire.send(0, &room_reject_packet(ROOM_REJECT_FULL));
        let mut first = Vec::new();
        let mut budget = 8;
        assert_eq!(scan_link_mode(&mut wire, &mut first, &mut budget), None);
        assert_eq!(first, vec![room_reject_packet(ROOM_REJECT_FULL).to_vec()]);
    }
}
