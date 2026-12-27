mod core;
mod ffi;
pub mod fastrom;
mod libretro;
mod link;
mod mock;
mod rumble;

pub use core::{
    AvInfo, ButtonMask, CoreError, RetroCore, Stick, GBA_H, GBA_W, MAX_FRAME_H, MAX_FRAME_W,
};
pub use ffi::{
    MEMORY_SYSTEM_RAM, NETPACKET_BROADCAST, NETPACKET_FLUSH_HINT, NETPACKET_RELIABLE,
    NETPACKET_UNRELIABLE, NETPACKET_UNSEQUENCED,
};
pub use libretro::{LibretroCore, OpenOptions};
pub use link::{Link, LinkChannel, LinkStats, LoopbackLink};
pub use mock::MockCore;
pub use rumble::Rumble;
