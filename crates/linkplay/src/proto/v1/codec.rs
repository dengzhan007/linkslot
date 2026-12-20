//! Pure encode/decode for LinkPlay Protocol V1 packets (wire revision 4).
//!
//! Layouts are the ones implemented by linkSlot before the extraction; only
//! the types changed: pad masks are `u16` and ROM digests are `[u8; 32]`.

use super::consts::*;

/// Raw SHA-256 of a ROM as carried on the wire.
pub type RomDigest = [u8; 32];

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

    /// Player-facing sentence for the refusal (kept with the type so the
    /// frontend API from `cable::FollowRefusal` is unchanged).
    pub fn text(self) -> &'static str {
        match self {
            FollowRefusal::Declined => "对方拒绝了切换",
            FollowRefusal::MissingRom => "对方没有这张卡",
            FollowRefusal::Busy => "对方现在无法切换",
        }
    }
}

/// What a game says when it starts, so the other end can compare without a
/// cable: same machine, same cart.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GameStart {
    pub platform: u8,
    pub core: u8,
    pub rom: RomDigest,
    pub name: String,
}

impl GameStart {
    /// Whether both ends are running the same cart on the same machine.
    pub fn agrees(&self, peer: &GameStart) -> bool {
        self.platform == peer.platform && self.core == peer.core && self.rom == peer.rom
    }
}

/// `[kind, platform, core, rom (32), name length, name...]`.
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

/// `[kind, reason]`.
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

/// Whether a frame carries part of a save-state hand-over. These are the bytes
/// the session counts to tell a slow transfer from a dead one; masks, hellos
/// and pings are excluded so a quiet pair's heartbeat never looks like progress.
pub fn is_state_frame(buf: &[u8]) -> bool {
    matches!(buf.first(), Some(&KIND_STATE) | Some(&KIND_STATE_END))
}

/// The host's complete input picture for one frame.
///
/// `pads` are the raw u16 masks of seats 1–4 in seat order.
pub fn pads_packet(frame: u64, pads: [u16; 4]) -> [u8; PADS_LEN] {
    let mut out = [0u8; PADS_LEN];
    out[0] = KIND_PADS;
    out[1..9].copy_from_slice(&frame.to_le_bytes());
    for (index, pad) in pads.iter().enumerate() {
        let at = 9 + index * 2;
        out[at..at + 2].copy_from_slice(&pad.to_le_bytes());
    }
    out
}

pub fn decode_pads(buf: &[u8]) -> Option<(u64, [u16; 4])> {
    if buf.len() != PADS_LEN || buf[0] != KIND_PADS {
        return None;
    }
    let frame = u64::from_le_bytes(buf[1..9].try_into().ok()?);
    let mut pads = [0u16; 4];
    for (index, pad) in pads.iter_mut().enumerate() {
        let at = 9 + index * 2;
        *pad = u16::from_le_bytes(buf[at..at + 2].try_into().ok()?);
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

/// One connected seat on the host's roster. The joiner page cannot see the
/// other joiners otherwise: each one only owns a single star-topology socket.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RoomRosterEntry {
    pub seat: u8,
    /// Whether this seat pressed A on its room page.
    pub ready: bool,
    pub name: String,
    pub game: String,
}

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
        let name = std::str::from_utf8(buf.get(at..at + name_len)?)
            .ok()?
            .to_string();
        at += name_len;
        let game_len = *buf.get(at)? as usize;
        at += 1;
        let game = std::str::from_utf8(buf.get(at..at + game_len)?)
            .ok()?
            .to_string();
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

pub fn link_mode_packet(mode: LinkMode, capacity: u8) -> [u8; LINK_MODE_LEN] {
    [KIND_LINK_MODE, LINK_PROTOCOL_VERSION, mode.wire(), capacity]
}

/// The same announcement with the host's game appended (a `GAME_START` frame).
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

pub fn link_join_packet(four_pad: bool) -> [u8; LINK_JOIN_LEN] {
    [
        KIND_LINK_JOIN,
        LINK_PROTOCOL_VERSION,
        if four_pad { LINK_JOIN_FOUR_PAD } else { 0 },
    ]
}

/// The joiner's same announcement with its own game appended.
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

/// `[kind, frame (8)]` — the frame a late seat starts at.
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

/// Reason byte on a room reject; the app uses it for the joiner's notice.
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

/// What one end tells the other about itself before any save state moves.
///
/// `platform` and `core` are the wire discriminants from [`PLATFORM_IDS`] and
/// [`CORE_IDS`]; `rom` is the full SHA-256 of the cart file. `device` is only
/// shown to the player and takes no part in [`Hello::agrees`].
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Hello {
    pub version: u8,
    pub platform: u8,
    pub core: u8,
    pub rom: RomDigest,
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
        String::from_utf8_lossy(&self.device[..end])
            .trim()
            .to_string()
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
/// machine's state *and* its battery save, length-prefixed.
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

/// `[kind, frame (8), mask (2)]`.
pub fn encode(frame: u64, mask: u16) -> [u8; PACKET] {
    let mut out = [0u8; PACKET];
    out[0] = KIND_MASK;
    out[1..9].copy_from_slice(&frame.to_le_bytes());
    out[9..].copy_from_slice(&mask.to_le_bytes());
    out
}

pub fn decode(buf: &[u8]) -> Option<(u64, u16)> {
    if buf.len() != PACKET || buf[0] != KIND_MASK {
        return None;
    }
    let frame = u64::from_le_bytes(buf[1..9].try_into().ok()?);
    let mask = u16::from_le_bytes(buf[9..].try_into().ok()?);
    Some((frame, mask))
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

/// Split a save state into indexed `STATE` chunks; the final chunk is
/// `STATE_END` carrying the FNV-1a checksum. Chunk 0 starts a new transfer;
/// an empty state still produces one `STATE_END` with no payload.
pub fn state_packets(state: &[u8]) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = state
        .chunks(STATE_CHUNK)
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

/// FNV-1a 32-bit checksum over a complete save state (not per chunk).
pub fn state_checksum(state: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in state {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}
