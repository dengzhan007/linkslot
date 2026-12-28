//! Famicom four-pad room (host + up to three joiners).
//!
//! The implementation lives in `linkplay::room`; this module keeps the
//! historical path and adapts `slot_retro::RetroCore` to LinkPlay's minimal
//! [`FrameCore`] contract.

pub use linkplay::room::{
    ClientStep, FrameCore, HostStep, RoomClient, RoomError, RoomHost, MAX_JOINERS, MAX_SEATS,
};

/// Adapts a libretro core to LinkPlay's room-core contract.
pub struct CoreAdapter<'a>(pub &'a mut dyn slot_retro::RetroCore);

impl FrameCore for CoreAdapter<'_> {
    fn run_frame_pads(&mut self, pads: [slot_retro::ButtonMask; 4]) {
        self.0.run_frame_pads(pads);
    }

    fn restore_state(&mut self, state: &[u8]) -> bool {
        self.0.unserialize(state).is_ok()
    }

    fn restore_save_ram(&mut self, save: &[u8]) -> bool {
        self.0.load_save_ram(save).is_ok()
    }
}
