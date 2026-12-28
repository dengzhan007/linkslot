//! LinkPlay Protocol V1 constants.
//!
//! Every value in this module is part of the cross-frontend wire contract
//! (`doc/link-protocol.md` §7): packet kinds, sizes, versions, platform/core
//! ids and timing. They are frozen — a change is a protocol-version event, and
//! the anti-reorder tests in `tests/conformance.rs` fail if the tables move.

/// LinkPlay Protocol revision implemented by this codec.
///
/// V1 is wire revision 4 with HELLO revision 2. See [`LINK_PROTOCOL_VERSION`]
/// and [`HELLO_VERSION`] for the two numbers that actually travel on the wire.
pub const LINKPLAY_PROTOCOL_VERSION: u8 = 1;

/// The cable/session protocol's own version, announced in `LINK_MODE` and
/// `LINK_JOIN` before any cable traffic.
pub const LINK_PROTOCOL_VERSION: u8 = 4;

/// HELLO's cable-layer version: single-machine multi-pad links require both
/// ends to agree on it. Independent from [`LINK_PROTOCOL_VERSION`].
pub const HELLO_VERSION: u8 = 2;

// ---------------------------------------------------------------------------
// Packet kinds (frozen; see doc/link-protocol.md §7.4)
// ---------------------------------------------------------------------------

/// `[kind, frame (8), mask (2)]` — one frame's pad mask.
pub const KIND_MASK: u8 = 0;
/// `[kind, chunk index, data...]` — a piece of a save-state hand-over.
pub const KIND_STATE: u8 = 1;
/// Final state chunk: `[kind, chunk index, data..., checksum (4)]`.
pub const KIND_STATE_END: u8 = 2;
/// `[kind]` — the joiner restored the state.
pub const KIND_READY: u8 = 3;
/// `[kind, version, platform, core, rom (32), device (16)]`.
pub const KIND_HELLO: u8 = 4;
/// `[kind, platform, core, rom (32), name len, name...]` — session control.
pub const KIND_GAME_START: u8 = 0x10;
/// `[kind]`.
pub const KIND_GAME_END: u8 = 0x11;
/// `[kind, reason]`.
pub const KIND_GAME_REFUSE: u8 = 0x12;
/// `[kind]`.
pub const KIND_PING: u8 = 0x13;
/// `[kind]`.
pub const KIND_PONG: u8 = 0x14;
/// `[kind, utc seconds (8), utc offset minutes (2)]` — the host's clock.
pub const KIND_TIME_SYNC: u8 = 0x1b;
/// `[kind]` — both ends lost lockstep and should re-arm from a fresh state.
pub const KIND_RESYNC: u8 = 0x1c;

/// Host → every joiner: one frame's four pad masks.
pub const KIND_PADS: u8 = 0x20;
/// Host → joiner: which seat this device drives, and the room capacity.
pub const KIND_SEAT: u8 = 0x21;
/// Host → every joiner: a seat left the room.
pub const KIND_SEAT_LOST: u8 = 0x22;
/// Host → every joiner: the room is over.
pub const KIND_ROOM_END: u8 = 0x23;
/// Host → every joiner: who is connected and which cart they announced.
pub const KIND_ROSTER: u8 = 0x24;
/// Either side → the other: the device name.
pub const KIND_NAME: u8 = 0x25;
/// Joiner → host: this seat has read the room and is ready.
pub const KIND_ROOM_READY: u8 = 0x26;
/// Host → joiners: every seat is ready; hand the wire to the room runtime.
pub const KIND_ROOM_START: u8 = 0x27;
/// Host → joiner: a paused picture/state snapshot for the room page.
pub const KIND_ROOM_PREVIEW: u8 = 0x28;
/// Both ways: the save-state signature at a lockstep frame (diagnostic).
pub const KIND_SIG: u8 = 0x29;
/// Host → joiner: the host's link mode and protocol revision.
pub const KIND_LINK_MODE: u8 = 0x2a;
/// Joiner → host: the joiner's protocol revision and four-pad capability.
pub const KIND_LINK_JOIN: u8 = 0x2b;
/// Joiner → host: leaving the room cleanly before START.
pub const KIND_ROOM_LEAVE: u8 = 0x2c;
/// Host → late joiner: the frame at which the new seat starts.
pub const KIND_ROOM_FRAME: u8 = 0x2d;
/// Host → late joiner: the join request was denied or timed out.
pub const KIND_ROOM_REJECT: u8 = 0x2e;
/// Host → late joiner: the request is waiting for the host's confirmation.
pub const KIND_ROOM_PENDING: u8 = 0x2f;

/// Every packet kind defined by V1, in numeric order: `(kind, name)`.
///
/// Append-only: a new kind takes a new number, an existing number never
/// changes meaning.
pub const PACKET_KINDS: &[(u8, &str)] = &[
    (KIND_MASK, "MASK"),
    (KIND_STATE, "STATE"),
    (KIND_STATE_END, "STATE_END"),
    (KIND_READY, "READY"),
    (KIND_HELLO, "HELLO"),
    (KIND_GAME_START, "GAME_START"),
    (KIND_GAME_END, "GAME_END"),
    (KIND_GAME_REFUSE, "GAME_REFUSE"),
    (KIND_PING, "PING"),
    (KIND_PONG, "PONG"),
    (KIND_TIME_SYNC, "TIME_SYNC"),
    (KIND_RESYNC, "RESYNC"),
    (KIND_PADS, "PADS"),
    (KIND_SEAT, "SEAT"),
    (KIND_SEAT_LOST, "SEAT_LOST"),
    (KIND_ROOM_END, "ROOM_END"),
    (KIND_ROSTER, "ROSTER"),
    (KIND_NAME, "NAME"),
    (KIND_ROOM_READY, "ROOM_READY"),
    (KIND_ROOM_START, "ROOM_START"),
    (KIND_ROOM_PREVIEW, "ROOM_PREVIEW"),
    (KIND_SIG, "SIG"),
    (KIND_LINK_MODE, "LINK_MODE"),
    (KIND_LINK_JOIN, "LINK_JOIN"),
    (KIND_ROOM_LEAVE, "ROOM_LEAVE"),
    (KIND_ROOM_FRAME, "ROOM_FRAME"),
    (KIND_ROOM_REJECT, "ROOM_REJECT"),
    (KIND_ROOM_PENDING, "ROOM_PENDING"),
];

// ---------------------------------------------------------------------------
// Sizes
// ---------------------------------------------------------------------------

/// Bytes in one lockstep `MASK` frame: kind, frame number, mask.
pub const PACKET: usize = 11;
/// Bytes in a four-pad `PADS` frame: kind, frame number, four masks.
pub const PADS_LEN: usize = 1 + 8 + 4 * 2;
/// `[kind, frame (8), signature (8)]`.
pub const SIG_LEN: usize = 17;
/// Maximum device-name bytes carried by `NAME`.
pub const NAME_MAX: usize = 16;
/// Longest game name carried by `GameStart`, in bytes.
pub const GAME_NAME_MAX: usize = 32;
/// Maximum device-name bytes carried by one roster entry.
pub const ROSTER_NAME_MAX: usize = 24;
/// Bytes a device name may take in a HELLO.
pub const HELLO_DEVICE: usize = 16;
/// `[kind, version, platform, core, rom (32), device (16)]`.
pub const HELLO_LEN: usize = 4 + 32 + HELLO_DEVICE;
/// `[kind, protocol_version, mode, capacity]`.
pub const LINK_MODE_LEN: usize = 4;
/// `[kind, protocol_version, flags]`. Bit 0 is the four-pad capability.
pub const LINK_JOIN_LEN: usize = 3;
/// `LINK_JOIN` flag: the joiner can drive four pads.
pub const LINK_JOIN_FOUR_PAD: u8 = 0x01;
/// `[kind, frame (8)]`.
pub const ROOM_FRAME_LEN: usize = 9;
/// `[kind, reason]`.
pub const ROOM_REJECT_LEN: usize = 2;
/// State-hand-over chunk size, in bytes.
pub const STATE_CHUNK: usize = 60_000;

/// Reason byte on a `ROOM_REJECT`: the host denied the join.
pub const ROOM_REJECT_DENIED: u8 = 0;
/// The host timed out the join request.
pub const ROOM_REJECT_TIMEOUT: u8 = 1;
/// The room is full.
pub const ROOM_REJECT_FULL: u8 = 2;
/// The host is busy.
pub const ROOM_REJECT_BUSY: u8 = 3;
/// The room is closed.
pub const ROOM_REJECT_CLOSED: u8 = 4;

// ---------------------------------------------------------------------------
// Timing (frames; frozen values used by the lockstep engine)
// ---------------------------------------------------------------------------

/// Input delay in frames: a mask sampled for frame N is sent for frame N+3.
pub const DELAY: u64 = 3;

/// Frames of blocked lockstep before the host asks both ends to re-arm.
///
/// Shorter than [`QUIET_FRAMES`]: a pair that lost frame lockstep cannot be
/// rescued by resending masks, and waiting the full quiet timeout only makes
/// the freeze longer.
pub const RESYNC_AFTER: u32 = 60;

/// Frames of blocked lockstep before the cable calls the pair lost.
pub const QUIET_FRAMES: u32 = 180;

// ---------------------------------------------------------------------------
// Frozen identity tables (doc/link-protocol.md §7.1, §7.2)
// ---------------------------------------------------------------------------

/// Wire discriminants of a machine (`GameStart.platform`, `Hello.platform`).
///
/// The order is the historical on-disk slot order: **append-only**. The names
/// are the same uppercase directory names `slot-model::MACHINES` uses.
pub const PLATFORM_IDS: &[(u8, &str)] = &[
    (0, "GBA"),
    (1, "GB"),
    (2, "GBC"),
    (3, "FC"),
    (4, "SFC"),
    (5, "MD"),
    (6, "Arcade"),
    (7, "NeoGeo"),
    (8, "ONS"),
];

/// Wire discriminants of an emulator core (`GameStart.core`, `Hello.core`).
///
/// The names are the cores' dylib ids (`slot_store::Core::as_str`). The order
/// is the historical discriminant order: **append-only**.
pub const CORE_IDS: &[(u8, &str)] = &[
    (0, "mgba"),
    (1, "gpsp"),
    (2, "fceumm"),
    (3, "supafaust"),
    (4, "genesis_plus_gx"),
    (5, "snes9x"),
    (6, "nestopia"),
    (7, "arqgba"),
    (8, "fbneo"),
    (9, "onsyuri"),
];

/// Wire id of a machine name from [`PLATFORM_IDS`].
pub fn platform_id(name: &str) -> Option<u8> {
    PLATFORM_IDS
        .iter()
        .find(|(_, candidate)| *candidate == name)
        .map(|(id, _)| *id)
}

/// Name of a wire platform id.
pub fn platform_name(id: u8) -> Option<&'static str> {
    PLATFORM_IDS
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .map(|(_, name)| *name)
}

/// Wire id of a core dylib id from [`CORE_IDS`].
pub fn core_id(id: &str) -> Option<u8> {
    CORE_IDS
        .iter()
        .find(|(_, candidate)| *candidate == id)
        .map(|(wire, _)| *wire)
}

/// Dylib id of a wire core id.
pub fn core_name(id: u8) -> Option<&'static str> {
    CORE_IDS
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .map(|(_, name)| *name)
}

/// Debug name of a packet kind.
pub fn kind_name(kind: u8) -> Option<&'static str> {
    PACKET_KINDS
        .iter()
        .find(|(candidate, _)| *candidate == kind)
        .map(|(_, name)| *name)
}

/// Whether `kind` is defined by V1.
pub fn is_known_kind(kind: u8) -> bool {
    kind_name(kind).is_some()
}
