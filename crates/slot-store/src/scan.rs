use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::gba::header_title_code;
use crate::Platform;

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Cart {
    pub platform: Platform,
    pub stem: String,
    pub rom: PathBuf,
    pub label: Option<PathBuf>,
    pub title: String,
    pub code: String,
    pub shell: Option<crate::ShellChoice>,
    /// Which physical Famicom/NES cartridge shell this game uses.
    pub model: crate::CartModel,
    /// The selected custom front-face overlay, if one is available.
    pub front: Option<PathBuf>,
}

impl Cart {
    pub fn read_header(&mut self) {
        match self.platform {
            Platform::Gba => {
                if let Some((title, code)) = header_title_code(&self.rom) {
                    self.title = title;
                    self.code = code;
                }
            }
            Platform::Gb | Platform::Gbc => {
                if let Some(title) = crate::gb::title(&self.rom) {
                    self.title = title;
                }
            }
            // A .nes file has no printable title header; feeding it to the
            // Game Boy reader would only invent mojibake. The shelf falls
            // back to the file name.
            Platform::Fc | Platform::Sfc | Platform::Md => {}
            // 街机 / NeoGeo 的"ROM"是 ZIP 压缩包，不是卡带：里面没有可打印的
            // 标题头，解压去猜游戏名只会写出乱码。名字一律取文件名。
            Platform::Arcade | Platform::Neogeo => {}
            // ONS 的标题来自压缩包/目录名，不读文件头。
            Platform::Ons => {}
        }
    }
}

#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "io: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e)
    }
}

pub fn scan(root: &Path) -> Result<Vec<Cart>, StoreError> {
    scan_with_metadata(root, true)
}

/// Full directory scan for the boot path: it deliberately skips the SQLite
/// metadata overlay so a first boot after adding games never waits on it.
fn scan_boot(root: &Path) -> Result<Vec<Cart>, StoreError> {
    scan_with_metadata(root, false)
}

fn scan_with_metadata(root: &Path, include_metadata: bool) -> Result<Vec<Cart>, StoreError> {
    let started = Instant::now();
    let carts = collect(root, include_metadata)?;
    let collected = started.elapsed();
    eprintln!(
        "slot: scan: {} games under {}",
        carts.len(),
        root.join("Games").display()
    );
    let report_started = Instant::now();
    if let Err(error) = write_library_report(root, &carts) {
        eprintln!("slot: library report: {error}");
    }
    eprintln!(
        "slot: scan: collect {:.1} ms, report {:.1} ms",
        collected.as_secs_f64() * 1e3,
        report_started.elapsed().as_secs_f64() * 1e3
    );
    Ok(carts)
}

/// Write the human-readable scan report.  The startup cache path calls this
/// too, so `slot-library.log` never goes stale just because the cache hit.
fn write_library_report(root: &Path, carts: &[Cart]) -> Result<(), StoreError> {
    // The report promises what the scan looks for. Deriving both lines from the
    // same platform list the collector walks keeps that promise true when a
    // machine is added, where a hand-written list silently goes stale.
    //
    // 街机 / NeoGeo 只有装了平台包才在这里出现：日志必须如实反映"没扫描"，
    // 否则用户会以为游戏丢在 Games/Arcade 里而扫描器视而不见。
    let scanned = crate::platform_packs::available_platforms(root);
    let expected: Vec<String> = scanned
        .iter()
        .map(|platform| format!("Games/{}", platform.dir_name()))
        .collect();
    let mut extensions: Vec<&str> = Vec::new();
    for platform in &scanned {
        for extension in platform.extensions() {
            if !extensions.contains(extension) {
                extensions.push(extension);
            }
        }
    }
    let supported: Vec<String> = extensions
        .iter()
        .map(|extension| format!(".{extension}"))
        .collect();
    let mut report = format!(
        "Slot R6 library scan: {} games\nExpected: {} (including subfolders).\nSupported: {}, case-insensitive. Archives are not ROM files.\n",
        carts.len(),
        expected.join(", "),
        supported.join(" / ")
    );
    for c in carts {
        report.push_str(&format!(
            "{}\t{}\t{}\n",
            c.platform.dir_name(),
            initial(&c.stem),
            c.rom.strip_prefix(root).unwrap_or(&c.rom).display()
        ));
    }
    let log_dir = root.join("linkSlot/Logs");
    std::fs::create_dir_all(&log_dir)?;
    std::fs::write(log_dir.join("slot-library.log"), report)?;
    Ok(())
}

/// Scan the library without writing the report log.
///
/// The Web game library is a read-only view and must not touch the card merely
/// because someone opened the page.  The cartridge and label rules stay shared
/// with [`scan`] through [`collect`].
pub fn scan_quiet(root: &Path) -> Result<Vec<Cart>, StoreError> {
    collect(root, true)
}

const CACHE_VERSION: u32 = 2;
const CACHE_FILE: &str = "linkSlot/Metadata/library.cache";
const RESCAN_FILE: &str = "linkSlot/Metadata/library.rescan";
/// Let the first frame, cart faces and initial UI get ahead before refreshing
/// edited metadata in the background.  The result is stored for the next boot.
const METADATA_REFRESH_DELAY: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
struct LibraryCache {
    version: u32,
    signature: u64,
    /// File stamps of the metadata sources the cached carts were resolved
    /// against.  Old caches omit it and simply schedule one background refresh.
    #[serde(default)]
    metadata_stamp: Option<u64>,
    carts: Vec<Cart>,
}

/// Startup scan: reuse the cart list when the Games/Labels tree still matches
/// the cache; otherwise run the full scan.  A one-shot marker (set by the
/// system menu or a restart path) forces the full scan even on a matching
/// cache.
pub fn scan_cached(root: &Path) -> Result<Vec<Cart>, StoreError> {
    scan_cached_deferred(root, METADATA_REFRESH_DELAY)
}

/// Cache-first boot candidate: return the last resolved non-empty list
/// without walking Games/Labels and without touching SQLite.  The caller must
/// run [`scan_cached`] in the background and reconcile any difference after
/// the first frame.  Missing, corrupt, old-version and empty caches return
/// `None`, so those boots keep the full synchronous scan fallback.
pub fn load_boot_snapshot(root: &Path) -> Option<Vec<Cart>> {
    let cache = load_cache_entry(root, false)?;
    (!cache.carts.is_empty()).then_some(cache.carts)
}

fn scan_cached_deferred(root: &Path, refresh_delay: Duration) -> Result<Vec<Cart>, StoreError> {
    let forced = rescan_requested(root);
    if forced {
        eprintln!("slot: scan: full rescan requested");
        // The card may not be mounted yet.  Do not clear the marker or overwrite
        // the cache with an empty list in that state.
        if !root.join("Games").is_dir() {
            if let Some(cached) = load_cache_any(root) {
                eprintln!("slot: scan: Games missing; using the cached list");
                return Ok(cached);
            }
        }
    } else {
        let started = Instant::now();
        if let Some(cache) = load_cache_entry(root, true) {
            let loaded = started.elapsed();
            if !cache.carts.is_empty() {
                // Never open the SQLite metadata database on the first-frame
                // path for a non-empty cache hit.  The cached carts are already
                // resolved; only changed metadata is refreshed, in the
                // background, and saved for the next boot.
                let stamp = metadata_stamp(root);
                if cache.metadata_stamp != Some(stamp) {
                    schedule_metadata_refresh(
                        root,
                        &cache.carts,
                        refresh_delay,
                    );
                }
            }
            let ready = started.elapsed();
            eprintln!(
                "slot: scan: cache hit ({} games, {:.1} ms)",
                cache.carts.len(),
                ready.as_secs_f64() * 1e3
            );
            eprintln!(
                "slot: scan: cache split: load {:.1} ms, metadata {:.1} ms",
                loaded.as_secs_f64() * 1e3,
                (ready - loaded).as_secs_f64() * 1e3
            );
            let report_started = Instant::now();
            if let Err(error) = write_library_report(root, &cache.carts) {
                eprintln!("slot: library report: {error}");
            }
            eprintln!(
                "slot: scan: report {:.1} ms",
                report_started.elapsed().as_secs_f64() * 1e3
            );
            return Ok(cache.carts);
        }
        eprintln!("slot: scan: cache miss; full scan");
    }

    match scan_boot(root) {
        Ok(carts) => {
            // A non-empty base scan has no SQLite overlay yet.  Save the base
            // list immediately (still far faster than blocking on the DB) and
            // let the next cache-hit boot refresh it in the background.  An
            // empty list has nothing to resolve and is complete right away.
            let stamp = carts.is_empty().then(|| metadata_stamp(root));
            let signature = library_signature(root);
            match save_cache_entry(root, signature, stamp, &carts) {
                Ok(()) => {
                    if forced {
                        clear_rescan(root);
                    }
                    if !carts.is_empty() {
                        schedule_metadata_refresh(
                            root,
                            &carts,
                            refresh_delay,
                        );
                    }
                }
                Err(error) => eprintln!("slot: library cache: {error}"),
            }
            Ok(carts)
        }
        Err(error) => {
            if forced {
                if let Some(cached) = load_cache_any(root) {
                    eprintln!(
                        "slot: scan: forced scan failed ({error}); using the cached list"
                    );
                    if let Err(report) = write_library_report(root, &cached) {
                        eprintln!("slot: library report: {report}");
                    }
                    return Ok(cached);
                }
            }
            Err(error)
        }
    }
}

/// Fast-Resume boot path: reuse the cached library list without walking
/// `Games/` directories, refreshing metadata for all carts, or writing the
/// library report—ONLY if the target resumed ROM still exists as a non-empty
/// file on disk and no full rescan was requested.  Any cache miss, missing
/// file, or 0-byte file transparently falls back to `scan_cached(root)`.
pub fn scan_fast_resume(
    root: &Path,
    stem: &str,
    platform: Platform,
) -> Result<Vec<Cart>, StoreError> {
    if !rescan_requested(root) {
        let started = Instant::now();
        if let Some(cached) = load_cache(root, false) {
            let target_ok = cached.iter().any(|c| {
                c.stem == stem
                    && c.platform == platform
                    && std::fs::metadata(&c.rom)
                        .map(|m| m.is_file() && m.len() > 0)
                        .unwrap_or(false)
            });
            if target_ok {
                eprintln!(
                    "slot: scan: fast-resume cache hit ({} games, {:.1} ms)",
                    cached.len(),
                    started.elapsed().as_secs_f64() * 1e3
                );
                return Ok(cached);
            }
            eprintln!(
                "slot: scan: fast-resume target missing in cache/disk; falling back to scan_cached"
            );
        }
    }
    scan_cached(root)
}

/// Ask the next startup to ignore the cache once and run the full scan.
pub fn request_rescan(root: &Path) -> Result<(), StoreError> {
    let path = root.join(RESCAN_FILE);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::File::create(path)?;
    use std::io::Write as _;
    file.write_all(b"1\n")?;
    file.sync_all()?;
    Ok(())
}

pub fn rescan_requested(root: &Path) -> bool {
    root.join(RESCAN_FILE).is_file()
}

fn clear_rescan(root: &Path) {
    let _ = std::fs::remove_file(root.join(RESCAN_FILE));
}

fn cache_path(root: &Path) -> PathBuf {
    root.join(CACHE_FILE)
}

fn load_cache_entry(root: &Path, require_signature: bool) -> Option<LibraryCache> {
    let bytes = std::fs::read(cache_path(root)).ok()?;
    let cache: LibraryCache = serde_json::from_slice(&bytes).ok()?;
    if cache.version != CACHE_VERSION {
        return None;
    }
    if require_signature && cache.signature != library_signature(root) {
        return None;
    }
    Some(cache)
}

fn load_cache(root: &Path, require_signature: bool) -> Option<Vec<Cart>> {
    load_cache_entry(root, require_signature).map(|cache| cache.carts)
}

fn load_cache_any(root: &Path) -> Option<Vec<Cart>> {
    let bytes = std::fs::read(cache_path(root)).ok()?;
    let cache: LibraryCache = serde_json::from_slice(&bytes).ok()?;
    (cache.version == CACHE_VERSION).then_some(cache.carts)
}

/// Re-apply the metadata database to a cache hit.  The signature deliberately
/// does not include `library.db` (the app writes it during boot), so cover,
/// shell and custom-front edits made while the device was off must be picked
/// up here without forcing a full directory walk.
fn refresh_metadata(root: &Path, carts: &mut [Cart]) {
    // Opening the SQLite metadata database on the vfat card is expensive
    // (~2.4 s in the 0-game PaperPlane boot trace).  With no carts there is no
    // cover, shell, model or front to refresh, so skip both metadata reads
    // entirely; an empty library must not pay for a database it cannot use.
    if carts.is_empty() {
        return;
    }
    let cached = crate::cart_meta::read_all(root);
    let mut index = crate::fronts::FrontIndex::load(root);
    let mut changed = false;
    for cart in carts {
        let key = crate::cart_meta::relative(root, &cart.rom);
        let Some(meta) = cached.get(&key) else {
            continue;
        };
        if let Some(cover) = meta.cover_path(root) {
            cart.label = Some(cover);
        }
        if let Some(shell) = meta.shell_choice() {
            cart.shell = Some(shell);
        }
        // A cache hit still has to pick up model edits made while the device
        // was off, for every platform (66SLOT is per game, not FC-only).
        cart.model = crate::CartModel::from_meta(&meta.extra);
        let (front, updated) = index.selected_path(root, cart, meta);
        cart.front = front;
        changed |= updated;
    }
    if changed {
        if let Err(error) = index.save(root) {
            eprintln!("slot: front cache: {error}");
        }
    }
}

/// Stamp of the UI-relevant metadata sources.  `-shm` is deliberately absent:
/// opening SQLite can update the shared-memory index without changing any
/// metadata.  `-wal` is included because uncheckpointed writes live only there.
fn metadata_stamp(root: &Path) -> u64 {
    use std::hash::{Hash as _, Hasher as _};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for file in [
        crate::cart_meta::DB_FILE,
        "linkSlot/Metadata/library.db-wal",
        "linkSlot/Metadata/fronts.cache.json",
    ] {
        file.hash(&mut hasher);
        hash_file_stamp(root, file, &mut hasher);
    }
    hasher.finish()
}

/// Resolve changed metadata after the UI has settled and save the result for
/// the next boot.  This boot keeps rendering the cached snapshot, so a vfat
/// SQLite stall never delays the first frame.
fn schedule_metadata_refresh(root: &Path, carts: &[Cart], delay: Duration) {
    let root = root.to_path_buf();
    let mut refreshed = carts.to_vec();
    let spawned = std::thread::Builder::new()
        .name("slot-meta-refresh".into())
        .spawn(move || {
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            // The process may have exited/rebooted or the card been removed
            // while the worker waited.  Never recreate directories after that.
            if !root.join("Games").is_dir() {
                return;
            }
            // Refresh the directory signature too: the first boot after adding
            // carts assigns their initial colours just after the scan, which
            // changes `cart_color.txt` and used to invalidate the saved cache
            // on the very next boot.  Saving here makes that next boot a hit.
            let signature = library_signature(&root);
            let stamp = metadata_stamp(&root);
            refresh_metadata(&root, &mut refreshed);
            match save_cache_entry(&root, signature, Some(stamp), &refreshed) {
                Ok(()) => eprintln!(
                    "slot: scan: metadata refresh saved for next boot ({} games)",
                    refreshed.len()
                ),
                Err(error) => eprintln!("slot: library cache: {error}"),
            }
        });
    match spawned {
        Ok(_) => eprintln!("slot: scan: metadata refresh deferred to background"),
        Err(error) => eprintln!("slot: scan: metadata refresh not scheduled: {error}"),
    }
}

fn save_cache_entry(
    root: &Path,
    signature: u64,
    metadata_stamp: Option<u64>,
    carts: &[Cart],
) -> Result<(), StoreError> {
    let cache = LibraryCache {
        version: CACHE_VERSION,
        signature,
        metadata_stamp,
        carts: carts.to_vec(),
    };
    let bytes = serde_json::to_vec(&cache)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::Other, error))?;
    let path = cache_path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("cache.tmp");
    std::fs::write(&tmp, bytes)?;
    #[cfg(windows)]
    {
        // Windows rename does not replace an existing file.
        let _ = std::fs::remove_file(&path);
    }
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn library_signature(root: &Path) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash as _, Hasher as _};

    let mut hasher = DefaultHasher::new();
    for platform in crate::platform_packs::available_platforms(root) {
        platform.dir_name().hash(&mut hasher);
    }
    hash_tree(&root.join("Games"), &mut hasher, false);
    hash_tree(&root.join("Labels"), &mut hasher, false);
    for file in [
        crate::CART_SHELL_FILE,
        crate::LABELS_SHELL_FILE,
        crate::cart_color::CART_COLOR_FILE,
    ] {
        hash_file_stamp(root, file, &mut hasher);
    }
    hasher.finish()
}

/// Hash directory entries without following directory symlinks, matching the
/// collector's traversal.  `with_stats` also hashes file size/mtime so a
/// replaced ROM invalidates the cache even when its name did not change.
fn hash_tree(base: &Path, hasher: &mut impl std::hash::Hasher, with_stats: bool) {
    use std::hash::Hash as _;

    if !base.is_dir() {
        "missing".hash(hasher);
        return;
    }
    let mut pending = vec![base.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            let rel = path.strip_prefix(base).unwrap_or(&path);
            rel.to_string_lossy().hash(hasher);
            let kind = entry.file_type().ok();
            if kind.is_some_and(|kind| kind.is_dir()) {
                "dir".hash(hasher);
                if with_stats {
                    if let Ok(meta) = entry.metadata() {
                        hash_stamp(&meta, hasher);
                    }
                }
                pending.push(path);
            } else {
                "file".hash(hasher);
                if with_stats {
                    if let Ok(meta) = entry.metadata() {
                        hash_stamp(&meta, hasher);
                    }
                }
            }
        }
    }
}

fn hash_file_stamp(root: &Path, file: &str, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash as _;

    match std::fs::metadata(root.join(file)) {
        Ok(meta) => {
            "present".hash(hasher);
            hash_stamp(&meta, hasher);
        }
        Err(_) => "missing".hash(hasher),
    }
}

fn hash_stamp(meta: &std::fs::Metadata, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash as _;
    use std::time::UNIX_EPOCH;

    meta.len().hash(hasher);
    if let Ok(modified) = meta.modified() {
        if let Ok(age) = modified.duration_since(UNIX_EPOCH) {
            age.as_secs().hash(hasher);
            age.subsec_nanos().hash(hasher);
        }
    }
}

fn collect(root: &Path, include_metadata: bool) -> Result<Vec<Cart>, StoreError> {
    let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap_or_default();
    let shells = crate::cart_shell::layered(
        &read(crate::CART_SHELL_FILE),
        &read(crate::LABELS_SHELL_FILE),
    );
    let colours = crate::cart_color::read(root);
    let cached = if include_metadata {
        crate::cart_meta::read_all(root)
    } else {
        HashMap::new()
    };
    let mut carts = Vec::new();
    let mut nested_listings: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();
    // 平台包的激活门就在这里：`available_platforms` 只在内置六台之外多出
    // 已激活的 Arcade/Neogeo，所以"没装包"连目录都不会被 `read_dir`。
    for platform in crate::platform_packs::available_platforms(root) {
        if platform == Platform::Ons {
            carts.extend(scan_ons(root));
            continue;
        }
        let dir = root.join("Games").join(platform.dir_name());
        let entries = rom_entries(&dir);
        let labels_dir = root.join("Labels").join(platform.dir_name());
        let labels = listing(&labels_dir);
        // 街机 / NeoGeo 用 DAT 决定"哪一条是游戏"、标题与机板。其它机种根本不
        // 读 DAT（hosted == false），下面的每个分支都会走"没有 entry"的老路径。
        let hosted = crate::platform_packs::is_hosted(platform);
        let catalog = if hosted {
            crate::arcade_dat::Catalog::load(root, platform)
        } else {
            crate::arcade_dat::Catalog::empty(platform)
        };
        // 判断"这个 clone 的母版在不在卡上"必须先知道目录里有哪些 set：
        // 只装了一个 clone 的用户仍然要能玩到它，不能静默吞掉。
        let sets: std::collections::BTreeSet<String> = if catalog.is_empty() {
            std::collections::BTreeSet::new()
        } else {
            entries
                .iter()
                .filter(|rom| !is_hidden(rom) && platform.accepts(rom) && rom.is_file())
                .filter_map(|rom| {
                    rom.file_stem()
                        .and_then(|stem| stem.to_str())
                        .map(|stem| stem.to_ascii_lowercase())
                })
                .collect()
        };
        let mut warned_orphan = false;
        for rom in entries {
            if is_hidden(&rom) || !platform.accepts(&rom) || !rom.is_file() {
                continue;
            }
            let Some(stem) = rom.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            // 卡上的 zip 名大小写不由我们决定（exFAT/Windows 大小写不敏感），
            // 先按 DAT 的原样查，再退回小写。
            let entry = if catalog.is_empty() {
                None
            } else {
                catalog
                    .get(stem)
                    .or_else(|| catalog.get(&stem.to_ascii_lowercase()))
            };
            if let Some(entry) = entry {
                // BIOS 集合不是游戏，不占书架。
                if entry.is_bios {
                    continue;
                }
                if !entry.parent.is_empty() {
                    if sets.contains(&entry.parent.to_ascii_lowercase()) {
                        // 母版在卡上：clone 收进"版本"子菜单，由母版代表。
                        continue;
                    }
                    if !warned_orphan {
                        // 每台机种只提醒一次：一个只拷了 clone 的库可能上千条，
                        // 逐条 eprintln 会把日志刷满。
                        warned_orphan = true;
                        eprintln!(
                            "slot: scan: {}/{} 是 {} 的 clone，但母版不在 Games/{}，按独立条目显示",
                            platform.dir_name(),
                            stem,
                            entry.parent,
                            platform.dir_name()
                        );
                    }
                }
            }
            // 街机的标题来自 DAT；缺 DAT 或缺这一条时退化成文件名，和内置机种
            // "没有标题就显示文件名"的既有行为一致。
            let title = match entry {
                Some(entry) if !entry.title.trim().is_empty() => entry.title.clone(),
                _ if hosted => stem.to_string(),
                _ => String::new(),
            };
            // 贴纸（cart 封面）查找顺序，stem 与 title 走**同一套**规则：
            //   1. `Labels/<dir>/<相对目录>/<stem>.png`
            //   2. `Labels/<dir>/<相对目录>/<title>.png`
            //   3. `Labels/<dir>/<stem>.png`
            //   4. `Labels/<dir>/<title>.png`
            // 同一层级里 stem 优先：两套命名并存时以文件名为准，更可预测。
            let folder = rom.parent().and_then(|parent| parent.strip_prefix(&dir).ok())
                .filter(|rel| !rel.as_os_str().is_empty()).map(|rel| labels_dir.join(rel));
            let mut nested = |name: &str| -> Option<PathBuf> {
                folder.as_ref().and_then(|folder| {
                    // Thousands of ROMs often share one deep Games/ subfolder.
                    // Listing the matching Labels/ subfolder once per folder,
                    // instead of once per ROM, is the difference between a
                    // large exFAT card scanning in seconds and in tens of
                    // seconds.
                    let entries = nested_listings.entry(folder.clone()).or_insert_with(|| listing(folder));
                    entries.get(name).map(|hit| folder.join(hit))
                })
            };
            let top = |name: &str| -> Option<PathBuf> {
                labels.get(name).map(|hit| labels_dir.join(hit))
            };
            let stem_name = format!("{stem}.png").to_lowercase();
            // 街机额外允许按标题命名的贴纸（`<title>.png`）；标题不能当文件名时
            // （含 `/` `\` `:`、过长）根本不查。
            let title_name = (hosted && title != stem && label_title_usable(&title))
                .then(|| format!("{}.png", title.to_lowercase()));
            let mut label = nested(&stem_name);
            if label.is_none() {
                if let Some(name) = &title_name {
                    label = nested(name);
                }
            }
            if label.is_none() {
                label = top(&stem_name);
            }
            if label.is_none() {
                if let Some(name) = &title_name {
                    label = top(name);
                }
            }
            let shell = shells.get(&crate::cart_shell::key(stem)).copied();
            let shell = colours
                .get(&crate::cart_color::key(platform, stem))
                .copied()
                .map(|colour| {
                    let mut choice = shell.unwrap_or(crate::ShellChoice {
                        outline: crate::Outline::Auto,
                        colour,
                        finish: crate::ShellFinish::Solid,
                    });
                    choice.colour = colour;
                    choice
                })
                .or(shell);
            let mut cart = Cart {
                platform,
                stem: stem.to_string(),
                title,
                code: String::new(),
                shell,
                label,
                rom,
                model: crate::CartModel::default(),
                front: None,
            };
            let meta = cached
                .get(&crate::cart_meta::relative(root, &cart.rom))
                .cloned();
            if let Some(meta) = meta {
                if let Some(cover) = meta.cover_path(root) {
                    cart.label = Some(cover);
                }
                if let Some(shell) = meta.shell_choice() {
                    cart.shell = Some(shell);
                }
                // Every cartridge platform can carry a model now: the classic
                // shells are the default and 66SLOT is opt-in per game.
                cart.model = crate::CartModel::from_meta(&meta.extra);
                cart.front = crate::fronts::selected_path(root, &cart, Some(&meta));
            }
            carts.push(cart);
        }
    }
    carts.sort_by(|a, b| {
        (a.platform as u8, sort_key(&a.stem)).cmp(&(b.platform as u8, sort_key(&b.stem)))
    });
    Ok(carts)
}

/// 标题能不能直接当文件名用。
///
/// FBNeo 的标题里有 `Street Fighter II: The World Warrior`、`Cadillacs and
/// Dinosaurs` 这种带冒号/斜杠的写法；冒号在 FAT/exFAT 上是非法字符，斜杠会被
/// 当成目录分隔符。这类标题干脆不做贴纸查找，回退到 stem 命名的贴纸。
fn label_title_usable(title: &str) -> bool {
    !title.trim().is_empty()
        && title.len() <= 120
        && !title.contains('/')
        && !title.contains('\\')
        && !title.contains(':')
}

pub fn listing(dir: &Path) -> HashMap<String, String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return HashMap::new();
    };
    entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .map(|name| (name.to_lowercase(), name))
        .collect()
}

/// Collect paths, not `DirEntry`s: a `DirEntry` can keep its parent
/// directory descriptor alive, and a library with thousands of ROMs can then
/// exhaust the process file-descriptor limit (`EMFILE`) before the shelf is
/// even built.
fn rom_entries(dir: &Path) -> Vec<PathBuf> {
    let mut pending = vec![dir.to_path_buf()];
    let mut files = Vec::new();
    while let Some(folder) = pending.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("slot: scan: {}: {e}", folder.display());
                }
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    eprintln!("slot: scan entry: {e}");
                    continue;
                }
            };
            let path = entry.path();
            if is_hidden(&path) {
                continue;
            }
            match entry.file_type() {
                // Do not follow directory symlinks: avoids cycles and
                // scanning outside Games.
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(_) => files.push(path),
                Err(_) => {}
            }
        }
    }
    files
}

/// Sorting and all navigation share the same pinyin/ASCII initial.
pub fn sort_key(stem: &str) -> (u8, String) {
    let letter = initial(stem);
    let group = if letter == '#' { 0 } else { 1 };
    (group, format!("{letter}{}", stem.trim().to_uppercase()))
}

pub fn initial(stem: &str) -> char {
    crate::title_search::initial(stem).unwrap_or('#')
}


pub fn is_hidden(p: &Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

/// Locate the ONS root script inside an installed game directory.  Only the
/// directory root is checked (nested copies such as `日文原版/nscript.dat` are
/// deliberately ignored).
pub fn ons_root_script(dir: &Path) -> Option<PathBuf> {
    slot_model::ONS_ROOT_SCRIPTS
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnsGameState {
    Installed { dir: PathBuf, script: PathBuf },
    Pending { zip: PathBuf },
    Incomplete { dir: PathBuf, zip: Option<PathBuf> },
}

pub fn ons_game_state(root: &Path, stem: &str) -> OnsGameState {
    let base = root.join("Games/ONS");
    let dir = base.join(stem);
    let zip = base.join(format!("{stem}.zip"));
    let zip = zip.is_file().then_some(zip);
    if dir.is_dir() {
        if let Some(script) = ons_root_script(&dir) {
            return OnsGameState::Installed { dir, script };
        }
        return OnsGameState::Incomplete { dir, zip };
    }
    if let Some(zip) = zip {
        return OnsGameState::Pending { zip };
    }
    OnsGameState::Incomplete { dir, zip: None }
}

/// ONS is directory based: one shelf card per top-level `<stem>/` directory
/// or `<stem>.zip`.  A same-named valid directory wins over the zip, while a
/// missing/incomplete directory leaves the zip pending (or the bare directory
/// marked incomplete).
fn scan_ons(root: &Path) -> Vec<Cart> {
    use std::collections::BTreeMap;
    let base = root.join("Games/ONS");
    let Ok(entries) = std::fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut found: BTreeMap<String, (Option<PathBuf>, Option<PathBuf>)> = BTreeMap::new();
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            found.entry(name).or_default().0 = Some(path);
        } else if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) {
                found.entry(stem).or_default().1 = Some(path);
            }
        }
    }
    let labels = listing(&root.join("Labels/ONS"));
    let mut carts = Vec::new();
    for (stem, (dir, zip)) in found {
        let installed = dir.as_deref().and_then(ons_root_script);
        let rom = installed.or_else(|| zip.clone()).or(dir).unwrap_or_default();
        if rom.as_os_str().is_empty() {
            continue;
        }
        let label = labels.get(&format!("{}.png", stem.to_lowercase())).map(|name| root.join("Labels/ONS").join(name));
        carts.push(Cart {
            platform: Platform::Ons,
            title: String::new(),
            stem,
            rom,
            label,
            code: String::new(),
            shell: None,
            model: crate::CartModel::default(),
            front: None,
        });
    }
    carts
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn rom(dir: &Path, name: &str) {
        let path = dir.join("Games/GBA").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; 0x100]).unwrap();
    }

    #[test]
    fn a_matching_cache_is_reused_and_a_new_rom_invalidates_it() {
        let dir = root();
        rom(dir.path(), "one.gba");
        assert_eq!(scan_cached(dir.path()).unwrap().len(), 1);
        assert!(load_cache(dir.path(), true).is_some());

        // Same tree: the cached list is valid and still has the cart.
        assert_eq!(scan_cached(dir.path()).unwrap().len(), 1);

        rom(dir.path(), "two.gba");
        assert!(
            load_cache(dir.path(), true).is_none(),
            "the signature did not notice the new ROM"
        );
        assert_eq!(scan_cached(dir.path()).unwrap().len(), 2);
    }

    #[test]
    fn a_corrupt_cache_falls_back_to_the_full_scan() {
        let dir = root();
        rom(dir.path(), "one.gba");
        let cache = cache_path(dir.path());
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(cache, b"not json").unwrap();
        assert_eq!(scan_cached(dir.path()).unwrap().len(), 1);
        assert!(load_cache(dir.path(), true).is_some());
    }

    #[test]
    fn the_rescan_marker_forces_a_scan_and_is_cleared_after_success() {
        let dir = root();
        rom(dir.path(), "one.gba");
        scan_cached(dir.path()).unwrap();
        request_rescan(dir.path()).unwrap();
        assert!(rescan_requested(dir.path()));
        assert_eq!(scan_cached(dir.path()).unwrap().len(), 1);
        assert!(
            !rescan_requested(dir.path()),
            "the one-shot marker survived a successful scan"
        );
        assert!(load_cache(dir.path(), true).is_some());
    }

    #[test]
    fn an_empty_cache_hit_does_not_open_or_create_the_metadata_database() {
        let dir = root();

        // Cache miss: a full scan of an empty library saves an empty cache.
        assert!(scan_cached(dir.path()).unwrap().is_empty());
        assert!(cache_path(dir.path()).is_file());
        let db = dir.path().join(crate::cart_meta::DB_FILE);
        // Other parts of the full scan may initialize the database.  Remove
        // it so the cache-hit call can prove it neither opens nor recreates it.
        let _ = std::fs::remove_file(&db);
        assert!(!db.exists());

        // Cache hit: on PaperPlane the vfat SQLite open in refresh_metadata
        // took ~2.4 s even with nothing to refresh.  The empty list must skip
        // it (and must not create the database as a side effect).
        assert!(scan_cached(dir.path()).unwrap().is_empty());
        assert!(
            !db.exists(),
            "an empty cache hit opened/created the metadata database"
        );
        assert!(
            dir.path().join("linkSlot/Logs/slot-library.log").is_file(),
            "the human-readable scan report must still be refreshed"
        );
    }

    #[test]
    fn changed_metadata_refreshes_in_background_and_is_ready_next_boot() {
        let dir = root();
        rom(dir.path(), "one.gba");
        let first = scan_cached(dir.path()).unwrap();
        assert_eq!(first.len(), 1);
        assert!(first[0].shell.is_none());
        let stamp = metadata_stamp(dir.path());
        assert_eq!(
            load_cache_entry(dir.path(), true).unwrap().metadata_stamp,
            None,
            "a base boot scan must not touch or claim SQLite metadata"
        );

        let cart = first[0].clone();
        crate::cart_meta::ensure(dir.path(), &cart).unwrap();
        crate::cart_meta::update(dir.path(), &cart, |meta| {
            meta.color = Some("#010203".into());
        })
        .unwrap();
        assert_ne!(
            metadata_stamp(dir.path()),
            stamp,
            "a metadata edit must invalidate the cached resolution"
        );

        // The cache-hit boot returns immediately with its already-resolved
        // snapshot; it must not touch SQLite synchronously.
        let stale = scan_cached_deferred(dir.path(), Duration::ZERO).unwrap();
        assert!(
            stale[0].shell.is_none(),
            "the cache-hit boot unexpectedly blocked on the changed metadata"
        );

        // The background worker resolves the edit and persists it for the next
        // boot.  Poll rather than assuming when that thread is scheduled.
        let mut persisted = false;
        for _ in 0..200 {
            if load_cache(dir.path(), true)
                .and_then(|carts| carts.into_iter().next())
                .is_some_and(|cart| cart.shell.is_some())
            {
                persisted = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(persisted, "background metadata refresh did not update the cache");

        let next = scan_cached_deferred(dir.path(), Duration::ZERO).unwrap();
        assert!(
            next[0].shell.is_some(),
            "the next boot did not receive the refreshed metadata from cache"
        );
    }

    #[test]
    fn boot_snapshot_returns_stale_nonempty_cache_without_validation() {
        let dir = root();
        rom(dir.path(), "one.gba");
        assert!(load_boot_snapshot(dir.path()).is_none(), "no cache yet");
        let first = scan(dir.path()).unwrap();
        assert_eq!(first.len(), 1);
        save_cache_entry(
            dir.path(),
            library_signature(dir.path()),
            None,
            &first,
        )
        .unwrap();
        // Adding a ROM invalidates the directory signature.  A validated load
        // rejects the cache, but the cache-first boot candidate still returns
        // the old shelf immediately for background reconciliation.
        rom(dir.path(), "two.gba");
        assert!(load_cache_entry(dir.path(), true).is_none());
        let snapshot = load_boot_snapshot(dir.path()).expect("non-empty candidate");
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].stem, "one");
    }

    #[test]
    fn boot_snapshot_skips_empty_corrupt_and_wrong_version_caches() {
        let dir = root();
        assert!(scan_cached(dir.path()).unwrap().is_empty());
        assert!(load_boot_snapshot(dir.path()).is_none(), "empty shelf uses normal path");
        let cache = cache_path(dir.path());
        std::fs::write(&cache, b"not json").unwrap();
        assert!(load_boot_snapshot(dir.path()).is_none());
        let wrong = LibraryCache {
            version: CACHE_VERSION + 1,
            signature: 1,
            metadata_stamp: None,
            carts: Vec::new(),
        };
        std::fs::write(&cache, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert!(load_boot_snapshot(dir.path()).is_none());
    }
}
