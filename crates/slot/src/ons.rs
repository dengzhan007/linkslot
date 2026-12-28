//! ONS (ONScripter) install, configuration and resolution.
//!
//! Games live under `Games/ONS` either as a `.zip` (pending install) or as an
//! extracted `<stem>/` directory whose root contains one of [`ONS_ROOT_SCRIPTS`].
//! Installation is deliberately kept here (not in `slot-store`) because it
//! pulls in zip/encoding/space checks and runs on a background thread in the
//! app.  All paths written are relative and validated; temporary files go to
//! `Games/ONS/.tmp/<stem>/` and are committed with a rename.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use slot_store::atomic_write;

pub const CONFIG_REL: &str = "linkSlot/Config/ons-games.json";
pub const ENCODINGS: [&str; 3] = ["GBK", "UTF-8", "SHIFTJIS"];
pub const MAX_ENTRIES: usize = 50_000;
pub const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub const SPACE_MARGIN: u64 = 64 * 1024 * 1024;
const MAX_RATIO_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RATIO: u64 = 1000;

static INSTALL_BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnsGameConfig {
    #[serde(default)]
    pub script: String,
    #[serde(default = "default_encoding")]
    pub encoding: String,
    #[serde(default)]
    pub source_zip: Option<String>,
    #[serde(default)]
    pub installed_at: u64,
    #[serde(default)]
    pub uncompressed_bytes: u64,
}

impl Default for OnsGameConfig {
    fn default() -> Self {
        Self {
            script: String::new(),
            encoding: default_encoding(),
            source_zip: None,
            installed_at: 0,
            uncompressed_bytes: 0,
        }
    }
}

fn default_encoding() -> String {
    "GBK".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OnsConfig {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub games: BTreeMap<String, OnsGameConfig>,
}

fn default_schema() -> u32 {
    1
}

impl Default for OnsConfig {
    fn default() -> Self {
        Self {
            schema: 1,
            games: BTreeMap::new(),
        }
    }
}

pub fn config_path(root: &Path) -> PathBuf {
    root.join(CONFIG_REL)
}

pub fn load_config(root: &Path) -> OnsConfig {
    let path = config_path(root);
    let Ok(bytes) = fs::read(&path) else {
        return OnsConfig::default();
    };
    match serde_json::from_slice::<OnsConfig>(&bytes) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("slot: ons config corrupt ({error}); backing up to .bak");
            let _ = fs::copy(&path, path.with_extension("json.bak"));
            OnsConfig::default()
        }
    }
}

pub fn save_config(root: &Path, config: &OnsConfig) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(config)
        .map_err(|error| io::Error::new(io::ErrorKind::Other, error))?;
    atomic_write(&config_path(root), &bytes)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Default encoding for a freshly installed/manual game.  UTF-8 script names
/// get UTF-8; everything else starts on GBK as the samples do.
pub fn default_encoding_for_script(script: &str) -> String {
    if script.to_ascii_lowercase().contains("utf8") {
        "UTF-8".to_string()
    } else {
        "GBK".to_string()
    }
}

pub fn normalize_encoding(value: &str) -> String {
    ENCODINGS
        .iter()
        .find(|e| e.eq_ignore_ascii_case(value.trim()))
        .map(|e| e.to_string())
        .unwrap_or_else(default_encoding)
}

pub fn next_encoding(current: &str, right: bool) -> &'static str {
    let current = ENCODINGS
        .iter()
        .position(|e| e.eq_ignore_ascii_case(current.trim()))
        .unwrap_or(0);
    if right {
        ENCODINGS[(current + 1) % ENCODINGS.len()]
    } else {
        ENCODINGS[(current + ENCODINGS.len() - 1) % ENCODINGS.len()]
    }
}

pub fn encoding_for(root: &Path, stem: &str) -> String {
    let config = load_config(root);
    if let Some(game) = config.games.get(stem) {
        return normalize_encoding(&game.encoding);
    }
    // Manual extracted directory with no record yet: derive the default from
    // the script itself so the first launch already uses the right code page.
    match slot_store::ons_game_state(root, stem) {
        slot_store::OnsGameState::Installed { script, .. } => {
            let name = script
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            default_encoding_for_script(name)
        }
        _ => default_encoding(),
    }
}

pub fn set_encoding(root: &Path, stem: &str, encoding: &str) -> io::Result<String> {
    let encoding = normalize_encoding(encoding);
    let mut config = load_config(root);
    let script = match slot_store::ons_game_state(root, stem) {
        slot_store::OnsGameState::Installed { script, .. } => script,
        _ => return Err(io::Error::new(io::ErrorKind::NotFound, "ONS 游戏尚未安装")),
    };
    let game = config.games.entry(stem.to_string()).or_default();
    if game.script.is_empty() {
        game.script = script
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("nscript.dat")
            .to_string();
    }
    if game.encoding.is_empty() {
        game.encoding = default_encoding();
    }
    game.encoding = encoding.clone();
    save_config(root, &config)?;
    Ok(encoding)
}

/// Fill in a missing config entry for a manually extracted directory so the
/// detail page and launcher have one consistent record.
pub fn ensure_registered(root: &Path, stem: &str) {
    let slot_store::OnsGameState::Installed { script, .. } = slot_store::ons_game_state(root, stem)
    else {
        return;
    };
    let config = load_config(root);
    if config.games.contains_key(stem) {
        return;
    }
    let mut config = config;
    let script_name = script
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("nscript.dat")
        .to_string();
    config.games.insert(
        stem.to_string(),
        OnsGameConfig {
            encoding: default_encoding_for_script(&script_name),
            script: script_name,
            source_zip: None,
            installed_at: now_secs(),
            uncompressed_bytes: dir_size(&root.join("Games/ONS").join(stem)),
        },
    );
    if let Err(error) = save_config(root, &config) {
        eprintln!("slot: ons config: {error}");
    }
}

fn dir_size(dir: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    total
}

#[derive(Clone, Debug)]
pub struct ResolvedOns {
    pub stem: String,
    pub dir: PathBuf,
    pub script: PathBuf,
    pub encoding: String,
    pub source_zip: Option<String>,
}

pub fn resolve_installed(root: &Path, stem: &str) -> Result<ResolvedOns, String> {
    let slot_store::OnsGameState::Installed { dir, script } = slot_store::ons_game_state(root, stem)
    else {
        return Err("ONS_E_NO_SCRIPT".to_string());
    };
    let encoding = encoding_for(root, stem);
    let config = load_config(root);
    let source_zip = config.games.get(stem).and_then(|g| g.source_zip.clone());
    Ok(ResolvedOns {
        stem: stem.to_string(),
        dir,
        script,
        encoding,
        source_zip,
    })
}

pub fn check_writable(dir: &Path) -> bool {
    let probe = dir.join(".linkslot-write-test");
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Free bytes available on the volume containing `path` (walks up to the
/// nearest existing ancestor).
pub fn available_space(path: &Path) -> Option<u64> {
    let mut probe = path;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    available_space_existing(probe)
}

#[cfg(unix)]
fn available_space_existing(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}

#[cfg(windows)]
fn available_space_existing(path: &Path) -> Option<u64> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_available: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut avail = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (ok != 0).then_some(avail)
}

#[cfg(not(any(unix, windows)))]
fn available_space_existing(_path: &Path) -> Option<u64> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallPhase {
    Inspect,
    Extract,
    Verify,
    Commit,
    Done,
}

#[derive(Clone, Debug)]
pub struct InstallProgress {
    pub phase: InstallPhase,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: usize,
    pub files_total: usize,
    pub message: String,
}

impl Default for InstallProgress {
    fn default() -> Self {
        Self {
            phase: InstallPhase::Inspect,
            bytes_done: 0,
            bytes_total: 0,
            files_done: 0,
            files_total: 0,
            message: String::new(),
        }
    }
}

impl InstallProgress {
    pub fn fraction(&self) -> f32 {
        if self.phase == InstallPhase::Done {
            return 1.0;
        }
        if self.bytes_total == 0 {
            return 0.0;
        }
        (self.bytes_done as f64 / self.bytes_total as f64).clamp(0.0, 1.0) as f32
    }
}

#[derive(Clone, Debug)]
pub struct ZipInspect {
    pub files: Vec<ZipEntry>,
    pub total_bytes: u64,
    pub root_script: String,
}

#[derive(Clone, Debug)]
pub struct ZipEntry {
    index: usize,
    path: String,
    size: u64,
    compressed: u64,
    is_dir: bool,
}

fn decode_name<R: Read>(file: &zip::read::ZipFile<'_, R>) -> String {
    let raw = file.name_raw();
    // `ZipFile::name()` decodes UTF-8-flagged entries as UTF-8 and everything
    // else as CP437.  When the decoded text's bytes equal the raw bytes the
    // name was already valid UTF-8/ASCII; otherwise it is a legacy code page
    // and ONS archives in the wild use GBK/CP936.
    if file.name().as_bytes() == raw {
        String::from_utf8_lossy(raw).into_owned()
    } else {
        let (decoded, _, had_errors) = encoding_rs::GBK.decode(raw);
        if had_errors {
            String::from_utf8_lossy(raw).into_owned()
        } else {
            decoded.into_owned()
        }
    }
}

/// Normalize a zip entry path: `\` -> `/`, strip leading `./`, reject absolute
/// paths, drive prefixes, `..`, NUL/control characters.  Returns `None` for
/// paths that must be skipped as junk, `Err` for unsafe paths.
fn sanitize_entry_path(name: &str) -> Result<Option<String>, String> {
    if name.contains('\0') || name.chars().any(|c| c.is_control()) {
        return Err("压缩包内包含非法路径".into());
    }
    let replaced = name.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in replaced.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err("压缩包内包含越界路径".into());
        }
        if part.contains(':') {
            return Err("压缩包内包含非法路径".into());
        }
        parts.push(part);
    }
    if replaced.starts_with('/') {
        return Err("压缩包内包含绝对路径".into());
    }
    if parts.is_empty() {
        return Ok(None);
    }
    let joined = parts.join("/");
    let lower = joined.to_ascii_lowercase();
    let junk = lower == ".ds_store"
        || lower.ends_with("/.ds_store")
        || lower == ".downloadtask"
        || lower.ends_with("/.downloadtask")
        || lower == "__macosx"
        || lower.starts_with("__macosx/")
        || lower.contains("/__macosx/");
    if junk {
        return Ok(None);
    }
    Ok(Some(joined))
}

fn is_regular_or_dir<R: Read>(file: &zip::read::ZipFile<'_, R>) -> bool {
    if let Some(mode) = file.unix_mode() {
        let ty = mode & 0o170000;
        if ty != 0 && ty != 0o100000 && ty != 0o040000 {
            return false;
        }
    }
    true
}

fn script_priority(name: &str) -> Option<usize> {
    slot_model::ONS_ROOT_SCRIPTS
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(name))
}

fn normalize_entries(raw: Vec<(usize, String, u64, u64, bool, bool)>) -> Result<Vec<ZipEntry>, String> {
    // Reject unsupported entry types up front (symlinks, devices).
    let mut entries: Vec<ZipEntry> = Vec::new();
    for (index, path, size, compressed, is_dir, allowed) in raw {
        if !allowed {
            return Err("压缩包内包含符号链接或不支持的条目".into());
        }
        let Some(path) = sanitize_entry_path(&path)? else { continue };
        entries.push(ZipEntry { index, path, size, compressed, is_dir });
    }
    if entries.is_empty() {
        return Err("压缩包为空".into());
    }
    // Strip one common top-level directory when every entry is below it.
    let mut first_level: HashSet<&str> = HashSet::new();
    let mut has_top_level_file = false;
    for entry in &entries {
        let mut parts = entry.path.splitn(2, '/');
        let first = parts.next().unwrap_or_default();
        first_level.insert(first);
        if parts.next().is_none() && !entry.is_dir {
            has_top_level_file = true;
        }
    }
    let strip = if first_level.len() == 1 && !has_top_level_file {
        first_level.into_iter().next().map(|s| format!("{s}/"))
    } else {
        None
    };
    if let Some(prefix) = strip {
        for entry in &mut entries {
            if let Some(rest) = entry.path.strip_prefix(&prefix) {
                entry.path = rest.to_string();
            }
        }
        entries.retain(|e| !e.path.is_empty());
    }
    // Duplicate files after normalization are ambiguous and rejected.
    let mut seen = HashSet::new();
    for entry in &entries {
        if !entry.is_dir && !seen.insert(entry.path.to_ascii_lowercase()) {
            return Err("压缩包内存在重名文件".into());
        }
    }
    Ok(entries)
}

fn find_root_script(entries: &[ZipEntry]) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for entry in entries {
        if entry.is_dir || entry.path.contains('/') {
            continue;
        }
        let Some(priority) = script_priority(&entry.path) else { continue };
        if best.as_ref().is_none_or(|(p, _)| priority < *p) {
            best = Some((priority, entry.path.clone()));
        }
    }
    best.map(|(_, name)| name)
}

pub fn inspect_zip(path: &Path) -> Result<ZipInspect, String> {
    let file = File::open(path).map_err(|error| format!("无法打开压缩包：{error}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| "压缩包损坏".to_string())?;
    if archive.len() > MAX_ENTRIES {
        return Err(format!("压缩包条目数超过上限（{MAX_ENTRIES}）"));
    }
    let mut raw = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let file = archive.by_index_raw(i).map_err(|_| "压缩包损坏".to_string())?;
        if file.encrypted() {
            return Err("不支持加密压缩包".into());
        }
        let name = decode_name(&file);
        let is_dir = file.is_dir();
        let size = file.size();
        let compressed = file.compressed_size();
        let allowed = is_regular_or_dir(&file);
        raw.push((i, name, size, compressed, is_dir, allowed));
    }
    let entries = normalize_entries(raw)?;
    if entries.len() > MAX_ENTRIES {
        return Err(format!("压缩包条目数超过上限（{MAX_ENTRIES}）"));
    }
    let mut total = 0u64;
    for entry in &entries {
        if entry.size > MAX_TOTAL_BYTES {
            return Err("压缩包内单个文件过大".into());
        }
        if entry.size > MAX_RATIO_BYTES
            && entry.compressed > 0
            && entry.size / entry.compressed > MAX_RATIO
        {
            return Err("压缩包压缩比异常".into());
        }
        total = total.saturating_add(entry.size);
        if total > MAX_TOTAL_BYTES {
            return Err("压缩包解压后超过大小上限（16 GB）".into());
        }
    }
    let root_script = find_root_script(&entries).ok_or_else(|| "未找到 ONS 脚本".to_string())?;
    Ok(ZipInspect {
        files: entries,
        total_bytes: total,
        root_script,
    })
}

/// Quick central-directory check used by the detail page; never decompresses.
pub fn pending_zip_info(path: &Path) -> Option<u64> {
    inspect_zip(path).ok().map(|i| i.total_bytes)
}

/// Read a small zip entry as bytes (used by tests and future metadata probes).
pub fn read_small_entry(path: &Path, virtual_path: &str) -> Result<Vec<u8>, String> {
    let info = inspect_zip(path)?;
    let entry = info
        .files
        .iter()
        .find(|e| e.path == virtual_path)
        .ok_or_else(|| "条目不存在".to_string())?;
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut f = archive.by_index(entry.index).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    f.read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn safe_target(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let mut target = base.to_path_buf();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => target.push(part),
            _ => return Err("压缩包内包含非法路径".into()),
        }
    }
    Ok(target)
}

/// Run an install.  Returns `Err("cancelled")` when `cancel` was set.
pub fn install_zip_blocking(
    root: &Path,
    stem: &str,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&InstallProgress),
) -> Result<OnsGameConfig, String> {
    if stem.is_empty() || stem.starts_with('.') || stem.contains(['/', '\\']) {
        return Err("游戏名称不合法".into());
    }
    let ons_dir = root.join("Games/ONS");
    let zip_path = ons_dir.join(format!("{stem}.zip"));
    if !zip_path.is_file() {
        return Err("未找到压缩包".into());
    }
    let mut progress = InstallProgress {
        phase: InstallPhase::Inspect,
        message: "检查压缩包…".into(),
        ..Default::default()
    };
    on_progress(&progress);
    let info = inspect_zip(&zip_path)?;
    progress.bytes_total = info.total_bytes;
    progress.files_total = info.files.iter().filter(|e| !e.is_dir).count();
    progress.message = format!("需要空间约 {} MB", info.total_bytes / (1024 * 1024));
    on_progress(&progress);
    if let Some(available) = available_space(&ons_dir) {
        if available < info.total_bytes.saturating_add(SPACE_MARGIN) {
            return Err(format!(
                "空间不足（需要 {}，可用 {}）",
                human_bytes(info.total_bytes.saturating_add(SPACE_MARGIN)),
                human_bytes(available)
            ));
        }
    }
    let tmp_root = ons_dir.join(".tmp");
    let tmp_dir = tmp_root.join(stem);
    if tmp_dir.exists() {
        fs::remove_dir_all(&tmp_dir).map_err(|e| format!("清理临时目录失败：{e}"))?;
    }
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("创建临时目录失败：{e}"))?;
    let cleanup = |tmp: &Path| {
        let _ = fs::remove_dir_all(tmp);
        if let Some(parent) = tmp.parent() {
            let _ = fs::remove_dir(parent);
        }
    };
    let result = (|| -> Result<OnsGameConfig, String> {
        let file = File::open(&zip_path).map_err(|e| format!("无法打开压缩包：{e}"))?;
        let mut archive = zip::ZipArchive::new(file).map_err(|_| "压缩包损坏".to_string())?;
        progress.phase = InstallPhase::Extract;
        progress.message = "解压游戏资源…".into();
        on_progress(&progress);
        let mut buf = vec![0u8; 1024 * 1024];
        for entry in &info.files {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let target = safe_target(&tmp_dir, &entry.path)?;
            if entry.is_dir {
                fs::create_dir_all(&target).map_err(|e| format!("写入失败：{e}"))?;
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("写入失败：{e}"))?;
            }
            let mut source = archive
                .by_index(entry.index)
                .map_err(|_| "压缩包损坏".to_string())?;
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|e| format!("写入失败：{e}"))?;
            let mut written = 0u64;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err("cancelled".into());
                }
                let n = source.read(&mut buf).map_err(|e| format!("解压失败：{e}"))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n]).map_err(|e| format!("写入失败：{e}"))?;
                written += n as u64;
                progress.bytes_done = progress.bytes_done.saturating_add(n as u64);
                progress.message = format!(
                    "已解压 {} / {}",
                    human_bytes(progress.bytes_done.min(progress.bytes_total)),
                    human_bytes(progress.bytes_total)
                );
                on_progress(&progress);
            }
            if written != entry.size {
                return Err("压缩包损坏".into());
            }
            progress.files_done += 1;
            on_progress(&progress);
        }
        progress.phase = InstallPhase::Verify;
        progress.message = "校验安装文件…".into();
        on_progress(&progress);
        let script_path = tmp_dir.join(&info.root_script);
        if !script_path.is_file() {
            return Err("未找到 ONS 脚本".into());
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        progress.phase = InstallPhase::Commit;
        progress.message = "完成".into();
        on_progress(&progress);
        let target_dir = ons_dir.join(stem);
        let trash_root = ons_dir.join(".trash");
        let mut backup: Option<PathBuf> = None;
        if target_dir.exists() {
            fs::create_dir_all(&trash_root).map_err(|e| format!("写入失败：{e}"))?;
            let backup_path = trash_root.join(format!("{stem}-{}", now_secs()));
            fs::rename(&target_dir, &backup_path).map_err(|e| format!("替换旧目录失败：{e}"))?;
            backup = Some(backup_path);
        }
        if let Err(error) = fs::rename(&tmp_dir, &target_dir) {
            if let Some(backup) = &backup {
                let _ = fs::rename(backup, &target_dir);
            }
            return Err(format!("提交安装失败：{error}"));
        }
        if let Some(parent) = tmp_dir.parent() {
            let _ = fs::remove_dir(parent);
        }
        if let Some(backup) = backup {
            let _ = fs::remove_dir_all(backup);
        }
        let mut config = load_config(root);
        let previous_encoding = config.games.get(stem).map(|g| g.encoding.clone());
        let encoding = previous_encoding
            .map(|e| normalize_encoding(&e))
            .unwrap_or_else(|| default_encoding_for_script(&info.root_script));
        let game = OnsGameConfig {
            script: info.root_script.clone(),
            encoding,
            source_zip: Some(format!("{stem}.zip")),
            installed_at: now_secs(),
            uncompressed_bytes: info.total_bytes,
        };
        config.games.insert(stem.to_string(), game.clone());
        save_config(root, &config).map_err(|e| format!("写入配置失败：{e}"))?;
        progress.bytes_done = progress.bytes_total;
        progress.phase = InstallPhase::Done;
        progress.message = "安装完成".into();
        on_progress(&progress);
        Ok(game)
    })();
    if result.is_err() {
        cleanup(&tmp_dir);
    }
    result
}

pub fn human_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.2} GB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB)
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

/// Delete an installed game directory and its config entry.  The original
/// `.zip` is never touched, so the card becomes "pending install" again.
pub fn delete_installed(root: &Path, stem: &str) -> Result<(), String> {
    if stem.is_empty() || stem.starts_with('.') || stem.contains(['/', '\\']) {
        return Err("游戏名称不合法".into());
    }
    let dir = root.join("Games/ONS").join(stem);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("删除失败：{e}"))?;
    }
    let mut config = load_config(root);
    if config.games.remove(stem).is_some() {
        let _ = save_config(root, &config);
    }
    Ok(())
}

/// Clean leftovers from a previous interrupted install.  Called once at boot.
pub fn cleanup_interrupted(root: &Path) {
    let tmp = root.join("Games/ONS/.tmp");
    if tmp.is_dir() {
        let _ = fs::remove_dir_all(&tmp);
    }
    let trash = root.join("Games/ONS/.trash");
    if trash.is_dir() {
        let _ = fs::remove_dir_all(&trash);
    }
}

pub struct InstallTask {
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<InstallProgress>>,
    pub result: Arc<Mutex<Option<Result<OnsGameConfig, String>>>>,
    pub done: Arc<AtomicBool>,
}

/// Start a single background install.  Returns `None` when another install is
/// already running.
pub fn start_install(root: PathBuf, stem: String, start_after: bool) -> Option<InstallTask> {
    if INSTALL_BUSY
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return None;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(Mutex::new(InstallProgress {
        phase: InstallPhase::Inspect,
        message: "检查压缩包…".into(),
        ..Default::default()
    }));
    let result = Arc::new(Mutex::new(None));
    let done = Arc::new(AtomicBool::new(false));
    let task = InstallTask {
        cancel: cancel.clone(),
        progress: progress.clone(),
        result: result.clone(),
        done: done.clone(),
    };
    let _ = start_after;
    std::thread::spawn(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut last_push = std::time::Instant::now();
            let mut last_phase: Option<InstallPhase> = None;
            install_zip_blocking(&root, &stem, &cancel, &mut |p| {
                let phase_changed = last_phase != Some(p.phase);
                if phase_changed
                    || last_push.elapsed().as_millis() >= 50
                    || p.phase == InstallPhase::Done
                {
                    last_push = std::time::Instant::now();
                    last_phase = Some(p.phase);
                    if let Ok(mut slot) = progress.lock() {
                        *slot = p.clone();
                    }
                }
            })
        }))
        .unwrap_or_else(|_| Err("安装线程异常".to_string()));
        if let Ok(mut slot) = result.lock() {
            *slot = Some(outcome);
        }
        INSTALL_BUSY.store(false, Ordering::Release);
        done.store(true, Ordering::Release);
    });
    Some(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_zip(path: &Path, entries: &[(&[u8], &[u8])]) {
        let file = File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            let opts = opts.clone();
            let name_str = String::from_utf8_lossy(name).into_owned();
            zip.start_file(name_str, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn installs_and_strips_top_level_directory() {
        let root = tempfile::tempdir().unwrap();
        let ons = root.path().join("Games/ONS");
        fs::create_dir_all(&ons).unwrap();
        make_zip(
            &ons.join("Demo.zip"),
            &[
                (b"Demo/nscript.dat", b"root script"),
                (b"Demo/fonts/default.ttf", b"font"),
            ],
        );
        let cancel = AtomicBool::new(false);
        let config = install_zip_blocking(root.path(), "Demo", &cancel, &mut |_| {}).unwrap();
        assert_eq!(config.script, "nscript.dat");
        assert_eq!(config.encoding, "GBK");
        assert!(ons.join("Demo/nscript.dat").is_file());
        assert!(ons.join("Demo/fonts/default.ttf").is_file());
        assert!(!ons.join(".tmp").exists());
        assert!(ons.join("Demo.zip").is_file(), "original zip must be kept");
    }

    #[test]
    fn missing_root_script_is_rejected_and_tmp_cleaned() {
        let root = tempfile::tempdir().unwrap();
        let ons = root.path().join("Games/ONS");
        fs::create_dir_all(&ons).unwrap();
        make_zip(
            &ons.join("Nested.zip"),
            &[("Nested/日文原版/nscript.dat".as_bytes(), &b"nested only"[..])],
        );
        let cancel = AtomicBool::new(false);
        let err = install_zip_blocking(root.path(), "Nested", &cancel, &mut |_| {}).unwrap_err();
        assert!(err.contains("脚本"), "{err}");
        assert!(!ons.join("Nested").exists());
        assert!(!ons.join(".tmp/Nested").exists());
    }

    #[test]
    fn path_traversal_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let ons = root.path().join("Games/ONS");
        fs::create_dir_all(&ons).unwrap();
        make_zip(&ons.join("Bad.zip"), &[(b"../evil.txt", b"x")]);
        let cancel = AtomicBool::new(false);
        assert!(install_zip_blocking(root.path(), "Bad", &cancel, &mut |_| {}).is_err());
    }

    #[test]
    fn cancel_leaves_no_partial_directory() {
        let root = tempfile::tempdir().unwrap();
        let ons = root.path().join("Games/ONS");
        fs::create_dir_all(&ons).unwrap();
        make_zip(
            &ons.join("Big.zip"),
            &[(b"Big/nscript.dat", &b"script"[..]), (b"Big/data.nsa", &[7u8; 65536][..])],
        );
        let cancel = AtomicBool::new(true);
        let err = install_zip_blocking(root.path(), "Big", &cancel, &mut |_| {}).unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(!ons.join("Big").exists());
    }

    #[test]
    fn reinstall_preserves_encoding_and_replaces_directory() {
        let root = tempfile::tempdir().unwrap();
        let ons = root.path().join("Games/ONS");
        fs::create_dir_all(ons.join("Demo")).unwrap();
        fs::write(ons.join("Demo/nscript.dat"), b"old").unwrap();
        set_encoding(root.path(), "Demo", "UTF-8").unwrap();
        make_zip(
            &ons.join("Demo.zip"),
            &[(b"nscript.dat", b"new"), (b"arc.nsa", b"data")],
        );
        let cancel = AtomicBool::new(false);
        let config = install_zip_blocking(root.path(), "Demo", &cancel, &mut |_| {}).unwrap();
        assert_eq!(config.encoding, "UTF-8");
        assert_eq!(fs::read(ons.join("Demo/nscript.dat")).unwrap(), b"new");
        assert!(!ons.join(".trash/Demo").exists());
    }

    #[test]
    fn delete_keeps_original_zip() {
        let root = tempfile::tempdir().unwrap();
        let ons = root.path().join("Games/ONS");
        fs::create_dir_all(ons.join("Demo")).unwrap();
        fs::write(ons.join("Demo/nscript.dat"), b"x").unwrap();
        fs::write(ons.join("Demo.zip"), b"zip").unwrap();
        delete_installed(root.path(), "Demo").unwrap();
        assert!(!ons.join("Demo").exists());
        assert!(ons.join("Demo.zip").is_file());
    }

    #[test]
    fn gbk_name_decodes_via_encoding_rs() {
        let (decoded, _, errors) = encoding_rs::GBK.decode(&[0xCE, 0xDE, 0xB1, 0xEA, 0xCC, 0xE2]);
        assert!(!errors);
        assert_eq!(decoded, "无标题");
    }

    #[test]
    fn encoding_cycles_and_normalizes() {
        assert_eq!(next_encoding("GBK", true), "UTF-8");
        assert_eq!(next_encoding("UTF-8", true), "SHIFTJIS");
        assert_eq!(next_encoding("SHIFTJIS", true), "GBK");
        assert_eq!(next_encoding("GBK", false), "SHIFTJIS");
        assert_eq!(normalize_encoding("utf-8"), "UTF-8");
        assert_eq!(normalize_encoding("wat"), "GBK");
    }

    #[test]
    fn script_detection_ignores_nested_copies_and_prefers_priority() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Games/ONS/G");
        fs::create_dir_all(dir.join("日文原版")).unwrap();
        fs::write(dir.join("日文原版/nscript.dat"), b"nested").unwrap();
        assert!(slot_store::ons_root_script(&dir).is_none());
        fs::write(dir.join("0.txt"), b"zero").unwrap();
        fs::write(dir.join("nscript.dat"), b"root").unwrap();
        assert_eq!(
            slot_store::ons_root_script(&dir).unwrap(),
            dir.join("nscript.dat")
        );
    }
}