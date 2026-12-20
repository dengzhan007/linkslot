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

pub use linkplay::sync::lockstep::{Cable, Pairing};
