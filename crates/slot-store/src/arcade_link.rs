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
//! Everything else stays single-player.  The list itself is **data, not code**:
//! it ships in the arcade platform pack
//! (`System/linkSlot/extensions/platforms/<pack-id>/metadata/arcade-link.json`),
//! so it can be updated together with the FBNeo core it was measured against.
//! There is no compiled-in whitelist — a card without the pack has nothing to
//! link.  The `arcade-link` mod may override the pack for development.

use std::collections::BTreeMap;
use std::path::Path;

/// One whitelisted arcade game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArcadeLink {
    /// How many people can play at once in the original cabinet.
    pub players: u8,
    /// Whether the driver hands over a complete save state.
    pub state: bool,
    /// SHA-256 of the ROM file the list was measured against.  `None` keeps
    /// the name-only behaviour for entries whose ROM was not available.
    pub sha256: Option<[u8; 32]>,
}


// ---------------------------------------------------------------- extensions
//
// The whitelist is loaded from data files, later ones winning:
//
// 1. the arcade platform pack,
//    `System/linkSlot/extensions/platforms/<pack-id>/metadata/arcade-link.json`
// 2. the whitelist mod, `linkSlot/mods/arcade-link/arcade-link.json`
//
// Both use the same shape:
//
// ```json
// { "schema": 1, "sets": [ { "set": "mslug", "players": 2,
//   "sha256": "…64 hex…", "verified": "2026-12-01" } ] }
// ```
//
// When an entry carries `sha256`, the installed ROM file must hash to that
// value before a link may start; a replaced/re-packed revision is then refused
// instead of inheriting the set's measured capability.  Entries without it
// (the ROM was not at hand when the list was generated) stay name-only.
//
// The pack is the shipped list; the mod can add/override/disable it for a
// development card.  `"disabled": true` removes a set instead of adding it.
// Anything unusable — an empty name, an oversized one, a broken file — is
// skipped with one log line; a bad file must never make linking impossible, it
// can only fail to add games.

/// Where a platform pack keeps its metadata.
const PACK_METADATA: &str = "System/linkSlot/extensions/platforms";
/// The whitelist mod's id and its data file inside the card.
pub const MOD_ID: &str = "arcade-link";
const MODS_DIR: &str = "linkSlot/mods";
const MOD_FILE: &str = "arcade-link.json";
const MAX_SETS: usize = 1024;
const MAX_NAME: usize = 64;

/// The whitelist as loaded for one card: the platform pack's data plus the
/// mod's overrides.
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
    /// SHA-256 (lower-case hex) of the ROM file this entry was measured on.
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    verified: String,
}

/// Parse a 64-char lower/upper-case hex SHA-256.
fn parse_sha256(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 {
        return None;
    }
    let mut digest = [0u8; 32];
    for (index, pair) in text.as_bytes().chunks_exact(2).enumerate() {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        digest[index] = ((high << 4) | low) as u8;
    }
    Some(digest)
}

impl ArcadeLinks {
    /// Load this card's pack whitelist, then its mod overrides.  Call it once
    /// per boot and again when packs or mods change: it reads files.
    pub fn load(root: &Path) -> Self {
        let mut links = Self::default();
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

    /// Whether the local ROM file is the content this entry was measured on.
    /// Entries without a digest accept any file with the right set name; a
    /// digest on the entry makes the check strict.
    pub fn accepts_digest(&self, stem: &str, digest: &[u8; 32]) -> bool {
        self.sets
            .get(stem)
            .is_some_and(|link| link.sha256.map_or(true, |want| &want == digest))
    }

    /// Whether the cabinet really seats four players at once (a four-pad
    /// room needs that, and FBNeo only polls ports 2/3 for those sets).
    pub fn seats_four(&self, stem: &str) -> bool {
        self.two_player(stem).is_some_and(|link| link.players >= 4)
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
            let sha256 = match set.sha256.as_deref() {
                Some(text) => match parse_sha256(text) {
                    Some(digest) => Some(digest),
                    None => {
                        eprintln!("slot: arcade link: {name}: bad sha256, set skipped");
                        continue;
                    }
                },
                None => None,
            };
            self.sets.insert(
                name.to_string(),
                ArcadeLink {
                    players: set.players.clamp(1, 4),
                    state: set.state.unwrap_or(true),
                    sha256,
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

    /// The shipped whitelist is the arcade platform pack's payload.  Keeping
    /// it next to the pack metadata is what makes "core + list" atomic.
    const SHIPPED: &str = include_str!("../../../packs/arcade-neogeo/arcade-link.json");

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

    fn pack_file(root: &std::path::Path, text: &str) {
        write(
            &root.join("System/linkSlot/extensions/platforms/cps1/metadata/arcade-link.json"),
            text,
        );
    }

    fn mod_file(root: &std::path::Path, text: &str) {
        write(
            &root.join("linkSlot/mods/arcade-link/mod.json"),
            r#"{"schema":2,"id":"arcade-link","name":"whitelist","version":"1.0.0","enabled":true}"#,
        );
        write(
            &root.join("linkSlot/mods/arcade-link/arcade-link.json"),
            text,
        );
    }

    /// Without the platform pack there is no list: the whitelist is data.
    #[test]
    fn an_empty_card_has_no_links() {
        let dir = tempfile::tempdir().unwrap();
        let links = ArcadeLinks::load(dir.path());
        assert!(links.is_empty());
    }

    /// The shipped pack file is the whole whitelist.
    #[test]
    fn the_pack_file_is_the_whitelist() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        pack_file(dir.path(), SHIPPED);

        let shipped: LinkFile = serde_json::from_str(SHIPPED).expect("shipped file parses");
        let links = ArcadeLinks::load(dir.path());
        assert_eq!(links.len(), shipped.sets.len());
        assert!(links.supports_two_player("ffightj"));
        assert!(links.supports_two_player("kov"));
        assert!(links.supports_two_player("nbbatman"));
        assert!(!links.supports_two_player("sf2"));

        let want = links.two_player("ffightj").unwrap().sha256.unwrap();
        assert!(links.accepts_digest("ffightj", &want));
        assert!(
            !links.accepts_digest("ffightj", &[0u8; 32]),
            "a different file must not inherit the entry"
        );
    }

    #[test]
    fn an_entry_without_a_digest_keeps_the_name_only_behaviour() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        pack_file(dir.path(), r#"{"schema":1,"sets":[{"set":"oldgame","players":2}]}"#);
        let links = ArcadeLinks::load(dir.path());
        assert!(links.accepts_digest("oldgame", &[0u8; 32]));
    }

    #[test]
    fn a_bad_digest_skips_the_entry() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        pack_file(
            dir.path(),
            r#"{"schema":1,"sets":[{"set":"badgame","players":2,"sha256":"not-a-sha"}]}"#,
        );
        assert!(!ArcadeLinks::load(dir.path()).supports_two_player("badgame"));
    }

    /// The mod overrides the pack, and `disabled` removes a set.
    #[test]
    fn the_mod_overrides_the_pack_and_can_disable_a_set() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        pack_file(
            dir.path(),
            r#"{"schema":1,"sets":[
                {"set":"mylinkgame","players":2},
                {"set":"othergame","players":2}
            ]}"#,
        );
        mod_file(
            dir.path(),
            r#"{"schema":1,"sets":[
                {"set":"mylinkgame","players":4},
                {"set":"othergame","disabled":true}
            ]}"#,
        );

        let links = ArcadeLinks::load(dir.path());
        assert_eq!(links.two_player("mylinkgame").unwrap().players, 4);
        assert!(!links.supports_two_player("othergame"), "disabled set goes");
    }

    #[test]
    fn broken_entries_and_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        pack_file(
            dir.path(),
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
            "\u{feff}{\"schema\":1,\"sets\":[{\"set\":\"mylinkgame\",\"players\":2}]}",
        );
        assert!(ArcadeLinks::load(dir.path()).supports_two_player("mylinkgame"));
    }

    /// The list is a curated result, not a dump: no duplicates, and every
    /// entry seats at least two players and starts from a save state.
    #[test]
    fn the_shipped_whitelist_is_well_formed() {
        let file: LinkFile = serde_json::from_str(SHIPPED).expect("shipped file parses");
        assert!(file.sets.len() >= 300, "the list shrank: {}", file.sets.len());

        let mut seen = std::collections::BTreeSet::new();
        let mut hashed = 0usize;
        for set in &file.sets {
            let name = set.set.trim();
            assert!(!name.is_empty(), "empty set name");
            assert!(name.len() <= MAX_NAME, "{name} is too long");
            assert!(
                (2..=4).contains(&set.players),
                "{name} seats {} players",
                set.players
            );
            assert!(!set.disabled, "{name} is disabled in the shipped list");
            assert!(
                set.state.unwrap_or(true),
                "{name} must hand over a complete save state"
            );
            if let Some(sha) = &set.sha256 {
                assert!(parse_sha256(sha).is_some(), "{name} has a bad sha256");
                hashed += 1;
            }
            assert!(seen.insert(name.to_string()), "{name} is listed twice");
        }
        assert!(
            hashed >= 300,
            "only {hashed} sets carry a content digest"
        );
    }
}
