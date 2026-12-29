use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use flate2::read::DeflateDecoder;

pub const UPGRADE_REL: &str = "linkSlot/Config/upgrade";
pub const STAGE_DIR: &str = "stage";
pub const STATUS_FILE: &str = "status.json";
pub const MAX_ZIP_BYTES: usize = 1024 * 1024 * 1024;
pub const KIND_APP: &str = "app";
pub const KIND_OS: &str = "os";
const MAX_UNCOMPRESSED: usize = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;
const MAX_ENTRY: usize = 64 * 1024 * 1024;
const MAX_CENTRAL_DIRECTORY: u64 = 16 * 1024 * 1024;
/// 开发/测试期允许重装同版本；v1.0.0 正式发布时改为 false，只接受更高版本。
pub const ALLOW_SAME_VERSION_REINSTALL: bool = true;
pub(crate) const REQUIRED_FILES: [&str; 5] = [
    "System/linkSlot/bin/linkslot",
    "System/linkSlot/bin/linksave",
    "System/linkSlot/bin/linksave_ext",
    "System/linkSlot/shell/launch.sh",
    "System/linkSlot/shell/linkslot.sh",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub files: usize,
    #[serde(default)]
    pub bytes: usize,
    #[serde(default)]
    pub build: String,
    #[serde(default)]
    pub message: String,
    /// 目标版本与当前版本相同（开发期允许的重装）。
    #[serde(default)]
    pub same_version: bool,
    /// `"app"` (default, L2 System/linkSlot zip) or `"os"` (full L1+L2 OS update).
    #[serde(default = "default_kind")]
    pub kind: String,
    /// OS upgrade phase: `""` | `"app"` | `"system"` | `"finalize"`.
    #[serde(default)]
    pub stage_step: String,
    /// 0..=100 coarse progress shown on Web and the handheld dialog.
    #[serde(default)]
    pub progress: u8,
    /// Rootfs OS VERSION at staging time.
    #[serde(default)]
    pub from_os_version: String,
    /// Target L1 PaperPlane sequence (e.g. 1005002 for 1.5.2).
    #[serde(default)]
    pub target_os_sequence: u64,
    /// Minimum rootfs OS VERSION required before applying this staged update.
    #[serde(default)]
    pub os_min: String,
    /// Maximum rootfs OS VERSION compatible with this staged update (empty = unlimited).
    #[serde(default)]
    pub os_max: String,
    /// One-shot flag for showing the post-upgrade result on the handheld.
    #[serde(default)]
    pub notice_pending: bool,
    /// Path of the L1 `.update` relative to `os-stage`.
    #[serde(default)]
    pub l1_path: String,
}

fn default_kind() -> String {
    KIND_APP.to_string()
}

impl Default for Status {
    fn default() -> Self {
        Self {
            state: "idle".into(),
            target: String::new(),
            files: 0,
            bytes: 0,
            build: String::new(),
            message: String::new(),
            same_version: false,
            kind: KIND_APP.to_string(),
            stage_step: String::new(),
            progress: 0,
            from_os_version: String::new(),
            target_os_sequence: 0,
            os_min: String::new(),
            os_max: String::new(),
            notice_pending: false,
            l1_path: String::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Manifest {
    schema: u32,
    product: String,
    version: String,
    #[serde(default)]
    build: String,
    #[serde(default)]
    os_min: Option<String>,
    #[serde(default)]
    os_max: Option<String>,
    files: BTreeMap<String, String>,
}

fn check_l2_os_compat(manifest: &Manifest, cur_os: Option<&str>) -> Result<(), String> {
    let Some(cur_os) = cur_os else { return Ok(()) };
    if let Some(min) = manifest.os_min.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if slot_device::paperplane::version_cmp(min, cur_os) == Some(std::cmp::Ordering::Greater) {
            return Err(format!(
                "此应用升级包要求系统版本不低于 {min}（当前系统 {cur_os}），请先升级系统或刷入完整镜像"
            ));
        }
    }
    if let Some(max) = manifest.os_max.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if slot_device::paperplane::version_cmp(max, cur_os) == Some(std::cmp::Ordering::Less) {
            return Err(format!(
                "此应用升级包最高支持系统版本 {max}（当前系统 {cur_os}），请使用完整镜像刷机"
            ));
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct ZipEntry {
    pub name: String,
    pub data: Vec<u8>,
}

pub fn upgrade_dir(root: &Path) -> PathBuf {
    root.join(UPGRADE_REL)
}

fn status_path(root: &Path) -> PathBuf {
    upgrade_dir(root).join(STATUS_FILE)
}

/// Read the persisted status.  Missing/corrupt status means idle; a failed
/// status is returned as an error so the device can tell the user why.
pub fn staged(root: &Path) -> Result<Option<Status>, String> {
    let mut status = read_status(root);
    if status.kind == KIND_OS {
        crate::os_upgrade::reconcile(root, &mut status);
        return crate::os_upgrade::staged(root);
    }
    reconcile_installed(root, &mut status);
    if status.state == "staged" {
        let slot = upgrade_dir(root).join(STAGE_DIR).join("System/linkSlot/bin/linkslot");
        if slot.is_file() {
            return Ok(Some(status));
        }
        return Err("升级包已损坏，请重新上传".into());
    }
    if status.state == "failed" {
        return Err(if status.message.is_empty() {
            "上次升级失败".into()
        } else {
            status.message
        });
    }
    Ok(None)
}

pub fn read_status(root: &Path) -> Status {
    let Ok(bytes) = std::fs::read(status_path(root)) else {
        return Status::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// After a successful reboot the target version is now running; clear the
/// stale "rebooting" marker and staging tree so About shows an idle state and
/// the next upload starts clean.  The old-System backup is intentionally kept.
fn reconcile_installed(root: &Path, status: &mut Status) {
    if status.kind == KIND_OS {
        return;
    }
    if (status.state == "applying" || status.state == "rebooting")
        && version_is_installed_or_older(&status.target, crate::PROJECT_VERSION)
    {
        let dir = upgrade_dir(root);
        let _ = std::fs::remove_dir_all(dir.join(STAGE_DIR));
        let _ = std::fs::remove_file(dir.join("apply.sh"));
        let _ = std::fs::remove_file(dir.join("apply.log"));
        let _ = std::fs::remove_file(dir.join("dirs.list"));
        let _ = std::fs::remove_file(dir.join("files.list"));
        *status = Status::default();
        let _ = write_status(root, status);
    }
}

pub(crate) fn write_status(root: &Path, status: &Status) -> Result<(), String> {
    let dir = upgrade_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建升级目录失败：{e}"))?;
    let bytes = serde_json::to_vec_pretty(status).map_err(|e| format!("状态序列化失败：{e}"))?;
    let path = status_path(root);
    let tmp = dir.join(format!("status.json.{}.tmp", unique_temp_tag()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入升级状态失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("提交升级状态失败：{e}"))?;
    Ok(())
}

pub fn status_value(root: &Path) -> Value {
    let mut status = read_status(root);
    if status.kind == KIND_OS {
        crate::os_upgrade::reconcile(root, &mut status);
    } else {
        reconcile_installed(root, &mut status);
    }
    let current_os = slot_device::paperplane::os_release_in(&slot_device::paperplane::os_root_prefix())
        .map(|r| r.version);
    let (compatible, compat_error_msg) = if status.kind == KIND_OS && status.state == "staged" {
        match crate::os_upgrade::compat_error(&status) {
            Some(reason) => (false, reason),
            None => (true, String::new()),
        }
    } else {
        (true, String::new())
    };
    json!({
        "state": status.state,
        "target": status.target,
        "files": status.files,
        "bytes": status.bytes,
        "build": status.build,
        "message": status.message,
        "same_version": status.same_version,
        "current": crate::PROJECT_VERSION,
        "kind": status.kind,
        "stage_step": status.stage_step,
        "progress": status.progress,
        "from_os_version": status.from_os_version,
        "target_os_sequence": status.target_os_sequence,
        "os_min": status.os_min,
        "os_max": status.os_max,
        "notice_pending": status.notice_pending,
        "l1_path": status.l1_path,
        "current_os_version": current_os,
        "compatible": compatible,
        "compat_error": compat_error_msg,
    })
}

/// Validate a version zip and extract only System/** + linkSlot/version.json into the
/// hidden staging directory. Existing System/ is never touched here.
///
/// The Web upload path passes the already-spooled archive file directly to
/// [`stage_file`], so a 512 MiB package never has to sit in RAM. This helper
/// keeps the byte-slice API used by tests tiny and routes through the same
/// streaming implementation.
pub fn stage(root: &Path, bytes: &[u8]) -> Result<Status, String> {
    check_zip_len(bytes.len() as u64)?;
    let dir = upgrade_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建升级目录失败：{e}"))?;
    let temp = dir.join(format!(".memory-upload-{}.part", unique_temp_tag()));
    std::fs::write(&temp, bytes).map_err(|e| format!("写入升级包临时文件失败：{e}"))?;
    let result = stage_file(root, &temp);
    let _ = std::fs::remove_file(&temp);
    result
}

fn check_zip_len(len: u64) -> Result<(), String> {
    if len > MAX_ZIP_BYTES as u64 {
        return Err(format!(
            "升级包超过 {} MiB 上限",
            MAX_ZIP_BYTES / (1024 * 1024)
        ));
    }
    Ok(())
}

pub(crate) fn unique_temp_tag() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos}", std::process::id())
}

/// Remove hidden upload/staging work files left by an interrupted process.
/// Called once when the Web server starts, before any new upload can begin.
pub fn cleanup_stale_temps(root: &Path) {
    let dir = upgrade_dir(root);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(".upgrade-upload-")
            || name.starts_with(".stage-build-")
            || name.starts_with(".memory-upload-")
            || name.starts_with(".os-upload-")
            || name.starts_with(".os-stage-build-"))
        {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

struct TempStage {
    path: PathBuf,
    armed: bool,
}

impl TempStage {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn commit(mut self, final_stage: &Path) -> Result<(), String> {
        if final_stage.exists() {
            std::fs::remove_dir_all(final_stage).map_err(|e| format!("清理旧升级暂存失败：{e}"))?;
        }
        std::fs::rename(&self.path, final_stage).map_err(|e| format!("提交升级暂存失败：{e}"))?;
        self.armed = false;
        Ok(())
    }
}

impl Drop for TempStage {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// One ZIP entry described by the central directory of an archive on disk.
#[derive(Clone, Debug)]
pub(crate) struct FileZipEntry {
    pub name: String,
    pub method: u16,
    pub crc: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub data_start: u64,
}

fn read_exact_at(
    file: &mut File,
    offset: u64,
    buf: &mut [u8],
    message: &str,
) -> Result<(), String> {
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| format!("{message}：{e}"))?;
    file.read_exact(buf).map_err(|_| message.to_string())
}

fn local_data_start_file(
    file: &mut File,
    file_len: u64,
    offset: u64,
    compressed_size: u64,
) -> Result<u64, String> {
    let mut header = [0u8; 30];
    read_exact_at(file, offset, &mut header, "ZIP 本地文件头损坏")?;
    if &header[..4] != b"PK\x03\x04" {
        return Err("ZIP 本地文件头损坏".into());
    }
    let name_len = u16::from_le_bytes([header[26], header[27]]) as u64;
    let extra_len = u16::from_le_bytes([header[28], header[29]]) as u64;
    let start = offset
        .checked_add(30)
        .and_then(|v| v.checked_add(name_len))
        .and_then(|v| v.checked_add(extra_len))
        .ok_or_else(|| "ZIP 本地头越界".to_string())?;
    let end = start
        .checked_add(compressed_size)
        .ok_or_else(|| "ZIP 数据越界".to_string())?;
    if end > file_len {
        return Err("ZIP 数据越界".into());
    }
    Ok(start)
}

/// Read only the tail/central directory from disk. Entry payloads stay on
/// disk until [`stream_file_entry`] extracts them one at a time.
fn parse_file_entries(file: &mut File, file_len: u64) -> Result<Vec<FileZipEntry>, String> {
    parse_file_entries_limited(
        file,
        file_len,
        MAX_ENTRIES,
        MAX_ENTRY as u64,
        MAX_UNCOMPRESSED as u64,
    )
}

pub(crate) fn parse_file_entries_limited(
    file: &mut File,
    file_len: u64,
    max_entries: usize,
    max_entry: u64,
    max_total: u64,
) -> Result<Vec<FileZipEntry>, String> {
    if file_len < 22 {
        return Err("不是完整的 ZIP 文件".into());
    }
    let tail_len = file_len.min((22 + 0xffff) as u64) as usize;
    let tail_start = file_len - tail_len as u64;
    let mut tail = vec![0u8; tail_len];
    read_exact_at(file, tail_start, &mut tail, "ZIP 结束目录损坏")?;
    let eocd_rel = find_eocd(&tail).ok_or_else(|| "找不到 ZIP 结束目录".to_string())?;
    let eocd_abs = tail_start + eocd_rel as u64;
    let eocd = &tail[eocd_rel..];
    let disk = u16_at(eocd, 4)?;
    let cd_disk = u16_at(eocd, 6)?;
    let entries_this_disk = u16_at(eocd, 8)? as usize;
    let total = u16_at(eocd, 10)? as usize;
    if disk != 0 || cd_disk != 0 || entries_this_disk != total {
        return Err("不支持分卷 ZIP".into());
    }
    if total > max_entries {
        return Err(format!("ZIP 条目超过 {max_entries} 个"));
    }
    let cd_size = u32_at(eocd, 12)? as u64;
    let cd_offset = u32_at(eocd, 16)? as u64;
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or_else(|| "ZIP 中央目录越界".to_string())?;
    if cd_end > eocd_abs || cd_end > file_len {
        return Err("ZIP 中央目录越界".into());
    }
    if cd_size > MAX_CENTRAL_DIRECTORY {
        return Err("ZIP 中央目录过大".into());
    }
    let mut directory = vec![0u8; cd_size as usize];
    read_exact_at(file, cd_offset, &mut directory, "ZIP 中央目录损坏")?;
    let data = directory.as_slice();
    let mut entries = Vec::with_capacity(total);
    let mut pos = 0usize;
    let mut total_uncompressed = 0u64;
    for _ in 0..total {
        if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
            return Err("ZIP 中央目录损坏".into());
        }
        let flags = u16_at(data, pos + 8)?;
        let method = u16_at(data, pos + 10)?;
        let crc = u32_at(data, pos + 16)?;
        let compressed_size = u32_at(data, pos + 20)? as u64;
        let uncompressed_size = u32_at(data, pos + 24)? as u64;
        let name_len = u16_at(data, pos + 28)? as usize;
        let extra_len = u16_at(data, pos + 30)? as usize;
        let comment_len = u16_at(data, pos + 32)? as usize;
        let local_offset = u32_at(data, pos + 42)? as u64;
        if flags & 1 != 0 {
            return Err("不支持加密 ZIP".into());
        }
        if method != 0 && method != 8 {
            return Err(format!("不支持的 ZIP 压缩方式 {method}"));
        }
        let name_end = pos + 46 + name_len;
        if name_end > data.len() {
            return Err("ZIP 文件名越界".into());
        }
        let name = std::str::from_utf8(&data[pos + 46..name_end])
            .map_err(|_| "ZIP 文件名不是 UTF-8".to_string())?
            .to_string();
        validate_name(&name)?;
        let is_dir = name.ends_with('/');
        if is_dir {
            if uncompressed_size != 0 || compressed_size != 0 {
                return Err("ZIP 目录条目包含数据".into());
            }
        } else {
            if uncompressed_size > max_entry {
                return Err(format!(
                    "ZIP 单文件超过 {} MiB",
                    max_entry / (1024 * 1024)
                ));
            }
            total_uncompressed = total_uncompressed
                .checked_add(uncompressed_size)
                .ok_or_else(|| "ZIP 解压总量越界".to_string())?;
            if total_uncompressed > max_total {
                return Err(format!(
                    "ZIP 解压超过 {} MiB",
                    max_total / (1024 * 1024)
                ));
            }
        }
        let data_start = local_data_start_file(file, file_len, local_offset, compressed_size)?;
        entries.push(FileZipEntry {
            name,
            method,
            crc,
            compressed_size,
            uncompressed_size,
            data_start,
        });
        pos = pos
            .checked_add(46 + name_len + extra_len + comment_len)
            .ok_or_else(|| "ZIP 中央目录越界".to_string())?;
    }
    Ok(entries)
}

/// Decode one entry in bounded chunks, enforcing its declared size and CRC.
/// The callback normally writes the chunk to a staging file and updates its
/// SHA-256; ignored archive members pass a no-op callback so they are still
/// checked for corrupt data without being allocated in memory.
pub(crate) fn stream_file_entry<F>(
    file: &mut File,
    entry: &FileZipEntry,
    max_entry: usize,
    mut on_chunk: F,
) -> Result<u64, String>
where
    F: FnMut(&[u8]) -> Result<(), String>,
{
    file.seek(SeekFrom::Start(entry.data_start))
        .map_err(|e| format!("定位 ZIP 条目失败：{e}"))?;
    let mut crc = crc32fast::Hasher::new();
    let mut written = 0u64;
    let mut feed = |chunk: &[u8]| -> Result<(), String> {
        written = written
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| "ZIP 单文件解压超过上限".to_string())?;
        if written > max_entry as u64 {
            return Err("ZIP 单文件解压超过上限".into());
        }
        crc.update(chunk);
        on_chunk(chunk)
    };
    let mut buffer = [0u8; 64 * 1024];
    if entry.method == 0 {
        if entry.compressed_size != entry.uncompressed_size {
            return Err("ZIP 存储条目大小不一致".into());
        }
        let mut limited = (&mut *file).take(entry.compressed_size);
        loop {
            let read = limited
                .read(&mut buffer)
                .map_err(|e| format!("ZIP 读取失败：{e}"))?;
            if read == 0 {
                break;
            }
            feed(&buffer[..read])?;
        }
    } else {
        let limited = (&mut *file).take(entry.compressed_size);
        let mut decoder = DeflateDecoder::new(limited);
        loop {
            let read = decoder
                .read(&mut buffer)
                .map_err(|e| format!("ZIP 解压失败：{e}"))?;
            if read == 0 {
                break;
            }
            feed(&buffer[..read])?;
        }
    }
    drop(feed);
    if written != entry.uncompressed_size {
        return Err("ZIP 条目解压大小不一致".into());
    }
    if crc.finalize() != entry.crc {
        return Err(format!("ZIP 文件 CRC 校验失败：{}", entry.name));
    }
    Ok(written)
}

/// Lightweight central-directory filename probe that does not apply per-entry
/// size limits (used to distinguish a large OS update zip from an L2-only zip
/// before enforcing the L2 64 MiB single-file cap).
pub(crate) fn zip_has_root_entry(file: &mut File, target_name: &str) -> bool {
    let Ok(file_len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    if file_len < 22 {
        return false;
    }
    let tail_len = file_len.min((22 + 0xffff) as u64) as usize;
    let tail_start = file_len - tail_len as u64;
    let mut tail = vec![0u8; tail_len];
    if read_exact_at(file, tail_start, &mut tail, "ZIP 结束目录损坏").is_err() {
        return false;
    }
    let Some(eocd_rel) = find_eocd(&tail) else {
        return false;
    };
    let eocd_abs = tail_start + eocd_rel as u64;
    let eocd = &tail[eocd_rel..];
    let (Ok(disk), Ok(cd_disk), Ok(total_u16)) = (u16_at(eocd, 4), u16_at(eocd, 6), u16_at(eocd, 10)) else {
        return false;
    };
    if disk != 0 || cd_disk != 0 {
        return false;
    }
    let (Ok(cd_size), Ok(cd_offset)) = (u32_at(eocd, 12), u32_at(eocd, 16)) else {
        return false;
    };
    let cd_size = cd_size as u64;
    let cd_offset = cd_offset as u64;
    if cd_size > MAX_CENTRAL_DIRECTORY || cd_offset.saturating_add(cd_size) > eocd_abs.min(file_len) {
        return false;
    }
    let mut directory = vec![0u8; cd_size as usize];
    if read_exact_at(file, cd_offset, &mut directory, "ZIP 中央目录损坏").is_err() {
        return false;
    }
    let data = directory.as_slice();
    let mut pos = 0usize;
    for _ in 0..(total_u16 as usize) {
        if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
            return false;
        }
        let Ok(name_len) = u16_at(data, pos + 28).map(|v| v as usize) else {
            return false;
        };
        let (Ok(extra_len), Ok(comment_len)) = (u16_at(data, pos + 30), u16_at(data, pos + 32)) else {
            return false;
        };
        let name_end = pos + 46 + name_len;
        if name_end > data.len() {
            return false;
        }
        if std::str::from_utf8(&data[pos + 46..name_end]).ok() == Some(target_name) {
            return true;
        }
        pos = name_end + extra_len as usize + comment_len as usize;
    }
    false
}

pub(crate) fn digest_text_matches(expected: &str, actual: &str) -> bool {
    expected.len() == 64
        && expected.bytes().all(|b| b.is_ascii_hexdigit())
        && actual.eq_ignore_ascii_case(expected)
}

/// Validate an uploaded version archive already stored on disk and extract
/// only `System/**` plus `linkSlot/version.json` into a temporary staging
/// directory. Files are decoded and hashed one at a time in 64 KiB chunks;
/// peak memory stays independent of the 512 MiB archive size. A temporary
/// directory is committed only after every entry and manifest hash passes.
pub fn stage_file(root: &Path, archive: &Path) -> Result<Status, String> {
    let file_len = std::fs::metadata(archive)
        .map_err(|e| format!("读取升级包失败：{e}"))?
        .len();
    check_zip_len(file_len)?;
    let mut file = File::open(archive).map_err(|e| format!("打开升级包失败：{e}"))?;
    if zip_has_root_entry(&mut file, crate::os_upgrade::MANIFEST_NAME) {
        return crate::os_upgrade::stage_file(root, archive);
    }
    let entries = parse_file_entries(&mut file, file_len)?;
    let mut manifest_entry: Option<&FileZipEntry> = None;
    let mut system_entries: BTreeMap<String, &FileZipEntry> = BTreeMap::new();
    for entry in &entries {
        if entry.name == "linkSlot/version.json" || entry.name == "version.json" {
            if manifest_entry.replace(entry).is_some() {
                return Err("升级包包含重复的 version.json".into());
            }
            continue;
        }
        if entry.name.starts_with("System/") && !entry.name.ends_with('/') {
            if system_entries.insert(entry.name.clone(), entry).is_some() {
                return Err(format!("升级包包含重复文件：{}", entry.name));
            }
        }
    }
    let Some(manifest_entry) = manifest_entry else {
        return Err("升级包缺少 linkSlot/version.json，请使用 v1.0.0 或更新的版本包".into());
    };
    let mut manifest_bytes = Vec::new();
    stream_file_entry(&mut file, manifest_entry, MAX_ENTRY, |chunk| {
        manifest_bytes.extend_from_slice(chunk);
        Ok(())
    })?;
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("version.json 格式错误：{e}"))?;
    if manifest.schema != 1 || manifest.product != "linkslot" {
        return Err("version.json 不是 linkSlot 版本清单".into());
    }
    let current = crate::PROJECT_VERSION;
    let same_version = version_is_equal(&manifest.version, current);
    if !version_is_newer(&manifest.version, current) {
        if same_version && ALLOW_SAME_VERSION_REINSTALL {
            // 开发期：允许重装同版本，方便反复验证。
        } else if same_version {
            return Err(format!(
                "目标版本 {} 与当前版本相同；正式版只接受更高版本",
                manifest.version
            ));
        } else {
            return Err(format!(
                "目标版本 {} 低于当前版本 {}，已拒绝升级",
                manifest.version, current
            ));
        }
    }
    if manifest.files.is_empty() {
        return Err("version.json 没有文件清单".into());
    }
    let cur_os = slot_device::paperplane::os_release_in(&slot_device::paperplane::os_root_prefix())
        .map(|r| r.version);
    check_l2_os_compat(&manifest, cur_os.as_deref())?;
    for required in REQUIRED_FILES {
        if !system_entries.contains_key(required) {
            return Err(format!("升级包缺少必需文件：{required}"));
        }
        if !manifest.files.contains_key(required) {
            return Err(format!("version.json 未列出必需文件：{required}"));
        }
    }
    for name in system_entries.keys() {
        if !manifest.files.contains_key(name) {
            return Err(format!("version.json 未列出文件：{name}"));
        }
    }
    for name in manifest.files.keys() {
        if name.starts_with("System/") && !system_entries.contains_key(name) {
            return Err(format!("version.json 列出的文件不存在：{name}"));
        }
    }
    // Entries outside System/** are intentionally not installed, but still
    // have their CRC verified without retaining their uncompressed bytes.
    for entry in &entries {
        if entry.name.ends_with('/')
            || entry.name == "linkSlot/version.json"
            || entry.name == "version.json"
            || entry.name.starts_with("System/")
        {
            continue;
        }
        stream_file_entry(&mut file, entry, MAX_ENTRY, |_| Ok(()))?;
    }

    let dir = upgrade_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建升级目录失败：{e}"))?;
    let build = dir.join(format!(".stage-build-{}", unique_temp_tag()));
    std::fs::create_dir_all(build.join("System")).map_err(|e| format!("创建升级暂存失败：{e}"))?;
    let guard = TempStage::new(build);
    let build = &guard.path;
    let manifest_path = build.join("linkSlot/version.json");
    if let Some(parent) = manifest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建版本清单目录失败：{e}"))?;
    }
    std::fs::write(&manifest_path, &manifest_bytes)
        .map_err(|e| format!("写入版本清单失败：{e}"))?;

    let mut total = 0usize;
    for (name, entry) in &system_entries {
        let expected = manifest
            .files
            .get(name)
            .expect("manifest coverage checked above")
            .trim();
        let expected = expected.strip_prefix("sha256:").unwrap_or(expected);
        let rel = name.strip_prefix("System/").unwrap_or(name);
        let dest = build.join("System").join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建暂存目录失败：{e}"))?;
        }
        let mut out = File::create(&dest).map_err(|e| format!("创建暂存文件失败：{e}"))?;
        let mut hasher = Sha256::new();
        let written = stream_file_entry(&mut file, entry, MAX_ENTRY, |chunk| {
            out.write_all(chunk)
                .map_err(|e| format!("写入暂存文件失败：{e}"))?;
            hasher.update(chunk);
            Ok(())
        })?;
        out.flush().map_err(|e| format!("写入暂存文件失败：{e}"))?;
        let actual = format!("{:x}", hasher.finalize());
        if !digest_text_matches(expected, &actual) {
            return Err(format!("文件校验失败：{name}"));
        }
        total = total
            .checked_add(written as usize)
            .ok_or_else(|| "升级包解压总量越界".to_string())?;
        if total > MAX_UNCOMPRESSED {
            return Err(format!(
                "升级包解压超过 {} MiB 上限",
                MAX_UNCOMPRESSED / (1024 * 1024)
            ));
        }
    }
    guard.commit(&dir.join(STAGE_DIR))?;
    let status = Status {
        state: "staged".into(),
        target: manifest.version.clone(),
        files: system_entries.len(),
        bytes: total,
        build: manifest.build,
        os_min: manifest.os_min.unwrap_or_default(),
        os_max: manifest.os_max.unwrap_or_default(),
        message: if same_version {
            "已上传同版本安装包，可在掌机 M → 系统 → 维护与更新 → 安装更新 重装".into()
        } else {
            "已上传，请在掌机 M → 系统 → 维护与更新 → 安装更新 确认安装".into()
        },
        same_version,
        ..Status::default()
    };
    write_status(root, &status)?;
    Ok(status)
}

/// Test-only reference implementation of the former in-memory validator.
#[cfg(test)]
fn stage_in_memory_reference(root: &Path, bytes: &[u8]) -> Result<Status, String> {
    if bytes.len() > MAX_ZIP_BYTES {
        return Err(format!(
            "升级包超过 {} MiB 上限",
            MAX_ZIP_BYTES / (1024 * 1024)
        ));
    }
    let entries = parse_zip(bytes)?;
    let mut files = BTreeMap::<String, Vec<u8>>::new();
    let mut manifest_bytes = None;
    for entry in entries {
        if entry.name == "linkSlot/version.json" || entry.name == "version.json" {
            if manifest_bytes.replace(entry.data).is_some() {
                return Err("升级包包含重复的 version.json".into());
            }
            continue;
        }
        if entry.name == "System/" || entry.name.starts_with("System/") {
            if entry.name.ends_with('/') {
                continue;
            }
            if files.insert(entry.name.clone(), entry.data).is_some() {
                return Err(format!("升级包包含重复文件：{}", entry.name));
            }
            continue;
        }
        // A release zip also carries user-data directory skeletons, Config/
        // bootlogo and README.  They are deliberately ignored: only System/**
        // is installed and user data is never overwritten.
        continue;
    }
    let Some(manifest_bytes) = manifest_bytes else {
        return Err("升级包缺少 linkSlot/version.json，请使用 v1.0.0 或更新的版本包".into());
    };
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("version.json 格式错误：{e}"))?;
    if manifest.schema != 1 || manifest.product != "linkslot" {
        return Err("version.json 不是 linkSlot 版本清单".into());
    }
    let current = crate::PROJECT_VERSION;
    let same_version = version_is_equal(&manifest.version, current);
    if !version_is_newer(&manifest.version, current) {
        if same_version && ALLOW_SAME_VERSION_REINSTALL {
            // 开发期：允许重装同版本，方便反复验证。
        } else if same_version {
            return Err(format!(
                "目标版本 {} 与当前版本相同；正式版只接受更高版本",
                manifest.version
            ));
        } else {
            return Err(format!(
                "目标版本 {} 低于当前版本 {}，已拒绝升级",
                manifest.version, current
            ));
        }
    }
    if manifest.files.is_empty() {
        return Err("version.json 没有文件清单".into());
    }
    let cur_os = slot_device::paperplane::os_release_in(&slot_device::paperplane::os_root_prefix())
        .map(|r| r.version);
    check_l2_os_compat(&manifest, cur_os.as_deref())?;
    for required in REQUIRED_FILES {
        if !files.contains_key(required) {
            return Err(format!("升级包缺少必需文件：{required}"));
        }
        if !manifest.files.contains_key(required) {
            return Err(format!("version.json 未列出必需文件：{required}"));
        }
    }
    let mut total = 0usize;
    for (name, data) in &files {
        if !manifest.files.contains_key(name) {
            return Err(format!("version.json 未列出文件：{name}"));
        }
        total = total
            .checked_add(data.len())
            .ok_or_else(|| "升级包解压总量越界".to_string())?;
        if total > MAX_UNCOMPRESSED {
            return Err(format!(
                "升级包解压超过 {} MiB 上限",
                MAX_UNCOMPRESSED / (1024 * 1024)
            ));
        }
    }
    for (name, expected) in &manifest.files {
        // 升级只安装 System/**；清单里的其它条目（图鉴、README 等）不参与替换。
        if !name.starts_with("System/") {
            continue;
        }
        let Some(data) = files.get(name) else {
            return Err(format!("version.json 列出的文件不存在：{name}"));
        };
        let expected = expected.trim();
        let expected = expected.strip_prefix("sha256:").unwrap_or(expected);
        if !digest_eq(expected, data) {
            return Err(format!("文件校验失败：{name}"));
        }
    }

    let dir = upgrade_dir(root);
    let stage = dir.join(STAGE_DIR);
    let stage_system = stage.join("System");
    if stage.exists() {
        std::fs::remove_dir_all(&stage).map_err(|e| format!("清理旧升级暂存失败：{e}"))?;
    }
    std::fs::create_dir_all(&stage_system).map_err(|e| format!("创建升级暂存失败：{e}"))?;
    let manifest_path = stage.join("linkSlot/version.json");
    if let Some(parent) = manifest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建版本清单目录失败：{e}"))?;
    }
    std::fs::write(&manifest_path, &manifest_bytes)
        .map_err(|e| format!("写入版本清单失败：{e}"))?;
    for (name, data) in &files {
        let rel = name.strip_prefix("System/").unwrap_or(name);
        let dest = stage_system.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建暂存目录失败：{e}"))?;
        }
        std::fs::write(&dest, data).map_err(|e| format!("写入暂存文件失败：{e}"))?;
    }
    let status = Status {
        state: "staged".into(),
        target: manifest.version.clone(),
        files: files.len(),
        bytes: total,
        build: manifest.build,
        os_min: manifest.os_min.unwrap_or_default(),
        os_max: manifest.os_max.unwrap_or_default(),
        message: if same_version {
            "已上传同版本安装包，可在掌机 M → 系统 → 维护与更新 → 安装更新 重装".into()
        } else {
            "已上传，请在掌机 M → 系统 → 维护与更新 → 安装更新 确认安装".into()
        },
        same_version,
        ..Status::default()
    };
    write_status(root, &status)?;
    Ok(status)
}

pub fn apply(root: &Path) -> Result<(), String> {
    if read_status(root).kind == KIND_OS {
        return crate::os_upgrade::apply(root);
    }
    let status = staged(root)?.ok_or_else(|| "没有已上传的版本包".to_string())?;
    if !cfg!(unix) {
        return Err("当前平台不支持设备升级".into());
    }
    let dir = upgrade_dir(root);
    let stage = dir.join(STAGE_DIR);
    let script = dir.join("apply.sh");
    let helper = helper_script();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建升级目录失败：{e}"))?;
    std::fs::write(&script, helper).map_err(|e| format!("写入升级脚本失败：{e}"))?;
    let mut applying = status;
    applying.state = "applying".into();
    applying.message = "正在升级，设备即将重启".into();
    write_status(root, &applying)?;
    let target = applying.target.clone();
    let child = Command::new("/bin/sh")
        .arg(&script)
        .arg(root)
        .arg(&stage)
        .arg(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            let failed = Status {
                state: "failed".into(),
                target: target.clone(),
                message: format!("无法启动升级进程：{e}"),
                ..Status::default()
            };
            let _ = write_status(root, &failed);
            format!("无法启动升级进程：{e}")
        })?;
    // Reap in the background; the helper reboots the device on success.
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
fn digest_eq(expected: &str, data: &[u8]) -> bool {
    let actual = sha256_hex(data);
    expected.len() == 64
        && expected.bytes().all(|b| b.is_ascii_hexdigit())
        && actual.eq_ignore_ascii_case(expected)
}

#[cfg(test)]
fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

/// True when the target is already running or has been superseded by a newer
/// build. A stale `applying`/`rebooting` marker from an older target must not
/// keep the Web About page saying "do not power off" forever.
fn version_is_installed_or_older(target: &str, current: &str) -> bool {
    match (parse_version(target), parse_version(current)) {
        (Some(target), Some(current)) => target <= current,
        _ => false,
    }
}

fn version_is_newer(target: &str, current: &str) -> bool {
    let Some(target) = parse_version(target) else {
        return false;
    };
    let Some(current) = parse_version(current) else {
        return false;
    };
    target > current
}

fn version_is_equal(left: &str, right: &str) -> bool {
    fn trimmed(mut parts: Vec<u64>) -> Vec<u64> {
        while parts.last() == Some(&0) {
            parts.pop();
        }
        parts
    }
    match (parse_version(left), parse_version(right)) {
        (Some(left), Some(right)) => trimmed(left) == trimmed(right),
        _ => false,
    }
}

fn parse_version(text: &str) -> Option<Vec<u64>> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return None;
    }
    parts
        .iter()
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                None
            } else {
                part.parse().ok()
            }
        })
        .collect()
}

#[cfg(any(test, feature = "test-support"))]
pub fn parse_zip(data: &[u8]) -> Result<Vec<ZipEntry>, String> {
    parse_zip_with_limits(data, MAX_ENTRY, MAX_UNCOMPRESSED)
}

/// 解析 ZIP，两个上限都由调用方给：`max_entry` 是**单个条目解压后**的上限，
/// `max_total` 是该 ZIP **所有条目解压后之和**的上限。
///
/// 这是供扩展包和回归测试使用的整包入内存解析器，单条目上限仍严格保持
/// [`MAX_ENTRY`]（64 MiB）；扩展包入口自己按需放宽到 96 MiB。Web 系统升级
/// 已改走 [`stage_file`] 的磁盘流式解压，不走这里，因此大升级包不会借这条
/// 内存路径抬高常驻插件安装的峰值内存。
pub fn parse_zip_with_limits(
    data: &[u8],
    max_entry: usize,
    max_total: usize,
) -> Result<Vec<ZipEntry>, String> {
    if data.len() < 22 {
        return Err("不是完整的 ZIP 文件".into());
    }
    let eocd = find_eocd(data).ok_or_else(|| "找不到 ZIP 结束目录".to_string())?;
    let disk = u16_at(data, eocd + 4)?;
    let cd_disk = u16_at(data, eocd + 6)?;
    let entries_this_disk = u16_at(data, eocd + 8)? as usize;
    let total = u16_at(data, eocd + 10)? as usize;
    if disk != 0 || cd_disk != 0 || entries_this_disk != total {
        return Err("不支持分卷 ZIP".into());
    }
    if total > MAX_ENTRIES {
        return Err(format!("ZIP 条目超过 {MAX_ENTRIES} 个"));
    }
    let cd_size = u32_at(data, eocd + 12)? as usize;
    let cd_offset = u32_at(data, eocd + 16)? as usize;
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or_else(|| "ZIP 中央目录越界".to_string())?;
    if cd_end > eocd {
        return Err("ZIP 中央目录越界".into());
    }
    let mut entries = Vec::with_capacity(total);
    let mut pos = cd_offset;
    let mut total_uncompressed = 0usize;
    for _ in 0..total {
        if pos + 46 > cd_end || &data[pos..pos + 4] != b"PK\x01\x02" {
            return Err("ZIP 中央目录损坏".into());
        }
        let flags = u16_at(data, pos + 8)?;
        let method = u16_at(data, pos + 10)?;
        let crc = u32_at(data, pos + 16)?;
        let compressed_size = u32_at(data, pos + 20)? as usize;
        let uncompressed_size = u32_at(data, pos + 24)? as usize;
        let name_len = u16_at(data, pos + 28)? as usize;
        let extra_len = u16_at(data, pos + 30)? as usize;
        let comment_len = u16_at(data, pos + 32)? as usize;
        let local_offset = u32_at(data, pos + 42)? as usize;
        if flags & 1 != 0 {
            return Err("不支持加密 ZIP".into());
        }
        if method != 0 && method != 8 {
            return Err(format!("不支持的 ZIP 压缩方式 {method}"));
        }
        let name_end = pos + 46 + name_len;
        if name_end > cd_end {
            return Err("ZIP 文件名越界".into());
        }
        let raw_name = &data[pos + 46..name_end];
        let name = std::str::from_utf8(raw_name)
            .map_err(|_| "ZIP 文件名不是 UTF-8".to_string())?
            .to_string();
        validate_name(&name)?;
        let is_dir = name.ends_with('/');
        if !is_dir {
            if uncompressed_size > max_entry {
                return Err(format!(
                    "ZIP 单文件超过 {} MiB",
                    max_entry / (1024 * 1024)
                ));
            }
            total_uncompressed = total_uncompressed
                .checked_add(uncompressed_size)
                .ok_or_else(|| "ZIP 解压总量越界".to_string())?;
            if total_uncompressed > max_total {
                return Err(format!(
                    "ZIP 解压超过 {} MiB",
                    max_total / (1024 * 1024)
                ));
            }
        }
        let data_start = local_data_start(data, local_offset, compressed_size)?;
        let data_end = data_start
            .checked_add(compressed_size)
            .ok_or_else(|| "ZIP 数据越界".to_string())?;
        if data_end > data.len() {
            return Err("ZIP 数据越界".into());
        }
        let entry_data = if is_dir {
            if uncompressed_size != 0 || compressed_size != 0 {
                return Err("ZIP 目录条目包含数据".into());
            }
            Vec::new()
        } else {
            let out = if method == 0 {
                if compressed_size != uncompressed_size {
                    return Err("ZIP 存储条目大小不一致".into());
                }
                data[data_start..data_end].to_vec()
            } else {
                let mut decoder = DeflateDecoder::new(&data[data_start..data_end]);
                let mut out = Vec::new();
                decoder
                    .by_ref()
                    .take(max_entry as u64 + 1)
                    .read_to_end(&mut out)
                    .map_err(|e| format!("ZIP 解压失败：{e}"))?;
                if out.len() > max_entry {
                    return Err("ZIP 单文件解压超过上限".into());
                }
                out
            };
            if out.len() != uncompressed_size {
                return Err("ZIP 条目解压大小不一致".into());
            }
            if crc32fast::hash(&out) != crc {
                return Err(format!("ZIP 文件 CRC 校验失败：{name}"));
            }
            out
        };
        entries.push(ZipEntry {
            name,
            data: entry_data,
        });
        pos = pos
            .checked_add(46 + name_len + extra_len + comment_len)
            .ok_or_else(|| "ZIP 中央目录越界".to_string())?;
    }
    Ok(entries)
}

/// 只放宽单文件上限、总量沿用升级包上限的便捷形式。
///
/// 仅供测试构造"扩展包入口能过、升级包入口过不去"的对照（`packs_qa`）；生产
/// 代码一律显式给出两个上限，免得"总量用哪个数"变成隐含约定。
#[cfg(any(test, feature = "test-support"))]
pub fn parse_zip_with_entry_limit(
    data: &[u8],
    max_entry: usize,
) -> Result<Vec<ZipEntry>, String> {
    parse_zip_with_limits(data, max_entry, MAX_UNCOMPRESSED)
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') {
        return Err("ZIP 文件路径不安全".into());
    }
    let trimmed = name.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(format!("ZIP 文件路径不安全：{name}"));
    }
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!("ZIP 文件路径不安全：{name}"));
        }
    }
    Ok(())
}

fn find_eocd(data: &[u8]) -> Option<usize> {
    if data.len() < 22 {
        return None;
    }
    let start = data.len().saturating_sub(22 + 0xffff);
    (start..=data.len() - 22)
        .rev()
        .find(|&pos| &data[pos..pos + 4] == b"PK\x05\x06")
}

fn local_data_start(data: &[u8], offset: usize, compressed_size: usize) -> Result<usize, String> {
    let header = offset
        .checked_add(30)
        .ok_or_else(|| "ZIP 本地头越界".to_string())?;
    if header > data.len() || &data[offset..offset + 4] != b"PK\x03\x04" {
        return Err("ZIP 本地文件头损坏".into());
    }
    let name_len = u16_at(data, offset + 26)? as usize;
    let extra_len = u16_at(data, offset + 28)? as usize;
    let start = header
        .checked_add(name_len)
        .and_then(|v| v.checked_add(extra_len))
        .ok_or_else(|| "ZIP 本地头越界".to_string())?;
    if start
        .checked_add(compressed_size)
        .is_none_or(|end| end > data.len())
    {
        return Err("ZIP 数据越界".into());
    }
    Ok(start)
}

fn u16_at(data: &[u8], pos: usize) -> Result<u16, String> {
    let bytes = data
        .get(pos..pos + 2)
        .ok_or_else(|| "ZIP 读取越界".to_string())?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], pos: usize) -> Result<u32, String> {
    let bytes = data
        .get(pos..pos + 4)
        .ok_or_else(|| "ZIP 读取越界".to_string())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn helper_script() -> &'static str {
    r#"#!/bin/sh
set -u
ROOT=$1
STAGE=$2
UP=$3
SYS=$ROOT/System
BACK=$UP/backup
OLD=$BACK/System-before-upgrade
STATUS=$UP/status.json
LOG=$ROOT/linkSlot/Logs/upgrade-apply.log
TARGET=$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$STAGE/version.json" | head -n 1)
mkdir -p "$UP" "$BACK" "$ROOT/linkSlot/Logs"
log() { printf '%s %s\n' "$(date '+%F %T')" "$*" >> "$LOG" 2>/dev/null; }
status() { printf '{"state":"%s","target":"%s","message":"%s"}\n' "$1" "$TARGET" "$2" > "$STATUS"; }
fail() {
    log "FAILED: $1"
    if [ -d "$OLD" ]; then
        rm -rf "$SYS"
        cp -R "$OLD" "$SYS"
    fi
    status failed "$1"
    sync
    exit 1
}
status applying "正在备份当前系统"
rm -rf "$OLD"
if ! cp -R "$SYS" "$OLD"; then
    status failed "无法备份当前系统"
    exit 1
fi
find "$STAGE/System" -type d > "$UP/dirs.list" || fail "无法枚举升级目录"
while IFS= read -r dir; do
    rel=${dir#"$STAGE/System"}
    [ -n "$rel" ] && { mkdir -p "$SYS$rel" || fail "无法创建目录 $rel"; }
done < "$UP/dirs.list"
find "$STAGE/System" -type f > "$UP/files.list" || fail "无法枚举升级文件"
while IFS= read -r file; do
    rel=${file#"$STAGE/System"}
    dest="$SYS$rel"
    tmp="$dest.upgrade-tmp"
    mkdir -p "$(dirname "$dest")" || fail "无法创建目录 $rel"
    cp "$file" "$tmp" || fail "无法写入 $rel"
    mv -f "$tmp" "$dest" || fail "无法提交 $rel"
done < "$UP/files.list"
VER=$(/lib/ld-linux-aarch64.so.1 "$SYS/linkSlot/bin/linksave" version 2>&1 || true)
case "$VER" in
    *linksave*) ;;
    *) log "new linksave failed: $VER"; fail "新同步引擎无法运行" ;;
esac
# The version manifest is root data, not System/**, so it needs its own
# commit.  Without this copy the binary updates while version.json keeps
# reporting the version that was installed from the SD card.
mkdir -p "$ROOT/linkSlot" || fail "无法创建 linkSlot 目录"
cp "$STAGE/linkSlot/version.json" "$ROOT/linkSlot/version.json.upgrade-tmp" || fail "无法写入 linkSlot/version.json"
mv -f "$ROOT/linkSlot/version.json.upgrade-tmp" "$ROOT/linkSlot/version.json" || fail "无法提交 linkSlot/version.json"
log "installed $TARGET"
status rebooting "升级完成，正在重启"
sync
# The app performs the clean restart (stop web, unload WiFi, settle saves,
# release logs, reboot). A bare reboot from this helper can hang the shutdown
# with the WiFi/DRM drivers still up, leaving the device powered with a dark
# screen and needing a long power-key hold.
log "rebooting is the app's job"
"#
}

#[cfg(any(test, feature = "test-support"))]
pub mod tests {
    use crate::rom_id::sha256_hex;
    #[test]
    fn the_helper_runs_the_binary_from_the_new_layout() {
        let script = helper_script();
        assert!(script.contains("$SYS/linkSlot/bin/linksave"));
        assert!(!script.contains("$SYS/bin/linksave"));
    }
    use super::*;

    fn zip_store(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let offset = out.len();
            let crc = crc32fast::hash(data);
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0x0800u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0x21u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0x0800u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(offset as u32).to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let central_offset = out.len();
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&(central_offset as u32).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[cfg(test)]
    fn zip_deflate(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let offset = out.len();
            let crc = crc32fast::hash(data);
            let mut encoder =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(data).unwrap();
            let compressed = encoder.finish().unwrap();
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0x0800u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0x21u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&compressed);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0x0800u16.to_le_bytes());
            central.extend_from_slice(&8u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(offset as u32).to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let central_offset = out.len();
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&(central_offset as u32).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[cfg(test)]
    fn manifest(files: &[(&str, &[u8])]) -> String {
        manifest_version(files, "99.0.0")
    }

    fn manifest_version(files: &[(&str, &[u8])], version: &str) -> String {
        let mut map = serde_json::Map::new();
        for (name, data) in files {
            map.insert(
                name.to_string(),
                json!(format!("sha256:{}", sha256_hex(data))),
            );
        }
        serde_json::to_string(&json!({
            "schema": 1,
            "product": "linkslot",
            "version": version,
            "build": "test",
            "files": map,
        }))
        .unwrap()
    }

    fn required_files() -> Vec<(&'static str, &'static [u8])> {
        vec![
            ("System/linkSlot/bin/linkslot", b"slot".as_slice()),
            ("System/linkSlot/bin/linksave", b"link".as_slice()),
            ("System/linkSlot/bin/linksave_ext", b"ext".as_slice()),
            ("System/linkSlot/shell/launch.sh", b"#!/bin/sh\n".as_slice()),
            ("System/linkSlot/shell/linkslot.sh", b"#!/bin/sh\n".as_slice()),
        ]
    }

    /// A small valid higher-version release archive for Web/socket tests.
    pub fn valid_package(version: &str) -> Vec<u8> {
        let files = required_files();
        let manifest = manifest_version(&files, version);
        let mut entries = files;
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        zip_store(&entries)
    }

    #[test]
    fn the_apply_helper_commits_the_version_manifest() {
        let script = helper_script();
        assert!(script.contains("$STAGE/linkSlot/version.json"));
        assert!(script.contains("$ROOT/linkSlot/version.json.upgrade-tmp"));
        assert!(script.contains("mv -f \"$ROOT/linkSlot/version.json.upgrade-tmp\" \"$ROOT/linkSlot/version.json\""));
    }

    #[test]
    fn version_comparison_is_numeric() {
        assert!(version_is_newer("0.0.36", "0.0.35"));
        assert!(version_is_newer("0.1.0", "0.0.99"));
        assert!(!version_is_newer("0.0.35", "0.0.35"));
        assert!(!version_is_newer("0.0.9", "0.0.10"));
        assert!(!version_is_newer("bad", "0.0.35"));
        assert!(version_is_equal("1.0.0", "1.0"));
        assert!(version_is_equal("1.0.0", "1.0.0"));
        assert!(!version_is_equal("1.0.0", "1.0.1"));
        assert!(!version_is_equal("1.0.0", "bad"));
    }

    #[test]
    fn a_reboot_marker_from_an_older_target_is_cleared() {
        let root = tempfile::tempdir().unwrap();
        let status = Status {
            state: "rebooting".into(),
            target: "0.0.1".into(),
            ..Status::default()
        };
        write_status(root.path(), &status).unwrap();
        let value = status_value(root.path());
        assert_eq!(value["state"], "idle", "stale marker stayed: {value}");
    }

    #[test]
    fn a_reboot_marker_for_a_newer_target_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let status = Status {
            state: "rebooting".into(),
            target: "99.0.0".into(),
            ..Status::default()
        };
        write_status(root.path(), &status).unwrap();
        let value = status_value(root.path());
        assert_eq!(value["state"], "rebooting", "pending target was cleared: {value}");
    }

    #[test]
    fn stages_a_valid_package_and_rejects_traversal() {
        let root = tempfile::tempdir().unwrap();
        let files = [
            ("System/linkSlot/bin/linkslot", b"slot".as_slice()),
            ("System/linkSlot/bin/linksave", b"link".as_slice()),
            ("System/linkSlot/bin/linksave_ext", b"ext".as_slice()),
            ("System/linkSlot/shell/launch.sh", b"#!/bin/sh\n".as_slice()),
            ("System/linkSlot/shell/linkslot.sh", b"#!/bin/sh\n".as_slice()),
            ("System/version.json", b"{}\n".as_slice()),
        ];
        let manifest = manifest(&files);
        let mut entries = files.to_vec();
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        let zip = zip_store(&entries);
        let status = stage(root.path(), &zip).unwrap();
        assert_eq!(status.state, "staged");
        assert_eq!(status.target, "99.0.0");
        assert!(upgrade_dir(root.path()).join("stage/System/linkSlot/bin/linkslot").is_file());

        let bad = zip_store(&[("../evil", b"x".as_slice())]);
        assert!(stage(root.path(), &bad).is_err());
    }

    #[test]
    fn same_version_reinstall_follows_the_development_switch() {
        let root = tempfile::tempdir().unwrap();
        let files = required_files();
        let manifest = manifest_version(&files, crate::PROJECT_VERSION);
        let mut entries = files;
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        let staged = stage(root.path(), &zip_store(&entries));
        if ALLOW_SAME_VERSION_REINSTALL {
            let status = staged.expect("开发期应允许重装同版本");
            assert_eq!(status.target, crate::PROJECT_VERSION);
            assert!(status.same_version);
        } else {
            assert!(staged.is_err(), "正式版应拒绝同版本");
        }
    }

    #[test]
    fn a_lower_version_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let files = required_files();
        let manifest = manifest_version(&files, "0.0.1");
        let mut entries = files;
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        let error = stage(root.path(), &zip_store(&entries)).unwrap_err();
        assert!(error.contains("低于"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_old_version_and_missing_manifest() {
        let root = tempfile::tempdir().unwrap();
        let zip = zip_store(&[("System/linkSlot/bin/linkslot", b"slot")]);
        assert!(stage(root.path(), &zip).is_err());
        let mut entries = vec![("System/linkSlot/bin/linkslot", b"slot".as_slice())];
        let manifest = manifest(&[("System/linkSlot/bin/linkslot", b"slot")]);
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        // Missing required files are rejected even if hashes are right.
        assert!(stage(root.path(), &zip_store(&entries)).is_err());
    }

    #[test]
    fn the_1gib_zip_ceiling_is_shared_with_http_spool_while_l2_uncompressed_stays_512mib() {
        assert_eq!(MAX_ZIP_BYTES, 1024 * 1024 * 1024);
        assert_eq!(MAX_UNCOMPRESSED, 512 * 1024 * 1024);
        assert_eq!(MAX_ZIP_BYTES, crate::limits::MAX_SPOOL_BYTES);
        assert!(crate::limits::MAX_BODY_BYTES < MAX_ZIP_BYTES);
        assert!(check_zip_len(MAX_ZIP_BYTES as u64).is_ok());
        let error = check_zip_len(MAX_ZIP_BYTES as u64 + 1).unwrap_err();
        assert!(error.contains("1024 MiB"), "{error}");

        // A sparse oversized file is rejected from metadata alone; stage_file
        // never reads or allocates the advertised 1024 MiB + 1 bytes.
        let card = tempfile::tempdir().unwrap();
        let archive = card.path().join("too-large.zip");
        let file = File::create(&archive).unwrap();
        file.set_len(MAX_ZIP_BYTES as u64 + 1).unwrap();
        drop(file);
        let error = stage_file(card.path(), &archive).unwrap_err();
        assert!(error.contains("1024 MiB"), "{error}");
        assert!(!upgrade_dir(card.path()).join("stage").exists());
    }

    #[test]
    fn disk_streaming_stage_matches_the_former_in_memory_reference() {
        let files = required_files();
        let manifest = manifest(&files);
        let mut entries = files.clone();
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        // Non-installed release members are ignored but still CRC-validated.
        entries.push(("README.txt", b"release notes".as_slice()));
        let package = zip_store(&entries);
        let old_card = tempfile::tempdir().unwrap();
        let new_card = tempfile::tempdir().unwrap();
        let expected = stage_in_memory_reference(old_card.path(), &package).unwrap();
        let actual = stage(new_card.path(), &package).unwrap();
        assert_eq!(actual.state, expected.state);
        assert_eq!(actual.target, expected.target);
        assert_eq!(actual.files, expected.files);
        assert_eq!(actual.bytes, expected.bytes);
        assert_eq!(actual.build, expected.build);
        assert_eq!(actual.message, expected.message);
        assert_eq!(actual.same_version, expected.same_version);
        for (name, data) in &files {
            let rel = name.strip_prefix("System/").unwrap();
            let staged = upgrade_dir(new_card.path()).join("stage/System").join(rel);
            assert_eq!(std::fs::read(staged).unwrap(), *data);
        }
    }

    #[test]
    fn a_bad_new_archive_never_destroys_the_previous_valid_stage() {
        let root = tempfile::tempdir().unwrap();
        let valid = required_files();
        let manifest = manifest_version(&valid, "99.0.0");
        let mut entries = valid.clone();
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        let status = stage(root.path(), &zip_store(&entries)).unwrap();
        assert_eq!(status.target, "99.0.0");
        let installed = upgrade_dir(root.path()).join("stage/System/linkSlot/bin/linkslot");
        assert_eq!(std::fs::read(&installed).unwrap(), b"slot");

        // Same names and shape, but one payload does not match its manifest.
        let mut tampered = entries.clone();
        tampered[0] = ("System/linkSlot/bin/linkslot", b"evil");
        let error = stage(root.path(), &zip_store(&tampered)).unwrap_err();
        assert!(error.contains("文件校验失败"), "{error}");
        assert_eq!(
            std::fs::read(&installed).unwrap(),
            b"slot",
            "a rejected upload must leave the previous valid staging tree intact"
        );
        assert_eq!(status_value(root.path())["target"], "99.0.0");

        // No hidden upload/build temporary files survive success or failure.
        let leftovers: Vec<String> = std::fs::read_dir(upgrade_dir(root.path()))
            .unwrap()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .filter(|name| name.starts_with(".memory-upload") || name.starts_with(".stage-build"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary entries left: {leftovers:?}"
        );
    }

    #[test]
    fn streaming_stage_accepts_deflated_members_above_the_old_128_mib_total() {
        // Three highly compressible 44 MiB System members: the ZIP itself is
        // tiny, but the decompressed payload is 132 MiB, beyond the old total
        // ceiling. Only the streaming path can accept this without holding
        // either the archive or the expanded members in memory all at once.
        let root = tempfile::tempdir().unwrap();
        let big = vec![0u8; 44 * 1024 * 1024];
        let mut files = required_files();
        files.push(("System/lib/data-a.bin", big.as_slice()));
        files.push(("System/lib/data-b.bin", big.as_slice()));
        files.push(("System/lib/data-c.bin", big.as_slice()));
        let manifest = manifest(&files);
        let mut entries = files.clone();
        entries.push(("linkSlot/version.json", manifest.as_bytes()));
        let package = zip_deflate(&entries);
        assert!(
            package.len() < 4 * 1024 * 1024,
            "the deflated fixture should be small, got {} bytes",
            package.len()
        );
        let status = stage(root.path(), &package).unwrap();
        assert_eq!(status.state, "staged");
        assert_eq!(status.files, files.len());
        assert!(status.bytes > 128 * 1024 * 1024);
        let staged = upgrade_dir(root.path()).join("stage/System/lib/data-a.bin");
        assert_eq!(std::fs::metadata(staged).unwrap().len(), big.len() as u64);
    }

    #[test]
    fn startup_cleanup_removes_orphaned_hidden_work_but_keeps_real_stage() {
        let root = tempfile::tempdir().unwrap();
        let dir = upgrade_dir(root.path());
        std::fs::create_dir_all(dir.join("stage/System")).unwrap();
        std::fs::create_dir_all(dir.join(".stage-build-dead")).unwrap();
        std::fs::write(dir.join(".stage-build-dead/partial"), b"x").unwrap();
        std::fs::write(dir.join(".upgrade-upload-dead.part"), b"partial upload").unwrap();
        std::fs::write(dir.join(".memory-upload-dead.part"), b"partial").unwrap();
        std::fs::write(dir.join("status.json"), b"{}").unwrap();
        std::fs::write(dir.join("stage/System/keep"), b"staged").unwrap();

        cleanup_stale_temps(root.path());
        assert!(dir.join("stage/System/keep").is_file());
        assert!(dir.join("status.json").is_file());
        assert!(!dir.join(".stage-build-dead").exists());
        assert!(!dir.join(".upgrade-upload-dead.part").exists());
        assert!(!dir.join(".memory-upload-dead.part").exists());
    }
}
