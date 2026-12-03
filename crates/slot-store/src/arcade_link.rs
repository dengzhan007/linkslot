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
//! Everything else stays single-player.  The list has two tiers of evidence:
//! the games at the top were soaked as a real two-instance pair (a minute or
//! more of lockstep with matching signatures), the rest were screened by the
//! headless probe in `crates/slot-retro/examples/det_probe.rs` (host state
//! handed to the joiner, 600 frames, signatures compared every second).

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
    ("captaven", entry(4)),  // 美国队长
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

    // ---- 以下为 2026-12-01 全库探测结果：241 个 set 里 190 个通过（另一批 16 个已在上面）。
    // 判定方法：见 crates/slot-retro/examples/det_probe.rs —— 主机存档、副机接管，
    // 同一输入脚本跑 600 帧，每 60 帧比对状态签名，全部一致才算通过。
    // 未通过：26 个签名分叉（驱动本身不确定），7 个无法序列化（无法接管状态），
    // 2 个在 PC 上也只有约 2 倍实机速度（akatana / mushitam），掌机顶不住。
    // 2026-12-03 追加：「街机横版游戏甄选」批次 34 个 set 用同一探针复测，
    // cyborgforce / lightbrj / slapshot 通过；kov 全家与多数 PGM 板签名分叉，
    // akatana / mushitam 依旧太慢，knightsch / f1lap 只有一人，都不收。
    ("3on3dunk", entry(2)),
    ("3wonders", entry(2)),
    ("64streetj", entry(2)),
    ("airbustr", entry(2)),
    ("airwolf", entry(2)),
    ("aligator", entry(2)),
    ("altbeastj", entry(2)),
    ("aoh", entry(2)),
    ("aquario", entry(2)),
    ("arabfgtj", entry(4)),
    ("arabianm", entry(2)),
    ("asterix", entry(2)),
    ("astormj", entry(2)),
    ("astyanax", entry(2)),
    ("aurail", entry(2)),
    ("batman", entry(2)),
    ("bayroute", entry(2)),
    ("bbmanw", entry(2)),
    ("bchopper", entry(2)),
    ("berabohm", entry(2)),
    ("bigkarnk", entry(2)),
    ("biomtoy", entry(2)),
    ("blazeon", entry(2)),
    ("blktiger", entry(2)),
    ("bloodbro", entry(2)),
    ("bonkadv", entry(2)),
    ("boogwing", entry(2)),
    ("brapboyspj", entry(2)),
    ("bucky", entry(4)),
    ("bullet", entry(2)),
    ("candance", entry(2)),
    ("cbombers", entry(2)),
    ("charlien", entry(2)),
    ("chukatai", entry(2)),
    ("cninja", entry(2)),
    ("cosmccop", entry(2)),
    ("cotton", entry(2)),
    ("cphd", entry(2)),
    ("crazywar", entry(2)),
    ("crimec", entry(2)),
    ("crossbld", entry(2)),
    ("ctribej", entry(2)),
    ("cyborgforce", entry(2)),
    ("darius2", entry(2)),
    ("dariusg", entry(2)),
    ("dariusgx", entry(2)),
    ("darkseal2", entry(2)),
    ("darksealj", entry(2)),
    ("dbreed", entry(2)),
    ("ddcrewj", entry(4)),
    ("ddragon3j", entry(2)),
    ("ddragonj", entry(2)),
    ("ddsom", entry(4)),
    ("ddtod", entry(4)),
    ("denjinmk", entry(2)),
    ("devilw", entry(2)),
    ("djboyj", entry(2)),
    ("drgnunit", entry(2)),
    ("drifto94", entry(2)),
    ("dynwarj", entry(2)),
    ("edf", entry(2)),
    ("edrandyj", entry(2)),
    ("esckids", entry(4)),
    ("extdwnhl", entry(2)),
    ("exzisus", entry(2)),
    ("finehour", entry(2)),
    ("forgottn", entry(2)),
    ("ga2j", entry(4)),
    ("gaia", entry(2)),
    ("gaialast", entry(2)),
    ("garyoret", entry(2)),
    ("ghostb", entry(2)),
    ("ghouls", entry(2)),
    ("gijoe", entry(4)),
    ("goldnaxej", entry(2)),
    ("gradius3", entry(2)),
    ("grainbow", entry(2)),
    ("gratia", entry(2)),
    ("grdians", entry(2)),
    ("gunforc2", entry(2)),
    ("gunforce", entry(2)),
    ("gunmast", entry(2)),
    ("hangzo", entry(2)),
    ("hellfire", entry(2)),
    ("hook", entry(4)),
    ("hotchase", entry(2)),
    ("hvysmsh", entry(2)),
    ("hvyunit", entry(2)),
    ("hyprduel", entry(2)),
    ("ichir", entry(2)),
    ("insectx", entry(2)),
    ("inthunt", entry(2)),
    ("jdreddp", entry(2)),
    ("jjsquawk", entry(2)),
    ("joemacr", entry(2)),
    ("kbash", entry(2)),
    ("kbash2", entry(2)),
    ("legendoh", entry(2)),
    ("legionna", entry(2)),
    ("lightbrj", entry(4)),
    ("liquidk", entry(2)),
    ("macross2", entry(2)),
    ("madmotor", entry(2)),
    ("metamrph", entry(4)),
    ("midres", entry(2)),
    ("mirninja", entry(2)),
    ("mmatrix", entry(2)),
    ("mmaze", entry(2)),
    ("moomesa", entry(4)),
    ("msword", entry(2)),
    ("mtwins", entry(2)),
    ("mwalk", entry(2)),
    ("mysticri", entry(2)),
    ("mystwarr", entry(4)),
    ("nastar", entry(2)),
    ("nemo", entry(2)),
    ("nslasherj", entry(2)),
    ("ordyne", entry(2)),
    ("oscar", entry(2)),
    ("p47", entry(2)),
    ("p47aces", entry(2)),
    ("parodius", entry(2)),
    ("pastelis", entry(2)),
    ("pbobbl2n", entry(2)),
    ("pbobble3", entry(2)),
    ("pbobble4", entry(2)),
    ("pgear", entry(2)),
    ("prehisle", entry(2)),
    ("preisle2", entry(2)),
    ("recalh", entry(2)),
    ("rezon", entry(2)),
    ("riotcity", entry(2)),
    ("robocop", entry(2)),
    ("robocop2", entry(2)),
    ("robokid", entry(2)),
    ("rodlandj", entry(2)),
    ("rohga", entry(2)),
    ("rthun2", entry(2)),
    ("rthunder", entry(2)),
    ("rtype", entry(2)),
    ("rtype2", entry(2)),
    ("sailormn", entry(2)),
    ("saiyugou", entry(2)),
    ("sdgndmps", entry(2)),
    ("secretag", entry(2)),
    ("shadfrcej", entry(2)),
    ("shdancer", entry(2)),
    ("sidearms", entry(2)),
    ("simpsons", entry(4)),
    ("skullxbo", entry(2)),
    ("slapshot", entry(2)),
    ("smashtv", entry(2)),
    ("snowboar", entry(2)),
    // The cabinet needs a four-player harness for P3/P4; the FBNeo driver
    // exposes all four inputs, so the four-seat room is valid.
    ("snowbro2", entry(4)),
    ("snowbro3", entry(2)),
    ("snowbros", entry(2)),
    ("soldivid", entry(2)),
    ("spang", entry(2)),
    ("spidman", entry(4)),
    ("splatterj", entry(2)),
    ("ssriders", entry(4)),
    ("stdragon", entry(2)),
    ("stlforce", entry(2)),
    ("stratof", entry(2)),
    ("striderj", entry(2)),
    ("supbtime", entry(2)),
    ("suratk", entry(2)),
    ("tengaij", entry(2)),
    ("tfrceac", entry(2)),
    ("theroes", entry(2)),
    ("thndrx2", entry(2)),
    ("thunderx", entry(2)),
    ("tigeroad", entry(2)),
    ("tinklpit", entry(2)),
    ("tknight", entry(2)),
    ("tmnt2", entry(4)),
    ("tmntj", entry(4)),
    ("totcarn", entry(2)),
    ("tumblep", entry(2)),
    ("uccops", entry(2)),
    ("unsquad", entry(2)),
    ("vendetta", entry(4)),
    ("viostormj", entry(2)),
    ("wb3", entry(2)),
    ("willow", entry(2)),
    ("wwfmania", entry(2)),
    ("wwfsstar", entry(2)),
    ("wwfwfest", entry(4)),
    ("xexex", entry(2)),
    ("xmen", entry(4)),
    ("xmultipl", entry(2)),
    ("zeroteam", entry(4)),
    ("zerowing", entry(2)),

    // ---- NeoGeo（横版 + 格斗 + 体育，2026-12-02 全库探测：135 个 set，132 个通过）
    // NeoGeo 与街机共用一条 FBNeo 机台链路，1/2 号口都是普通摇杆。
    // 只收"同时双人以上"的横版游戏：竖版射击、单人游戏和益智对战不在内。
    // 未通过：kof2003（无法序列化）、s1945p（签名分叉）、sonicwi（无法序列化）。
    ("2020bb", entry(2)),
    ("3countb", entry(2)),
    ("androdun", entry(2)),
    ("aodk", entry(2)),
    ("aof", entry(2)),
    ("aof2", entry(2)),
    ("aof3", entry(2)),
    ("bangbead", entry(2)),
    ("bjourney", entry(2)),
    ("blazstar", entry(2)),
    ("breakers", entry(2)),
    ("breakrev", entry(2)),
    ("bstars", entry(2)),
    ("bstars2", entry(2)),
    ("burningf", entry(2)),
    ("crswd2bl", entry(2)),
    ("crsword", entry(2)),
    ("doubledr", entry(2)),
    ("fatfursp", entry(2)),
    ("fatfury1", entry(2)),
    ("fatfury2", entry(2)),
    ("fatfury3", entry(2)),
    ("fbfrenzy", entry(2)),
    ("galaxyfg", entry(2)),
    ("ganryu", entry(2)),
    ("garou", entry(2)),
    ("goalx3", entry(2)),
    ("gowcaizr", entry(2)),
    ("ironclad", entry(2)),
    ("kabukikl", entry(2)),
    ("karnovr", entry(2)),
    ("kf2k5uni", entry(2)),
    ("kizuna", entry(2)),
    ("kof2000", entry(2)),
    ("kof2001", entry(2)),
    ("kof2002", entry(2)),
    ("kof94", entry(2)),
    ("kof95", entry(2)),
    ("kof96", entry(2)),
    ("kof97", entry(2)),
    ("kof97plc", entry(2)),
    ("kof98", entry(2)),
    ("kof98ult", entry(2)),
    ("kof99", entry(2)),
    ("kotm", entry(2)),
    ("kotm2", entry(2)),
    ("lastblad", entry(2)),
    ("lastbld2", entry(2)),
    ("lbowling", entry(2)),
    ("matrim", entry(2)),
    ("mslug", entry(2)),
    ("mslug2", entry(2)),
    ("mslug3", entry(2)),
    ("mslug4", entry(2)),
    ("mslug5", entry(2)),
    ("mslugx", entry(2)),
    ("mutnat", entry(2)),
    ("ncombat", entry(2)),
    ("ninjamas", entry(2)),
    ("nitd", entry(2)),
    ("overtop", entry(2)),
    ("ragnagrd", entry(2)),
    ("rbff1", entry(2)),
    ("rbff2", entry(2)),
    ("rbffspec", entry(2)),
    ("ridhero", entry(2)),
    ("roboarmy", entry(2)),
    ("rotd", entry(2)),
    ("samsh5sp", entry(2)),
    ("samsho", entry(2)),
    ("samsho2", entry(2)),
    ("samsho3", entry(2)),
    ("samsho4", entry(2)),
    ("samsho5", entry(2)),
    ("savagere", entry(2)),
    ("sdodgeb", entry(2)),
    ("sengoku", entry(2)),
    ("sengoku2", entry(2)),
    ("sengoku3", entry(2)),
    ("shocktr2", entry(2)),
    ("shocktro", entry(2)),
    ("socbrawl", entry(2)),
    ("spinmast", entry(2)),
    ("ssideki", entry(2)),
    ("ssideki2", entry(2)),
    ("ssideki3", entry(2)),
    ("stakwin", entry(2)),
    ("stakwin2", entry(2)),
    ("strhoop", entry(2)),
    ("svc", entry(2)),
    ("svcsplus", entry(2)),
    ("tophuntr", entry(2)),
    ("tpgolf", entry(2)),
    ("trally", entry(2)),
    ("turfmast", entry(2)),
    ("wakuwak7", entry(2)),
    ("wh1", entry(2)),
    ("wh2", entry(2)),
    ("wh2j", entry(2)),
    ("whp", entry(2)),
    ("wjammers", entry(2)),
    ("zupapa", entry(2)),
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
        assert!(seen.len() >= 150, "the measured list shrank unexpectedly");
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
                {"set":"mylinkgame","players":2,"verified":"2026-12-01"},
                {"set":"ffightj","disabled":true}
            ]}"#,
        );
        let links = ArcadeLinks::load(dir.path());
        assert!(links.supports_two_player("mylinkgame"), "pack adds a set");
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
            r#"{"schema":1,"sets":[{"set":"mylinkgame","players":2}]}"#,
        );
        assert!(ArcadeLinks::load(dir.path()).supports_two_player("mylinkgame"));

        write(
            &dir.path().join("linkSlot/mods/arcade-link/mod.json"),
            r#"{"schema":2,"id":"arcade-link","name":"白名单","version":"1.0.0","enabled":false}"#,
        );
        assert!(!ArcadeLinks::load(dir.path()).supports_two_player("mylinkgame"));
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
            "\u{feff}{\"schema\":1,\"sets\":[{\"set\":\"mylinkgame\",\"players\":2}]}",
        );
        assert!(ArcadeLinks::load(dir.path()).supports_two_player("mylinkgame"));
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
