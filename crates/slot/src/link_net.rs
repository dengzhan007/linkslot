//! TCP transport for the link feature.
//!
//! The implementation lives in `linkplay::transport::tcp`; this module keeps
//! the historical path so the frontend and its tests are unchanged.

pub use linkplay::transport::tcp::{Cancel, RoomListener, TcpLink, HOST_BOUND, ROOM_JOINERS};
