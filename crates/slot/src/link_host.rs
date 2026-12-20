//! Frontend adapter: a libretro core exposed through LinkPlay's [`Host`] boundary.
//!
//! This is the smallest piece of the P4 wiring: `LockstepEngine` (and later the
//! `Session` facade) only talks to `linkplay::engine::Host`; this struct maps
//! that onto `slot_retro::RetroCore` so libretro cores can drive an engine.

use linkplay::engine::{Event, Host, HostError};
use linkplay::input::ButtonMask;
use slot_retro::RetroCore;

/// Borrows a libretro core as a LinkPlay [`Host`].
///
/// The caller owns the frame counter and the local pads: update them with
/// [`CoreHost::set_frame`] / [`CoreHost::set_pads`] before ticking the engine,
/// and apply a returned `Step::RunFrame` by calling the core with those pads.
pub struct CoreHost<'a> {
    core: &'a mut dyn RetroCore,
    frame: u64,
    pads: [ButtonMask; 4],
}

impl<'a> CoreHost<'a> {
    pub fn new(core: &'a mut dyn RetroCore, frame: u64) -> Self {
        CoreHost {
            core,
            frame,
            pads: [ButtonMask::default(); 4],
        }
    }

    /// Set the current frame number (the engine's shared frame counter).
    pub fn set_frame(&mut self, frame: u64) {
        self.frame = frame;
    }

    /// Set the local input masks for every seat (seat 0 = P1).
    pub fn set_pads(&mut self, pads: [ButtonMask; 4]) {
        self.pads = pads;
    }

    /// Borrow the wrapped core again (for example to run the frame after a
    /// `Step::RunFrame`).
    pub fn core_mut(&mut self) -> &mut dyn RetroCore {
        self.core
    }
}

impl Host for CoreHost<'_> {
    fn frame(&self) -> u64 {
        self.frame
    }

    fn poll_input(&mut self) -> [ButtonMask; 4] {
        self.pads
    }

    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        self.core
            .serialize()
            .map_err(|error| HostError::SaveState(error.to_string()))
    }

    fn load_state(&mut self, state: &[u8]) -> Result<(), HostError> {
        self.core
            .unserialize(state)
            .map_err(|error| HostError::LoadState(error.to_string()))
    }

    fn save_ram(&mut self) -> Option<Vec<u8>> {
        self.core.save_ram()
    }

    fn load_save_ram(&mut self, save: &[u8]) -> Result<(), HostError> {
        self.core
            .load_save_ram(save)
            .map_err(|error| HostError::LoadState(error.to_string()))
    }

    fn on_event(&mut self, _event: &Event) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use slot_retro::MockCore;
    use std::path::Path;

    #[test]
    fn frame_and_pads_come_from_the_caller() {
        let mut core = MockCore::new();
        let mut host = CoreHost::new(&mut core, 41);
        assert_eq!(host.frame(), 41);
        let pads = [
            ButtonMask(ButtonMask::A),
            ButtonMask(ButtonMask::B),
            ButtonMask::default(),
            ButtonMask::default(),
        ];
        host.set_pads(pads);
        assert_eq!(host.poll_input(), pads);
        host.set_frame(42);
        assert_eq!(host.frame(), 42);
        host.on_event(&Event::Phase(linkplay::engine::Phase::Playing));
    }

    #[test]
    fn state_round_trips_through_the_libretro_core() {
        let mut core = MockCore::new().with_state_bytes(32);
        core.run_frame_pads([ButtonMask(ButtonMask::START); 4]);
        let saved = {
            let mut host = CoreHost::new(&mut core, 0);
            host.save_state().expect("mock serialize")
        };
        assert_eq!(saved.len(), 32);
        let mut fresh = MockCore::new().with_state_bytes(32);
        {
            let mut host = CoreHost::new(&mut fresh, 0);
            host.load_state(&saved).expect("mock unserialize");
        }
        assert_eq!(fresh.frames(), core.frames());
    }

    #[test]
    fn a_rejected_state_is_reported_as_a_host_error() {
        let mut core = MockCore::new().with_state_bytes(32);
        let mut host = CoreHost::new(&mut core, 0);
        assert!(matches!(
            host.load_state(&[1, 2, 3]),
            Err(HostError::LoadState(_))
        ));
    }

    #[test]
    fn battery_save_is_forwarded_only_when_the_core_has_one() {
        let mut core = MockCore::new();
        // No ROM loaded: the mock has no SRAM yet.
        {
            let mut host = CoreHost::new(&mut core, 0);
            assert!(host.save_ram().is_none());
            assert!(matches!(
                host.load_save_ram(&[0u8; 8]),
                Err(HostError::LoadState(_))
            ));
        }
        core.load(Path::new("test.gba")).expect("mock load");
        let mut host = CoreHost::new(&mut core, 0);
        let save = vec![7u8; 8 * 1024];
        host.load_save_ram(&save).expect("matching SRAM size");
        assert_eq!(host.save_ram(), Some(save.clone()));
        // Wrong size is rejected.
        assert!(matches!(
            host.load_save_ram(&[0u8; 4]),
            Err(HostError::LoadState(_))
        ));
        assert_eq!(host.core_mut().save_ram(), Some(save));
    }
}
