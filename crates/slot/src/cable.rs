use std::collections::BTreeMap;

use slot_retro::ButtonMask;

use crate::rom_id::Digest;

pub const DELAY: u64 = 3;

/// Frames of blocked lockstep before the host asks both ends to re-arm.
///
/// Shorter than [`QUIET_FRAMES`]: a pair that has lost frame lockstep (one
/// end restarted its cable, so their frame counters no longer line up) cannot
/// be rescued by resending masks, and waiting the full quiet timeout only
/// makes the freeze longer.
pub const RESYNC_AFTER: u32 = 60;

const PACKET: usize = 11;

const KIND_MASK: u8 = 0;
const KIND_STATE: u8 = 1;
const KIND_STATE_END: u8 = 2;
const KIND_READY: u8 = 3;
const KIND_HELLO: u8 = 4;
/// The two ends lost lockstep; both should drop this cable and let the
/// session re-arm them from a fresh state (the next attach sends one).
const KIND_RESYNC: u8 = 0x1c;
/// Session control, not cable traffic: the two ends talk about *which game* is
/// running while neither has a cable open. The worker forwards these to the
/// app instead of feeding them to the cable.
const KIND_GAME_START: u8 = 0x10;
const KIND_GAME_END: u8 = 0x11;
const KIND_GAME_REFUSE: u8 = 0x12;
const KIND_PING: u8 = 0x13;
const KIND_PONG: u8 = 0x14;
/// The host's clock, so the joiner's time matches the moment it joins.
const KIND_TIME_SYNC: u8 = 0x1b;

/// Host → every joiner: one frame's four pad masks.
///
/// The per-seat `Cable` only knows its own pair, so a four-pad room needs one
/// combined packet that every joiner can run from.
const KIND_PADS: u8 = 0x20;
/// Host → joiner: which seat this device drives.
const KIND_SEAT: u8 = 0x21;
/// Host → every joiner: a seat left the room.
const KIND_SEAT_LOST: u8 = 0x22;
/// Host → every joiner: the room is over.
const KIND_ROOM_END: u8 = 0x23;
/// Host → every joiner: who is connected, and which cart they announced.
const KIND_ROSTER: u8 = 0x24;
/// Either side → the other: the device name, used by the room page before the
/// per-seat cable hello has been pumped.
const KIND_NAME: u8 = 0x25;
/// Joiner → host: this seat has read the room and pressed A to get ready.
const KIND_ROOM_READY: u8 = 0x26;
/// Host → joiners: every seat is ready; hand the wire to the room runtime.
const KIND_ROOM_START: u8 = 0x27;
/// Host → joiner: a paused picture/state snapshot for the room page.  This is
/// separate from the cable `KIND_STATE` stream, which belongs to a live link.
const KIND_ROOM_PREVIEW: u8 = 0x28;
/// Both ways, once every two seconds: the save-state signature at a lockstep
/// frame.  Two ends that disagree there have silently diverged.
const KIND_SIG: u8 = 0x29;
/// Host → joiner: the host's link mode and protocol revision, sent before any
/// pair/room decision.
const KIND_LINK_MODE: u8 = 0x2a;
/// Joiner → host: the joiner's protocol revision and four-pad capability.  The
/// host uses it to reject an old client before it can occupy a room seat.
const KIND_LINK_JOIN: u8 = 0x2b;
/// Joiner → host: the joiner is leaving the room cleanly before START.  The
/// host can release the seat immediately instead of waiting for the socket
/// close grace.
const KIND_ROOM_LEAVE: u8 = 0x2c;
/// Host → late joiner: the frame at which the new seat starts.  It precedes
/// the late seat's state so both sides agree on the first pad frame.
const KIND_ROOM_FRAME: u8 = 0x2d;
/// Host → late joiner: the host denied or timed out the join request.
const KIND_ROOM_REJECT: u8 = 0x2e;
/// Host → late joiner: the request is waiting for the host's confirmation.
/// This extends the joiner's SEAT wait past the normal 3 s handshake window.
const KIND_ROOM_PENDING: u8 = 0x2f;
/// `[kind, frame (8), signature (8)]`
pub const SIG_LEN: usize = 17;
pub const NAME_MAX: usize = 16;
/// Why one end will not follow the other into a game.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum FollowRefusal {
    /// The player said no.
    Declined,
    /// The cart is not on this card.
    MissingRom,
    /// Something local says "not now": a one-cart card, a read-only card, a
    /// write in flight.
    Busy,
}

impl FollowRefusal {
    pub fn code(self) -> u8 {
        match self {
            FollowRefusal::Declined => 0,
            FollowRefusal::MissingRom => 1,
            FollowRefusal::Busy => 2,
        }
    }

    pub fn from_code(code: u8) -> Option<FollowRefusal> {
        Some(match code {
            0 => FollowRefusal::Declined,
            1 => FollowRefusal::MissingRom,
            2 => FollowRefusal::Busy,
            _ => return None,
        })
    }

    pub fn text(self) -> &'static str {
        match self {
            FollowRefusal::Declined => "对方拒绝了切换",
            FollowRefusal::MissingRom => "对方没有这张卡",
            FollowRefusal::Busy => "对方现在无法切换",
        }
    }
}

/// Longest game name carried by [`GameStart`], in bytes.
pub const GAME_NAME_MAX: usize = 32;

/// What a game says when it starts, so the other end can compare without a
/// cable: same machine, same cart.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GameStart {
    pub platform: u8,
    pub core: u8,
    pub rom: Digest,
    pub name: String,
}

impl GameStart {
    /// Whether both ends are running the same cart on the same machine.
    pub fn agrees(&self, peer: &GameStart) -> bool {
        self.platform == peer.platform && self.core == peer.core && self.rom == peer.rom
    }
}

pub fn game_start_packet(start: &GameStart) -> Vec<u8> {
    let mut end = 0;
    for (at, ch) in start.name.trim().char_indices() {
        let next = at + ch.len_utf8();
        if next > GAME_NAME_MAX {
            break;
        }
        end = next;
    }
    let mut out = Vec::with_capacity(13 + end);
    out.push(KIND_GAME_START);
    out.push(start.platform);
    out.push(start.core);
    out.extend_from_slice(&start.rom);
    out.push(end as u8);
    out.extend_from_slice(&start.name.trim().as_bytes()[..end]);
    out
}

pub fn decode_game_start(buf: &[u8]) -> Option<GameStart> {
    // kind, platform, core, rom (32), name length, name: the length sits at
    // 35 and the name starts at 36.
    if buf.len() < 36 || buf[0] != KIND_GAME_START {
        return None;
    }
    let name_len = *buf.get(35)? as usize;
    let name = buf.get(36..36 + name_len)?;
    if buf.len() != 36 + name_len {
        return None;
    }
    Some(GameStart {
        platform: buf[1],
        core: buf[2],
        rom: buf[3..35].try_into().ok()?,
        name: String::from_utf8_lossy(name).trim().to_string(),
    })
}

pub fn game_end_packet() -> [u8; 1] {
    [KIND_GAME_END]
}

pub fn refuse_packet(reason: FollowRefusal) -> [u8; 2] {
    [KIND_GAME_REFUSE, reason.code()]
}

pub fn decode_refuse(buf: &[u8]) -> Option<FollowRefusal> {
    if buf.len() != 2 || buf[0] != KIND_GAME_REFUSE {
        return None;
    }
    FollowRefusal::from_code(buf[1])
}

pub fn ping_packet() -> [u8; 1] {
    [KIND_PING]
}

pub fn pong_packet() -> [u8; 1] {
    [KIND_PONG]
}

pub fn is_ping(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_PING)
}

pub fn is_pong(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_PONG)
}

/// Whether a frame belongs to the session layer rather than the cable.
pub fn is_control(buf: &[u8]) -> bool {
    matches!(
        buf.first(),
        Some(&KIND_GAME_START)
            | Some(&KIND_GAME_END)
            | Some(&KIND_GAME_REFUSE)
            | Some(&KIND_PING)
            | Some(&KIND_PONG)
            | Some(&KIND_TIME_SYNC)
            | Some(&KIND_SEAT)
            | Some(&KIND_SEAT_LOST)
            | Some(&KIND_ROOM_END)
            | Some(&KIND_ROSTER)
            | Some(&KIND_NAME)
            | Some(&KIND_ROOM_READY)
            | Some(&KIND_ROOM_START)
            | Some(&KIND_ROOM_PREVIEW)
            | Some(&KIND_LINK_MODE)
            | Some(&KIND_LINK_JOIN)
            | Some(&KIND_ROOM_LEAVE)
            | Some(&KIND_ROOM_FRAME)
            | Some(&KIND_ROOM_REJECT)
            | Some(&KIND_ROOM_PENDING)
    )
}

/// Whether a frame carries part of a save-state hand-over.  These are the bytes
/// the session counts to tell a slow transfer from a dead one; masks, hellos
/// and pings are excluded so a quiet pair's heartbeat never looks like progress.
pub fn is_state_frame(buf: &[u8]) -> bool {
    matches!(buf.first(), Some(&KIND_STATE) | Some(&KIND_STATE_END))
}

/// Bytes in a four-pad frame: kind, frame number, four masks.
pub const PADS_LEN: usize = 1 + 8 + 4 * 2;

/// The host's complete input picture for one frame.
pub fn pads_packet(frame: u64, pads: [ButtonMask; 4]) -> [u8; PADS_LEN] {
    let mut out = [0u8; PADS_LEN];
    out[0] = KIND_PADS;
    out[1..9].copy_from_slice(&frame.to_le_bytes());
    for (index, pad) in pads.iter().enumerate() {
        let at = 9 + index * 2;
        out[at..at + 2].copy_from_slice(&pad.0.to_le_bytes());
    }
    out
}

pub fn decode_pads(buf: &[u8]) -> Option<(u64, [ButtonMask; 4])> {
    if buf.len() != PADS_LEN || buf[0] != KIND_PADS {
        return None;
    }
    let frame = u64::from_le_bytes(buf[1..9].try_into().ok()?);
    let mut pads = [ButtonMask::default(); 4];
    for (index, pad) in pads.iter_mut().enumerate() {
        let at = 9 + index * 2;
        *pad = ButtonMask(u16::from_le_bytes(buf[at..at + 2].try_into().ok()?));
    }
    Some((frame, pads))
}

pub fn is_pads(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_PADS)
}

/// Tell a joiner which seat it owns and how wide the room is.
pub fn seat_packet(seat: u8, capacity: u8) -> [u8; 3] {
    [KIND_SEAT, seat, capacity]
}

pub fn decode_seat(buf: &[u8]) -> Option<(u8, u8)> {
    if buf.len() != 3 || buf[0] != KIND_SEAT {
        return None;
    }
    Some((buf[1], buf[2]))
}

/// A seat left (or was dropped from) the room.
pub fn seat_lost_packet(seat: u8) -> [u8; 2] {
    [KIND_SEAT_LOST, seat]
}

pub fn decode_seat_lost(buf: &[u8]) -> Option<u8> {
    if buf.len() != 2 || buf[0] != KIND_SEAT_LOST {
        return None;
    }
    Some(buf[1])
}

/// One connected seat on the host's roster.  The joiner page cannot see the
/// other joiners otherwise: each one only owns a single star-topology socket.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RoomRosterEntry {
    pub seat: u8,
    /// Whether this seat pressed A on its room page.
    pub ready: bool,
    pub name: String,
    pub game: String,
}

pub const ROSTER_NAME_MAX: usize = 24;

/// Host → every joiner: the connected P2–P4 seats and the carts they announced.
pub fn roster_packet(entries: &[RoomRosterEntry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + entries.len() * (2 + ROSTER_NAME_MAX + 1 + GAME_NAME_MAX));
    out.push(KIND_ROSTER);
    out.push(entries.len().min(4) as u8);
    for entry in entries.iter().take(4) {
        out.push(entry.seat);
        out.push(u8::from(entry.ready));
        let name = entry.name.as_bytes();
        let name = &name[..name.len().min(ROSTER_NAME_MAX)];
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        let game = entry.game.as_bytes();
        let game = &game[..game.len().min(GAME_NAME_MAX)];
        out.push(game.len() as u8);
        out.extend_from_slice(game);
    }
    out
}

pub fn decode_roster(buf: &[u8]) -> Option<Vec<RoomRosterEntry>> {
    if buf.len() < 2 || buf[0] != KIND_ROSTER {
        return None;
    }
    let count = buf[1] as usize;
    let mut out = Vec::with_capacity(count);
    let mut at = 2;
    for _ in 0..count {
        let seat = *buf.get(at)?;
        at += 1;
        let ready = *buf.get(at)? != 0;
        at += 1;
        let name_len = *buf.get(at)? as usize;
        at += 1;
        let name = std::str::from_utf8(buf.get(at..at + name_len)?).ok()?.to_string();
        at += name_len;
        let game_len = *buf.get(at)? as usize;
        at += 1;
        let game = std::str::from_utf8(buf.get(at..at + game_len)?).ok()?.to_string();
        at += game_len;
        out.push(RoomRosterEntry {
            seat,
            ready,
            name,
            game,
        });
    }
    (at == buf.len()).then_some(out)
}

pub fn is_roster(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_ROSTER)
}

pub fn name_packet(name: &str) -> Vec<u8> {
    let bytes = name.as_bytes();
    let len = bytes.len().min(NAME_MAX);
    let mut out = Vec::with_capacity(2 + len);
    out.push(KIND_NAME);
    out.push(len as u8);
    out.extend_from_slice(&bytes[..len]);
    out
}

pub fn decode_name(buf: &[u8]) -> Option<String> {
    if buf.len() < 2 || buf[0] != KIND_NAME {
        return None;
    }
    let len = buf[1] as usize;
    if len > NAME_MAX || buf.len() != 2 + len {
        return None;
    }
    std::str::from_utf8(&buf[2..]).ok().map(str::to_string)
}

pub fn is_name(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_NAME)
}

pub fn room_ready_packet(ready: bool) -> [u8; 2] {
    [KIND_ROOM_READY, u8::from(ready)]
}

pub fn decode_room_ready(buf: &[u8]) -> Option<bool> {
    (buf.len() == 2 && buf[0] == KIND_ROOM_READY).then(|| buf[1] != 0)
}

pub fn room_start_packet() -> [u8; 1] {
    [KIND_ROOM_START]
}

pub fn is_room_start(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_ROOM_START)
}

pub fn room_preview_packet(state: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(state.len() + 1);
    packet.push(KIND_ROOM_PREVIEW);
    packet.extend_from_slice(state);
    packet
}

pub fn decode_room_preview(buf: &[u8]) -> Option<&[u8]> {
    (buf.first() == Some(&KIND_ROOM_PREVIEW)).then(|| &buf[1..])
}

pub fn room_end_packet() -> [u8; 1] {
    [KIND_ROOM_END]
}

pub fn is_room_end(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_ROOM_END)
}

/// The host's clock, packed for the joiner: UTC seconds and the owner's offset.
pub fn time_sync_packet(utc: i64, offset_min: i16) -> [u8; 11] {
    let mut out = [0u8; 11];
    out[0] = KIND_TIME_SYNC;
    out[1..9].copy_from_slice(&utc.to_le_bytes());
    out[9..11].copy_from_slice(&offset_min.to_le_bytes());
    out
}

pub fn decode_time_sync(buf: &[u8]) -> Option<(i64, i16)> {
    if buf.len() != 11 || buf[0] != KIND_TIME_SYNC {
        return None;
    }
    Some((
        i64::from_le_bytes(buf[1..9].try_into().ok()?),
        i16::from_le_bytes(buf[9..11].try_into().ok()?),
    ))
}

const CHUNK: usize = 60_000;

/// The cable protocol's own version. Bumped when a packet's meaning changes;
/// the single-machine handshake (FC/SFC/MD) requires the two ends to agree on it.
pub const HELLO_VERSION: u8 = 2;

/// Link-session protocol revision.  The host announces this in
/// [`link_mode_packet`] before any cable traffic; a joiner that does not see a
/// matching mode packet is told to update instead of silently falling back to
/// the old pair path.
pub const LINK_PROTOCOL_VERSION: u8 = 4;

/// Which shape the host opened on this socket.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum LinkMode {
    Pair,
    Room,
}

impl LinkMode {
    fn wire(self) -> u8 {
        match self {
            LinkMode::Pair => 0,
            LinkMode::Room => 1,
        }
    }

    fn from_wire(value: u8) -> Option<LinkMode> {
        match value {
            0 => Some(LinkMode::Pair),
            1 => Some(LinkMode::Room),
            _ => None,
        }
    }
}

/// `[kind, protocol_version, mode, capacity]`.
pub const LINK_MODE_LEN: usize = 4;

pub fn link_mode_packet(mode: LinkMode, capacity: u8) -> [u8; LINK_MODE_LEN] {
    [KIND_LINK_MODE, LINK_PROTOCOL_VERSION, mode.wire(), capacity]
}

/// The same announcement with the host's game appended (a `GAME_START` frame).
///
/// The GAME_START announce is the only other place the two ends tell each other
/// which cart they run, and it can be missed (a late core, a slow link), which
/// used to let two *different* games attach and trade save states.  The mode
/// handshake is the first thing on the wire, so the identity belongs there too:
/// the joiner checks it before it even hands its wire to the cable.
pub fn link_mode_packet_with_game(mode: LinkMode, capacity: u8, game: &GameStart) -> Vec<u8> {
    let mut out = link_mode_packet(mode, capacity).to_vec();
    out.extend_from_slice(&game_start_packet(game));
    out
}

pub fn decode_link_mode(buf: &[u8]) -> Option<(u8, LinkMode, u8)> {
    if buf.len() != LINK_MODE_LEN || buf[0] != KIND_LINK_MODE {
        return None;
    }
    let mode = LinkMode::from_wire(buf[2])?;
    Some((buf[1], mode, buf[3]))
}

/// [`decode_link_mode`] plus the optional game the host appended.
///
/// The game is `None` for a peer that does not know its cart yet (or an older
/// build's short packet); the caller then falls back to the GAME_START announce.
pub fn decode_link_mode_game(buf: &[u8]) -> Option<(u8, LinkMode, u8, Option<GameStart>)> {
    if buf.len() < LINK_MODE_LEN || buf[0] != KIND_LINK_MODE {
        return None;
    }
    let mode = LinkMode::from_wire(buf[2])?;
    let game = decode_game_start(&buf[LINK_MODE_LEN..]);
    Some((buf[1], mode, buf[3], game))
}

/// `[kind, protocol_version, flags]`.  Bit 0 is the four-pad capability.
pub const LINK_JOIN_LEN: usize = 3;
pub const LINK_JOIN_FOUR_PAD: u8 = 0x01;

pub fn link_join_packet(four_pad: bool) -> [u8; LINK_JOIN_LEN] {
    [
        KIND_LINK_JOIN,
        LINK_PROTOCOL_VERSION,
        if four_pad { LINK_JOIN_FOUR_PAD } else { 0 },
    ]
}

/// The joiner's same announcement with its own game appended; see
/// [`link_mode_packet_with_game`] for why the identity travels in the handshake.
pub fn link_join_packet_with_game(four_pad: bool, game: &GameStart) -> Vec<u8> {
    let mut out = link_join_packet(four_pad).to_vec();
    out.extend_from_slice(&game_start_packet(game));
    out
}

pub fn decode_link_join(buf: &[u8]) -> Option<(u8, u8)> {
    if buf.len() != LINK_JOIN_LEN || buf[0] != KIND_LINK_JOIN {
        return None;
    }
    Some((buf[1], buf[2]))
}

/// [`decode_link_join`] plus the optional game the joiner appended.
pub fn decode_link_join_game(buf: &[u8]) -> Option<(u8, u8, Option<GameStart>)> {
    if buf.len() < LINK_JOIN_LEN || buf[0] != KIND_LINK_JOIN {
        return None;
    }
    let game = decode_game_start(&buf[LINK_JOIN_LEN..]);
    Some((buf[1], buf[2], game))
}

/// `[kind]`.
pub fn room_leave_packet() -> [u8; 1] {
    [KIND_ROOM_LEAVE]
}

pub fn is_room_leave(buf: &[u8]) -> bool {
    buf.len() == 1 && buf[0] == KIND_ROOM_LEAVE
}

pub const ROOM_FRAME_LEN: usize = 9;

pub fn room_frame_packet(frame: u64) -> [u8; ROOM_FRAME_LEN] {
    let mut out = [0u8; ROOM_FRAME_LEN];
    out[0] = KIND_ROOM_FRAME;
    out[1..9].copy_from_slice(&frame.to_le_bytes());
    out
}

pub fn decode_room_frame(buf: &[u8]) -> Option<u64> {
    if buf.len() != ROOM_FRAME_LEN || buf[0] != KIND_ROOM_FRAME {
        return None;
    }
    Some(u64::from_le_bytes(buf[1..9].try_into().ok()?))
}

pub const ROOM_REJECT_LEN: usize = 2;

/// Reason byte on a room reject; the app uses it for the joiner's notice.
pub const ROOM_REJECT_DENIED: u8 = 0;
pub const ROOM_REJECT_TIMEOUT: u8 = 1;
pub const ROOM_REJECT_FULL: u8 = 2;
pub const ROOM_REJECT_BUSY: u8 = 3;
pub const ROOM_REJECT_CLOSED: u8 = 4;

pub fn room_reject_packet(reason: u8) -> [u8; ROOM_REJECT_LEN] {
    [KIND_ROOM_REJECT, reason]
}

pub fn decode_room_reject(buf: &[u8]) -> Option<u8> {
    if buf.len() != ROOM_REJECT_LEN || buf[0] != KIND_ROOM_REJECT {
        return None;
    }
    Some(buf[1])
}

pub fn room_pending_packet() -> [u8; 1] {
    [KIND_ROOM_PENDING]
}

pub fn is_room_pending(buf: &[u8]) -> bool {
    buf == [KIND_ROOM_PENDING]
}

/// Bytes a device name may take in a hello. See `linkcfg::DEVICE_NAME_MAX`.
pub const HELLO_DEVICE: usize = 16;

/// What one end tells the other about itself before any save state moves.
///
/// The single-machine path (Famicom / Super Famicom / Mega Drive) has no BIOS
/// to compare
/// (the GBA pair's check, see `link_state::same_bios`) and no core that would
/// reject a foreign state: a console save state is a shapeless blob that the
/// core will happily write into whichever cart it is running. So the two ends
/// say what they are and what they are playing, and a mismatch is refused
/// before the first byte of state lands.
///
/// `platform` and `core` are the `slot-store` discriminants; `rom` is the
/// full SHA-256 of the cart file, so both ends can compare exact content.
///
/// `device` is only ever shown to the player ("对方：客厅机"); it takes no part
/// in `agrees`, so two devices may carry the same name without failing.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Hello {
    pub version: u8,
    pub platform: u8,
    pub core: u8,
    pub rom: Digest,
    pub device: [u8; HELLO_DEVICE],
}

impl Hello {
    /// Whether this end and `peer` are in the same game on the same machine.
    pub fn agrees(&self, peer: &Hello) -> bool {
        self.version == peer.version
            && self.platform == peer.platform
            && self.core == peer.core
            && self.rom == peer.rom
    }

    /// The device name as text: trailing NULs dropped, and a name that was cut
    /// mid-character still renders (the lossy decode only loses that one).
    pub fn device_name(&self) -> String {
        let end = self
            .device
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(HELLO_DEVICE);
        String::from_utf8_lossy(&self.device[..end]).trim().to_string()
    }

    /// The same hello, labelled with `name` cut to the slot on a character
    /// boundary.
    pub fn named(mut self, name: &str) -> Hello {
        self.device = [0; HELLO_DEVICE];
        let mut end = 0;
        for (at, ch) in name.trim().char_indices() {
            let next = at + ch.len_utf8();
            if next > HELLO_DEVICE {
                break;
            }
            end = next;
        }
        self.device[..end].copy_from_slice(&name.trim().as_bytes()[..end]);
        self
    }
}

const HELLO_ROM_AT: usize = 4;
const HELLO_DEVICE_AT: usize = HELLO_ROM_AT + 32;
pub const HELLO_LEN: usize = HELLO_DEVICE_AT + HELLO_DEVICE;

pub fn hello_packet(hello: Hello) -> [u8; HELLO_LEN] {
    let mut out = [0u8; HELLO_LEN];
    out[0] = KIND_HELLO;
    out[1] = hello.version;
    out[2] = hello.platform;
    out[3] = hello.core;
    out[HELLO_ROM_AT..HELLO_DEVICE_AT].copy_from_slice(&hello.rom);
    out[HELLO_DEVICE_AT..].copy_from_slice(&hello.device);
    out
}

pub fn decode_hello(buf: &[u8]) -> Option<Hello> {
    if buf.len() != HELLO_LEN || buf[0] != KIND_HELLO {
        return None;
    }
    let mut device = [0u8; HELLO_DEVICE];
    device.copy_from_slice(&buf[HELLO_DEVICE_AT..]);
    Some(Hello {
        version: buf[1],
        platform: buf[2],
        core: buf[3],
        rom: buf[HELLO_ROM_AT..HELLO_DEVICE_AT].try_into().ok()?,
        device,
    })
}

/// The single machine's opening transfer (Famicom / Super Famicom): one
/// machine's state *and* its battery save.
///
/// A save state does not carry SRAM, so two devices whose `.sav` files differ
/// would start the same game from the same frame with different save data
/// behind it — a divergence that shows up minutes later, as a desync. Sending
/// the SRAM too is a few kilobytes and removes the whole class.
pub fn single_payload(state: &[u8], sav: Option<&[u8]>) -> Vec<u8> {
    let sav = sav.unwrap_or(&[]);
    let mut out = Vec::with_capacity(8 + state.len() + sav.len());
    out.extend_from_slice(&(state.len() as u32).to_le_bytes());
    out.extend_from_slice(state);
    out.extend_from_slice(&(sav.len() as u32).to_le_bytes());
    out.extend_from_slice(sav);
    out
}

/// Read back what [`single_payload`] wrote. `None` for anything that is not
/// exactly that shape — a peer that never sent one, or a truncated transfer.
pub fn decode_single_payload(buf: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let state_len = u32::from_le_bytes(buf.get(..4)?.try_into().ok()?) as usize;
    let state = buf.get(4..4 + state_len)?.to_vec();
    let rest = buf.get(4 + state_len..)?;
    let sav_len = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let sav = rest.get(4..4 + sav_len)?.to_vec();
    if rest.len() != 4 + sav_len {
        return None;
    }
    Some((state, (!sav.is_empty()).then_some(sav)))
}

pub fn encode(frame: u64, mask: ButtonMask) -> [u8; PACKET] {
    let mut out = [0u8; PACKET];
    out[0] = KIND_MASK;
    out[1..9].copy_from_slice(&frame.to_le_bytes());
    out[9..].copy_from_slice(&mask.0.to_le_bytes());
    out
}

pub fn decode(buf: &[u8]) -> Option<(u64, ButtonMask)> {
    if buf.len() != PACKET || buf[0] != KIND_MASK {
        return None;
    }
    let frame = u64::from_le_bytes(buf[1..9].try_into().ok()?);
    let mask = u16::from_le_bytes(buf[9..].try_into().ok()?);
    Some((frame, ButtonMask(mask)))
}

pub fn ready_packet() -> [u8; 1] {
    [KIND_READY]
}

/// Ask the peer to re-arm the pair from a fresh state.
pub fn resync_packet() -> [u8; 1] {
    [KIND_RESYNC]
}

pub fn is_resync(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_RESYNC)
}

/// One end's save-state signature at a lockstep frame.
pub fn sig_packet(frame: u64, sig: u64) -> [u8; SIG_LEN] {
    let mut out = [0u8; SIG_LEN];
    out[0] = KIND_SIG;
    out[1..9].copy_from_slice(&frame.to_le_bytes());
    out[9..17].copy_from_slice(&sig.to_le_bytes());
    out
}

pub fn is_sig(buf: &[u8]) -> bool {
    buf.first() == Some(&KIND_SIG)
}

pub fn decode_sig(buf: &[u8]) -> Option<(u64, u64)> {
    if buf.len() != SIG_LEN || buf[0] != KIND_SIG {
        return None;
    }
    let frame = u64::from_le_bytes(buf[1..9].try_into().ok()?);
    let sig = u64::from_le_bytes(buf[9..17].try_into().ok()?);
    Some((frame, sig))
}

pub fn state_packets(state: &[u8]) -> Vec<Vec<u8>> {
    // Each chunk carries its index, and a chunk 0 starts a new transfer: a
    // piece lost in the hand-over (or a resend) then re-assembles instead of
    // gluing half a state to a whole one.  The final chunk also carries a FNV-1a
    // checksum so a truncated/mixed assembly is never handed to the core.
    let mut out: Vec<Vec<u8>> = state
        .chunks(CHUNK)
        .enumerate()
        .map(|(index, c)| {
            let mut p = Vec::with_capacity(c.len() + 2);
            p.push(KIND_STATE);
            p.push(index as u8);
            p.extend_from_slice(c);
            p
        })
        .collect();
    let checksum = state_checksum(state).to_le_bytes();
    match out.last_mut() {
        Some(last) => {
            last[0] = KIND_STATE_END;
            last.extend_from_slice(&checksum);
        }
        None => {
            let mut empty = vec![KIND_STATE_END, 0];
            empty.extend_from_slice(&checksum);
            out.push(empty);
        }
    }
    out
}

fn state_checksum(state: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in state {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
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
                let Some((&index, data)) = buf.split_first().and_then(|(_, rest)| rest.split_first())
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
                    let expected =
                        u32::from_le_bytes(tail.try_into().unwrap_or([0u8; 4]));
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

/// Frames of blocked lockstep before the cable calls the pair lost. Three
/// seconds, not one: a peer may be loading its core or between carts, and a
/// session keeps the socket anyway, so patience is cheaper than a false
/// disconnect.
pub const QUIET_FRAMES: u32 = 180;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_state_frames_count_towards_the_hand_over() {
        let state = state_packets(&vec![7u8; 5_000]);
        assert!(state.iter().all(|frame| is_state_frame(frame)));
        assert!(!is_state_frame(&pads_packet(
            1,
            [ButtonMask::default(); 4]
        )));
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
    fn only_the_first_ask_on_a_cable_is_sent() {        let mut cable = Cable::new(0, Pairing::PairedGba);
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
        assert_eq!(
            decode_link_join(&pair),
            Some((LINK_PROTOCOL_VERSION, 0))
        );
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
        assert_eq!((version, flags), (LINK_PROTOCOL_VERSION, LINK_JOIN_FOUR_PAD));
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
        let payload = vec![0x5a; CHUNK + 32];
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
        let payload = vec![0x5a; CHUNK * 2 + 10];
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
