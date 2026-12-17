use std::collections::BTreeMap;

use slot_retro::ButtonMask;

pub use linkplay::proto::v1::{
    decode_game_start, decode_hello, decode_link_join, decode_link_join_game, decode_link_mode,
    decode_link_mode_game, decode_name, decode_refuse, decode_room_frame, decode_room_preview,
    decode_room_ready, decode_room_reject, decode_roster, decode_seat, decode_seat_lost,
    decode_sig, decode_single_payload, decode_time_sync, game_end_packet, game_start_packet,
    hello_packet, is_control, is_name, is_pads, is_ping, is_pong, is_resync, is_room_end,
    is_room_leave, is_room_pending, is_room_start, is_roster, is_sig, is_state_frame,
    link_join_packet, link_join_packet_with_game, link_mode_packet, link_mode_packet_with_game,
    name_packet, ping_packet, pong_packet, ready_packet, refuse_packet, resync_packet,
    room_end_packet, room_frame_packet, room_leave_packet, room_pending_packet,
    room_preview_packet, room_ready_packet, room_reject_packet, room_start_packet, roster_packet,
    seat_lost_packet, seat_packet, sig_packet, single_payload, state_checksum, state_packets,
    time_sync_packet, FollowRefusal, GameStart, Hello, LinkMode, RoomRosterEntry, DELAY,
    GAME_NAME_MAX, HELLO_DEVICE, HELLO_LEN, HELLO_VERSION, KIND_GAME_END, KIND_GAME_REFUSE,
    KIND_GAME_START, KIND_HELLO, KIND_LINK_JOIN, KIND_LINK_MODE, KIND_MASK, KIND_NAME, KIND_PADS,
    KIND_PING, KIND_PONG, KIND_READY, KIND_RESYNC, KIND_ROOM_END, KIND_ROOM_FRAME, KIND_ROOM_LEAVE,
    KIND_ROOM_PENDING, KIND_ROOM_PREVIEW, KIND_ROOM_READY, KIND_ROOM_REJECT, KIND_ROOM_START,
    KIND_ROSTER, KIND_SEAT, KIND_SEAT_LOST, KIND_SIG, KIND_STATE, KIND_STATE_END, KIND_TIME_SYNC,
    LINK_JOIN_FOUR_PAD, LINK_JOIN_LEN, LINK_MODE_LEN, LINK_PROTOCOL_VERSION, NAME_MAX, PACKET,
    PADS_LEN, QUIET_FRAMES, RESYNC_AFTER, ROOM_FRAME_LEN, ROOM_REJECT_BUSY, ROOM_REJECT_CLOSED,
    ROOM_REJECT_DENIED, ROOM_REJECT_FULL, ROOM_REJECT_LEN, ROOM_REJECT_TIMEOUT, ROSTER_NAME_MAX,
    SIG_LEN, STATE_CHUNK,
};

// ---------------------------------------------------------------------------
// ButtonMask adapters
//
// LinkPlay speaks raw u16 masks; the frontend's input type is
// `slot_retro::ButtonMask`. These four wrappers keep the previous cable API
// and behaviour byte-for-byte identical.
// ---------------------------------------------------------------------------

pub fn encode(frame: u64, mask: ButtonMask) -> [u8; PACKET] {
    linkplay::proto::v1::encode(frame, mask.0)
}

pub fn decode(buf: &[u8]) -> Option<(u64, ButtonMask)> {
    linkplay::proto::v1::decode(buf).map(|(frame, mask)| (frame, ButtonMask(mask)))
}

pub fn pads_packet(frame: u64, pads: [ButtonMask; 4]) -> [u8; PADS_LEN] {
    linkplay::proto::v1::pads_packet(frame, pads.map(|pad| pad.0))
}

pub fn decode_pads(buf: &[u8]) -> Option<(u64, [ButtonMask; 4])> {
    linkplay::proto::v1::decode_pads(buf).map(|(frame, pads)| (frame, pads.map(ButtonMask)))
}

/// How the two ends of a cable link are shaped.
///
/// The Advance's link mode runs **two** GBAs inside one core and serializes
/// them as a pair, so its save states are wrapped per player and the two ends
/// have to agree on the BIOS. A Famicom, Super Famicom or Mega Drive is
/// **one** machine with two pads: its state is the whole truth, nothing is
/// paired, and the identity of the game is the only thing worth comparing.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Pairing {
    /// mGBA's two-GBA link: paired states, BIOS check on the joiner.
    PairedGba,
    /// One machine, two pads (FC/SFC/MD): state plus SRAM, gated on a hello.
    SingleMachine(Hello),
}

pub struct Cable {
    player: u8,
    pairing: Pairing,
    frame: u64,
    local: BTreeMap<u64, ButtonMask>,
    remote: BTreeMap<u64, ButtonMask>,
    stalled: u32,
    primed: bool,
    incoming: Vec<u8>,
    complete: bool,
    peer_ready: bool,
    peer_hello: Option<Hello>,
    /// This cable has already asked for one re-arm.
    resync_sent: bool,
    /// The host state packets, kept so a lost chunk can be sent again.
    state_out: Vec<Vec<u8>>,
    /// State bytes this cable has accepted.  The session reads it to tell a slow
    /// hand-over (keep the pair paused) from a dead one (give up).
    state_in: u64,
    /// Every frame this cable has accepted, for the hand-over timeout log: it
    /// tells "no state arrived" from "nothing at all arrived".
    frames_in: u64,
}

impl Cable {
    pub fn new(player: u8, pairing: Pairing) -> Self {
        Self::new_at_frame(player, pairing, 0)
    }

    /// A cable whose first stepped frame is `frame`.  A late-joining room seat
    /// must start at the host's current frame, not at zero.
    pub(crate) fn new_at_frame(player: u8, pairing: Pairing, frame: u64) -> Self {
        let idle = ButtonMask::default();
        let seed: BTreeMap<u64, ButtonMask> =
            (frame..frame + DELAY as u64).map(|f| (f, idle)).collect();
        Cable {
            player,
            pairing,
            frame,
            local: seed.clone(),
            remote: seed,
            stalled: 0,
            primed: player == 0,
            incoming: Vec::new(),
            complete: false,
            peer_ready: player != 0,
            peer_hello: None,
            resync_sent: false,
            state_out: Vec::new(),
            state_in: 0,
            frames_in: 0,
        }
    }

    pub fn pairing(&self) -> Pairing {
        self.pairing
    }

    /// What the other end said it was, once its hello has landed.
    pub fn peer_hello(&self) -> Option<Hello> {
        self.peer_hello
    }

    /// Whether frames may be stepped at all.
    ///
    /// A Famicom/Super Famicom/Mega Drive pair waits for the other end to say
    /// it is the same game: the seeded idle frames are enough for `ready()` to
    /// answer for the first `DELAY` frames, and running them against a cart
    /// that turns out to be a different game is exactly the thing the hello
    /// exists to prevent.
    /// The mGBA pair has no such gate — its BIOS check happens on the state.
    pub fn may_run(&self) -> bool {
        match self.pairing {
            Pairing::PairedGba => true,
            Pairing::SingleMachine(mine) => self.peer_hello.is_some_and(|peer| mine.agrees(&peer)),
        }
    }

    /// Keep the state packets the host sent, so they can be repeated when the
    /// peer never reports READY (a lost chunk leaves it stuck at frame 0).
    pub fn remember_state(&mut self, packets: Vec<Vec<u8>>) {
        self.state_out = packets;
    }

    pub fn state_packets_to_resend(&self) -> &[Vec<u8>] {
        &self.state_out
    }

    pub fn primed(&self) -> bool {
        self.primed
    }

    /// State bytes this cable has accepted so far.
    pub fn state_bytes_in(&self) -> u64 {
        self.state_in
    }

    /// Frames this cable has accepted so far (any kind).
    pub fn frames_in(&self) -> u64 {
        self.frames_in
    }

    pub fn armed(&self) -> bool {
        self.primed && self.peer_ready
    }

    pub fn peer_ready(&self) -> bool {
        self.peer_ready
    }

    pub fn take_state(&mut self) -> Option<Vec<u8>> {
        if !self.complete {
            return None;
        }
        self.complete = false;
        Some(std::mem::take(&mut self.incoming))
    }

    pub fn prime(&mut self) {
        self.primed = true;
    }

    /// One re-arm request per cable. A fresh `Cable` resets this, so a peer
    /// that ignores the request falls back to the quiet timeout instead of
    /// being asked on every stalled frame.
    pub fn request_resync(&mut self) -> bool {
        if self.resync_sent {
            return false;
        }
        self.resync_sent = true;
        true
    }

    pub fn player(&self) -> u8 {
        self.player
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub fn stalled(&self) -> u32 {
        self.stalled
    }

    /// A mask we still hold for `frame`, for resending to a peer that is a
    /// little behind: the seeded delay window is the only slack a lockstep
    /// pair has.
    pub fn peek_mask(&self, frame: u64) -> Option<[u8; PACKET]> {
        self.local.get(&frame).map(|mask| encode(frame, *mask))
    }

    /// Frame numbers of the masks held for each side, for the stall log.
    pub fn mask_frames(&self) -> (Vec<u64>, Vec<u64>) {
        (
            self.local.keys().copied().collect(),
            self.remote.keys().copied().collect(),
        )
    }

    pub fn sample(&mut self, mask: ButtonMask) -> [u8; PACKET] {
        let frame = self.frame + DELAY;
        let mask = *self.local.entry(frame).or_insert(mask);
        encode(frame, mask)
    }

    pub fn accept(&mut self, buf: &[u8]) -> bool {
        self.frames_in = self.frames_in.saturating_add(1);
        match buf.first() {
            Some(&KIND_READY) => {
                self.peer_ready = true;
                return true;
            }
            Some(&KIND_HELLO) => {
                // A hello is the peer's identity, not a state packet and not a
                // "I have restored your state" — `peer_ready` is that, and only
                // READY sets it. A hello that will not parse is ignored rather
                // than fatal, so a peer from before this packet still works.
                if let Some(hello) = decode_hello(buf) {
                    self.peer_hello = Some(hello);
                    return true;
                }
                return false;
            }
            Some(&KIND_STATE) | Some(&KIND_STATE_END) => {
                // Counted even when the checksum turns out bad: the session's
                // question is "is bytes of a hand-over still arriving?", not
                // "has this cable primed yet".
                self.state_in = self.state_in.saturating_add(buf.len() as u64);
                let end = buf[0] == KIND_STATE_END;
                // `buf[1]` is the chunk index; 0 means "a new transfer starts",
                // so anything half-received before it is dropped.
                let Some((&index, data)) =
                    buf.split_first().and_then(|(_, rest)| rest.split_first())
                else {
                    return false;
                };
                if index == 0 {
                    self.incoming.clear();
                    // The host repeats the same state packets when READY is
                    // slow.  A new chunk 0 must start a fresh transfer, not
                    // leave `complete` set from the previous one: otherwise a
                    // large PGM state (KOV2 is ~380 KB) can be taken while only
                    // the first chunks of the repeat have arrived, and
                    // `decode_single_payload` fails on the truncated payload.
                    self.complete = false;
                }
                if end {
                    // `data` carries the four checksum bytes after the payload.
                    if data.len() < 4 {
                        self.complete = false;
                        return false;
                    }
                    let (payload, tail) = data.split_at(data.len() - 4);
                    self.incoming.extend_from_slice(payload);
                    let expected = u32::from_le_bytes(tail.try_into().unwrap_or([0u8; 4]));
                    if state_checksum(&self.incoming) == expected {
                        self.complete = true;
                    } else {
                        crate::link_log::warn(
                            "cable: state checksum mismatch; waiting for a full resend",
                        );
                        self.complete = false;
                    }
                } else {
                    self.incoming.extend_from_slice(data);
                }
                return true;
            }
            _ => {}
        }
        let Some((frame, mask)) = decode(buf) else {
            return false;
        };
        if frame < self.frame {
            return false;
        }
        self.remote.insert(frame, mask);
        true
    }

    pub fn ready(&self) -> Option<(ButtonMask, ButtonMask)> {
        if !self.primed {
            return None;
        }
        let mine = *self.local.get(&self.frame)?;
        let theirs = *self.remote.get(&self.frame)?;
        match self.player {
            0 => Some((mine, theirs)),
            _ => Some((theirs, mine)),
        }
    }

    pub fn advance(&mut self) {
        self.local.remove(&self.frame);
        self.remote.remove(&self.frame);
        self.frame += 1;
        self.stalled = 0;
    }

    pub fn stall(&mut self) {
        self.stalled = self.stalled.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_state_frames_count_towards_the_hand_over() {
        let state = state_packets(&vec![7u8; 5_000]);
        assert!(state.iter().all(|frame| is_state_frame(frame)));
        assert!(!is_state_frame(&pads_packet(1, [ButtonMask::default(); 4])));
        assert!(!is_state_frame(&ping_packet()));
        assert!(!is_state_frame(&pong_packet()));
        assert!(!is_state_frame(&room_end_packet()));
        assert!(!is_state_frame(&[]));
    }

    #[test]
    fn a_cable_counts_the_state_bytes_it_accepts() {
        let mut cable = Cable::new(1, Pairing::PairedGba);
        assert_eq!(cable.state_bytes_in(), 0);
        let packets = state_packets(&vec![7u8; 130_000]);
        let total: u64 = packets.iter().map(|frame| frame.len() as u64).sum();
        for frame in &packets {
            cable.accept(frame);
        }
        assert_eq!(cable.state_bytes_in(), total);
        // Masks and pings are not hand-over progress.
        cable.accept(&pads_packet(0, [ButtonMask::default(); 4]));
        cable.accept(&ping_packet());
        assert_eq!(cable.state_bytes_in(), total);
    }

    #[test]
    fn a_room_reject_keeps_its_reason() {
        let packet = room_reject_packet(ROOM_REJECT_FULL);
        assert!(is_control(&packet));
        assert_eq!(decode_room_reject(&packet), Some(ROOM_REJECT_FULL));
        assert_eq!(decode_room_reject(&packet[..1]), None);
    }

    #[test]
    fn a_room_pending_packet_is_a_control_frame() {
        let packet = room_pending_packet();
        assert!(is_control(&packet));
        assert!(is_room_pending(&packet));
        assert!(!is_room_pending(&[]));
    }

    #[test]
    fn only_the_first_ask_on_a_cable_is_sent() {
        let mut cable = Cable::new(0, Pairing::PairedGba);
        assert!(cable.request_resync());
        assert!(!cable.request_resync());
        // The re-attach builds a fresh cable, which may ask once more.
        let mut fresh = Cable::new(0, Pairing::PairedGba);
        assert!(fresh.request_resync());
    }

    #[test]
    fn a_resync_request_is_not_mistaken_for_a_mask() {
        assert!(is_resync(&resync_packet()));
        assert!(decode(&resync_packet()).is_none());
        assert!(!is_control(&resync_packet()));
    }

    #[test]
    fn link_join_control_round_trips() {
        let join = link_join_packet(true);
        assert!(is_control(&join));
        assert_eq!(
            decode_link_join(&join),
            Some((LINK_PROTOCOL_VERSION, LINK_JOIN_FOUR_PAD))
        );
        let pair = link_join_packet(false);
        assert_eq!(decode_link_join(&pair), Some((LINK_PROTOCOL_VERSION, 0)));
        assert!(decode_link_join(&[KIND_LINK_JOIN, 1]).is_none());
    }

    #[test]
    fn the_handshake_can_carry_the_game_identity() {
        let game = GameStart {
            platform: 1,
            core: 0,
            rom: [7u8; 32],
            name: "口袋妖怪 红宝石".into(),
        };
        let mode = link_mode_packet_with_game(LinkMode::Pair, 2, &game);
        assert!(is_control(&mode));
        let (version, kind, capacity, peer) = decode_link_mode_game(&mode).expect("mode");
        assert_eq!(
            (version, kind, capacity),
            (LINK_PROTOCOL_VERSION, LinkMode::Pair, 2)
        );
        assert_eq!(peer.map(|game| game.rom), Some([7u8; 32]));
        // The short packet still decodes, so a peer that does not know its cart
        // yet is not refused; it just falls back to the GAME_START announce.
        assert_eq!(
            decode_link_mode_game(&link_mode_packet(LinkMode::Room, 4))
                .expect("short mode")
                .3,
            None
        );

        let join = link_join_packet_with_game(true, &game);
        assert!(is_control(&join));
        let (version, flags, peer) = decode_link_join_game(&join).expect("join");
        assert_eq!(
            (version, flags),
            (LINK_PROTOCOL_VERSION, LINK_JOIN_FOUR_PAD)
        );
        assert_eq!(
            peer.map(|game| game.name),
            Some("口袋妖怪 红宝石".to_string())
        );
        assert_eq!(
            decode_link_join_game(&link_join_packet(false))
                .expect("short join")
                .2,
            None
        );
        // A game blob with a bad name length does not take the packet down.
        let mut broken = link_mode_packet_with_game(LinkMode::Pair, 2, &game);
        broken[LINK_MODE_LEN + 35] = 255;
        assert!(decode_link_mode_game(&broken).is_some());
    }

    #[test]
    fn link_mode_control_round_trips() {
        let pair = link_mode_packet(LinkMode::Pair, 2);
        assert!(is_control(&pair));
        assert_eq!(
            decode_link_mode(&pair),
            Some((LINK_PROTOCOL_VERSION, LinkMode::Pair, 2))
        );

        let room = link_mode_packet(LinkMode::Room, 4);
        assert!(is_control(&room));
        assert_eq!(
            decode_link_mode(&room),
            Some((LINK_PROTOCOL_VERSION, LinkMode::Room, 4))
        );
        assert!(decode_link_mode(&[KIND_LINK_MODE, LINK_PROTOCOL_VERSION, 9, 4]).is_none());
        assert!(decode_link_mode(&[KIND_SEAT, 1, 4]).is_none());
    }

    #[test]
    fn a_four_pad_frame_round_trips() {
        let pads = [
            ButtonMask(ButtonMask::A),
            ButtonMask(ButtonMask::B | ButtonMask::START),
            ButtonMask(ButtonMask::UP),
            ButtonMask(ButtonMask::SELECT),
        ];
        let packet = pads_packet(42, pads);
        assert_eq!(packet.len(), PADS_LEN);
        assert!(is_pads(&packet));
        assert!(!is_control(&packet), "a frame of pads is cable data");
        assert_eq!(decode_pads(&packet), Some((42, pads)));
    }

    #[test]
    fn seat_control_packets_round_trip() {
        let seat = seat_packet(2, 4);
        assert!(is_control(&seat));
        assert_eq!(decode_seat(&seat), Some((2, 4)));

        let lost = seat_lost_packet(3);
        assert!(is_control(&lost));
        assert_eq!(decode_seat_lost(&lost), Some(3));

        assert!(is_control(&room_end_packet()));
        assert!(is_room_end(&room_end_packet()));
        assert!(is_control(&room_leave_packet()));
        assert!(is_room_leave(&room_leave_packet()));
        assert!(!is_room_leave(&room_end_packet()));
    }

    #[test]
    fn a_state_signature_round_trips() {
        let packet = sig_packet(4321, 0x0123_4567_89ab_cdef);
        assert!(is_sig(&packet));
        assert!(
            !is_control(&packet),
            "a signature is cable traffic, not a session control frame"
        );
        assert_eq!(decode_sig(&packet), Some((4321, 0x0123_4567_89ab_cdef)));
        assert!(decode_sig(&[KIND_SIG, 1, 2]).is_none());
    }

    #[test]
    fn a_room_roster_round_trips() {
        let entries = vec![
            RoomRosterEntry {
                seat: 2,
                ready: true,
                name: "客厅机".into(),
                game: "Mario".into(),
            },
            RoomRosterEntry {
                seat: 3,
                ready: false,
                name: String::new(),
                game: "Contra".into(),
            },
        ];
        let packet = roster_packet(&entries);
        assert!(is_control(&packet));
        assert!(is_roster(&packet));
        assert_eq!(decode_roster(&packet), Some(entries));
        assert!(decode_roster(&[KIND_ROSTER, 1, 2]).is_none());
    }

    #[test]
    fn a_corrupt_state_transfer_is_not_taken() {
        let payload = vec![0x5a; STATE_CHUNK + 32];
        let packets = state_packets(&payload);
        let mut cable = Cable::new(1, Pairing::PairedGba);
        for packet in &packets[..packets.len() - 1] {
            assert!(cable.accept(packet));
        }
        let mut corrupt = packets.last().expect("last state packet").clone();
        *corrupt.last_mut().expect("checksum") ^= 0x80;
        assert!(cable.accept(&corrupt));
        assert!(
            cable.take_state().is_none(),
            "a corrupt transfer was handed to the core"
        );
        for packet in &packets {
            assert!(cable.accept(packet));
        }
        assert_eq!(cable.take_state().as_deref(), Some(payload.as_slice()));
    }

    #[test]
    fn a_repeated_state_transfer_restarts_cleanly() {
        let payload = vec![0x5a; STATE_CHUNK * 2 + 10];
        let packets = state_packets(&payload);
        let mut cable = Cable::new(1, Pairing::PairedGba);

        for packet in &packets {
            assert!(cable.accept(packet));
        }
        assert_eq!(cable.take_state().as_deref(), Some(payload.as_slice()));

        // The host repeats the state when READY is slow.  Its new chunk 0 must
        // clear the previous completion; otherwise take_state can hand back
        // only the first chunk of the repeat.
        assert!(cable.accept(&packets[0]));
        assert!(cable.take_state().is_none(), "a partial repeat was taken");
        for packet in &packets[1..] {
            assert!(cable.accept(packet));
        }
        assert_eq!(cable.take_state().as_deref(), Some(payload.as_slice()));
    }
}
