//! Same-Wi-Fi link discovery.
//!
//! The implementation lives in `linkplay::transport::discovery`; this module
//! keeps the historical path so the frontend and its tests are unchanged.

pub use linkplay::transport::discovery::{advertise, discover, HostAdvert};
