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

use std::collections::BTreeMap;
use std::path::Path;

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

// ---------------------------------------------------------------- extensions
//
// The table above is only the fallback: a card may add sets without a new
// build, so the whitelist can ship as data.  Two optional files are merged on
// top of it, later ones winning:
//
// 1. the arcade platform pack,
//    `System/linkSlot/extensions/platforms/<pack-id>/metadata/arcade-link.json`
// 2. the whitelist mod, `linkSlot/mods/arcade-link/arcade-link.json`
//
// Both use the same shape:
//
// ```json
// { "schema": 1, "sets": [ { "set": "mslug", "players": 2, "verified": "2026-12-01" } ] }
// ```
//
// `"disabled": true` removes a set (including a built-in one) instead of
// adding it.  Anything unusable — an empty name, an oversized one, a broken
// file — is skipped with one log line; a bad extension must never make linking
// impossible, it can only fail to add games.

/// Where a platform pack keeps its metadata.
const PACK_METADATA: &str = "System/linkSlot/extensions/platforms";
/// The whitelist mod's id and its data file inside the card.
pub const MOD_ID: &str = "arcade-link";
const MODS_DIR: &str = "linkSlot/mods";
const MOD_FILE: &str = "arcade-link.json";
const MAX_SETS: usize = 1024;
const MAX_NAME: usize = 64;

/// The whitelist as loaded for one card: built-ins plus whatever the pack and
/// the mod add or remove.
#[derive(Clone, Debug, Default)]
pub struct ArcadeLinks {
    sets: BTreeMap<String, ArcadeLink>,
}

#[derive(serde::Deserialize)]
struct LinkFile {
    #[serde(default)]
    #[allow(dead_code)]
    schema: u32,
    #[serde(default)]
    sets: Vec<LinkSet>,
}

#[derive(serde::Deserialize)]
struct LinkSet {
    #[serde(default)]
    set: String,
    #[serde(default)]
    players: u8,
    #[serde(default)]
    disabled: bool,
    /// `false` would mark a driver without complete save states; every set
    /// that passes the soak has them, so the field is optional.
    #[serde(default)]
    state: Option<bool>,
    #[serde(default)]
    #[allow(dead_code)]
    verified: String,
}

impl ArcadeLinks {
    /// Only the table compiled into the program.
    pub fn builtin() -> Self {
        Self {
            sets: TWO_PLAYER
                .iter()
                .map(|(name, link)| ((*name).to_string(), *link))
                .collect(),
        }
    }

    /// Built-ins plus this card's pack and mod files.  Call it once per boot and
    /// again when packs or mods change: it reads files.
    pub fn load(root: &Path) -> Self {
        let mut links = Self::builtin();
        if let Some(path) = pack_file(root) {
            links.apply(&path);
        }
        if let Some(path) = mod_file(root) {
            links.apply(&path);
        }
        links
    }

    pub fn supports_two_player(&self, stem: &str) -> bool {
        self.sets.contains_key(stem)
    }

    pub fn two_player(&self, stem: &str) -> Option<ArcadeLink> {
        self.sets.get(stem).copied()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.sets.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.sets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }

    fn apply(&mut self, path: &Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("slot: arcade link: {}: {error}", path.display());
                }
                return;
            }
        };
        // A mod edited on Windows usually starts with a UTF-8 BOM.
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let file: LinkFile = match serde_json::from_str(text) {
            Ok(file) => file,
            Err(error) => {
                eprintln!("slot: arcade link: {}: {error}", path.display());
                return;
            }
        };
        if file.sets.len() > MAX_SETS {
            eprintln!(
                "slot: arcade link: {}: {} sets (max {MAX_SETS}), ignored",
                path.display(),
                file.sets.len()
            );
            return;
        }
        let mut added = 0usize;
        let mut removed = 0usize;
        for set in file.sets {
            let name = set.set.trim();
            if name.is_empty() || name.len() > MAX_NAME {
                continue;
            }
            if set.disabled {
                if self.sets.remove(name).is_some() {
                    removed += 1;
                }
                continue;
            }
            self.sets.insert(
                name.to_string(),
                ArcadeLink {
                    players: set.players.clamp(1, 4),
                    state: set.state.unwrap_or(true),
                },
            );
            added += 1;
        }
        eprintln!(
            "slot: arcade link: {}: +{added} -{removed} ({} total)",
            path.display(),
            self.sets.len()
        );
    }
}

/// The arcade platform pack's optional whitelist file.
fn pack_file(root: &Path) -> Option<std::path::PathBuf> {
    let record = crate::platform_packs::records(root).into_iter().find(|record| {
        record.kind.trim().eq_ignore_ascii_case("platform")
            && record
                .platforms
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case("arcade"))
    })?;
    Some(
        root.join(PACK_METADATA)
            .join(record.id)
            .join("metadata")
            .join(MOD_FILE),
    )
}

/// The whitelist mod's data file, when the mod is installed and enabled.
fn mod_file(root: &Path) -> Option<std::path::PathBuf> {
    let dir = root.join(MODS_DIR).join(MOD_ID);
    let meta = std::fs::read_to_string(dir.join("mod.json")).ok()?;
    let enabled = serde_json::from_str::<serde_json::Value>(&meta)
        .ok()?
        .get("enabled")
        .and_then(|enabled| enabled.as_bool())
        .unwrap_or(true);
    enabled.then(|| dir.join(MOD_FILE))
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

    fn write(path: &std::path::Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A pack record is what makes the loader look inside the pack metadata.
    fn pack_record(root: &std::path::Path) {
        write(
            &root.join("linkSlot/Config/packs/installed.json"),
            r#"[{"kind":"platform","platforms":["arcade"],"cores":["fbneo"],"id":"cps1"}]"#,
        );
    }

    #[test]
    fn only_the_builtin_table_without_any_files() {
        let dir = tempfile::tempdir().unwrap();
        let links = ArcadeLinks::load(dir.path());
        assert!(links.supports_two_player("ffightj"));
        assert_eq!(links.len(), names().count());
    }

    #[test]
    fn a_pack_file_adds_sets_and_can_disable_a_builtin() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        write(
            &dir
                .path()
                .join("System/linkSlot/extensions/platforms/cps1/metadata/arcade-link.json"),
            r#"{"schema":1,"sets":[
                {"set":"mslug","players":2,"verified":"2026-12-01"},
                {"set":"ffightj","disabled":true}
            ]}"#,
        );
        let links = ArcadeLinks::load(dir.path());
        assert!(links.supports_two_player("mslug"), "pack adds a set");
        assert!(!links.supports_two_player("ffightj"), "disabled builtin goes");
        assert!(links.supports_two_player("dino"), "untouched builtins stay");
    }

    #[test]
    fn an_enabled_mod_wins_over_the_pack_and_a_disabled_one_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        write(
            &dir.path().join("linkSlot/mods/arcade-link/mod.json"),
            r#"{"schema":2,"id":"arcade-link","name":"白名单","version":"1.0.0","enabled":true}"#,
        );
        write(
            &dir.path().join("linkSlot/mods/arcade-link/arcade-link.json"),
            r#"{"schema":1,"sets":[{"set":"mslug","players":2}]}"#,
        );
        assert!(ArcadeLinks::load(dir.path()).supports_two_player("mslug"));

        write(
            &dir.path().join("linkSlot/mods/arcade-link/mod.json"),
            r#"{"schema":2,"id":"arcade-link","name":"白名单","version":"1.0.0","enabled":false}"#,
        );
        assert!(!ArcadeLinks::load(dir.path()).supports_two_player("mslug"));
    }

    #[test]
    fn broken_entries_and_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        write(
            &dir
                .path()
                .join("System/linkSlot/extensions/platforms/cps1/metadata/arcade-link.json"),
            r#"{"schema":1,"sets":[{"set":"","players":2},{"set":"okset","players":2}]}"#,
        );
        write(
            &dir.path().join("linkSlot/mods/arcade-link/mod.json"),
            r#"{"enabled":true}"#,
        );
        write(
            &dir.path().join("linkSlot/mods/arcade-link/arcade-link.json"),
            "not json at all",
        );
        let links = ArcadeLinks::load(dir.path());
        assert!(links.supports_two_player("okset"));
        assert!(!links.supports_two_player(""));
        assert!(links.supports_two_player("ffightj"), "builtins survive a bad mod");
    }

    /// Windows editors write a BOM by default; a mod file must still load.
    #[test]
    fn a_utf8_bom_does_not_hide_a_mod_file() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("linkSlot/mods/arcade-link/mod.json"),
            r#"{"enabled":true}"#,
        );
        write(
            &dir.path().join("linkSlot/mods/arcade-link/arcade-link.json"),
            "\u{feff}{\"schema\":1,\"sets\":[{\"set\":\"mslug\",\"players\":2}]}",
        );
        assert!(ArcadeLinks::load(dir.path()).supports_two_player("mslug"));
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
