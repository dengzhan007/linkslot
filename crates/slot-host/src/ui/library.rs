//! Read-only view of linkSlot's game library for host mode.
//!
//! Host mode never imports ROMs or writes linkSlot's database.  It reads the
//! supported platforms (the same GBA / GB / GBC / FC / SFC / MD / Arcade / NeoGeo
//! order as the handheld) from `linkSlot/Metadata/library.db`, resolves the
//! already imported cover files:
//! `BoxFronts/<platform>/<stem>.{png,jpg,jpeg}` (retail box art) first, then
//! the database `cover` path / `Labels/<platform>/<stem|title>.png` fallback,
//! and pulls optional metadata (recents, favourites, playtime, last selection, UTC
//! offset) from the companion app's files.  Missing or unreadable data is
//! represented as an empty-state status instead of failing the host-mode
//! session.

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SLOT_ROOT_ENV: &str = "SLOT_ROOT";
pub const DEFAULT_SLOT_ROOT: &str = "/mnt/sdcard";
pub const DB_REL_PATH: &str = "linkSlot/Metadata/library.db";
pub const SELECTED_CORE_FILE: &str = "linkSlot/Config/selected_core.txt";
pub const CORES_DIR_REL: &str = "System/linkSlot/cores";

/// Platforms shown by the host-mode desktop, in the same tab order as the
/// handheld (`Platform::ALL`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostPlatform {
    Gba,
    Gb,
    Gbc,
    Fc,
    Sfc,
    Md,
    Arcade,
    Neogeo,
    Ons,
}

impl HostPlatform {
    pub const COUNT: usize = 9;
    pub const ALL: [HostPlatform; Self::COUNT] = [
        HostPlatform::Gba,
        HostPlatform::Gb,
        HostPlatform::Gbc,
        HostPlatform::Fc,
        HostPlatform::Sfc,
        HostPlatform::Md,
        HostPlatform::Arcade,
        HostPlatform::Neogeo,
        HostPlatform::Ons,
    ];

    pub fn index(self) -> usize {
        match self {
            HostPlatform::Gba => 0,
            HostPlatform::Gb => 1,
            HostPlatform::Gbc => 2,
            HostPlatform::Fc => 3,
            HostPlatform::Sfc => 4,
            HostPlatform::Md => 5,
            HostPlatform::Arcade => 6,
            HostPlatform::Neogeo => 7,
            HostPlatform::Ons => 8,
        }
    }

    /// Directory name used by linkSlot's card layout and SQLite `carts.platform`.
    pub fn dir_name(self) -> &'static str {
        match self {
            HostPlatform::Gba => "GBA",
            HostPlatform::Gb => "GB",
            HostPlatform::Gbc => "GBC",
            HostPlatform::Fc => "FC",
            HostPlatform::Sfc => "SFC",
            HostPlatform::Md => "MD",
            HostPlatform::Arcade => "Arcade",
            HostPlatform::Neogeo => "NeoGeo",
            HostPlatform::Ons => "ONS",
        }
    }

    /// Platform string sent in the legacy `action.json` handoff.
    pub fn action_name(self) -> &'static str {
        match self {
            HostPlatform::Gba => "GBA",
            HostPlatform::Gb => "GB",
            HostPlatform::Gbc => "GBC",
            HostPlatform::Fc => "FC",
            HostPlatform::Sfc => "SFC",
            HostPlatform::Md => "MD",
            HostPlatform::Arcade => "ARCADE",
            HostPlatform::Neogeo => "NEOGEO",
            HostPlatform::Ons => "ONS",
        }
    }

    /// Compact label used on the platform tabs and placeholder cards.
    pub fn label(self) -> &'static str {
        match self {
            HostPlatform::Gba => "GBA",
            HostPlatform::Gb => "GB",
            HostPlatform::Gbc => "GBC",
            HostPlatform::Fc => "FC",
            HostPlatform::Sfc => "SFC",
            HostPlatform::Md => "MD",
            HostPlatform::Arcade => "街机",
            HostPlatform::Neogeo => "NEO",
            HostPlatform::Ons => "ONS",
        }
    }

    /// Full display name used in metadata and empty-state copy.
    pub fn display_name(self) -> &'static str {
        match self {
            HostPlatform::Gba => "GBA",
            HostPlatform::Gb => "GB",
            HostPlatform::Gbc => "GBC",
            HostPlatform::Fc => "FC",
            HostPlatform::Sfc => "SFC",
            HostPlatform::Md => "MD",
            HostPlatform::Arcade => "街机",
            HostPlatform::Neogeo => "NEO GEO",
            HostPlatform::Ons => "ONS 视觉小说",
        }
    }

    pub fn is_arcade(self) -> bool {
        matches!(self, HostPlatform::Arcade | HostPlatform::Neogeo)
    }

    pub fn is_ons(self) -> bool {
        self == HostPlatform::Ons
    }

    /// Whether the user may pick a different libretro core for this platform.
    pub fn has_core_picker(self) -> bool {
        !self.is_arcade() && !self.is_ons()
    }

    pub fn default_core_id(self) -> &'static str {
        match self {
            HostPlatform::Gba | HostPlatform::Gb | HostPlatform::Gbc => "mgba",
            HostPlatform::Fc => "fceumm",
            HostPlatform::Sfc => "snes9x",
            HostPlatform::Md => "genesis_plus_gx",
            HostPlatform::Arcade | HostPlatform::Neogeo => "fbneo",
            HostPlatform::Ons => "onsyuri",
        }
    }

    /// Cores linkSlot lets the user pick for this platform, in display order.
    pub fn core_ids(self) -> &'static [&'static str] {
        const GBA: [&str; 3] = ["mgba", "gpsp", "arqgba"];
        const MGBA: [&str; 1] = ["mgba"];
        const FC: [&str; 2] = ["fceumm", "nestopia"];
        const SFC: [&str; 2] = ["snes9x", "supafaust"];
        const MD: [&str; 1] = ["genesis_plus_gx"];
        const FBNEO: [&str; 1] = ["fbneo"];
        const ONS: [&str; 1] = ["onsyuri"];
        match self {
            HostPlatform::Gba => &GBA,
            HostPlatform::Gb | HostPlatform::Gbc => &MGBA,
            HostPlatform::Fc => &FC,
            HostPlatform::Sfc => &SFC,
            HostPlatform::Md => &MD,
            HostPlatform::Arcade | HostPlatform::Neogeo => &FBNEO,
            HostPlatform::Ons => &ONS,
        }
    }

    pub fn from_token(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gba" => Some(HostPlatform::Gba),
            "gb" | "dmg" | "gameboy" => Some(HostPlatform::Gb),
            "gbc" | "cgb" | "gameboycolor" => Some(HostPlatform::Gbc),
            "fc" | "nes" | "famicom" => Some(HostPlatform::Fc),
            "sfc" | "snes" | "superfamicom" | "super-famicom" => Some(HostPlatform::Sfc),
            "md" | "genesis" | "megadrive" | "mega-drive" => Some(HostPlatform::Md),
            "arcade" => Some(HostPlatform::Arcade),
            "neogeo" | "neo-geo" | "neo" => Some(HostPlatform::Neogeo),
            "ons" => Some(HostPlatform::Ons),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostCoreInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
    /// Library filename stem inside `cores/<id>/` (`<dylib>_libretro.so`).
    pub dylib: &'static str,
}

pub const HOST_CORES: [HostCoreInfo; 10] = [
    HostCoreInfo {
        id: "mgba",
        name: "mGBA",
        note: "默认核心",
        dylib: "mgba",
    },
    HostCoreInfo {
        id: "gpsp",
        name: "gpSP",
        note: "高速核心",
        dylib: "gpsp",
    },
    HostCoreInfo {
        id: "arqgba",
        name: "arqGBA",
        note: "备用核心",
        dylib: "arq_gba",
    },
    HostCoreInfo {
        id: "fceumm",
        name: "FCEUmm",
        note: "默认核心",
        dylib: "fceumm",
    },
    HostCoreInfo {
        id: "nestopia",
        name: "Nestopia",
        note: "高兼容核心",
        dylib: "nestopia",
    },
    HostCoreInfo {
        id: "snes9x",
        name: "Snes9x",
        note: "默认核心",
        dylib: "snes9x",
    },
    HostCoreInfo {
        id: "supafaust",
        name: "supafaust",
        note: "备用核心",
        dylib: "supafaust",
    },
    HostCoreInfo {
        id: "genesis_plus_gx",
        name: "Genesis Plus GX",
        note: "默认核心",
        dylib: "genesis_plus_gx",
    },
    HostCoreInfo {
        id: "fbneo",
        name: "FBNeo",
        note: "街机核心",
        dylib: "fbneo",
    },
    HostCoreInfo {
        id: "onsyuri",
        name: "OnscripterYuri",
        note: "ONS 核心",
        dylib: "onsyuri",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreChoice {
    pub info: HostCoreInfo,
    pub installed: bool,
}

pub fn core_info(id: &str) -> Option<HostCoreInfo> {
    let wanted = id.trim().to_ascii_lowercase();
    let wanted = wanted.strip_suffix("_libretro").unwrap_or(&wanted);
    // Accept the upstream library stem and the pre-rename legacy id so an old
    // `selected_core.txt` entry keeps working after upgrading the core pack.
    let wanted = match wanted {
        "arq_gba" | "armgba" => "arqgba",
        other => other,
    };
    HOST_CORES.iter().copied().find(|core| core.id == wanted)
}

fn core_installed(root: &Path, id: &str) -> bool {
    let Some(info) = core_info(id) else {
        return false;
    };
    root.join(CORES_DIR_REL)
        .join(info.id)
        .join(format!("{}_libretro.so", info.dylib))
        .is_file()
}

#[cfg(test)]
pub(crate) fn install_core_artifact(root: &Path, id: &str) {
    let info = core_info(id).unwrap_or(HOST_CORES[0]);
    let path = root
        .join(CORES_DIR_REL)
        .join(info.id)
        .join(format!("{}_libretro.so", info.dylib));
    let _ = fs::create_dir_all(path.parent().unwrap());
    let _ = fs::write(path, b"fake");
}

/// Same policy as linkSlot's `available_options(root, Platform)`:
/// offer installed cores in the canonical order.  Built-in cartridge
/// platforms keep the default core visible as a disabled fallback when nothing
/// is installed; Arcade and NeoGeo have no manual core picker until FBNeo is
/// present.
pub fn core_options_for(root: &Path, platform: HostPlatform) -> Vec<CoreChoice> {
    let mut choices: Vec<CoreChoice> = platform
        .core_ids()
        .iter()
        .filter_map(|id| core_info(id))
        .map(|info| CoreChoice {
            info,
            installed: core_installed(root, info.id),
        })
        .filter(|choice| choice.installed)
        .collect();
    if choices.is_empty() && platform.has_core_picker() {
        if let Some(info) = core_info(platform.default_core_id()) {
            choices.push(CoreChoice {
                info,
                installed: false,
            });
        }
    }
    choices
}

fn read_selected_cores(root: &Path) -> HashMap<String, String> {
    let Ok(text) = fs::read_to_string(root.join(SELECTED_CORE_FILE)) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with(';')
            || trimmed.starts_with('[')
        {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let Some(core) = core_info(value) else {
            continue;
        };
        out.insert(key.to_string(), core.id.to_string());
    }
    out
}

/// Persist one game's core choice in the same `stem = core_id` file and
/// format linkSlot uses (`slot-store::ini::write(SELECTED_CORE_FILE, ...)`).
/// Other games, comments and unknown lines are preserved; the update goes
/// through a same-directory temp file, fsync and rename.
pub fn write_selected_core(root: &Path, stem: &str, core_id: &str) -> Result<(), String> {
    let info = core_info(core_id).ok_or_else(|| format!("未知核心：{core_id}"))?;
    if stem.is_empty()
        || stem.trim() != stem
        || stem
            .chars()
            .any(|ch| ch == '\n' || ch == '\r' || ch == '=' || ch.is_control())
    {
        return Err(format!("无效的游戏标识：{stem:?}"));
    }
    let path = root.join(SELECTED_CORE_FILE);
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("读取 {} 失败：{err}", path.display())),
    };
    let mut out = String::with_capacity(existing.len() + stem.len() + info.id.len() + 8);
    let mut replaced = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        let key = if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with(';')
            || trimmed.starts_with('[')
        {
            None
        } else {
            trimmed.split_once('=').map(|(key, _)| key.trim())
        };
        if key == Some(stem) {
            if !replaced {
                out.push_str(stem);
                out.push_str(" = ");
                out.push_str(info.id);
                out.push('\n');
                replaced = true;
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !replaced {
        out.push_str(stem);
        out.push_str(" = ");
        out.push_str(info.id);
        out.push('\n');
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("创建目录失败：{err}"))?;
        let tmp = parent.join("selected_core.txt.tmp");
        let result = (|| -> std::io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp)?;
            use std::io::Write as _;
            file.write_all(out.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &path)?;
            if let Ok(dir) = fs::File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        })();
        if let Err(err) = result {
            let _ = fs::remove_file(&tmp);
            return Err(format!("写入 {} 失败：{err}", path.display()));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    Recent,
    Title,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            SortMode::Recent => "最近游玩",
            SortMode::Title => "名称排序",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            SortMode::Recent => SortMode::Title,
            SortMode::Title => SortMode::Recent,
        }
    }
}

/// Main-screen layout selected by Y.  Sort order is independent and stays as
/// the library's default recent order while switching layouts preserves the
/// currently selected game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Shelf,
    Grid,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Shelf => "封面货架",
            ViewMode::Grid => "紧凑网格",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            ViewMode::Shelf => ViewMode::Grid,
            ViewMode::Grid => ViewMode::Shelf,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryStatus {
    Ready,
    Empty,
    Missing,
    Error(String),
}

impl LibraryStatus {
    pub fn empty_title(&self, platform: HostPlatform) -> String {
        match self {
            LibraryStatus::Ready => String::new(),
            LibraryStatus::Empty => format!("还没有 {} 游戏", platform.display_name()),
            LibraryStatus::Missing => "未读取到 linkSlot 游戏库".to_string(),
            LibraryStatus::Error(_) => "读取游戏库失败".to_string(),
        }
    }

    pub fn empty_body(&self, platform: HostPlatform) -> String {
        match self {
            LibraryStatus::Ready => String::new(),
            LibraryStatus::Empty if platform.is_arcade() => format!(
                "请先在掌机模式通过 linkSlot 启用 {} 平台包并导入游戏，再重新进入主机模式。",
                platform.display_name()
            ),
            LibraryStatus::Empty => format!(
                "请先在掌机模式通过 linkSlot 导入 {} 游戏，再重新进入主机模式。",
                platform.display_name()
            ),
            LibraryStatus::Missing => {
                "未找到 linkSlot/Metadata/library.db，请确认 SD 卡已挂载并在掌机模式导入过游戏。"
                    .to_string()
            }
            LibraryStatus::Error(detail) => {
                format!("无法读取 linkSlot 游戏库：{detail}。请返回掌机模式后再试。")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostGame {
    pub platform: HostPlatform,
    pub rom: String,
    pub stem: String,
    pub title: String,
    pub cover: Option<PathBuf>,
    /// Optional plain-text description uploaded from the Web UI
    /// (`Info/<platform>/<stem>.txt`). Empty files are treated as absent.
    pub intro: Option<String>,
    /// Optional silent demo clip (`Info/<platform>/<stem>.mp4`).
    pub video: Option<PathBuf>,
    pub recent_rank: Option<usize>,
    pub favorite: bool,
    pub playtime_seconds: u64,
    pub last_played_at: Option<u64>,
}

impl HostGame {
    pub fn has_stats(&self) -> bool {
        self.playtime_seconds > 0 || self.last_played_at.is_some()
    }

    pub fn badge(&self) -> &'static str {
        match (self.recent_rank, self.favorite) {
            (Some(_), _) => "最近游玩",
            (None, true) => "收藏",
            _ => self.platform.label(),
        }
    }

    pub fn meta_line(&self, now_secs: u64, utc_offset_min: i32) -> String {
        let mut parts = vec![self.platform.display_name().to_string()];
        if self.playtime_seconds > 0 {
            parts.push(format!("已游玩 {}", format_duration(self.playtime_seconds)));
        } else {
            parts.push("尚未游玩".to_string());
        }
        if let Some(last) = self.last_played_at {
            parts.push(format!(
                "上次启动 {}",
                format_last_played(last, now_secs, utc_offset_min)
            ));
        }
        parts.join("  ·  ")
    }
}

#[derive(Debug, Clone)]
pub struct HostLibrary {
    pub root: PathBuf,
    pub utc_offset_min: i32,
    pub preferred: Option<(HostPlatform, String)>,
    pub selected_cores: HashMap<String, String>,
    platform: HostPlatform,
    games: [Vec<HostGame>; HostPlatform::COUNT],
    statuses: [LibraryStatus; HostPlatform::COUNT],
    core_options: [Vec<CoreChoice>; HostPlatform::COUNT],
}

pub fn resolve_root(explicit: Option<&str>) -> PathBuf {
    if let Some(path) = explicit {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    match std::env::var_os(SLOT_ROOT_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from(DEFAULT_SLOT_ROOT),
    }
}

pub fn database_path(root: &Path) -> PathBuf {
    root.join(DB_REL_PATH)
}

pub fn database_exists(root: &Path) -> bool {
    database_path(root).is_file()
}

impl HostLibrary {
    /// Load the supported platforms under `root`.  Never fails: a
    /// missing/corrupt database becomes an empty-state [`LibraryStatus`] so
    /// the UI can still explain the situation on the TV.
    pub fn load(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let mut library = HostLibrary {
            root: root.clone(),
            utc_offset_min: 480,
            preferred: None,
            selected_cores: read_selected_cores(&root),
            platform: HostPlatform::Gba,
            games: std::array::from_fn(|_| Vec::new()),
            statuses: std::array::from_fn(|_| LibraryStatus::Empty),
            core_options: std::array::from_fn(|index| {
                core_options_for(&root, HostPlatform::ALL[index])
            }),
        };
        let db_path = database_path(&root);
        if !db_path.is_file() {
            for status in &mut library.statuses {
                *status = LibraryStatus::Missing;
            }
            return library;
        }
        match load_rows(&db_path, &root) {
            Ok(rows) => {
                for game in rows {
                    library.games[game.platform.index()].push(game);
                }
            }
            Err(err) => {
                for status in &mut library.statuses {
                    *status = LibraryStatus::Error(err.clone());
                }
                return library;
            }
        }

        let config_dir = root.join("linkSlot/Config");
        let recents = read_ranked_list(&config_dir.join("recents.txt"));
        let favorites: HashSet<(HostPlatform, String)> =
            read_ranked_list(&config_dir.join("favorites.txt"))
                .into_keys()
                .collect();
        let stats = read_playtime_stats(&root);
        let (preferred, offset) = read_slot_state(&config_dir.join("slot.state"));
        if let Some(offset) = offset {
            library.utc_offset_min = offset;
        }
        library.preferred = preferred;

        for platform in HostPlatform::ALL {
            let games = &mut library.games[platform.index()];
            for game in games.iter_mut() {
                let key = (game.platform, game.stem.clone());
                game.recent_rank = recents.get(&key).copied();
                game.favorite = favorites.contains(&key);
                if let Some((seconds, last)) = stats.get(&key) {
                    game.playtime_seconds = *seconds;
                    game.last_played_at = *last;
                }
            }
            sort_games_vec(games, SortMode::Recent);
            library.statuses[platform.index()] = if games.is_empty() {
                LibraryStatus::Empty
            } else {
                LibraryStatus::Ready
            };
        }
        library
    }

    pub fn platform(&self) -> HostPlatform {
        self.platform
    }

    pub fn set_platform(&mut self, platform: HostPlatform) {
        self.platform = platform;
    }

    pub fn games(&self) -> &[HostGame] {
        &self.games[self.platform.index()]
    }

    pub fn games_for(&self, platform: HostPlatform) -> &[HostGame] {
        &self.games[platform.index()]
    }

    pub fn status(&self) -> &LibraryStatus {
        &self.statuses[self.platform.index()]
    }

    pub fn status_for(&self, platform: HostPlatform) -> &LibraryStatus {
        &self.statuses[platform.index()]
    }

    pub fn core_options(&self) -> &[CoreChoice] {
        &self.core_options[self.platform.index()]
    }

    pub fn core_options_for(&self, platform: HostPlatform) -> &[CoreChoice] {
        &self.core_options[platform.index()]
    }

    pub fn is_empty(&self) -> bool {
        self.games().is_empty()
    }

    /// Core id linkSlot would launch this game with: the saved choice when it
    /// is still installed and valid for the platform, otherwise the platform
    /// default (or the first installed choice if the default is absent).
    pub fn current_core_id(&self, stem: &str) -> &'static str {
        self.current_core_id_for(self.platform, stem)
    }

    pub fn current_core_id_for(&self, platform: HostPlatform, stem: &str) -> &'static str {
        let options = self.core_options_for(platform);
        let recorded = self
            .selected_cores
            .get(stem)
            .and_then(|id| core_info(id))
            .filter(|info| platform.core_ids().contains(&info.id))
            .filter(|info| {
                options
                    .iter()
                    .any(|choice| choice.installed && choice.info.id == info.id)
            });
        if let Some(info) = recorded {
            return info.id;
        }
        let default_id = platform.default_core_id();
        if options
            .iter()
            .any(|choice| choice.installed && choice.info.id == default_id)
        {
            return default_id;
        }
        options
            .iter()
            .find(|choice| choice.installed)
            .map(|choice| choice.info.id)
            .or_else(|| core_info(default_id).map(|info| info.id))
            .unwrap_or(default_id)
    }

    pub fn current_core(&self, stem: &str) -> HostCoreInfo {
        core_info(self.current_core_id(stem)).unwrap_or(HOST_CORES[0])
    }

    pub fn current_core_for(&self, platform: HostPlatform, stem: &str) -> HostCoreInfo {
        core_info(self.current_core_id_for(platform, stem)).unwrap_or(HOST_CORES[0])
    }

    pub fn set_current_core(&mut self, stem: &str, core_id: &str) {
        self.selected_cores
            .insert(stem.to_string(), core_id.to_string());
    }

    /// Unix timestamp (seconds) of the auto-resume state (`resume.state`) that
    /// linkSlot loads on a normal launch for this game and its current core.
    /// Missing or empty files mean “continue” is not available.
    pub fn quick_save_at(&self, platform: HostPlatform, stem: &str) -> Option<u64> {
        let core = slot_store::Core::parse(self.current_core_id_for(platform, stem))?;
        if !core.uses_libretro_state() {
            return None;
        }
        let platform = host_platform_to_store(platform);
        let dir = slot_store::StateRing::new(&self.root, platform, core, stem).dir().to_path_buf();
        let meta = fs::metadata(dir.join("resume.state")).ok()?;
        if !meta.is_file() || meta.len() == 0 {
            return None;
        }
        let modified = meta.modified().ok()?;
        let secs = modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Some(secs)
    }

    pub fn sort_games(&mut self, mode: SortMode) {
        let platform = self.platform;
        sort_games_vec(&mut self.games[platform.index()], mode);
    }

    pub fn initial_selection(&self) -> usize {
        self.initial_selection_for(self.platform)
    }

    pub fn initial_selection_for(&self, platform: HostPlatform) -> usize {
        self.preferred
            .as_ref()
            .filter(|(pref_platform, _)| *pref_platform == platform)
            .and_then(|(_, stem)| {
                self.games_for(platform)
                    .iter()
                    .position(|game| game.stem == *stem)
            })
            .unwrap_or(0)
    }
}

fn sort_games_vec(games: &mut [HostGame], mode: SortMode) {
    match mode {
        SortMode::Recent => games.sort_by(|a, b| {
            let rank_a = a.recent_rank.unwrap_or(usize::MAX);
            let rank_b = b.recent_rank.unwrap_or(usize::MAX);
            rank_a
                .cmp(&rank_b)
                .then_with(|| title_key(&a.title).cmp(&title_key(&b.title)))
                .then_with(|| a.stem.cmp(&b.stem))
        }),
        SortMode::Title => games.sort_by(|a, b| {
            title_key(&a.title)
                .cmp(&title_key(&b.title))
                .then_with(|| a.stem.cmp(&b.stem))
        }),
    }
}

fn title_key(title: &str) -> String {
    title.trim().to_lowercase()
}

fn load_rows(db_path: &Path, root: &Path) -> Result<Vec<HostGame>, String> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| err.to_string())?;
    let _ = conn.busy_timeout(Duration::from_millis(750));
    let mut stmt = conn
        .prepare("SELECT rom, platform, stem, title, cover FROM carts")
        .map_err(|err| err.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            let rom: String = row.get(0)?;
            let platform: String = row.get(1)?;
            let stem: String = row.get(2)?;
            let title: Option<String> = row.get(3)?;
            let cover: Option<String> = row.get(4)?;
            Ok((rom, platform, stem, title, cover))
        })
        .map_err(|err| err.to_string())?;
    let mut games = Vec::new();
    for row in rows {
        let (rom, platform, stem, title, cover) = row.map_err(|err| err.to_string())?;
        let Some(platform) = HostPlatform::from_token(&platform) else {
            continue;
        };
        let stem = if stem.trim().is_empty() {
            Path::new(&rom)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        } else {
            stem
        };
        if stem.is_empty() {
            continue;
        }
        let title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| stem.clone());
        let (intro, video) = resolve_info_assets(root, platform, &stem);
        games.push(HostGame {
            platform,
            cover: resolve_cover(root, platform, &stem, &title, cover.as_deref()),
            rom,
            stem,
            title,
            intro,
            video,
            recent_rank: None,
            favorite: false,
            playtime_seconds: 0,
            last_played_at: None,
        });
    }
    Ok(games)
}

/// Resolve the image shown on a host-mode card.
///
/// Retail box art (`BoxFronts/<platform>/<stem>`) wins over the cartridge
/// label / database cover so the TV shelf matches the Web detail page when a
/// box front has been imported or copied onto the card.  PNG, JPEG and JPEG
/// box fronts are supported by the host decoder; anything else falls back to
/// the original database-cover / `Labels/` scheme.
fn resolve_cover(
    root: &Path,
    platform: HostPlatform,
    stem: &str,
    title: &str,
    cover: Option<&str>,
) -> Option<PathBuf> {
    if is_safe_component(stem) {
        let box_dir = root.join("BoxFronts").join(platform.dir_name());
        for ext in ["png", "jpg", "jpeg"] {
            let path = box_dir.join(format!("{stem}.{ext}"));
            if path.is_file() {
                return Some(path);
            }
        }
    }
    if let Some(rel) = cover {
        let rel = rel.trim().trim_start_matches("./");
        if !rel.is_empty() {
            let candidate = Path::new(rel);
            let safe = candidate.is_relative()
                && !candidate
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir));
            if safe {
                let path = root.join(candidate);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    let label_dir = root.join("Labels").join(platform.dir_name());
    for name in [stem, title] {
        if !is_safe_component(name) {
            continue;
        }
        let path = label_dir.join(format!("{name}.png"));
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn is_safe_component(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && name != "." && name != ".."
}

fn host_platform_to_store(platform: HostPlatform) -> slot_store::Platform {
    match platform {
        HostPlatform::Gba => slot_store::Platform::Gba,
        HostPlatform::Gb => slot_store::Platform::Gb,
        HostPlatform::Gbc => slot_store::Platform::Gbc,
        HostPlatform::Fc => slot_store::Platform::Fc,
        HostPlatform::Sfc => slot_store::Platform::Sfc,
        HostPlatform::Md => slot_store::Platform::Md,
        HostPlatform::Arcade => slot_store::Platform::Arcade,
        HostPlatform::Neogeo => slot_store::Platform::Neogeo,
        HostPlatform::Ons => slot_store::Platform::Ons,
    }
}

/// Web uploads place the description and demo clip beside each other under
/// `Info/<platform>/`; both are optional and an unreadable/blank intro behaves
/// like “no description” so the detail page falls back to its empty state.
fn resolve_info_assets(
    root: &Path,
    platform: HostPlatform,
    stem: &str,
) -> (Option<String>, Option<PathBuf>) {
    if !is_safe_component(stem) {
        return (None, None);
    }
    let dir = root.join("Info").join(platform.dir_name());
    let intro = fs::read_to_string(dir.join(format!("{stem}.txt")))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    let video = dir.join(format!("{stem}.mp4"));
    let video = video.is_file().then_some(video);
    (intro, video)
}

fn parse_platform_key(line: &str) -> Option<(HostPlatform, String)> {
    let (platform, stem) = line.trim().split_once('/')?;
    let platform = HostPlatform::from_token(platform)?;
    let stem = stem.trim();
    if stem.is_empty() {
        None
    } else {
        Some((platform, stem.to_string()))
    }
}

fn read_ranked_list(path: &Path) -> HashMap<(HostPlatform, String), usize> {
    let mut map = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        if let Some(key) = parse_platform_key(line) {
            let next = map.len();
            map.entry(key).or_insert(next);
        }
    }
    map
}

fn read_slot_state(path: &Path) -> (Option<(HostPlatform, String)>, Option<i32>) {
    let Ok(text) = fs::read_to_string(path) else {
        return (None, None);
    };
    let mut preferred = None;
    let mut offset = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().trim_matches('"').trim_matches('\'');
        if key == "shelf_cart" {
            if let Some(key) = parse_platform_key(value) {
                preferred = Some(key);
            }
        } else if key == "utc_offset_min" {
            if let Ok(min) = value.parse::<i32>() {
                offset = Some(min);
            }
        }
    }
    (preferred, offset)
}

/// Aggregate `States/<platform>/<core>/<stem>/playtime.json` across cores for
/// every host-supported platform.  A single walk of each state tree is cheaper
/// on the SD card than probing every game.
fn read_playtime_stats(root: &Path) -> HashMap<(HostPlatform, String), (u64, Option<u64>)> {
    let mut stats: HashMap<(HostPlatform, String), (u64, Option<u64>)> = HashMap::new();
    for platform in HostPlatform::ALL {
        let states_root = root.join("States").join(platform.dir_name());
        let Ok(cores) = fs::read_dir(&states_root) else {
            continue;
        };
        for core in cores.flatten() {
            let core_path = core.path();
            if !core_path.is_dir() {
                continue;
            }
            let Ok(games) = fs::read_dir(&core_path) else {
                continue;
            };
            for game in games.flatten() {
                let game_path = game.path();
                if !game_path.is_dir() {
                    continue;
                }
                let Ok(bytes) = fs::read(game_path.join("playtime.json")) else {
                    continue;
                };
                let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                    continue;
                };
                if value
                    .get("schema")
                    .and_then(Value::as_u64)
                    .is_some_and(|schema| schema > 1)
                {
                    continue;
                }
                let seconds = value
                    .get("total_seconds")
                    .and_then(Value::as_u64)
                    .or_else(|| value.get("seconds").and_then(Value::as_u64))
                    .unwrap_or(0);
                let last = value
                    .get("last_played_at")
                    .and_then(Value::as_u64)
                    .filter(|v| *v > 0);
                if seconds == 0 && last.is_none() {
                    continue;
                }
                let stem = game.file_name().to_string_lossy().to_string();
                let entry = stats.entry((platform, stem)).or_insert((0, None));
                entry.0 = entry.0.max(seconds);
                entry.1 = match (entry.1, last) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            }
        }
    }
    stats
}

pub fn clock_text(now_secs: u64, utc_offset_min: i32) -> String {
    let local = local_secs(now_secs, utc_offset_min);
    format!("{:02}:{:02}", (local / 3600) % 24, (local / 60) % 60)
}

pub fn format_duration(seconds: u64) -> String {
    if seconds < 60 {
        return "不足 1 分钟".to_string();
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes} 分钟");
    }
    let hours = minutes / 60;
    let rem = minutes % 60;
    if rem == 0 {
        format!("{hours} 小时")
    } else {
        format!("{hours} 小时 {rem} 分")
    }
}

pub fn format_last_played(last_secs: u64, now_secs: u64, utc_offset_min: i32) -> String {
    let offset = i64::from(utc_offset_min) * 60;
    let last_local = last_secs as i64 + offset;
    let now_local = now_secs as i64 + offset;
    let last_day = last_local.div_euclid(86_400);
    let today = now_local.div_euclid(86_400);
    let (y, m, d) = civil_from_days(last_day);
    let time = format!(
        "{:02}:{:02}",
        (last_local.rem_euclid(86_400) / 3600),
        (last_local.rem_euclid(3600) / 60)
    );
    if last_day == today {
        format!("今天 {time}")
    } else if last_day + 1 == today {
        format!("昨天 {time}")
    } else {
        let (now_y, _, _) = civil_from_days(today);
        if y == now_y {
            format!("{m}月{d}日 {time}")
        } else {
            format!("{y}-{m:02}-{d:02} {time}")
        }
    }
}

/// Short relative label for a quick-save timestamp: "刚刚", "2 分钟前",
/// "3 小时前", then the same calendar format as last-played.
pub fn format_saved_ago(saved_secs: u64, now_secs: u64, utc_offset_min: i32) -> String {
    let age = now_secs.saturating_sub(saved_secs);
    if age < 60 {
        "刚刚".to_string()
    } else if age < 3600 {
        format!("{} 分钟前", age / 60)
    } else if age < 86_400 {
        format!("{} 小时前", age / 3600)
    } else {
        format_last_played(saved_secs, now_secs, utc_offset_min)
    }
}

fn local_secs(now_secs: u64, utc_offset_min: i32) -> i64 {
    (now_secs as i64 + i64::from(utc_offset_min) * 60).max(0)
}

/// Days since 1970-01-01 -> (year, month, day), Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

    struct TempRoot(PathBuf);
    impl TempRoot {
        fn new(tag: &str) -> Self {
            let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("linkdock-ui-lib-{}-{tag}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            TempRoot(path)
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_db(root: &Path, rows: &[(&str, &str, &str, &str, Option<&str>)]) {
        let db = database_path(root);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE carts (
                rom TEXT NOT NULL,
                platform TEXT NOT NULL,
                stem TEXT NOT NULL,
                title TEXT,
                cover TEXT
            );",
        )
        .unwrap();
        for (rom, platform, stem, title, cover) in rows {
            conn.execute(
                "INSERT INTO carts (rom, platform, stem, title, cover) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![rom, platform, stem, title, cover],
            )
            .unwrap();
        }
    }

    fn write_cover_for(root: &Path, platform: HostPlatform, name: &str, bytes: &[u8]) -> PathBuf {
        let path = root
            .join("Labels")
            .join(platform.dir_name())
            .join(format!("{name}.png"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn write_box_front_for(root: &Path, platform: HostPlatform, file: &str, bytes: &[u8]) -> PathBuf {
        let path = root
            .join("BoxFronts")
            .join(platform.dir_name())
            .join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn box_fronts_take_priority_and_unsupported_formats_fall_back() {
        let tmp = TempRoot::new("boxfronts");
        let ct_label = write_cover_for(&tmp.0, HostPlatform::Gba, "ct", b"label");
        let ct_box = write_box_front_for(&tmp.0, HostPlatform::Gba, "ct.png", b"box");
        let aladdin_db = write_cover_for(&tmp.0, HostPlatform::Gba, "aladdin", b"db-cover");
        write_cover_for(&tmp.0, HostPlatform::Gba, "aladdin", b"same");
        let mario_box = write_box_front_for(&tmp.0, HostPlatform::Gba, "mario.jpg", b"box-jpg");
        let zelda_label = write_cover_for(&tmp.0, HostPlatform::Gba, "zelda", b"label");
        write_box_front_for(&tmp.0, HostPlatform::Gba, "zelda.webp", b"box-webp");
        make_db(
            &tmp.0,
            &[
                (
                    "Roms/GBA/CT.gba",
                    "GBA",
                    "ct",
                    "CT特种部队1",
                    Some("Labels/GBA/ct.png"),
                ),
                (
                    "Roms/GBA/Aladdin.gba",
                    "GBA",
                    "aladdin",
                    "阿拉丁",
                    Some("Labels/GBA/aladdin.png"),
                ),
                ("Roms/GBA/Mario.gba", "GBA", "mario", "马里奥", None),
                ("Roms/GBA/Zelda.gba", "GBA", "zelda", "塞尔达", None),
            ],
        );
        let mut lib = HostLibrary::load(&tmp.0);
        let by_stem = |lib: &HostLibrary, stem: &str| {
            lib.games_for(HostPlatform::Gba)
                .iter()
                .find(|g| g.stem == stem)
                .unwrap()
                .cover
                .clone()
        };
        assert_eq!(by_stem(&lib, "ct").as_deref(), Some(ct_box.as_path()));
        assert_eq!(
            by_stem(&lib, "aladdin").as_deref(),
            Some(aladdin_db.as_path())
        );
        assert_eq!(by_stem(&lib, "mario").as_deref(), Some(mario_box.as_path()));
        assert_eq!(
            by_stem(&lib, "zelda").as_deref(),
            Some(zelda_label.as_path())
        );
        assert_ne!(by_stem(&lib, "ct").as_deref(), Some(ct_label.as_path()));
        let _ = &mut lib;
    }

    #[test]
    fn missing_database_is_an_empty_state_not_an_error() {
        let tmp = TempRoot::new("missing");
        let lib = HostLibrary::load(&tmp.0);
        assert_eq!(lib.status_for(HostPlatform::Gba), &LibraryStatus::Missing);
        assert_eq!(lib.status_for(HostPlatform::Fc), &LibraryStatus::Missing);
        assert!(lib.is_empty());
        assert!(lib
            .status_for(HostPlatform::Gba)
            .empty_body(HostPlatform::Gba)
            .contains("library.db"));
    }

    #[test]
    fn platform_registry_matches_handheld_order_and_aliases() {
        assert_eq!(
            HostPlatform::ALL
                .iter()
                .map(|p| p.dir_name())
                .collect::<Vec<_>>(),
            vec!["GBA", "GB", "GBC", "FC", "SFC", "MD", "Arcade", "NeoGeo", "ONS"]
        );
        for (index, platform) in HostPlatform::ALL.iter().copied().enumerate() {
            assert_eq!(platform.index(), index);
            assert_eq!(HostPlatform::from_token(platform.dir_name()), Some(platform));
            assert_eq!(
                HostPlatform::from_token(platform.action_name()),
                Some(platform)
            );
            assert!(!platform.label().is_empty());
            assert!(!platform.display_name().is_empty());
            assert!(platform.core_ids().contains(&platform.default_core_id()));
        }
        assert_eq!(HostPlatform::from_token("snes"), Some(HostPlatform::Sfc));
        assert_eq!(HostPlatform::from_token("GBC"), Some(HostPlatform::Gbc));
        assert_eq!(HostPlatform::from_token("genesis"), Some(HostPlatform::Md));
        assert_eq!(HostPlatform::from_token("dmg"), Some(HostPlatform::Gb));
        assert_eq!(HostPlatform::from_token("psp"), None);
    }

    #[test]
    fn loads_supported_platforms_and_resolves_covers() {
        let tmp = TempRoot::new("load");
        let cover_path = write_cover_for(&tmp.0, HostPlatform::Gba, "ct", b"fake");
        let fallback_path = write_cover_for(&tmp.0, HostPlatform::Gba, "aladdin", b"fake");
        let fc_path = write_cover_for(&tmp.0, HostPlatform::Fc, "mario", b"fake");
        let gb_path = write_cover_for(&tmp.0, HostPlatform::Gb, "tetris", b"fake");
        let gbc_path = write_cover_for(&tmp.0, HostPlatform::Gbc, "crystal", b"fake");
        let sfc_path = write_cover_for(&tmp.0, HostPlatform::Sfc, "smw", b"fake");
        let md_path = write_cover_for(&tmp.0, HostPlatform::Md, "sonic", b"fake");
        let arcade_path = write_cover_for(&tmp.0, HostPlatform::Arcade, "SF2 Title", b"fake");
        make_db(
            &tmp.0,
            &[
                (
                    "Roms/GBA/CT.gba",
                    "GBA",
                    "ct",
                    "CT特种部队1",
                    Some("Labels/GBA/ct.png"),
                ),
                ("Roms/GBA/Aladdin.gba", "GBA", "aladdin", "", None),
                ("Roms/GB/Tetris.gb", "GB", "tetris", "Tetris", Some("Labels/GB/tetris.png")),
                (
                    "Roms/GBC/Crystal.gbc",
                    "GBC",
                    "crystal",
                    "宝可梦 水晶",
                    Some("Labels/GBC/crystal.png"),
                ),
                ("Roms/FC/Mario.nes", "FC", "mario", "马里奥", None),
                ("Roms/SFC/SMW.sfc", "SFC", "smw", "超级马里奥世界", Some("Labels/SFC/smw.png")),
                ("Roms/MD/Sonic.md", "MD", "sonic", "索尼克", Some("Labels/MD/sonic.png")),
                ("Roms/Arcade/sf2.zip", "Arcade", "sf2", "SF2 Title", None),
                ("Roms/NeoGeo/kof.zip", "NeoGeo", "kof", "KOF", None),
            ],
        );
        let mut lib = HostLibrary::load(&tmp.0);
        assert_eq!(lib.status_for(HostPlatform::Gba), &LibraryStatus::Ready);
        assert_eq!(lib.games_for(HostPlatform::Gba).len(), 2);
        let ct = lib
            .games_for(HostPlatform::Gba)
            .iter()
            .find(|g| g.stem == "ct")
            .unwrap();
        assert_eq!(ct.title, "CT特种部队1");
        assert_eq!(ct.cover.as_deref(), Some(cover_path.as_path()));
        let aladdin = lib
            .games_for(HostPlatform::Gba)
            .iter()
            .find(|g| g.stem == "aladdin")
            .unwrap();
        assert_eq!(aladdin.title, "aladdin");
        assert_eq!(aladdin.cover.as_deref(), Some(fallback_path.as_path()));

        lib.set_platform(HostPlatform::Gb);
        assert_eq!(lib.status_for(HostPlatform::Gb), &LibraryStatus::Ready);
        let gb = &lib.games()[0];
        assert_eq!(gb.title, "Tetris");
        assert_eq!(gb.badge(), "GB");
        assert_eq!(gb.cover.as_deref(), Some(gb_path.as_path()));
        assert!(gb.meta_line(0, 480).starts_with("GB  ·  "));

        lib.set_platform(HostPlatform::Gbc);
        assert_eq!(lib.status_for(HostPlatform::Gbc), &LibraryStatus::Ready);
        let gbc = &lib.games()[0];
        assert_eq!(gbc.title, "宝可梦 水晶");
        assert_eq!(gbc.badge(), "GBC");
        assert_eq!(gbc.cover.as_deref(), Some(gbc_path.as_path()));

        lib.set_platform(HostPlatform::Fc);
        let fc = &lib.games()[0];
        assert_eq!(fc.platform, HostPlatform::Fc);
        assert_eq!(fc.title, "马里奥");
        assert_eq!(fc.cover.as_deref(), Some(fc_path.as_path()));
        assert_eq!(fc.badge(), "FC");
        assert!(fc.meta_line(0, 480).starts_with("FC  ·  "));

        lib.set_platform(HostPlatform::Sfc);
        assert_eq!(lib.status_for(HostPlatform::Sfc), &LibraryStatus::Ready);
        let sfc = &lib.games()[0];
        assert_eq!(sfc.title, "超级马里奥世界");
        assert_eq!(sfc.badge(), "SFC");
        assert_eq!(sfc.cover.as_deref(), Some(sfc_path.as_path()));

        lib.set_platform(HostPlatform::Md);
        assert_eq!(lib.status_for(HostPlatform::Md), &LibraryStatus::Ready);
        let md = &lib.games()[0];
        assert_eq!(md.title, "索尼克");
        assert_eq!(md.badge(), "MD");
        assert_eq!(md.cover.as_deref(), Some(md_path.as_path()));

        lib.set_platform(HostPlatform::Arcade);
        let arcade = &lib.games()[0];
        assert_eq!(arcade.platform, HostPlatform::Arcade);
        assert_eq!(arcade.badge(), "街机");
        assert_eq!(arcade.cover.as_deref(), Some(arcade_path.as_path()));

        lib.set_platform(HostPlatform::Neogeo);
        assert_eq!(lib.status_for(HostPlatform::Neogeo), &LibraryStatus::Ready);
        assert_eq!(lib.games()[0].badge(), "NEO");
    }

    #[test]
    fn quick_save_paths_cover_gb_gbc_sfc_and_md() {
        let tmp = TempRoot::new("quick-save-all");
        make_db(
            &tmp.0,
            &[
                ("Roms/GB/Tetris.gb", "GB", "tetris", "Tetris", None),
                ("Roms/GBC/Crystal.gbc", "GBC", "crystal", "Crystal", None),
                ("Roms/SFC/SMW.sfc", "SFC", "smw", "SMW", None),
                ("Roms/MD/Sonic.md", "MD", "sonic", "Sonic", None),
            ],
        );
        let lib = HostLibrary::load(&tmp.0);
        for (platform, store, core, stem) in [
            (HostPlatform::Gb, slot_store::Platform::Gb, "mgba", "tetris"),
            (HostPlatform::Gbc, slot_store::Platform::Gbc, "mgba", "crystal"),
            (HostPlatform::Sfc, slot_store::Platform::Sfc, "snes9x", "smw"),
            (
                HostPlatform::Md,
                slot_store::Platform::Md,
                "genesis_plus_gx",
                "sonic",
            ),
        ] {
            assert_eq!(lib.quick_save_at(platform, stem), None);
            let dir = slot_store::state_dir(&tmp.0, store, slot_store::Core::parse(core).unwrap(), stem);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("resume.state"), b"state").unwrap();
            assert!(
                lib.quick_save_at(platform, stem).is_some(),
                "{platform:?} quick save must resolve under States/{}",
                platform.dir_name()
            );
        }
    }

    #[test]
    fn empty_platform_has_its_own_empty_state_while_others_stay_ready() {
        let tmp = TempRoot::new("empty");
        make_db(
            &tmp.0,
            &[("Roms/FC/Mario.nes", "FC", "mario", "马里奥", None)],
        );
        let mut lib = HostLibrary::load(&tmp.0);
        assert_eq!(lib.status_for(HostPlatform::Gba), &LibraryStatus::Empty);
        assert!(lib.games().is_empty());
        assert!(lib
            .status_for(HostPlatform::Gba)
            .empty_title(HostPlatform::Gba)
            .contains("GBA"));
        assert!(lib
            .status_for(HostPlatform::Gba)
            .empty_body(HostPlatform::Gba)
            .contains("GBA"));
        lib.set_platform(HostPlatform::Fc);
        assert_eq!(lib.status_for(HostPlatform::Fc), &LibraryStatus::Ready);
        assert_eq!(lib.games().len(), 1);
        lib.set_platform(HostPlatform::Arcade);
        assert!(lib
            .status_for(HostPlatform::Arcade)
            .empty_body(HostPlatform::Arcade)
            .contains("平台包"));
    }

    #[test]
    fn corrupt_database_reports_error_state() {
        let tmp = TempRoot::new("corrupt");
        let db = database_path(&tmp.0);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::write(&db, b"not sqlite").unwrap();
        let lib = HostLibrary::load(&tmp.0);
        for platform in HostPlatform::ALL {
            assert!(matches!(
                lib.status_for(platform),
                LibraryStatus::Error(_)
            ));
            assert!(lib.games_for(platform).is_empty());
        }
    }

    #[test]
    fn recents_favorites_playtime_and_preferred_selection_are_loaded() {
        let tmp = TempRoot::new("meta");
        make_db(
            &tmp.0,
            &[
                ("a.gba", "GBA", "a", "Alpha", None),
                ("b.gba", "GBA", "b", "Beta", None),
                ("c.gba", "GBA", "c", "Gamma", None),
                ("m.nes", "FC", "m", "Mario", None),
            ],
        );
        let config = tmp.0.join("linkSlot/Config");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("recents.txt"),
            "GBA/b\nGBA/a\nFC/other\nFC/m\n",
        )
        .unwrap();
        fs::write(config.join("favorites.txt"), "GBA/c\nFC/m\n").unwrap();
        fs::write(
            config.join("slot.state"),
            "utc_offset_min=540\nshelf_cart=GBA/c\n",
        )
        .unwrap();
        let state = tmp.0.join("States/GBA/mgba/a");
        fs::create_dir_all(&state).unwrap();
        fs::write(
            state.join("playtime.json"),
            r#"{"schema":1,"seconds":1200,"last_played_at":1700000000}"#,
        )
        .unwrap();
        let fc_state = tmp.0.join("States/FC/fceumm/m");
        fs::create_dir_all(&fc_state).unwrap();
        fs::write(
            fc_state.join("playtime.json"),
            r#"{"schema":1,"seconds":300,"last_played_at":1700000100}"#,
        )
        .unwrap();

        let mut lib = HostLibrary::load(&tmp.0);
        assert_eq!(lib.utc_offset_min, 540);
        assert_eq!(
            lib.preferred,
            Some((HostPlatform::Gba, "c".to_string()))
        );
        assert_eq!(lib.initial_selection(), 2);
        assert_eq!(lib.initial_selection_for(HostPlatform::Fc), 0);
        let order: Vec<_> = lib.games().iter().map(|g| g.stem.as_str()).collect();
        assert_eq!(order, vec!["b", "a", "c"]);
        let a = lib.games().iter().find(|g| g.stem == "a").unwrap();
        assert_eq!(a.playtime_seconds, 1200);
        assert_eq!(a.last_played_at, Some(1_700_000_000));
        assert_eq!(a.recent_rank, Some(1));
        let c = lib.games().iter().find(|g| g.stem == "c").unwrap();
        assert!(c.favorite);
        assert_eq!(c.badge(), "收藏");
        let b = lib.games().iter().find(|g| g.stem == "b").unwrap();
        assert_eq!(b.badge(), "最近游玩");

        lib.set_platform(HostPlatform::Fc);
        let m = &lib.games()[0];
        assert_eq!(m.stem, "m");
        assert_eq!(m.playtime_seconds, 300);
        assert_eq!(m.last_played_at, Some(1_700_000_100));
        assert!(m.favorite);
        assert_eq!(m.recent_rank, Some(3));
    }

    #[test]
    fn title_sort_is_stable_and_case_insensitive() {
        let tmp = TempRoot::new("sort");
        make_db(
            &tmp.0,
            &[
                ("z.gba", "GBA", "z", "zelda", None),
                ("a.gba", "GBA", "a", "Alpha", None),
                ("m.gba", "GBA", "m", "mario", None),
            ],
        );
        let mut lib = HostLibrary::load(&tmp.0);
        lib.sort_games(SortMode::Title);
        let order: Vec<_> = lib.games().iter().map(|g| g.stem.as_str()).collect();
        assert_eq!(order, vec!["a", "m", "z"]);
        assert_eq!(SortMode::Recent.toggled(), SortMode::Title);
        assert_eq!(SortMode::Title.toggled(), SortMode::Recent);
        assert_eq!(ViewMode::Shelf.label(), "封面货架");
        assert_eq!(ViewMode::Grid.label(), "紧凑网格");
        assert_eq!(ViewMode::Shelf.toggled(), ViewMode::Grid);
        assert_eq!(ViewMode::Grid.toggled(), ViewMode::Shelf);
    }

    #[test]
    fn duration_and_relative_time_formatting() {
        assert_eq!(format_duration(30), "不足 1 分钟");
        assert_eq!(format_duration(90), "1 分钟");
        assert_eq!(format_duration(3600), "1 小时");
        assert_eq!(format_duration(3600 + 40 * 60), "1 小时 40 分");
        // 2023-11-14 22:13:20 UTC = 2023-11-15 06:13:20 at UTC+8.
        assert_eq!(clock_text(1_700_000_000, 480), "06:13");
        let now = 1_700_000_000 + 24 * 3600;
        assert_eq!(format_last_played(1_700_000_000, now, 480), "昨天 06:13");
        assert_eq!(
            format_last_played(1_700_000_000, 1_700_000_000 + 60, 480),
            "今天 06:13"
        );
        let same_year = 1_700_000_000 + 40 * 86_400;
        let _ = same_year;
    }

    fn install_core(root: &Path, id: &str) {
        install_core_artifact(root, id);
    }

    #[test]
    fn core_options_mirror_link_slot_availability_and_recorded_choice() {
        let tmp = TempRoot::new("cores");
        make_db(
            &tmp.0,
            &[
                ("a.gba", "GBA", "a", "Alpha", None),
                ("b.gba", "GBA", "b", "Beta", None),
                ("m.nes", "FC", "m", "Mario", None),
                ("w.sfc", "SFC", "w", "World", None),
                ("s.md", "MD", "s", "Sonic", None),
            ],
        );
        install_core(&tmp.0, "mgba");
        install_core(&tmp.0, "arqgba");
        install_core(&tmp.0, "fceumm");
        install_core(&tmp.0, "snes9x");
        install_core(&tmp.0, "supafaust");
        install_core(&tmp.0, "genesis_plus_gx");
        let config = tmp.0.join("linkSlot/Config");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("selected_core.txt"),
            "# keep me\na = armgba\nb = gpsp\nm = nestopia\nw = supafaust\ns = genesis_plus_gx\n",
        )
        .unwrap();
        let mut lib = HostLibrary::load(&tmp.0);
        let ids: Vec<_> = lib.core_options().iter().map(|c| c.info.id).collect();
        assert_eq!(ids, vec!["mgba", "arqgba"], "uninstalled gpSP is hidden");
        assert_eq!(lib.current_core_id("a"), "arqgba");
        // Recorded gpSP is no longer installed on this card -> default mGBA.
        assert_eq!(lib.current_core_id("b"), "mgba");
        assert_eq!(lib.current_core("a").name, "arqGBA");

        lib.set_platform(HostPlatform::Fc);
        let fc_ids: Vec<_> = lib.core_options().iter().map(|c| c.info.id).collect();
        assert_eq!(fc_ids, vec!["fceumm"]);
        assert_eq!(lib.current_core_id("m"), "fceumm");
        assert_eq!(lib.current_core("m").name, "FCEUmm");

        lib.set_platform(HostPlatform::Gb);
        let gb_ids: Vec<_> = lib.core_options().iter().map(|c| c.info.id).collect();
        assert_eq!(gb_ids, vec!["mgba"]);
        assert_eq!(lib.current_core_id("tetris"), "mgba");
        lib.set_platform(HostPlatform::Gbc);
        assert_eq!(lib.current_core_id("crystal"), "mgba");

        lib.set_platform(HostPlatform::Sfc);
        let sfc_ids: Vec<_> = lib.core_options().iter().map(|c| c.info.id).collect();
        assert_eq!(sfc_ids, vec!["snes9x", "supafaust"]);
        assert_eq!(lib.current_core_id("w"), "supafaust");
        assert_eq!(lib.current_core_id("other"), "snes9x");

        lib.set_platform(HostPlatform::Md);
        let md_ids: Vec<_> = lib.core_options().iter().map(|c| c.info.id).collect();
        assert_eq!(md_ids, vec!["genesis_plus_gx"]);
        assert_eq!(lib.current_core_id("s"), "genesis_plus_gx");
        assert_eq!(lib.current_core("s").name, "Genesis Plus GX");

        lib.set_platform(HostPlatform::Arcade);
        assert!(lib.core_options().is_empty());
        assert_eq!(lib.current_core_id("sf2"), "fbneo");
        install_core(&tmp.0, "fbneo");
        let mut lib = HostLibrary::load(&tmp.0);
        lib.set_platform(HostPlatform::Neogeo);
        let neo_ids: Vec<_> = lib.core_options().iter().map(|c| c.info.id).collect();
        assert_eq!(neo_ids, vec!["fbneo"]);
        assert_eq!(lib.current_core("kof").name, "FBNeo");
    }

    #[test]
    fn no_installed_cores_keeps_a_disabled_fallback_only_for_cart_platforms() {
        let tmp = TempRoot::new("no-cores");
        let choices = core_options_for(&tmp.0, HostPlatform::Gba);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].info.id, "mgba");
        assert!(!choices[0].installed);
        let fc = core_options_for(&tmp.0, HostPlatform::Fc);
        assert_eq!(fc.len(), 1);
        assert_eq!(fc[0].info.id, "fceumm");
        assert!(!fc[0].installed);
        let sfc = core_options_for(&tmp.0, HostPlatform::Sfc);
        assert_eq!(sfc.len(), 1);
        assert_eq!(sfc[0].info.id, "snes9x");
        assert!(!sfc[0].installed);
        let md = core_options_for(&tmp.0, HostPlatform::Md);
        assert_eq!(md.len(), 1);
        assert_eq!(md[0].info.id, "genesis_plus_gx");
        assert!(!md[0].installed);
        assert!(core_options_for(&tmp.0, HostPlatform::Arcade).is_empty());
    }

    #[test]
    fn write_selected_core_updates_one_game_and_preserves_other_lines() {
        let tmp = TempRoot::new("write-core");
        let config = tmp.0.join("linkSlot/Config");
        fs::create_dir_all(&config).unwrap();
        let path = config.join("selected_core.txt");
        fs::write(
            &path,
            "# comment\nalpha = mgba\nbeta = arqgba\nalpha = gpsp\n",
        )
        .unwrap();
        write_selected_core(&tmp.0, "alpha", "gpsp").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# comment\nalpha = gpsp\nbeta = arqgba\n"
        );
        write_selected_core(&tmp.0, "beta", "mgba").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# comment\nalpha = gpsp\nbeta = mgba\n"
        );
        write_selected_core(&tmp.0, "gamma", "armgba").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# comment\nalpha = gpsp\nbeta = mgba\ngamma = arqgba\n"
        );
        write_selected_core(&tmp.0, "mario", "nestopia").unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("mario = nestopia\n"));
        assert!(!config.join("selected_core.txt.tmp").exists());
    }

    #[test]
    fn write_selected_core_rejects_unknown_core_and_malformed_keys() {
        let tmp = TempRoot::new("bad-core");
        assert!(write_selected_core(&tmp.0, "alpha", "unknown").is_err());
        assert!(write_selected_core(&tmp.0, "bad=key", "mgba").is_err());
        assert!(write_selected_core(&tmp.0, "bad\nkey", "mgba").is_err());
        assert!(write_selected_core(&tmp.0, " ", "mgba").is_err());
        assert!(!tmp.0.join(SELECTED_CORE_FILE).exists());
    }
}