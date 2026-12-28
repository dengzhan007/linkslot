//! Which kind of cable pairing a game uses.
//!
//! A Famicom / Super Famicom / Mega Drive (one machine, two pads) and arcade
//! cabinets carry the game's identity in a `HELLO` (`SingleMachine`); a paired
//! GBA link uses mGBA's two-GBA mode (`PairedGba`). The frontend reads the
//! cart hash and device name; LinkPlay shapes the `Pairing` value.

use crate::proto::v1::{Hello, HELLO_DEVICE, HELLO_VERSION};
use crate::sync::lockstep::Pairing;

/// Build the `SingleMachine` HELLO pairing from already-resolved identity
/// fields (`platform` / `core` are the wire ids, `device` the friendly name).
pub fn single_machine_pairing(platform: u8, core: u8, rom: [u8; 32], device: &str) -> Pairing {
    let hello = Hello {
        version: HELLO_VERSION,
        platform,
        core,
        rom,
        device: [0; HELLO_DEVICE],
    }
    .named(device);
    Pairing::SingleMachine(hello)
}

/// The cable pairing for the current game: `SingleMachine` when the core is a
/// single-machine link (FC/SFC/MD or arcade), otherwise mGBA's `PairedGba`.
pub fn cable_pairing(
    single_machine: bool,
    platform: u8,
    core: u8,
    rom: [u8; 32],
    device: &str,
) -> Pairing {
    if single_machine {
        single_machine_pairing(platform, core, rom, device)
    } else {
        Pairing::PairedGba
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_machine_pairing_carries_the_identity_and_device_name() {
        let pairing = single_machine_pairing(3, 2, [7; 32], "LivingRoom");
        match pairing {
            Pairing::SingleMachine(hello) => {
                assert_eq!(hello.version, HELLO_VERSION);
                assert_eq!(hello.platform, 3);
                assert_eq!(hello.core, 2);
                assert_eq!(hello.rom, [7; 32]);
                assert_eq!(hello.device_name(), "LivingRoom");
                assert!(hello.agrees(&hello));
            }
            other => panic!("expected SingleMachine, got {other:?}"),
        }
    }

    #[test]
    fn a_paired_core_always_uses_paired_gba() {
        assert_eq!(cable_pairing(false, 0, 0, [9; 32], "x"), Pairing::PairedGba);
        match cable_pairing(true, 4, 3, [1; 32], "SFC") {
            Pairing::SingleMachine(hello) => {
                assert_eq!(hello.platform, 4);
                assert_eq!(hello.core, 3);
                assert_eq!(hello.rom, [1; 32]);
            }
            other => panic!("expected SingleMachine, got {other:?}"),
        }
    }

    #[test]
    fn long_device_names_are_cut_on_a_character_boundary() {
        let pairing = single_machine_pairing(
            3,
            2,
            [0; 32],
            "  \u{9b42}\u{9b42}\u{9b42}\u{9b42}\u{9b42}\u{9b42}  ",
        );
        let Pairing::SingleMachine(hello) = pairing else {
            panic!("expected SingleMachine");
        };
        // 15-byte device field holds five 3-byte characters.
        assert_eq!(
            hello.device_name(),
            "\u{9b42}\u{9b42}\u{9b42}\u{9b42}\u{9b42}"
        );
    }
}
