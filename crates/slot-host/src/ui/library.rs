//! Read-only view of linkSlot's GBA library.
//!
//! linkDock never imports ROMs or writes linkSlot's database.  It reads the
//! GBA rows from `linkSlot/Metadata/library.db`, resolves the already imported
//! cover files under `Labels/GBA/`, and pulls optional metadata (recents,
//! favourites, playtime, last selection, UTC offset) from the companion
//! app's files.  Missing or unreadable data is represented as an empty-state
//! status instead of failing the host-mode session.

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PLATFORM: &str = "GBA";
pub const SLOT_ROOT_ENV: &str = "SLOT_ROOT";
pub const DEFAULT_SLOT_ROOT: &str = "/mnt/sdcard";
pub const DB_REL_PATH: &str = "linkSlot/Metadata/library.db";
pub const COVER_DIR_REL: &str = "Labels/GBA";
pub const SELECTED_CORE_FILE: &str = "linkSlot/Config/selected_core.txt";
pub const CORES_DIR_REL: &str = "System/linkSlot/cores";
pub const DEFAULT_CORE_ID: &str = "mgba";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GbaCoreInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
}

pub const GBA_CORES: [GbaCoreInfo; 3] = [
    GbaCoreInfo {
        id: "mgba",
        name: "mGBA",
        note: "默认核心",
    },
    GbaCoreInfo {
        id: "gpsp",
        name: "gpSP",
        note: "高速核心",
    },
    GbaCoreInfo {
        id: "armgba",
        name: "armGBA",
        note: "备用核心",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreChoice {
    pub info: GbaCoreInfo,
    pub installed: bool,
}

pub fn core_info(id: &str) -> Option<GbaCoreInfo> {
    GBA_CORES.iter().copied().find(|core| core.id == id)
}

/// Same policy as linkSlot's `available_options(root, Platform::Gba)`:
/// offer installed GBA cores in the canonical order; if none is installed,
/// keep mGBA visible as a disabled fallback entry so the page is never blank.
pub fn gba_core_options(root: &Path) -> Vec<CoreChoice> {
    let mut choices: Vec<CoreChoice> = GBA_CORES
        .iter()
        .copied()
        .map(|info| CoreChoice {
            info,
            installed: root
                .join(CORES_DIR_REL)
                .join(info.id)
                .join(format!("{}_libretro.so", info.id))
                .is_file(),
        })
        .filter(|choice| choice.installed)
        .collect();
    if choices.is_empty() {
        choices.push(CoreChoice {
            info: GBA_CORES[0],
            installed: false,
        });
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
        let core = match value.trim().to_ascii_lowercase().as_str() {
            "mgba" => "mgba",
            "gpsp" => "gpsp",
            "armgba" | "armgba_libretro" => "armgba",
            _ => continue,
        };
        out.insert(key.to_string(), core.to_string());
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
    pub fn empty_title(&self) -> &'static str {
        match self {
            LibraryStatus::Ready => "",
            LibraryStatus::Empty => "游戏库为空",
            LibraryStatus::Missing => "未读取到 linkSlot 游戏库",
            LibraryStatus::Error(_) => "读取游戏库失败",
        }
    }

    pub fn empty_body(&self) -> String {
        match self {
            LibraryStatus::Ready => String::new(),
            LibraryStatus::Empty => {
                "请先在掌机模式通过 linkSlot 导入 GBA 游戏，再重新进入主机模式。".to_string()
            }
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
pub struct GbaGame {
    pub rom: String,
    pub stem: String,
    pub title: String,
    pub cover: Option<PathBuf>,
    pub recent_rank: Option<usize>,
    pub favorite: bool,
    pub playtime_seconds: u64,
    pub last_played_at: Option<u64>,
}

impl GbaGame {
    pub fn has_stats(&self) -> bool {
        self.playtime_seconds > 0 || self.last_played_at.is_some()
    }

    pub fn badge(&self) -> &'static str {
        match (self.recent_rank, self.favorite) {
            (Some(_), _) => "最近游玩",
            (None, true) => "收藏",
            _ => "GBA",
        }
    }

    pub fn meta_line(&self, now_secs: u64, utc_offset_min: i32) -> String {
        let mut parts = vec![PLATFORM.to_string()];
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
pub struct GbaLibrary {
    pub root: PathBuf,
    pub games: Vec<GbaGame>,
    pub status: LibraryStatus,
    pub utc_offset_min: i32,
    pub preferred_stem: Option<String>,
    pub core_options: Vec<CoreChoice>,
    pub selected_cores: HashMap<String, String>,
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

impl GbaLibrary {
    /// Load the GBA library under `root`.  Never fails: a missing/corrupt
    /// database becomes an empty-state [`LibraryStatus`] so the UI can still
    /// explain the situation on the TV.
    pub fn load(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let mut library = GbaLibrary {
            root: root.clone(),
            games: Vec::new(),
            status: LibraryStatus::Empty,
            utc_offset_min: 480,
            preferred_stem: None,
            core_options: gba_core_options(&root),
            selected_cores: read_selected_cores(&root),
        };
        let db_path = database_path(&root);
        if !db_path.is_file() {
            library.status = LibraryStatus::Missing;
            return library;
        }
        match load_rows(&db_path) {
            Ok(rows) => {
                library.games = rows;
                library.status = if library.games.is_empty() {
                    LibraryStatus::Empty
                } else {
                    LibraryStatus::Ready
                };
                if matches!(library.status, LibraryStatus::Empty) {
                    return library;
                }
            }
            Err(err) => {
                library.status = LibraryStatus::Error(err);
                return library;
            }
        }

        let config_dir = root.join("linkSlot/Config");
        let recents = read_ranked_list(&config_dir.join("recents.txt"));
        let favorites: HashSet<String> = read_ranked_list(&config_dir.join("favorites.txt"))
            .into_keys()
            .collect();
        let stats = read_playtime_stats(&root);
        let (preferred, offset) = read_slot_state(&config_dir.join("slot.state"));
        if let Some(offset) = offset {
            library.utc_offset_min = offset;
        }
        library.preferred_stem = preferred;

        for game in &mut library.games {
            game.recent_rank = recents.get(&game.stem).copied();
            game.favorite = favorites.contains(&game.stem);
            if let Some((seconds, last)) = stats.get(&game.stem) {
                game.playtime_seconds = *seconds;
                game.last_played_at = *last;
            }
        }
        library.sort_games(SortMode::Recent);
        library
    }

    pub fn is_empty(&self) -> bool {
        self.games.is_empty()
    }

    /// Core id linkSlot would launch this game with: the saved choice when it
    /// is still installed, otherwise the default mGBA (or the first installed
    /// choice if mGBA is absent).
    pub fn current_core_id(&self, stem: &str) -> &'static str {
        let recorded = self
            .selected_cores
            .get(stem)
            .and_then(|id| core_info(id))
            .filter(|info| {
                self.core_options
                    .iter()
                    .any(|choice| choice.installed && choice.info.id == info.id)
            });
        if let Some(info) = recorded {
            return info.id;
        }
        if self
            .core_options
            .iter()
            .any(|choice| choice.installed && choice.info.id == DEFAULT_CORE_ID)
        {
            return DEFAULT_CORE_ID;
        }
        self.core_options
            .iter()
            .find(|choice| choice.installed)
            .map(|choice| choice.info.id)
            .unwrap_or(DEFAULT_CORE_ID)
    }

    pub fn current_core(&self, stem: &str) -> GbaCoreInfo {
        core_info(self.current_core_id(stem)).unwrap_or(GBA_CORES[0])
    }

    pub fn set_current_core(&mut self, stem: &str, core_id: &str) {
        self.selected_cores
            .insert(stem.to_string(), core_id.to_string());
    }

    pub fn sort_games(&mut self, mode: SortMode) {
        match mode {
            SortMode::Recent => self.games.sort_by(|a, b| {
                let rank_a = a.recent_rank.unwrap_or(usize::MAX);
                let rank_b = b.recent_rank.unwrap_or(usize::MAX);
                rank_a
                    .cmp(&rank_b)
                    .then_with(|| title_key(&a.title).cmp(&title_key(&b.title)))
                    .then_with(|| a.stem.cmp(&b.stem))
            }),
            SortMode::Title => self.games.sort_by(|a, b| {
                title_key(&a.title)
                    .cmp(&title_key(&b.title))
                    .then_with(|| a.stem.cmp(&b.stem))
            }),
        }
    }

    pub fn initial_selection(&self) -> usize {
        self.preferred_stem
            .as_deref()
            .and_then(|stem| self.games.iter().position(|g| g.stem == stem))
            .unwrap_or(0)
    }
}

fn title_key(title: &str) -> String {
    title.trim().to_lowercase()
}

fn load_rows(db_path: &Path) -> Result<Vec<GbaGame>, String> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| err.to_string())?;
    let _ = conn.busy_timeout(Duration::from_millis(750));
    let mut stmt = conn
        .prepare("SELECT rom, stem, title, cover FROM carts WHERE platform = 'GBA'")
        .map_err(|err| err.to_string())?;
    let root = db_path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let rows = stmt
        .query_map([], |row| {
            let rom: String = row.get(0)?;
            let stem: String = row.get(1)?;
            let title: Option<String> = row.get(2)?;
            let cover: Option<String> = row.get(3)?;
            Ok((rom, stem, title, cover))
        })
        .map_err(|err| err.to_string())?;
    let mut games = Vec::new();
    for row in rows {
        let (rom, stem, title, cover) = row.map_err(|err| err.to_string())?;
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
        games.push(GbaGame {
            cover: resolve_cover(&root, &stem, cover.as_deref()),
            rom,
            stem,
            title,
            recent_rank: None,
            favorite: false,
            playtime_seconds: 0,
            last_played_at: None,
        });
    }
    Ok(games)
}

fn resolve_cover(root: &Path, stem: &str, cover: Option<&str>) -> Option<PathBuf> {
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
    if is_safe_component(stem) {
        let path = root.join(COVER_DIR_REL).join(format!("{stem}.png"));
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn is_safe_component(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && name != "." && name != ".."
}

fn parse_platform_key(line: &str) -> Option<String> {
    let (platform, stem) = line.trim().split_once('/')?;
    if platform.eq_ignore_ascii_case(PLATFORM) {
        let stem = stem.trim();
        if !stem.is_empty() {
            return Some(stem.to_string());
        }
    }
    None
}

fn read_ranked_list(path: &Path) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        if let Some(stem) = parse_platform_key(line) {
            let next = map.len();
            map.entry(stem).or_insert(next);
        }
    }
    map
}

fn read_slot_state(path: &Path) -> (Option<String>, Option<i32>) {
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
            if let Some(stem) = parse_platform_key(value) {
                preferred = Some(stem);
            }
        } else if key == "utc_offset_min" {
            if let Ok(min) = value.parse::<i32>() {
                offset = Some(min);
            }
        }
    }
    (preferred, offset)
}

/// Aggregate `States/GBA/<core>/<stem>/playtime.json` across cores.  A single
/// walk of the state tree is cheaper on the SD card than probing every game.
fn read_playtime_stats(root: &Path) -> HashMap<String, (u64, Option<u64>)> {
    let mut stats: HashMap<String, (u64, Option<u64>)> = HashMap::new();
    let states_root = root.join("States/GBA");
    let Ok(cores) = fs::read_dir(&states_root) else {
        return stats;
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
            let entry = stats.entry(stem).or_insert((0, None));
            entry.0 = entry.0.max(seconds);
            entry.1 = match (entry.1, last) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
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

    fn write_cover(root: &Path, stem: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join(COVER_DIR_REL).join(format!("{stem}.png"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn missing_database_is_an_empty_state_not_an_error() {
        let tmp = TempRoot::new("missing");
        let lib = GbaLibrary::load(&tmp.0);
        assert_eq!(lib.status, LibraryStatus::Missing);
        assert!(lib.is_empty());
        assert!(lib.status.empty_body().contains("library.db"));
    }

    #[test]
    fn loads_only_gba_rows_and_resolves_covers() {
        let tmp = TempRoot::new("load");
        let cover_path = write_cover(&tmp.0, "ct", b"fake");
        let fallback_path = write_cover(&tmp.0, "aladdin", b"fake");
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
                ("Roms/FC/Mario.nes", "FC", "mario", "马里奥", None),
            ],
        );
        let lib = GbaLibrary::load(&tmp.0);
        assert_eq!(lib.status, LibraryStatus::Ready);
        assert_eq!(lib.games.len(), 2);
        let ct = lib.games.iter().find(|g| g.stem == "ct").unwrap();
        assert_eq!(ct.title, "CT特种部队1");
        assert_eq!(ct.cover.as_deref(), Some(cover_path.as_path()));
        let aladdin = lib.games.iter().find(|g| g.stem == "aladdin").unwrap();
        assert_eq!(aladdin.title, "aladdin");
        assert_eq!(aladdin.cover.as_deref(), Some(fallback_path.as_path()));
    }

    #[test]
    fn empty_gba_table_has_empty_status() {
        let tmp = TempRoot::new("empty");
        make_db(
            &tmp.0,
            &[("Roms/FC/Mario.nes", "FC", "mario", "马里奥", None)],
        );
        let lib = GbaLibrary::load(&tmp.0);
        assert_eq!(lib.status, LibraryStatus::Empty);
        assert!(lib.games.is_empty());
    }

    #[test]
    fn corrupt_database_reports_error_state() {
        let tmp = TempRoot::new("corrupt");
        let db = database_path(&tmp.0);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::write(&db, b"not sqlite").unwrap();
        let lib = GbaLibrary::load(&tmp.0);
        assert!(matches!(lib.status, LibraryStatus::Error(_)));
        assert!(lib.games.is_empty());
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
            ],
        );
        let config = tmp.0.join("linkSlot/Config");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("recents.txt"), "GBA/b\nGBA/a\nFC/other\n").unwrap();
        fs::write(config.join("favorites.txt"), "GBA/c\n").unwrap();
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

        let lib = GbaLibrary::load(&tmp.0);
        assert_eq!(lib.utc_offset_min, 540);
        assert_eq!(lib.preferred_stem.as_deref(), Some("c"));
        assert_eq!(lib.initial_selection(), 2);
        let order: Vec<_> = lib.games.iter().map(|g| g.stem.as_str()).collect();
        assert_eq!(order, vec!["b", "a", "c"]);
        let a = lib.games.iter().find(|g| g.stem == "a").unwrap();
        assert_eq!(a.playtime_seconds, 1200);
        assert_eq!(a.last_played_at, Some(1_700_000_000));
        assert_eq!(a.recent_rank, Some(1));
        let c = lib.games.iter().find(|g| g.stem == "c").unwrap();
        assert!(c.favorite);
        assert_eq!(c.badge(), "收藏");
        let b = lib.games.iter().find(|g| g.stem == "b").unwrap();
        assert_eq!(b.badge(), "最近游玩");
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
        let mut lib = GbaLibrary::load(&tmp.0);
        lib.sort_games(SortMode::Title);
        let order: Vec<_> = lib.games.iter().map(|g| g.stem.as_str()).collect();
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
        let path = root
            .join(CORES_DIR_REL)
            .join(id)
            .join(format!("{id}_libretro.so"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"fake").unwrap();
    }

    #[test]
    fn core_options_mirror_link_slot_availability_and_recorded_choice() {
        let tmp = TempRoot::new("cores");
        make_db(
            &tmp.0,
            &[
                ("a.gba", "GBA", "a", "Alpha", None),
                ("b.gba", "GBA", "b", "Beta", None),
            ],
        );
        install_core(&tmp.0, "mgba");
        install_core(&tmp.0, "armgba");
        let config = tmp.0.join("linkSlot/Config");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("selected_core.txt"),
            "# keep me\na = armgba\nb = gpsp\n",
        )
        .unwrap();
        let lib = GbaLibrary::load(&tmp.0);
        let ids: Vec<_> = lib.core_options.iter().map(|c| c.info.id).collect();
        assert_eq!(ids, vec!["mgba", "armgba"], "uninstalled gpSP is hidden");
        assert_eq!(lib.current_core_id("a"), "armgba");
        // Recorded gpSP is no longer installed on this card -> default mGBA.
        assert_eq!(lib.current_core_id("b"), "mgba");
        assert_eq!(lib.current_core("a").name, "armGBA");
    }

    #[test]
    fn no_installed_cores_keeps_a_disabled_mgba_fallback() {
        let tmp = TempRoot::new("no-cores");
        let choices = gba_core_options(&tmp.0);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].info.id, "mgba");
        assert!(!choices[0].installed);
    }

    #[test]
    fn write_selected_core_updates_one_game_and_preserves_other_lines() {
        let tmp = TempRoot::new("write-core");
        let config = tmp.0.join("linkSlot/Config");
        fs::create_dir_all(&config).unwrap();
        let path = config.join("selected_core.txt");
        fs::write(
            &path,
            "# comment\nalpha = mgba\nbeta = armgba\nalpha = gpsp\n",
        )
        .unwrap();
        write_selected_core(&tmp.0, "alpha", "gpsp").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# comment\nalpha = gpsp\nbeta = armgba\n"
        );
        write_selected_core(&tmp.0, "beta", "mgba").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# comment\nalpha = gpsp\nbeta = mgba\n"
        );
        write_selected_core(&tmp.0, "gamma", "armgba").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# comment\nalpha = gpsp\nbeta = mgba\ngamma = armgba\n"
        );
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
