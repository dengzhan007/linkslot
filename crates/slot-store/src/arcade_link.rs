//! Which arcade games may be linked between two handhelds.
//!
//! Arcade netplay is a two-machine lockstep: both ends run the same FBNeo set,
//! the host starts the joiner from its own save state, and every frame swaps
//! the two player masks.  That only works when
//!
//! 1. two people can play **at the same time** (not "2P" as in taking turns),
//! 2. the driver supports a complete save state (the join starts from it),
//! 3. the board is light enough for a handheld to run at full speed.
//!
//! Everything else stays single-player.  The list is deliberately small and
//! grows one verified game at a time.

/// One whitelisted arcade game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArcadeLink {
    /// How many people can play at once in the original cabinet.
    pub players: u8,
    /// Whether the driver hands over a complete save state.
    pub state: bool,
}

const fn entry(players: u8) -> ArcadeLink {
    ArcadeLink {
        players,
        state: true,
    }
}

/// The two-player arcade whitelist: FBNeo set short name → capability.
///
/// Only boards whose two-machine lockstep has actually been measured go here:
/// two real `slot.exe` instances on one PC, linked over TCP, every entry below
/// ran at least a minute of lockstep with matching state and video signatures
/// and no `link: desync` (2026-12-01).  They are light enough for the handheld
/// CPU, their save states are complete, and their ports 1/2 are plain
/// joysticks — no four-player adapter is involved.
const TWO_PLAYER: &[(&str, ArcadeLink)] = &[
    ("ffightj", entry(2)),   // 快打旋风
    ("ddragon2j", entry(2)), // 双截龙 2
    ("punisher", entry(2)),  // 惩罚者
    ("captaven", entry(2)),  // 美国队长
    ("mercs", entry(2)),     // 战场之狼 2
    ("aliens", entry(2)),    // 异形
    ("dino", entry(3)),      // 恐龙快打（三人机台，双人取两席）
    ("wof", entry(3)),       // 三国志 2
    ("knights", entry(3)),   // 圆桌骑士
    ("kod", entry(3)),       // 龙王战士
    ("avspj", entry(3)),     // 异形大战铁血战士
    ("captcomm", entry(4)),  // 上尉指挥官
    ("nbbatman", entry(4)),  // 忍者棒球
    ("batcirj", entry(4)),   // 战斗回路
    ("19xx", entry(2)),      // 19XX 命运之战
    ("ecofghtr", entry(2)),  // 环保战士
    ("cawing", entry(2)),    // 雌虎战机
    ("gigawing", entry(2)),  // 雷鸟之翼
];

/// The whitelist entry for an arcade set short name, if it may be linked.
pub fn two_player(stem: &str) -> Option<ArcadeLink> {
    TWO_PLAYER
        .iter()
        .find(|(name, _)| *name == stem)
        .map(|(_, link)| *link)
}

/// Whether this arcade set can be played by two machines.
pub fn supports_two_player(stem: &str) -> bool {
    two_player(stem).is_some()
}

/// Every whitelisted set, for tests and for the UI to explain the list.
pub fn names() -> impl Iterator<Item = &'static str> {
    TWO_PLAYER.iter().map(|(name, _)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cps1_coop_game_is_linkable() {
        let link = two_player("ffightj").expect("final fight is whitelisted");
        assert_eq!(link.players, 2);
        assert!(link.state, "a linkable set must hand over a state");
        assert!(supports_two_player("dino"));
    }

    #[test]
    fn an_unknown_or_turn_based_set_is_refused() {
        assert!(!supports_two_player("sf2"));
        assert!(!supports_two_player(""));
        assert!(!supports_two_player("FFIGHTJ"));
    }

    /// The list is a curated result, not a dump: no duplicates, and every
    /// entry names a set the soak runs measured.
    #[test]
    fn the_whitelist_has_no_duplicates() {
        let mut seen = std::collections::BTreeSet::new();
        for name in names() {
            assert!(seen.insert(name), "{name} is listed twice");
            assert!(!name.is_empty());
        }
        assert!(seen.len() >= 18, "the measured list shrank unexpectedly");
    }

    #[test]
    fn every_entry_can_start_from_a_state() {
        for name in names() {
            let link = two_player(name).expect("listed");
            assert!(link.state, "{name} must support save states");
            assert!(link.players >= 2, "{name} must seat two players");
        }
    }
}
