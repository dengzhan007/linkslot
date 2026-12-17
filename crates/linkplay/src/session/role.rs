//! Role and link-shape decisions that depend only on the local console, core
//! and running cart — never on a live wire or the frontend's app state.

use crate::session::pairing::cable_pairing;
use crate::sync::lockstep::Pairing;

/// Whether this console/game runs on the four-pad room path: the Famicom
/// (Four Score via fceumm) or an arcade set that really seats four (FBNeo
/// polls the extra ports itself).
pub fn four_pad_room(platform_is_fc: bool, arcade_room: bool) -> bool {
    platform_is_fc || arcade_room
}

/// Whether the session runs on the lockstep cable (state transfer and a joint
/// start) rather than gpSP's netpacket (each side's own save): a single-machine
/// or arcade cable link, or the mGBA core itself.
pub fn cable_link(single_machine_link: bool, arcade_link: bool, core_is_mgba: bool) -> bool {
    single_machine_link || arcade_link || core_is_mgba
}

/// The pairing identity for a link opened on this console: `PairedGba` unless
/// this is a single-machine/arcade cable link, otherwise the local machine
/// identity built from the platform, core, cart hash and device name.
pub fn link_pairing(
    single_machine_link: bool,
    arcade_link: bool,
    platform: u8,
    core: u8,
    rom: [u8; 32],
    device: &str,
) -> Pairing {
    if !(single_machine_link || arcade_link) {
        return Pairing::PairedGba;
    }
    cable_pairing(true, platform, core, rom, device)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_four_pad_room_is_famicom_or_a_four_seat_arcade_set() {
        assert!(four_pad_room(true, false));
        assert!(four_pad_room(false, true));
        assert!(four_pad_room(true, true));
        assert!(!four_pad_room(false, false));
    }

    #[test]
    fn the_cable_covers_single_machine_arcade_and_mgba() {
        assert!(cable_link(true, false, false));
        assert!(cable_link(false, true, false));
        assert!(cable_link(false, false, true));
        assert!(!cable_link(false, false, false));
    }

    #[test]
    fn the_pairing_is_paired_gba_except_on_cable_links() {
        // gpSP netpacket / non-cable link: both sides play their own save.
        assert_eq!(
            link_pairing(false, false, 4, 1, [7; 32], "LivingRoom"),
            Pairing::PairedGba
        );
        // Single-machine and arcade links carry this machine's identity.
        for (single, arcade) in [(true, false), (false, true)] {
            let pairing = link_pairing(single, arcade, 3, 2, [7; 32], "LivingRoom");
            assert_eq!(pairing, cable_pairing(true, 3, 2, [7; 32], "LivingRoom"));
            match pairing {
                Pairing::SingleMachine(hello) => {
                    assert_eq!(hello.platform, 3);
                    assert_eq!(hello.core, 2);
                    assert_eq!(hello.rom, [7; 32]);
                    assert_eq!(
                        hello.device[..10],
                        *b"LivingRoom",
                        "device name rides in HELLO"
                    );
                }
                Pairing::PairedGba => panic!("a cable link must be single-machine"),
            }
        }
    }
}
