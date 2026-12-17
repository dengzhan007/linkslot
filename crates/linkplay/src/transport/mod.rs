//! Transport layer: the frame [`Channel`] contract, TCP framing, same-LAN
//! discovery and the device radio helper.
//!
//! Everything here is UI-free and independent of any frontend. `tcp` and
//! `discovery` need only `std`; `hotspot` is behind the optional `device`
//! feature because it drives the card's shell scripts.

pub mod channel;
pub mod discovery;
pub mod hotspot;
pub mod loopback;
pub mod tcp;

pub use channel::{Channel, NETPACKET_RELIABLE};
pub use tcp::Cancel;
