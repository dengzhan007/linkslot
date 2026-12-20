//! LinkPlay Protocol **V1** — the frozen wire format.
//!
//! V1 corresponds to wire revision 4 (`LINK_PROTOCOL_VERSION`) with HELLO
//! revision 2 (`HELLO_VERSION`). Everything here is pure: encoding takes plain
//! values and returns bytes, decoding takes bytes and returns plain values.
//! Nothing touches the filesystem, sockets, UI, or an emulator core, so the
//! format can be re-implemented in any language from
//! `doc/link-protocol.md` + `tests/vectors/v1.json`.
//!
//! Pad masks are raw `u16` (bit 0–11 defined, 12–15 reserved zero). A frontend
//! adapts its own input type at the boundary.

pub mod codec;
pub mod consts;
pub mod vectors;

pub use codec::*;
pub use consts::*;
pub use vectors::*;
