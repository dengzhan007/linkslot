//! LinkPlay — the link-session protocol and runtime extracted from linkSlot.
//!
//! The crate is deliberately free of UI and frontend dependencies. Today it
//! carries the frozen V1 wire protocol ([`proto::v1`]); the transport, room,
//! lockstep and session layers move here in later phases (P1–P4 of
//! `doc/linkplay-design.md`).
//!
//! Protocol versioning: LinkPlay Protocol **V1** is wire revision 4 with
//! HELLO revision 2 (`LINK_PROTOCOL_VERSION` / `HELLO_VERSION`).

pub mod proto;
