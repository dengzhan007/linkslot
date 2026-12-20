//! Transport layer: the frame [`Channel`] contract, TCP framing, same-LAN
//! discovery and the device radio helper.
//!
//! Everything here is UI-free and independent of any frontend. `tcp` and
//! `discovery` need only `std`; `hotspot` is behind the optional `device`
//! feature because it drives the card's shell scripts.

pub mod channel;
pub mod discovery;
pub mod hello_watch;
pub mod hotspot;
pub mod loopback;
pub mod replay;
pub mod tcp;

pub use channel::{Channel, NETPACKET_RELIABLE};
pub use hello_watch::{HelloWatch, HelloWatchWire};
pub use replay::ReplayLink;
pub use tcp::Cancel;
