//! Follow-the-host policy: when the peer plays a different cart (or the same
//! cart on another core) should the joiner be offered a switch, wait, or do
//! nothing?
//!
//! The frontend owns the cart lookup, the core registry, the dialogs and the
//! actual refusal packets; this module decides the pure questions around them.

use crate::proto::v1::GameStart;

/// Whether `own` and `peer` are the same cart on a different core: the host's
/// state blob is core-specific, so the joiner has to adopt the host's core.
pub fn same_cart_other_core(own: &GameStart, peer: &GameStart) -> bool {
    own.platform == peer.platform && own.rom == peer.rom && own.core != peer.core
}

/// The `(peer.rom, own.core, peer.core)` key remembered for a mismatch notice,
/// or `None` when this is not a same-cart core mismatch at all.
pub fn core_mismatch_key(own: &GameStart, peer: &GameStart) -> Option<([u8; 32], u8, u8)> {
    same_cart_other_core(own, peer).then_some((peer.rom, own.core, peer.core))
}

/// Outcome of registering a same-cart core mismatch against the remembered key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreMismatch {
    /// Key to store as "last mismatch noted".
    pub key: ([u8; 32], u8, u8),
    /// True the first time this key is seen (the only time the UI/log acts).
    pub first: bool,
}

/// Register a same-cart core mismatch: `None` when the pair is not one.
/// `noted` is the previously stored key (`None` initially).
pub fn register_core_mismatch(
    own: Option<&GameStart>,
    peer: &GameStart,
    noted: Option<([u8; 32], u8, u8)>,
) -> Option<CoreMismatch> {
    let own = own?;
    let key = core_mismatch_key(own, peer)?;
    Some(CoreMismatch {
        key,
        first: noted != Some(key),
    })
}

/// Whether the joiner should go on to check a follow offer at all.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FollowGate {
    /// Nothing to do now: the UI is already asking, this ROM is already being
    /// followed, this side is the host, or the peer runs the same game.
    Skip,
    /// Continue: handle same-cart/different-core first, then offer or refuse.
    CheckMismatch,
}

/// Gate for a joiner's follow offer. The host never asks to follow; a joiner
/// that already agreed to follow this ROM or is being asked does nothing; a
/// peer running the same game needs no follow.
pub fn follow_gate(
    own: Option<&GameStart>,
    peer: &GameStart,
    is_host: bool,
    follow_pending: bool,
    following_rom: Option<[u8; 32]>,
) -> FollowGate {
    if follow_pending || following_rom == Some(peer.rom) || is_host {
        return FollowGate::Skip;
    }
    if own.is_some_and(|own| own.agrees(peer)) {
        return FollowGate::Skip;
    }
    FollowGate::CheckMismatch
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str, core: u8, rom: [u8; 32]) -> GameStart {
        GameStart {
            platform: 0,
            core,
            rom,
            name: name.into(),
        }
    }

    #[test]
    fn same_cart_on_another_core_is_a_mismatch_but_other_roms_are_not() {
        let own = game("Ruby", 1, [1; 32]);
        let other_core = game("Ruby", 2, [1; 32]);
        let other_rom = game("Sapphire", 1, [2; 32]);
        let other_platform = GameStart {
            platform: 1,
            ..other_core.clone()
        };
        assert!(same_cart_other_core(&own, &other_core));
        assert!(
            !same_cart_other_core(&own, &own),
            "same core is not a mismatch"
        );
        assert!(!same_cart_other_core(&own, &other_rom));
        assert!(!same_cart_other_core(&own, &other_platform));
        assert_eq!(core_mismatch_key(&own, &other_core), Some(([1; 32], 1, 2)));
        assert_eq!(core_mismatch_key(&own, &other_rom), None);
    }

    #[test]
    fn only_the_first_registration_of_a_key_is_marked_first() {
        let own = game("Ruby", 1, [1; 32]);
        let peer = game("Ruby", 2, [1; 32]);
        let first = register_core_mismatch(Some(&own), &peer, None).expect("mismatch");
        assert_eq!(first.key, ([1; 32], 1, 2));
        assert!(first.first);
        let again = register_core_mismatch(Some(&own), &peer, Some(first.key)).unwrap();
        assert!(!again.first, "the same mismatch must not repeat the notice");
        // Another peer core is a new key.
        let third = game("Ruby", 3, [1; 32]);
        assert!(
            register_core_mismatch(Some(&own), &third, Some(first.key))
                .unwrap()
                .first
        );
        // Not a mismatch / no local game: nothing to register.
        assert!(register_core_mismatch(None, &peer, None).is_none());
        assert!(register_core_mismatch(Some(&own), &own, None).is_none());
    }

    #[test]
    fn a_joiner_is_only_offered_a_follow_when_it_is_not_already_busy() {
        let own = game("Contra", 2, [7; 32]);
        let peer = game("Mario", 2, [8; 32]);
        assert_eq!(
            follow_gate(Some(&own), &peer, false, false, None),
            FollowGate::CheckMismatch
        );
        // Host never follows the joiner.
        assert_eq!(
            follow_gate(Some(&own), &peer, true, false, None),
            FollowGate::Skip
        );
        // A question is already on screen.
        assert_eq!(
            follow_gate(Some(&own), &peer, false, true, None),
            FollowGate::Skip
        );
        // A switch to this very ROM is already in flight.
        assert_eq!(
            follow_gate(Some(&own), &peer, false, false, Some(peer.rom)),
            FollowGate::Skip
        );
        // A different ROM being followed does not block a new offer.
        assert_eq!(
            follow_gate(Some(&own), &peer, false, false, Some([9; 32])),
            FollowGate::CheckMismatch
        );
        // Same game: nothing to follow.
        assert_eq!(
            follow_gate(Some(&own), &own, false, false, None),
            FollowGate::Skip
        );
        // No local game yet: the gate opens (consider_follow finds no cart and refuses).
        assert_eq!(
            follow_gate(None, &peer, false, false, None),
            FollowGate::CheckMismatch
        );
    }
}
