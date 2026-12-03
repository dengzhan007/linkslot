//! Chinese display titles for the arcade cabinet marquee.
//!
//! Arcade ROMs have no display-name metadata; the FBNeo DAT title is English.
//! The cabinet marquee gets a separate set/stem → 中文名 table so the carousel
//! and info card can keep the DAT title while only the red-boxed marquee changes.
//!
//! The table is **pack data**: it ships in the arcade platform pack
//! (`System/linkSlot/extensions/platforms/<pack-id>/metadata/arcade-titles.zh-CN.json`)
//! so a title fix is released together with the DAT and FBNeo core it describes,
//! not with the app.  A card without the pack has no Chinese marquee title and
//! falls back to the DAT title.

use std::collections::HashMap;
use std::path::Path;

use slot_model::Platform;

/// The file name inside the platform pack's `metadata/` directory.
pub const PACK_FILE: &str = "arcade-titles.zh-CN.json";

/// Far above the hand-written table; a file claiming more is treated as broken
/// instead of letting it fill the device's memory.
const MAX_TITLES: usize = 20_000;
/// A set name / title longer than this is not a real entry (FBNeo sets are ~60).
const MAX_SET_NAME: usize = 128;
const MAX_TITLE_CHARS: usize = 80;

/// The per-cabinet set → 中文名 tables.
///
/// Loaded from the card once per boot / library refresh, then read per frame.
#[derive(Clone, Debug, Default)]
pub struct ArcadeTitles {
    arcade: HashMap<String, String>,
    neogeo: HashMap<String, String>,
}

impl ArcadeTitles {
    /// Read both cabinets' tables from the card.
    ///
    /// Any problem degrades to an empty table: a missing or broken file only
    /// costs the Chinese marquee title, never a game.
    pub fn load(root: &Path) -> Self {
        Self {
            arcade: load_platform(root, Platform::Arcade),
            neogeo: load_platform(root, Platform::Neogeo),
        }
    }

    /// Short Chinese name for a set/stem, or `None` when the installed pack has
    /// no mapping for it.
    pub fn marquee(&self, platform: Platform, stem: &str) -> Option<&str> {
        let table = match platform {
            Platform::Arcade => &self.arcade,
            Platform::Neogeo => &self.neogeo,
            _ => return None,
        };
        table.get(&stem.to_ascii_lowercase()).map(String::as_str)
    }

    /// Number of mapped sets for one cabinet (diagnostics and tests).
    pub fn len(&self, platform: Platform) -> usize {
        match platform {
            Platform::Arcade => self.arcade.len(),
            Platform::Neogeo => self.neogeo.len(),
            _ => 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.arcade.is_empty() && self.neogeo.is_empty()
    }
}

#[derive(serde::Deserialize)]
struct TitleFile {
    #[serde(default)]
    #[allow(dead_code)]
    schema: u32,
    #[serde(default)]
    #[allow(dead_code)]
    language: String,
    #[serde(default)]
    titles: HashMap<String, String>,
}

fn load_platform(root: &Path, platform: Platform) -> HashMap<String, String> {
    let Some(path) = crate::platform_packs::metadata_path(root, platform, PACK_FILE) else {
        // No pack activates this cabinet at all: nothing to load, not a fault.
        return HashMap::new();
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("slot: arcade titles: {}: {error}", path.display());
            }
            return HashMap::new();
        }
    };
    // A file edited on Windows usually starts with a UTF-8 BOM.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let file: TitleFile = match serde_json::from_str(text) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("slot: arcade titles: {}: {error}", path.display());
            return HashMap::new();
        }
    };
    if file.titles.len() > MAX_TITLES {
        eprintln!(
            "slot: arcade titles: {}: {} titles (max {MAX_TITLES}), ignored",
            path.display(),
            file.titles.len()
        );
        return HashMap::new();
    }
    let mut table = HashMap::with_capacity(file.titles.len());
    for (set, title) in file.titles {
        let set = set.trim();
        let title = title.trim();
        if set.is_empty()
            || set.len() > MAX_SET_NAME
            || title.is_empty()
            || title.chars().count() > MAX_TITLE_CHARS
        {
            continue;
        }
        table.insert(set.to_ascii_lowercase(), title.to_string());
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped table is the arcade platform pack's payload.  Keeping it in
    /// `packs/arcade-neogeo/` is what makes a title fix ship with that pack.
    const SHIPPED: &str = include_str!("../../../packs/arcade-neogeo/arcade-titles.zh-CN.json");

    fn write(path: &std::path::Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A pack record is what makes the loader look inside the pack metadata.
    fn pack_record(root: &std::path::Path) {
        write(
            &root.join("linkSlot/Config/packs/installed.json"),
            r#"[{"kind":"platform","platforms":["arcade","neogeo"],"cores":["fbneo"],"id":"cps1"}]"#,
        );
    }

    fn pack_file(root: &std::path::Path, text: &str) {
        write(
            &root
                .join("System/linkSlot/extensions/platforms/cps1/metadata")
                .join(PACK_FILE),
            text,
        );
    }

    /// Without the platform pack there is no table: titles are pack data.
    #[test]
    fn an_empty_card_has_no_titles() {
        let dir = tempfile::tempdir().unwrap();
        let titles = ArcadeTitles::load(dir.path());
        assert!(titles.is_empty());
        assert_eq!(titles.marquee(Platform::Arcade, "nbbatman"), None);
    }

    /// The shipped pack file is the whole table.
    #[test]
    fn the_pack_file_is_the_marquee_table() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        pack_file(dir.path(), SHIPPED);

        let titles = ArcadeTitles::load(dir.path());
        assert_eq!(
            titles.marquee(Platform::Arcade, "nbbatman"),
            Some("忍者棒球")
        );
        assert_eq!(
            titles.marquee(Platform::Arcade, "NBBATMAN"),
            Some("忍者棒球"),
            "set names are matched case-insensitively"
        );
        assert_eq!(
            titles.marquee(Platform::Arcade, "not-a-real-set"),
            None
        );
        assert!(
            titles.len(Platform::Arcade) >= 200,
            "expected the full front-end table, got {} sets",
            titles.len(Platform::Arcade)
        );
        assert_eq!(
            titles.marquee(Platform::Gba, "nbbatman"),
            None,
            "only the two hosted cabinets have a marquee table"
        );
    }

    /// A broken file is cosmetic damage, not a reason to fail the boot.
    #[test]
    fn a_broken_file_is_just_no_titles() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        pack_file(dir.path(), "{ not json");
        let titles = ArcadeTitles::load(dir.path());
        assert!(titles.is_empty());
        assert_eq!(titles.marquee(Platform::Arcade, "nbbatman"), None);
    }

    /// One row can be broken without discarding the usable table around it.
    #[test]
    fn unusable_rows_are_skipped_one_by_one() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        let long_set = "x".repeat(MAX_SET_NAME + 1);
        let mut rows = serde_json::Map::new();
        rows.insert(String::new(), serde_json::json!("空 set"));
        rows.insert(long_set, serde_json::json!("x"));
        rows.insert("good".to_string(), serde_json::json!(" 好名字 "));
        rows.insert("blank-title".to_string(), serde_json::json!("   "));
        let file = serde_json::json!({
            "schema": 1,
            "language": "zh-CN",
            "titles": rows,
        });
        pack_file(dir.path(), &file.to_string());
        let titles = ArcadeTitles::load(dir.path());
        assert_eq!(titles.len(Platform::Arcade), 1);
        assert_eq!(titles.marquee(Platform::Arcade, "good"), Some("好名字"));
    }

    /// A missing file inside an installed pack is tolerated like a broken DAT.
    #[test]
    fn a_missing_file_in_an_installed_pack_is_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        pack_record(dir.path());
        let titles = ArcadeTitles::load(dir.path());
        assert!(titles.is_empty());
    }
}
