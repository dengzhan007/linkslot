//! Per-player button merging.
//!
//! Every logical button a player can see is the OR of its sources' mappings.
//! P1 has the built-in pad plus at most one external pad; P2–P4 have at most
//! one source each, so the same structure covers them without a special case.
//! An `Up` is only forwarded when the last source holding that button lets go,
//! and a disconnected source only removes its own contribution.

use std::collections::{BTreeMap, BTreeSet};

use slot_input::Btn;
use slot_retro::Stick;
use slot_store::{ControllerId, PlayerSlot};

/// One player's sources and the buttons they are holding.
#[derive(Default)]
pub struct SlotState {
    sources: BTreeSet<ControllerId>,
    held: BTreeMap<Btn, BTreeSet<ControllerId>>,
}

impl SlotState {
    pub fn add_source(&mut self, source: &ControllerId) {
        self.sources.insert(source.clone());
    }

    pub fn remove_source(&mut self, source: &ControllerId) {
        self.sources.remove(source);
    }

    pub fn has_source(&self, source: &ControllerId) -> bool {
        self.sources.contains(source)
    }

    /// Record a press.  True only for the source that takes the button from
    /// released to held; a second source pressing the same button is swallowed
    /// but still tracked, so the release gate stays correct.
    pub fn press(&mut self, source: &ControllerId, btn: Btn) -> bool {
        let set = self.held.entry(btn).or_default();
        if !set.insert(source.clone()) {
            return false;
        }
        set.len() == 1
    }

    /// Record a release.  True only when no source holds the button any more.
    pub fn release(&mut self, source: &ControllerId, btn: Btn) -> bool {
        let Some(set) = self.held.get_mut(&btn) else {
            return false;
        };
        if !set.remove(source) {
            return false;
        }
        if !set.is_empty() {
            return false;
        }
        self.held.remove(&btn);
        true
    }

    /// Drop every contribution of one source; returns the buttons that went
    /// from held to released because of it.
    pub fn release_all(&mut self, source: &ControllerId) -> Vec<Btn> {
        let mut released = Vec::new();
        for (btn, set) in &mut self.held {
            if set.remove(source) && set.is_empty() {
                released.push(*btn);
            }
        }
        self.held.retain(|_, set| !set.is_empty());
        released
    }

    pub fn held(&self, btn: Btn) -> bool {
        self.held.contains_key(&btn)
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }
}

/// Routes a source's logical buttons into its player slot and merges them.
#[derive(Default)]
pub struct PlayerRouter {
    slots: [SlotState; 4],
    assigned: BTreeMap<ControllerId, PlayerSlot>,
    source_sticks: BTreeMap<ControllerId, Stick>,
    slot_sticks: [Stick; 4],
}

fn index(slot: PlayerSlot) -> Option<usize> {
    match slot {
        PlayerSlot::P1 => Some(0),
        PlayerSlot::P2 => Some(1),
        PlayerSlot::P3 => Some(2),
        PlayerSlot::P4 => Some(3),
        PlayerSlot::None => None,
    }
}

impl PlayerRouter {
    /// Assign a source to a player slot.  A move releases the source's old
    /// contributions first; the returned edges must be sent to the old player
    /// so a slot change cannot strand a button.
    pub fn assign(&mut self, source: ControllerId, slot: PlayerSlot) -> Vec<(PlayerSlot, Btn)> {
        let old = self.assigned.insert(source.clone(), slot);
        let mut released = Vec::new();
        if let Some(old_slot) = old {
            if old_slot != slot {
                if let Some(i) = index(old_slot) {
                    for btn in self.slots[i].release_all(&source) {
                        released.push((old_slot, btn));
                    }
                    self.slots[i].remove_source(&source);
                    self.recompute_stick(i);
                }
            }
        }
        if let Some(i) = index(slot) {
            self.slots[i].add_source(&source);
            self.recompute_stick(i);
        }
        released
    }

    pub fn slot_of(&self, source: &ControllerId) -> PlayerSlot {
        self.assigned
            .get(source)
            .copied()
            .unwrap_or(PlayerSlot::None)
    }

    /// A source's press, gated by the player-wide OR.  An unassigned source
    /// contributes nothing.
    pub fn press(&mut self, source: &ControllerId, btn: Btn) -> bool {
        match self
            .assigned
            .get(source)
            .copied()
            .and_then(index)
            .map(|i| self.slots[i].press(source, btn))
        {
            Some(forward) => forward,
            None => false,
        }
    }

    /// A source's release, gated by the player-wide OR.
    pub fn release(&mut self, source: &ControllerId, btn: Btn) -> bool {
        match self
            .assigned
            .get(source)
            .copied()
            .and_then(index)
            .map(|i| self.slots[i].release(source, btn))
        {
            Some(forward) => forward,
            None => false,
        }
    }

    /// Remove a disconnected source from its slot.  Returns the buttons that
    /// it alone held; contributions of any other source stay untouched.
    pub fn disconnect(&mut self, source: &ControllerId) -> Vec<(PlayerSlot, Btn)> {
        let Some(slot) = self.assigned.remove(source) else {
            return Vec::new();
        };
        let Some(i) = index(slot) else {
            return Vec::new();
        };
        let released = self.slots[i]
            .release_all(source)
            .into_iter()
            .map(|btn| (slot, btn))
            .collect();
        self.slots[i].remove_source(source);
        self.source_sticks.remove(source);
        self.recompute_stick(i);
        released
    }

    /// Drop one source's contributions without removing its assignment.
    pub fn clear_source(&mut self, source: &ControllerId) -> Vec<(PlayerSlot, Btn)> {
        let Some(slot) = self.assigned.get(source).copied() else {
            return Vec::new();
        };
        let Some(i) = index(slot) else {
            return Vec::new();
        };
        self.slots[i]
            .release_all(source)
            .into_iter()
            .map(|btn| (slot, btn))
            .collect()
    }

    /// Update one source's analog stick.  The player sees the strongest
    /// magnitude on each axis, so two P1 sources cannot sum past full scale.
    pub fn set_stick(&mut self, source: &ControllerId, stick: Stick) {
        self.source_sticks.insert(source.clone(), stick);
        if let Some(i) = self.assigned.get(source).copied().and_then(index) {
            self.recompute_stick(i);
        }
    }

    /// The analog stick currently seen by one player.  Missing/unassigned
    /// players read as centred.
    pub fn stick(&self, slot: PlayerSlot) -> Stick {
        index(slot).map_or(Stick::ZERO, |i| self.slot_sticks[i])
    }

    pub fn source_stick(&self, source: &ControllerId) -> Stick {
        self.source_sticks.get(source).copied().unwrap_or(Stick::ZERO)
    }

    pub fn held(&self, slot: PlayerSlot, btn: Btn) -> bool {
        index(slot).is_some_and(|i| self.slots[i].held(btn))
    }

    fn recompute_stick(&mut self, at: usize) {
        let mut merged = Stick::ZERO;
        for (source, slot) in &self.assigned {
            if index(*slot) != Some(at) {
                continue;
            }
            let Some(&stick) = self.source_sticks.get(source) else {
                continue;
            };
            merged.x = strongest(merged.x, stick.x);
            merged.y = strongest(merged.y, stick.y);
            merged.rx = strongest(merged.rx, stick.rx);
            merged.ry = strongest(merged.ry, stick.ry);
        }
        self.slot_sticks[at] = merged;
    }
}

fn strongest(one: i16, two: i16) -> i16 {
    if i32::from(two).abs() > i32::from(one).abs() {
        two
    } else {
        one
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin() -> ControllerId {
        ControllerId::builtin()
    }

    fn external(key: &str) -> ControllerId {
        ControllerId::external(key)
    }

    /// The plan's P1 OR rule: the first source's Down is the only Down; the
    /// last source's Up is the only Up.
    #[test]
    fn p1_merges_two_sources_with_or() {
        let mut router = PlayerRouter::default();
        let pad = external("bt:B1:3B:A9:BE:7B:4A");
        router.assign(builtin(), PlayerSlot::P1);
        router.assign(pad.clone(), PlayerSlot::P1);

        assert!(router.press(&builtin(), Btn::A), "first Down was swallowed");
        assert!(
            !router.press(&pad, Btn::A),
            "second source opening the same button must not re-fire it"
        );
        assert!(!router.release(&builtin(), Btn::A), "an Up escaped early");
        assert!(router.held(PlayerSlot::P1, Btn::A));
        assert!(router.release(&pad, Btn::A), "the last Up was swallowed");
        assert!(!router.held(PlayerSlot::P1, Btn::A));
    }

    /// A source that pressed while the other already held must still be
    /// tracked, or its Up would cut the button out from under the holder.
    #[test]
    fn a_suppressed_press_still_counts_for_the_release_gate() {
        let mut router = PlayerRouter::default();
        let pad = external("bt:B1:3B:A9:BE:7B:4A");
        router.assign(builtin(), PlayerSlot::P1);
        router.assign(pad.clone(), PlayerSlot::P1);

        assert!(router.press(&pad, Btn::Start));
        assert!(!router.press(&builtin(), Btn::Start));
        assert!(
            !router.release(&pad, Btn::Start),
            "the builtin still holds it"
        );
        assert!(router.held(PlayerSlot::P1, Btn::Start));
        assert!(router.release(&builtin(), Btn::Start));
        assert!(!router.held(PlayerSlot::P1, Btn::Start));
    }

    #[test]
    fn a_disconnect_only_releases_that_source() {
        let mut router = PlayerRouter::default();
        let pad = external("bt:B1:3B:A9:BE:7B:4A");
        router.assign(builtin(), PlayerSlot::P1);
        router.assign(pad.clone(), PlayerSlot::P1);

        assert!(router.press(&builtin(), Btn::A));
        assert!(!router.press(&pad, Btn::A));
        assert!(router.press(&pad, Btn::B));
        let released = router.disconnect(&pad);
        assert_eq!(released, vec![(PlayerSlot::P1, Btn::B)]);
        assert!(
            router.held(PlayerSlot::P1, Btn::A),
            "the builtin's A went with the other pad"
        );
        assert!(router.release(&builtin(), Btn::A));
    }

    #[test]
    fn players_never_share_held_state() {
        let mut router = PlayerRouter::default();
        let one = external("bt:one");
        let two = external("bt:two");
        router.assign(builtin(), PlayerSlot::P1);
        router.assign(one.clone(), PlayerSlot::P2);
        router.assign(two.clone(), PlayerSlot::P3);

        assert!(router.press(&builtin(), Btn::A));
        assert!(router.press(&one, Btn::A));
        assert!(router.press(&two, Btn::A));
        assert_eq!(router.disconnect(&one), vec![(PlayerSlot::P2, Btn::A)]);
        assert!(router.held(PlayerSlot::P1, Btn::A));
        assert!(!router.held(PlayerSlot::P2, Btn::A));
        assert!(router.held(PlayerSlot::P3, Btn::A));
    }

    #[test]
    fn unassigned_controllers_contribute_nothing() {
        let mut router = PlayerRouter::default();
        let pad = external("bt:idle");
        router.assign(pad.clone(), PlayerSlot::None);
        assert!(!router.press(&pad, Btn::A));
        assert!(!router.held(PlayerSlot::P1, Btn::A));
        assert!(router.disconnect(&pad).is_empty());
    }

    #[test]
    fn moving_a_slot_releases_the_old_players_buttons() {
        let mut router = PlayerRouter::default();
        let pad = external("bt:move");
        router.assign(pad.clone(), PlayerSlot::P1);
        assert!(router.press(&pad, Btn::A));
        let released = router.assign(pad.clone(), PlayerSlot::P2);
        assert_eq!(released, vec![(PlayerSlot::P1, Btn::A)]);
        assert!(!router.held(PlayerSlot::P1, Btn::A));
        assert!(!router.held(PlayerSlot::P2, Btn::A));
        assert!(router.press(&pad, Btn::A), "the moved pad cannot press");
        assert!(router.held(PlayerSlot::P2, Btn::A));
    }

    #[test]
    fn p1_sticks_use_the_strongest_source_and_survive_the_other_disconnect() {
        let mut router = PlayerRouter::default();
        let pad = external("bt:stick");
        router.assign(builtin(), PlayerSlot::P1);
        router.assign(pad.clone(), PlayerSlot::P1);
        router.set_stick(
            &builtin(),
            Stick {
                x: 1200,
                y: -400,
                rx: 0,
                ry: 0,
            },
        );
        router.set_stick(
            &pad,
            Stick {
                x: -2200,
                y: 300,
                rx: 4000,
                ry: -5000,
            },
        );
        assert_eq!(
            router.stick(PlayerSlot::P1),
            Stick {
                x: -2200,
                y: -400,
                rx: 4000,
                ry: -5000
            }
        );

        router.disconnect(&pad);
        assert_eq!(
            router.stick(PlayerSlot::P1),
            Stick {
                x: 1200,
                y: -400,
                rx: 0,
                ry: 0
            },
            "the built-in stick went with the external pad"
        );
    }

    #[test]
    fn a_stick_is_removed_when_its_source_moves_away() {
        let mut router = PlayerRouter::default();
        let pad = external("bt:move-stick");
        router.assign(pad.clone(), PlayerSlot::P1);
        router.set_stick(
            &pad,
            Stick {
                x: 9000,
                y: 0,
                rx: 0,
                ry: 0,
            },
        );
        assert_eq!(router.stick(PlayerSlot::P1).x, 9000);
        router.assign(pad.clone(), PlayerSlot::P2);
        assert_eq!(router.stick(PlayerSlot::P1), Stick::ZERO);
        assert_eq!(router.stick(PlayerSlot::P2).x, 9000);
    }
}
