//! Full linkSlot OS (L1 rootfs + L2 card payload) update orchestration.
//!
//! Flow:
//!   Web uploads a `linkslotOS-<device>-<version>-update.zip` to `/api/upgrade`
//!   -> `upgrade::stage_file` detects `linkslot-os-update.json` at the zip root
//!      and delegates to [`stage_file`], which streams L1 `.update` and L2 files
//!      into a temporary `os-stage` tree, verifies every hash and compatibility
//!      rule, and only then swaps `os-stage` atomically (a failed upload never
//!      clobbers a previously staged package). Nothing on `System/` is modified
//!      during upload.
//!   Handheld confirms with a physical button -> [`apply`] spawns `os_apply.sh`
//!      which installs L2 (atomic directory swap + backup in `backup-os/`) and
//!      then runs `ppupdate install` on the idle A/B system slot (writing
//!      progress to `status.json`), and finally sets `state = "rebooting"`.
//!   Clean reboot is performed by the running frontend (`paperplane_request`),
//!   never by `os_apply.sh`. On next boot, `boot.sh` promotes a healthy trial
//!   slot to `good`; [`reconcile`] checks `/etc/paperplane-release` `VERSION`
//!   (NOT the L2 `PROJECT_VERSION`, which was already overwritten on GAMES!)
//!   to mark `done` or to restore L2 from `backup-os` and mark `rolled_back`.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::upgrade::{
    digest_text_matches, parse_file_entries_limited, stream_file_entry, unique_temp_tag,
    upgrade_dir, write_status, FileZipEntry, Status, KIND_OS, MAX_ZIP_BYTES, REQUIRED_FILES,
};
use slot_device::paperplane::{
    is_linkslot_os_in, os_release_in, version_cmp, version_sequence,
};

pub const MANIFEST_NAME: &str = "linkslot-os-update.json";
pub const PRODUCT: &str = "linkslot-os-update";
pub const OS_STAGE_DIR: &str = "os-stage";
pub const BACKUP_DIR: &str = "backup-os";
pub const OS_SCRIPT_NAME: &str = "os_apply.sh";
pub const OS_ENV_NAME: &str = "os_apply.env";
pub const OS_BOOT_ID_NAME: &str = "os_apply.bootid";
pub const OS_LOG_NAME: &str = "os_apply.log";
const APPLY_LOCK_NAME: &str = "apply.lock";
const RECONCILE_LOCK_NAME: &str = "reconcile.lock";

pub const OS_MAX_ENTRIES: usize = 2048;
pub const OS_MAX_UNCOMPRESSED: u64 = 1536 * 1024 * 1024;
pub const OS_MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;
pub const OS_MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_OS_MANIFEST_BYTES: usize = 1024 * 1024;
const MAX_APP_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
const OS_MIN_FREE_BASE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct L1Info {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct L2Info {
    pub dir: String,
    pub manifest_sha256: String,
    pub files_count: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OsUpdateManifest {
    pub schema: u32,
    pub product: String,
    pub version: String,
    pub sequence: u64,
    pub device: String,
    pub chip: String,
    pub l1: L1Info,
    pub l2: L2Info,
    /// Minimum rootfs OS version that can OTA directly to this package.
    #[serde(default)]
    pub min_baseline: String,
    /// Optional outer `os_min` fallback when L2 `version.json` omits `os_min`.
    #[serde(default)]
    pub os_min: Option<String>,
}

impl OsUpdateManifest {
    pub fn effective_min_baseline(&self) -> &str {
        if self.min_baseline.trim().is_empty() {
            "1.5.2"
        } else {
            self.min_baseline.trim()
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct AppVersionManifest {
    pub schema: u32,
    pub product: String,
    pub version: String,
    #[serde(default)]
    pub build: String,
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub os_min: Option<String>,
    #[serde(default)]
    pub os_max: Option<String>,
}

fn sha256_bytes(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("读取文件失败 {}：{e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件失败 {}：{e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn expected_digest(raw: &str) -> &str {
    let s = raw.trim();
    s.strip_prefix("sha256:").unwrap_or(s).trim()
}

/// Strict relative path guard (no leading `/`, `\`, `..`, drive letters, NULs).
pub fn safe_rel_path(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(|c| c.is_control())
    {
        return Err(format!("非法包内路径：{name}"));
    }
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!("非法包内路径：{name}"));
        }
    }
    Ok(())
}

fn l1_filename(device: &str, version: &str) -> String {
    format!("paperplane-{device}-{version}.update")
}

fn is_hex_len(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Lightweight sanity check of a staged `.update` header (signature bytes and
/// Ed25519 validity are fully verified by `ppupdate` itself before it writes
/// any sector, so this check only catches obvious upload mismatches early).
pub fn check_ppupdate_header(
    head: &[u8],
    expected_version: &str,
    expected_sequence: u64,
    expected_device: &str,
    expected_chip: &str,
) -> Result<(), String> {
    let end = head
        .windows(2)
        .position(|w| w == b"\n\n")
        .ok_or_else(|| "系统更新文件头部不完整".to_string())?;
    let text = std::str::from_utf8(&head[..end])
        .map_err(|_| "系统更新文件头部编码错误".to_string())?;
    let mut lines = text.lines();
    if lines.next() != Some("PPUPDATE 1") {
        return Err("系统更新文件不是 PPUPDATE 1 格式".into());
    }
    let mut fields = BTreeMap::<&str, &str>::new();
    let mut sig: Option<&str> = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("sig=") {
            sig = Some(rest);
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| "系统更新文件头部字段损坏".to_string())?;
        fields.insert(k, v);
    }
    if fields.get("format").copied() != Some("1")
        || fields.get("compression").copied() != Some("zstd")
    {
        return Err("系统更新文件压缩格式不受支持".into());
    }
    if fields.get("version").copied() != Some(expected_version)
        || fields.get("sequence").and_then(|s| s.parse::<u64>().ok()) != Some(expected_sequence)
    {
        return Err(format!(
            "系统更新文件版本与外层清单不一致（期望 {expected_version}）"
        ));
    }
    let devices_ok = fields
        .get("devices")
        .map(|d| d.split(',').any(|part| part == expected_device))
        .unwrap_or(false);
    if !devices_ok {
        return Err(format!("系统更新文件不适用于当前机型 {expected_device}"));
    }
    if fields.get("chip").copied() != Some(expected_chip) {
        return Err(format!("系统更新文件芯片型号不符（期望 {expected_chip}）"));
    }
    for key in ["payload_sha256", "system_sha256"] {
        if !fields.get(key).is_some_and(|v| is_hex_len(v, 64)) {
            return Err(format!("系统更新文件 {key} 无效"));
        }
    }
    if !fields.get("build_id").is_some_and(|v| !v.is_empty()) {
        return Err("系统更新文件缺少 build_id".into());
    }
    let sig = sig.ok_or_else(|| "系统更新文件未签名".to_string())?;
    let mut sig_parts = sig.split_whitespace();
    let pub_hex = sig_parts.next().unwrap_or("");
    let sig_hex = sig_parts.next().unwrap_or("");
    if sig_parts.next().is_some() || !is_hex_len(pub_hex, 64) || !is_hex_len(sig_hex, 128) {
        return Err("系统更新文件签名格式无效".into());
    }
    Ok(())
}

fn read_ppupdate_header_file(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|e| format!("读取系统更新文件失败：{e}"))?;
    let mut buf = vec![0u8; 4096];
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = file
            .read(&mut buf[filled..])
            .map_err(|e| format!("读取系统更新文件头失败：{e}"))?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    buf.truncate(filled);
    Ok(buf)
}

/// Compare `os_min` against the currently running rootfs OS VERSION.
pub fn compat_error_in(status: &Status, rootfs: &Path) -> Option<String> {
    if !is_linkslot_os_in(rootfs) {
        return Some("当前设备尚未刷入带自签基线的 linkSlot OS 完整镜像，请先刷入完整镜像后再使用系统更新".into());
    }
    let Some(cur) = os_release_in(rootfs) else {
        return Some("无法读取当前系统版本（/etc/paperplane-release 异常），已停止升级".into());
    };
    if status.target_os_sequence <= cur.sequence {
        return Some(format!(
            "升级包系统版本 {} 不高于当前系统版本 {}，不支持同版本或降级升级",
            status.target, cur.version
        ));
    }
    if !status.os_min.trim().is_empty() {
        match version_cmp(status.os_min.trim(), &cur.version) {
            Some(std::cmp::Ordering::Greater) => {
                return Some(format!(
                    "此升级包要求系统不低于 {}（当前 {}），不支持直接跨级升级，请改用完整镜像刷机或先升到中间版本",
                    status.os_min, cur.version
                ));
            }
            None => {
                return Some(format!("升级包要求的最低系统版本 {} 格式无效", status.os_min));
            }
            _ => {}
        }
    }
    if !status.os_max.trim().is_empty() {
        match version_cmp(status.os_max.trim(), &cur.version) {
            Some(std::cmp::Ordering::Less) => {
                return Some(format!(
                    "此升级包最高支持系统版本 {}（当前 {}），请使用完整镜像刷机",
                    status.os_max, cur.version
                ));
            }
            None => {
                return Some(format!("升级包要求的最高系统版本 {} 格式无效", status.os_max));
            }
            _ => {}
        }
    }
    None
}

pub fn compat_error(status: &Status) -> Option<String> {
    compat_error_in(status, &slot_device::paperplane::os_root_prefix())
}

pub fn os_stage_dir(root: &Path) -> PathBuf {
    upgrade_dir(root).join(OS_STAGE_DIR)
}

pub fn stage_file(root: &Path, archive: &Path) -> Result<Status, String> {
    stage_file_in(
        root,
        archive,
        &slot_device::paperplane::os_root_prefix(),
        &|| {
            let cur = crate::upgrade::read_status(root);
            if cur.state == "applying" || cur.state == "rebooting" {
                Err("设备正在安装更新，请重启完成后再上传新包".to_string())
            } else {
                Ok(())
            }
        },
    )
}

pub fn stage_file_in<F>(
    root: &Path,
    archive: &Path,
    rootfs: &Path,
    check_busy: &F,
) -> Result<Status, String>
where
    F: Fn() -> Result<(), String>,
{
    if !is_linkslot_os_in(rootfs) {
        return Err("当前设备尚未刷入 linkSlot OS 1.5.2 或更新的自签基线完整镜像，无法使用系统升级包".into());
    }
    let cur_os = os_release_in(rootfs)
        .ok_or_else(|| "无法读取当前系统版本（/etc/paperplane-release 异常）".to_string())?;
    check_busy()?;

    let file_len = fs::metadata(archive)
        .map_err(|e| format!("读取升级包失败：{e}"))?
        .len();
    if file_len > MAX_ZIP_BYTES as u64 {
        return Err(format!(
            "升级包超过 {} MiB 上限",
            MAX_ZIP_BYTES / (1024 * 1024)
        ));
    }
    let mut file = File::open(archive).map_err(|e| format!("打开升级包失败：{e}"))?;
    let entries = parse_file_entries_limited(
        &mut file,
        file_len,
        OS_MAX_ENTRIES,
        OS_MAX_UPDATE_BYTES,
        OS_MAX_UNCOMPRESSED,
    )?;

    let mut manifest_entry: Option<&FileZipEntry> = None;
    let mut by_name = BTreeMap::<&str, &FileZipEntry>::new();
    for entry in &entries {
        safe_rel_path(&entry.name)?;
        if by_name.insert(entry.name.as_str(), entry).is_some() {
            return Err(format!("升级包包含重复文件：{}", entry.name));
        }
        if entry.name == MANIFEST_NAME && !entry.name.ends_with('/') {
            manifest_entry = Some(entry);
        }
    }
    let Some(manifest_entry) = manifest_entry else {
        return Err("升级包缺少 linkslot-os-update.json，不是完整的系统升级包".into());
    };
    if manifest_entry.uncompressed_size > MAX_OS_MANIFEST_BYTES as u64 {
        return Err("升级包清单文件过大".into());
    }
    let mut manifest_bytes = Vec::new();
    stream_file_entry(&mut file, manifest_entry, MAX_OS_MANIFEST_BYTES, |chunk| {
        manifest_bytes.extend_from_slice(chunk);
        Ok(())
    })?;
    let manifest: OsUpdateManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|e| format!("系统升级清单格式错误：{e}"))?;
    if manifest.schema != 1 || manifest.product != PRODUCT {
        return Err("系统升级清单 schema 或 product 不匹配".into());
    }
    if version_sequence(&manifest.version) != Some(manifest.sequence) {
        return Err(format!(
            "升级包版本 {} 与序号 {} 不一致",
            manifest.version, manifest.sequence
        ));
    }
    if manifest.sequence <= cur_os.sequence {
        return Err(format!(
            "升级包系统版本 {} 不高于当前系统版本 {}，不支持同版本或降级升级",
            manifest.version, cur_os.version
        ));
    }
    if manifest.device != cur_os.device || manifest.device != "rg34xx" {
        return Err(format!(
            "升级包机型 {} 与当前机型 {} 不匹配",
            manifest.device, cur_os.device
        ));
    }
    if manifest.chip != cur_os.chip || manifest.chip != "h700" {
        return Err(format!(
            "升级包芯片 {} 与当前芯片 {} 不匹配",
            manifest.chip, cur_os.chip
        ));
    }
    safe_rel_path(&manifest.l1.path)?;
    if !manifest.l1.path.starts_with("system/") || !manifest.l1.path.ends_with(".update") {
        return Err(format!("系统更新路径不合法：{}", manifest.l1.path));
    }
    if manifest.l1.bytes == 0 || manifest.l1.bytes > OS_MAX_UPDATE_BYTES {
        return Err(format!("系统更新文件大小超出允许范围：{} 字节", manifest.l1.bytes));
    }
    if !is_hex_len(&manifest.l1.sha256, 64) || !is_hex_len(&manifest.l2.manifest_sha256, 64) {
        return Err("升级包清单中的 SHA-256 格式无效".into());
    }
    if manifest.l2.dir != "app" {
        return Err("升级包 L2 目录声明无效（应为 app）".into());
    }
    let min_baseline = manifest.effective_min_baseline().to_string();
    if version_sequence(&min_baseline).is_none() {
        return Err(format!("升级包最低可升级基线 min_baseline={min_baseline} 无效"));
    }
    if version_cmp(&min_baseline, &cur_os.version) == Some(std::cmp::Ordering::Greater) {
        return Err(format!(
            "当前系统版本 {} 过低，此升级包要求当前系统不低于 {min_baseline}，请先升级至中间版本或刷完整镜像",
            cur_os.version
        ));
    }

    let l1_entry = by_name
        .get(manifest.l1.path.as_str())
        .copied()
        .ok_or_else(|| format!("升级包缺少系统更新文件：{}", manifest.l1.path))?;
    if l1_entry.uncompressed_size != manifest.l1.bytes || l1_entry.name.ends_with('/') {
        return Err("系统更新文件大小与清单不一致".into());
    }
    let app_manifest_name = "app/linkSlot/version.json";
    let app_manifest_entry = by_name
        .get(app_manifest_name)
        .copied()
        .ok_or_else(|| "升级包缺少 L2 清单 app/linkSlot/version.json".to_string())?;
    if app_manifest_entry.uncompressed_size > MAX_APP_MANIFEST_BYTES as u64 {
        return Err("L2 version.json 过大".into());
    }
    let mut app_manifest_bytes = Vec::new();
    stream_file_entry(
        &mut file,
        app_manifest_entry,
        MAX_APP_MANIFEST_BYTES,
        |chunk| {
            app_manifest_bytes.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    if sha256_bytes(&app_manifest_bytes) != manifest.l2.manifest_sha256.to_ascii_lowercase() {
        return Err("L2 version.json 哈希与外层清单不一致".into());
    }
    let app_manifest: AppVersionManifest = serde_json::from_slice(&app_manifest_bytes)
        .map_err(|e| format!("L2 version.json 格式错误：{e}"))?;
    if app_manifest.schema != 1 || app_manifest.product != "linkslot" {
        return Err("L2 version.json 不是 linkSlot 版本清单".into());
    }
    if app_manifest.version != manifest.version {
        return Err(format!(
            "L2 版本 {} 与系统升级版本 {} 不一致（双包必须同源）",
            app_manifest.version, manifest.version
        ));
    }
    // app.os_min: the minimum OS version the new L2 app can safely run on
    // (defaults to min_baseline, never above the package's own OS version).
    // If cur OS < app.os_min the package may still be staged so the user sees
    // the exact incompatibility reason, but compat_error/apply refuse to run.
    let app_os_min = app_manifest
        .os_min
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            manifest.os_min.as_deref().map(str::trim).filter(|s| !s.is_empty())
        })
        .unwrap_or(&min_baseline);
    if version_sequence(app_os_min).is_none()
        || version_cmp(app_os_min, &manifest.version) == Some(std::cmp::Ordering::Greater)
    {
        return Err(format!(
            "L2 version.json 的最低兼容系统 os_min={app_os_min} 无效或高于升级包自身版本 {}",
            manifest.version
        ));
    }
    let app_os_max = app_manifest
        .os_max
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    if !app_os_max.is_empty()
        && (version_sequence(app_os_max).is_none()
            || version_cmp(app_os_max, &manifest.version) == Some(std::cmp::Ordering::Greater))
    {
        return Err(format!(
            "L2 version.json 的最高兼容系统 os_max={app_os_max} 无效或高于升级包自身版本 {}",
            manifest.version
        ));
    }
    let effective_os_min = if version_cmp(app_os_min, &min_baseline)
        == Some(std::cmp::Ordering::Greater)
    {
        app_os_min.to_string()
    } else {
        min_baseline.clone()
    };

    let mut system_entries = BTreeMap::<String, &FileZipEntry>::new();
    for (name, entry) in &by_name {
        if entry.name.ends_with('/') {
            continue;
        }
        if let Some(rel) = name.strip_prefix("app/System/") {
            safe_rel_path(rel)?;
            if system_entries.insert(name.to_string(), *entry).is_some() {
                return Err(format!("升级包包含重复文件：{name}"));
            }
        }
    }
    if system_entries.is_empty() || app_manifest.files.is_empty() {
        return Err("L2 文件清单为空".into());
    }
    for required in REQUIRED_FILES {
        let full = format!("app/{required}");
        if !system_entries.contains_key(&full) || !app_manifest.files.contains_key(required) {
            return Err(format!("升级包缺少必需前端文件：{required}"));
        }
    }
    for (name, entry) in &system_entries {
        let rel = name.strip_prefix("app/").unwrap_or(name);
        let expected = app_manifest
            .files
            .get(rel)
            .ok_or_else(|| format!("version.json 未列出文件：{rel}"))?;
        if !is_hex_len(expected_digest(expected), 64) {
            return Err(format!("version.json 中 {rel} 的 SHA-256 无效"));
        }
        if entry.uncompressed_size > OS_MAX_FILE_BYTES as u64 {
            return Err(format!("L2 单文件超过 {} MiB 限制：{rel}", OS_MAX_FILE_BYTES / (1024 * 1024)));
        }
    }
    for key in app_manifest.files.keys() {
        if key.starts_with("System/") {
            let full = format!("app/{key}");
            if !system_entries.contains_key(&full) {
                return Err(format!("version.json 列出的文件不存在：{key}"));
            }
        }
    }

    // Stream into a fresh sibling build directory on the same filesystem.
    let dir = upgrade_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建升级目录失败：{e}"))?;
    let build = dir.join(format!(".os-stage-build-{}", unique_temp_tag()));
    fs::create_dir_all(&build).map_err(|e| format!("创建系统升级暂存目录失败：{e}"))?;
    let cleanup_guard = TempDirGuard::new(build.clone());
    fs::write(build.join(MANIFEST_NAME), &manifest_bytes)
        .map_err(|e| format!("写入系统升级清单失败：{e}"))?;

    // 1. Stream L1 .update to disk (never held in memory).
    let l1_dest = build.join(&manifest.l1.path);
    if let Some(parent) = l1_dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建系统更新目录失败：{e}"))?;
    }
    let mut l1_out =
        File::create(&l1_dest).map_err(|e| format!("写入系统更新文件失败：{e}"))?;
    let mut l1_hasher = Sha256::new();
    let l1_written = stream_file_entry(&mut file, l1_entry, OS_MAX_UPDATE_BYTES as usize, |chunk| {
        l1_out
            .write_all(chunk)
            .map_err(|e| format!("写入系统更新文件失败：{e}"))?;
        l1_hasher.update(chunk);
        Ok(())
    })?;
    l1_out
        .flush()
        .and_then(|_| l1_out.sync_all())
        .map_err(|e| format!("刷新系统更新文件失败：{e}"))?;
    drop(l1_out);
    if l1_written != manifest.l1.bytes
        || !digest_text_matches(&manifest.l1.sha256, &format!("{:x}", l1_hasher.finalize()))
    {
        return Err("系统更新文件 .update 的 SHA-256 校验失败".into());
    }
    let head = read_ppupdate_header_file(&l1_dest)?;
    check_ppupdate_header(
        &head,
        &manifest.version,
        manifest.sequence,
        &manifest.device,
        &manifest.chip,
    )?;

    // 2. Write L2 version.json and stream app/System/** files, then verify all hashes.
    let vj_dest = build.join("app/linkSlot/version.json");
    fs::create_dir_all(vj_dest.parent().unwrap())
        .map_err(|e| format!("创建版本清单目录失败：{e}"))?;
    fs::write(&vj_dest, &app_manifest_bytes)
        .map_err(|e| format!("写入 L2 version.json 失败：{e}"))?;
    for (name, entry) in &system_entries {
        let dest = build.join(name);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建 L2 暂存目录失败：{e}"))?;
        }
        let mut out = File::create(&dest).map_err(|e| format!("创建 L2 暂存文件失败：{e}"))?;
        let written = stream_file_entry(&mut file, entry, OS_MAX_FILE_BYTES, |chunk| {
            out.write_all(chunk)
                .map_err(|e| format!("写入 L2 暂存文件失败：{e}"))
        })?;
        out.flush().map_err(|e| format!("刷新 L2 文件失败：{e}"))?;
        if written != entry.uncompressed_size {
            return Err(format!("文件大小不一致：{name}"));
        }
    }

    // 3. Stream any other entries to /dev/null so CRC corruption anywhere in
    //    the zip is caught too.
    for entry in &entries {
        if entry.name.ends_with('/')
            || entry.name == MANIFEST_NAME
            || entry.name == manifest.l1.path
            || entry.name == app_manifest_name
            || entry.name.starts_with("app/System/")
        {
            continue;
        }
        stream_file_entry(&mut file, entry, OS_MAX_FILE_BYTES, |_| Ok(()))?;
    }

    // Shared on-disk verifier (also run by apply() before touching System/).
    verify_staged_payload(&build, &manifest, &app_manifest)?;

    // Atomically swap into os-stage (keep old os-stage alive until the very end).
    let stage = os_stage_dir(root);
    let old_dir = dir.join(format!(".os-stage-old-{}", unique_temp_tag()));
    let had_old = stage.exists();
    if had_old {
        fs::rename(&stage, &old_dir).map_err(|e| format!("轮换旧系统暂存目录失败：{e}"))?;
    }
    if let Err(e) = fs::rename(&build, &stage) {
        if had_old {
            let _ = fs::rename(&old_dir, &stage);
        }
        return Err(format!("提交系统升级暂存失败：{e}"));
    }
    let _ = cleanup_guard.disarm_and_keep();
    if had_old {
        let _ = fs::remove_dir_all(&old_dir);
    }

    check_busy()?;
    let status = Status {
        state: "staged".into(),
        kind: KIND_OS.into(),
        target: manifest.version.clone(),
        files: manifest.l2.files_count,
        bytes: manifest.l2.bytes.min(usize::MAX as u64) as usize,
        build: app_manifest.build,
        message: format!(
            "已上传完整系统更新 {}（含系统底层与前端，约 {} 个前端文件），请到掌机「M → 系统 → 维护与更新 → 安装更新」确认安装",
            manifest.version, manifest.l2.files_count
        ),
        same_version: false,
        stage_step: String::new(),
        progress: 0,
        from_os_version: cur_os.version,
        target_os_sequence: manifest.sequence,
        os_min: effective_os_min,
        os_max: app_os_max.to_string(),
        notice_pending: false,
        l1_path: manifest.l1.path,
    };
    write_status(root, &status)?;
    Ok(status)
}

fn verify_staged_payload(
    stage_root: &Path,
    manifest: &OsUpdateManifest,
    app_manifest: &AppVersionManifest,
) -> Result<(), String> {
    let l1_path = stage_root.join(&manifest.l1.path);
    if !l1_path.is_file() {
        return Err("已暂存的系统更新文件缺失，请重新上传".into());
    }
    if sha256_file(&l1_path)? != manifest.l1.sha256.to_ascii_lowercase() {
        return Err("已暂存的系统更新文件哈希不符，请重新上传".into());
    }
    let vj = stage_root.join("app/linkSlot/version.json");
    if sha256_file(&vj)? != manifest.l2.manifest_sha256.to_ascii_lowercase() {
        return Err("已暂存的 version.json 哈希不符，请重新上传".into());
    }
    for (rel, expected) in &app_manifest.files {
        if !rel.starts_with("System/") {
            continue;
        }
        safe_rel_path(rel)?;
        let p = stage_root.join("app").join(rel);
        if !p.is_file() {
            return Err(format!("已暂存文件缺失：{rel}"));
        }
        let actual = sha256_file(&p)?;
        if !digest_text_matches(expected_digest(expected), &actual) {
            return Err(format!("已暂存文件校验失败：{rel}"));
        }
    }
    Ok(())
}

struct TempDirGuard {
    path: PathBuf,
    armed: bool,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }
    fn disarm_and_keep(mut self) -> PathBuf {
        self.armed = false;
        std::mem::take(&mut self.path)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub fn staged(root: &Path) -> Result<Option<Status>, String> {
    let mut status = crate::upgrade::read_status(root);
    reconcile(root, &mut status);
    if status.state == "staged" || (status.kind == KIND_OS && status.state == "failed") {
        let stage = os_stage_dir(root);
        if stage.join(MANIFEST_NAME).is_file()
            && stage.join("app/System/linkSlot/bin/linkslot").is_file()
        {
            status.state = "staged".into();
            return Ok(Some(status));
        }
        if status.state == "staged" {
            // Staged marker points at files that vanished; clear it cleanly.
            status.state = "idle".into();
            status.message.clear();
            let _ = write_status(root, &status);
        }
    }
    Ok(None)
}

/// Free bytes available to unprivileged users on the filesystem holding `path`.
#[cfg(unix)]
pub fn free_space_bytes(path: &Path) -> u64 {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return u64::MAX;
    };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
        return u64::MAX;
    }
    let unit = if st.f_frsize > 0 { st.f_frsize } else { st.f_bsize };
    (st.f_bavail as u64).saturating_mul(unit as u64)
}

#[cfg(not(unix))]
pub fn free_space_bytes(_path: &Path) -> u64 {
    u64::MAX
}

pub fn check_free_space(free: u64, l2_bytes: u64) -> Result<(), String> {
    let need = OS_MIN_FREE_BASE_BYTES.saturating_add(l2_bytes);
    if free < need {
        return Err(format!(
            "存储卡剩余空间不足（至少需要约 {} MiB 可用空间用于备份与系统切换），请清理后重试",
            need / (1024 * 1024)
        ));
    }
    Ok(())
}

pub fn apply(root: &Path) -> Result<(), String> {
    apply_with(root, &crate::system_update::ppupdate_path(), false)
}

fn apply_with(root: &Path, ppupdate_bin: &Path, inline_sync: bool) -> Result<(), String> {
    if !cfg!(unix) {
        return Err("当前平台不支持设备升级".into());
    }
    let rootfs = slot_device::paperplane::os_root_prefix();
    let mut cur = crate::upgrade::read_status(root);
    reconcile(root, &mut cur);
    if cur.state == "applying" {
        return Err("更新正在安装中，请勿重复操作".into());
    }
    let st = staged(root)?.ok_or_else(|| "没有已上传的完整系统更新包".to_string())?;
    if let Some(reason) = compat_error_in(&st, &rootfs) {
        return Err(reason);
    }

    let dir = upgrade_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建升级目录失败：{e}"))?;
    let lock_path = dir.join(APPLY_LOCK_NAME);
    if lock_path.exists() {
        // A previous crashed helper might have left the lock without an active
        // state. If status is no longer applying, it is safe to reclaim.
        let _ = fs::remove_file(&lock_path);
    }
    let lock_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|_| "已有升级任务正在执行，请稍候".to_string())?;
    drop(lock_file);

    let stage = os_stage_dir(root);
    let manifest: OsUpdateManifest = serde_json::from_slice(
        &fs::read(stage.join(MANIFEST_NAME)).map_err(|e| format!("读取系统升级清单失败：{e}"))?,
    )
    .map_err(|e| format!("系统升级清单解析失败：{e}"))?;
    let app_manifest: AppVersionManifest = serde_json::from_slice(
        &fs::read(stage.join("app/linkSlot/version.json"))
            .map_err(|e| format!("读取 L2 version.json 失败：{e}"))?,
    )
    .map_err(|e| format!("L2 version.json 解析失败：{e}"))?;

    // Re-verify staged bytes on disk before touching anything (FAT32 contents
    // could have been modified via USB mass storage after upload).
    if let Err(reason) = verify_staged_payload(&stage, &manifest, &app_manifest) {
        let _ = fs::remove_file(&lock_path);
        return Err(reason);
    }
    if let Err(reason) = check_free_space(free_space_bytes(root), st.bytes as u64) {
        let _ = fs::remove_file(&lock_path);
        return Err(reason);
    }

    let script = dir.join(OS_SCRIPT_NAME);
    fs::write(&script, helper_script()).map_err(|e| {
        let _ = fs::remove_file(&lock_path);
        format!("写入升级脚本失败：{e}")
    })?;
    let env_text = build_env_file(&manifest, &st);
    fs::write(dir.join(OS_ENV_NAME), env_text).map_err(|e| {
        let _ = fs::remove_file(&lock_path);
        format!("写入升级参数失败：{e}")
    })?;
    let boot_id = current_boot_id();
    fs::write(dir.join(OS_BOOT_ID_NAME), boot_id.as_bytes()).ok();

    let log_path = dir.join(OS_LOG_NAME);
    let (stdout_cfg, stderr_cfg) = match OpenOptions::new().create(true).write(true).truncate(true).open(&log_path) {
        Ok(f) => match f.try_clone() {
            Ok(f2) => (Stdio::from(f), Stdio::from(f2)),
            Err(_) => (Stdio::from(f), Stdio::null()),
        },
        Err(_) => (Stdio::null(), Stdio::null()),
    };

    let mut applying = st.clone();
    applying.state = "applying".into();
    applying.stage_step = "app".into();
    applying.progress = 1;
    applying.notice_pending = false;
    applying.message = "正在准备安装完整系统更新，请勿断电或拔出存储卡".into();
    if let Err(e) = write_status(root, &applying) {
        let _ = fs::remove_file(&lock_path);
        return Err(e);
    }

    let spawn_result = Command::new("/bin/sh")
        .arg(&script)
        .arg(root)
        .arg(&dir)
        .arg(ppupdate_bin)
        .stdin(Stdio::null())
        .stdout(stdout_cfg)
        .stderr(stderr_cfg)
        .spawn();

    let mut child = match spawn_result {
        Ok(child) => child,
        Err(e) => {
            let _ = fs::remove_file(&lock_path);
            let mut failed = applying;
            failed.state = "failed".into();
            failed.message = format!("无法启动升级进程：{e}");
            let _ = write_status(root, &failed);
            return Err(format!("无法启动升级进程：{e}"));
        }
    };

    let root_buf = root.to_path_buf();
    let lock_buf = lock_path.clone();
    if inline_sync {
        // Test helper: run to completion synchronously on the calling thread.
        let _ = child.wait();
        reap_finished(root, &lock_path);
        return Ok(());
    }
    std::thread::spawn(move || {
        let _ = child.wait();
        reap_finished(&root_buf, &lock_buf);
    });
    Ok(())
}

fn reap_finished(root: &Path, lock_path: &Path) {
    let _ = fs::remove_file(lock_path);
    let cur = crate::upgrade::read_status(root);
    if cur.kind == KIND_OS && cur.state == "applying" {
        // Helper died without writing failed/rebooting (killed or crashed).
        let target = cur.target.clone();
        let restored = restore_l2_backup(root, &target).is_ok();
        let mut failed = cur;
        failed.state = "failed".into();
        failed.progress = 0;
        failed.message = if restored {
            "安装进程异常中断，已恢复原有前端文件，当前系统仍可正常使用，请重试".into()
        } else {
            "安装进程异常中断，当前系统未切换；可重启设备确认状态后重试".into()
        };
        let _ = write_status(root, &failed);
    }
}

/// Direct script runner for container/unit tests where `rootfs` differs from
/// `PPUPDATE_ROOT` — runs `os_apply.sh` against already-verified staged files.
/// Returns `true` if the script exited 0.
pub fn run_apply_script_for_test(
    root: &Path,
    ppupdate_bin: &Path,
    skip_linksave_check: bool,
) -> Result<bool, String> {
    let dir = upgrade_dir(root);
    let stage = os_stage_dir(root);
    let manifest: OsUpdateManifest = serde_json::from_slice(
        &fs::read(stage.join(MANIFEST_NAME)).map_err(|e| format!("读取系统升级清单失败：{e}"))?,
    )
    .map_err(|e| format!("系统升级清单解析失败：{e}"))?;
    let st = crate::upgrade::read_status(root);
    fs::write(dir.join(OS_ENV_NAME), build_env_file(&manifest, &st))
        .map_err(|e| format!("写入升级参数失败：{e}"))?;
    let script = dir.join(OS_SCRIPT_NAME);
    fs::write(&script, helper_script()).map_err(|e| format!("写入升级脚本失败：{e}"))?;
    let mut cmd = Command::new("/bin/sh");
    cmd.arg(&script)
        .arg(root)
        .arg(&dir)
        .arg(ppupdate_bin)
        .stdin(Stdio::null());
    if skip_linksave_check {
        cmd.env("OS_APPLY_SKIP_LINKSAVE_CHECK", "1");
    }
    let out = cmd.output().map_err(|e| format!("运行升级脚本失败：{e}"))?;
    Ok(out.status.success())
}

fn build_env_file(manifest: &OsUpdateManifest, st: &Status) -> String {
    // Values are validated alphanumeric/path-safe tokens before being sourced.
    fn clean(s: &str) -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':'))
            .collect()
    }
    let u_name = Path::new(&manifest.l1.path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| l1_filename(&manifest.device, &manifest.version));
    format!(
        "TARGET='{}'\nFROM_VERSION='{}'\nSEQ='{}'\nFILES='{}'\nBYTES='{}'\nBUILD='{}'\nOS_MIN='{}'\nU_REL='{}'\nU_NAME='{}'\n",
        clean(&st.target),
        clean(&st.from_os_version),
        st.target_os_sequence,
        st.files,
        st.bytes,
        clean(&st.build),
        clean(&st.os_min),
        clean(&manifest.l1.path),
        clean(&u_name),
    )
}

fn current_boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn reconcile(root: &Path, status: &mut Status) {
    if status.kind != KIND_OS {
        return;
    }
    reconcile_in(
        root,
        &slot_device::paperplane::os_root_prefix(),
        &current_boot_id(),
        status,
    );
}

pub fn reconcile_in(
    root: &Path,
    rootfs: &Path,
    cur_boot_id: &str,
    status: &mut Status,
) {
    if status.kind != KIND_OS || (status.state != "rebooting" && status.state != "applying") {
        return;
    }
    let dir = upgrade_dir(root);
    let lock_path = dir.join(RECONCILE_LOCK_NAME);
    // Drop a stale lock left by a crashed process (>2 min old).
    if let Ok(meta) = fs::metadata(&lock_path) {
        if let Ok(modified) = meta.modified() {
            if modified.elapsed().map(|d| d > Duration::from_secs(120)).unwrap_or(false) {
                let _ = fs::remove_file(&lock_path);
            }
        }
    }
    let Ok(lock_file) = OpenOptions::new().write(true).create_new(true).open(&lock_path) else {
        return;
    };
    drop(lock_file);
    let _guard = RemoveFileOnDrop(lock_path);

    let mut fresh = crate::upgrade::read_status(root);
    if fresh.kind != KIND_OS || (fresh.state != "rebooting" && fresh.state != "applying") {
        *status = fresh;
        return;
    }
    if fresh.state == "applying" {
        // Only reconcile `applying` if the machine actually rebooted since the
        // script was launched (boot_id changed); otherwise the helper is live.
        let stored = fs::read_to_string(dir.join(OS_BOOT_ID_NAME)).unwrap_or_default();
        if stored.trim().is_empty() || cur_boot_id.is_empty() || stored.trim() == cur_boot_id {
            return;
        }
    }

    let rel = os_release_in(rootfs);
    let running_version = rel.as_ref().map(|r| r.version.as_str()).unwrap_or("");
    let seq_ok = rel.as_ref().map(|r| fresh.target_os_sequence == 0 || r.sequence == fresh.target_os_sequence).unwrap_or(false);
    if !running_version.is_empty() && running_version == fresh.target && seq_ok {
        cleanup_staging_artifacts(root, &fresh.l1_path, false);
        fresh.state = "done".into();
        fresh.progress = 100;
        fresh.stage_step = "finalize".into();
        fresh.notice_pending = true;
        fresh.message = format!("已升级至 linkSlot OS {}", fresh.target);
        let _ = write_status(root, &fresh);
        *status = fresh;
        return;
    }

    // Rebooted into the old slot (ppbootctl trial reverted or power cut before
    // trial record committed). Restore L2 from backup so GAMES matches rootfs.
    let restore_result = restore_l2_backup(root, &fresh.target);
    cleanup_staging_artifacts(root, &fresh.l1_path, true);
    let cur_text = if running_version.is_empty() {
        if fresh.from_os_version.is_empty() {
            "原版本".to_string()
        } else {
            fresh.from_os_version.clone()
        }
    } else {
        running_version.to_string()
    };
    fresh.state = "rolled_back".into();
    fresh.progress = 0;
    fresh.stage_step = String::new();
    fresh.notice_pending = true;
    fresh.message = if restore_result.is_ok() {
        format!("上次系统升级未生效，已安全回退至 linkSlot OS {cur_text}，可重新上传升级包")
    } else {
        format!("上次系统升级未生效（当前系统 {cur_text}），部分界面文件可能仍为新版，请重启一次或重新上传升级包")
    };
    let _ = write_status(root, &fresh);
    *status = fresh;
}

struct RemoveFileOnDrop(PathBuf);

impl Drop for RemoveFileOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn cleanup_staging_artifacts(root: &Path, l1_path: &str, remove_update_leftover: bool) {
    let dir = upgrade_dir(root);
    for item in [OS_STAGE_DIR, BACKUP_DIR] {
        let _ = fs::remove_dir_all(dir.join(item));
    }
    for file in [OS_SCRIPT_NAME, OS_ENV_NAME, OS_BOOT_ID_NAME, "apply.sh"] {
        let _ = fs::remove_file(dir.join(file));
    }
    if remove_update_leftover {
        let name = Path::new(l1_path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with("paperplane-") && name.ends_with(".update") {
            let _ = fs::remove_file(root.join("Update").join(name));
        }
    }
}

/// One-shot acknowledgment from the handheld after displaying a terminal notice.
pub fn mark_notice_shown(root: &Path) {
    let mut st = crate::upgrade::read_status(root);
    if st.kind == KIND_OS && st.notice_pending {
        st.notice_pending = false;
        let _ = write_status(root, &st);
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("创建目录失败 {}：{e}", dst.display()))?;
    let entries = fs::read_dir(src).map_err(|e| format!("读取目录失败 {}：{e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("枚举目录失败：{e}"))?;
        let src_p = entry.path();
        let dst_p = dst.join(entry.file_name());
        let ft = entry
            .file_type()
            .map_err(|e| format!("读取文件类型失败：{e}"))?;
        if ft.is_dir() {
            copy_dir_all(&src_p, &dst_p)?;
        } else if ft.is_file() {
            fs::copy(&src_p, &dst_p).map_err(|e| format!("复制文件失败 {}：{e}", src_p.display()))?;
        }
    }
    Ok(())
}

/// Restore `System/linkSlot` and `linkSlot/version.json` from `backup-os` if
/// that backup was made for `expected_target`. Uses sibling temp trees + rename
/// so `System/linkSlot` is never half-populated on failure.
pub fn restore_l2_backup(root: &Path, expected_target: &str) -> Result<(), String> {
    let bk = upgrade_dir(root).join(BACKUP_DIR);
    let meta = fs::read_to_string(bk.join("backup.meta")).unwrap_or_default();
    let target_ok = meta.lines().any(|line| {
        line.strip_prefix("TARGET=").map(str::trim) == Some(expected_target)
    });
    if !target_ok {
        return Err("没有与本次更新匹配的原版备份，跳过恢复".into());
    }
    let bk_sys = bk.join("System-linkSlot-before");
    if bk_sys.is_dir() {
        let tag = unique_temp_tag();
        let next = root.join(format!("System/.linkslot-restore-{tag}"));
        let prev = root.join(format!("System/.linkslot-restored-old-{tag}"));
        let _ = fs::remove_dir_all(&next);
        copy_dir_all(&bk_sys, &next)?;
        let sys = root.join("System/linkSlot");
        let had_sys = sys.exists();
        if had_sys {
            fs::rename(&sys, &prev).map_err(|e| format!("暂移当前前端目录失败：{e}"))?;
        }
        if let Err(e) = fs::rename(&next, &sys) {
            if had_sys {
                let _ = fs::rename(&prev, &sys);
            }
            let _ = fs::remove_dir_all(&next);
            return Err(format!("恢复前端目录失败：{e}"));
        }
        let _ = fs::remove_dir_all(&prev);
    }
    let bk_vj = bk.join("version.json.before");
    if bk_vj.is_file() {
        let dst_dir = root.join("linkSlot");
        fs::create_dir_all(&dst_dir).map_err(|e| format!("创建 version.json 目录失败：{e}"))?;
        let tmp = dst_dir.join(format!(".version.json.restore-{}", unique_temp_tag()));
        fs::copy(&bk_vj, &tmp).map_err(|e| format!("复制 version.json 备份失败：{e}"))?;
        fs::rename(&tmp, dst_dir.join("version.json"))
            .map_err(|e| format!("替换 version.json 失败：{e}"))?;
    }
    Ok(())
}

/// Install helper shell script (POSIX `/bin/sh`). Never reboots the device —
/// only updates `status.json` and exits; the running frontend watches for
/// `state == "rebooting"` and performs the clean PaperPlane shutdown.
pub fn helper_script() -> &'static str {
    r#"#!/bin/sh
# linkSlot OS full update helper (L2 card payload + L1 A/B system slot).
# Runs as a detached child of the frontend. Never reboots by itself.
set -u

ROOT=$1
UP=$2
PPUPDATE=$3

STAGE=$UP/os-stage
BK=$UP/backup-os
SYS=$ROOT/System/linkSlot
VJ=$ROOT/linkSlot/version.json
UPDIR=$ROOT/Update
LOGDIR=$ROOT/linkSlot/Logs
LOG=$LOGDIR/os-upgrade.log
mkdir -p "$UP" "$UPDIR" "$LOGDIR"

. "$UP/os_apply.env"

log() { printf '%s %s\n' "$(date '+%F %T' 2>/dev/null || echo now)" "$*" >> "$LOG" 2>/dev/null; }

json_escape() {
    printf '%s' "$1" | tr '\n\r\t' '   ' | sed 's/\\/\\\\/g; s/"/\\"/g'
}

write_status() {
    st=$1; step=$2; prog=$3; msg=$4
    esc_msg=$(json_escape "$msg")
    esc_target=$(json_escape "$TARGET")
    esc_from=$(json_escape "$FROM_VERSION")
    esc_build=$(json_escape "$BUILD")
    esc_min=$(json_escape "$OS_MIN")
    tmp="$UP/.status.sh.$$.tmp"
    cat > "$tmp" <<EOF
{"state":"$st","target":"$esc_target","kind":"os","files":$FILES,"bytes":$BYTES,"build":"$esc_build","message":"$esc_msg","same_version":false,"stage_step":"$step","progress":$prog,"from_os_version":"$esc_from","target_os_sequence":$SEQ,"os_min":"$esc_min","notice_pending":false,"l1_path":"$U_REL"}
EOF
    mv -f "$tmp" "$UP/status.json"
}

sync_fs() { sync 2>/dev/null || true; }

restore_l2_from_backup() {
    if [ ! -d "$BK/System-linkSlot-before" ]; then
        return 1
    fi
    tmp_sys="$ROOT/System/.linkslot-restore.$$"
    old_sys="$ROOT/System/.linkslot-before-restore.$$"
    rm -rf "$tmp_sys"
    if ! cp -R "$BK/System-linkSlot-before" "$tmp_sys"; then
        rm -rf "$tmp_sys"
        return 1
    fi
    if [ -d "$SYS" ]; then
        rm -rf "$old_sys"
        mv "$SYS" "$old_sys" || { rm -rf "$tmp_sys"; return 1; }
    fi
    if ! mv "$tmp_sys" "$SYS"; then
        [ -d "$old_sys" ] && mv "$old_sys" "$SYS"
        return 1
    fi
    rm -rf "$old_sys"
    if [ -f "$BK/version.json.before" ]; then
        mkdir -p "$ROOT/linkSlot"
        cp "$BK/version.json.before" "$VJ.os-tmp" && mv -f "$VJ.os-tmp" "$VJ"
    fi
    return 0
}

fail_app() {
    log "L2 FAILED: $1"
    if restore_l2_from_backup; then
        write_status failed app 0 "$1（已恢复原界面文件，系统未重启）"
    else
        write_status failed app 0 "$1（系统未重启，可重启设备后重试）"
    fi
    sync_fs
    exit 1
}

fail_sys() {
    reason=$1
    log "L1 FAILED: $reason"
    # Move .update back into os-stage so a retry can run immediately.
    STAGE_U_DIR="$STAGE/$(dirname "$U_REL")"
    mkdir -p "$STAGE_U_DIR" 2>/dev/null || true
    if [ -f "$UPDIR/$U_NAME" ]; then
        mv -f "$UPDIR/$U_NAME" "$STAGE_U_DIR/$U_NAME" 2>/dev/null || true
    fi
    rm -f "$UP/.pp.out" "$UP/.pp.err" 2>/dev/null || true
    case "$reason" in
        invalid) msg="系统更新包签名校验或格式校验未通过（invalid），请核对升级包来源" ;;
        reflash) msg="分区布局或启动方式不兼容在线升级（reflash），请使用完整镜像重刷" ;;
        device)  msg="设备型号与系统更新包不匹配（device）" ;;
        nospace) msg="存储空间不足，无法写入系统分区（nospace）" ;;
        connect) msg="连接系统更新组件失败（connect）" ;;
        failed)  msg="写入系统分区或回读校验失败（failed），当前系统未改动，可重试" ;;
        *)       msg="系统更新安装失败（${reason}），当前系统未切换，可重试" ;;
    esac
    if restore_l2_from_backup; then
        write_status failed system 0 "$msg"
    else
        write_status failed system 0 "$msg（原界面恢复未完成，请重启设备）"
    fi
    sync_fs
    exit 1
}

log "os_apply started target=$TARGET seq=$SEQ"

# ---------------------------------------------------------------- Stage 0
write_status applying app 1 "正在备份当前界面文件…"
STAGE_U="$STAGE/$U_REL"
U_DEST="$UPDIR/$U_NAME"

# Normalise retry state: if a previous attempt died after moving .update to
# GAMES/Update, move it back into os-stage before starting over.
if [ ! -f "$STAGE_U" ] && [ -f "$U_DEST" ]; then
    mkdir -p "$(dirname "$STAGE_U")" 2>/dev/null || true
    mv -f "$U_DEST" "$STAGE_U" || fail_app "无法恢复系统更新文件位置"
fi
[ -f "$STAGE_U" ] || fail_app "暂存的系统更新文件缺失，请重新上传升级包"

BK_NEW="$UP/.backup-os-new.$$"
BK_OLD="$UP/.backup-os-old.$$"
rm -rf "$BK_NEW" "$BK_OLD"
mkdir -p "$BK_NEW" || fail_app "无法创建备份目录"
if [ -d "$SYS" ]; then
    cp -R "$SYS" "$BK_NEW/System-linkSlot-before" || { rm -rf "$BK_NEW"; fail_app "无法备份当前前端文件（空间可能不足）"; }
fi
if [ -f "$VJ" ]; then
    cp "$VJ" "$BK_NEW/version.json.before" || { rm -rf "$BK_NEW"; fail_app "无法备份 version.json"; }
fi
printf 'TARGET=%s\nSEQ=%s\n' "$TARGET" "$SEQ" > "$BK_NEW/backup.meta"
sync_fs
if [ -d "$BK" ]; then
    mv "$BK" "$BK_OLD" || { rm -rf "$BK_NEW"; fail_app "无法轮换旧备份目录"; }
fi
if ! mv "$BK_NEW" "$BK"; then
    [ -d "$BK_OLD" ] && mv "$BK_OLD" "$BK"
    fail_app "无法提交备份目录"
fi
rm -rf "$BK_OLD"
sync_fs
log "backup committed"

# ---------------------------------------------------------------- Stage 1 (L2)
# Idempotent short-circuit on retry: if version.json already matches target and
# new linkslot binary is present, skip rewriting System/linkSlot.
L2_ALREADY=0
if [ -f "$VJ" ] && [ -f "$SYS/bin/linkslot" ]; then
    cur_vj=$(tr -d ' \r\n' < "$VJ" 2>/dev/null || true)
    case "$cur_vj" in
        *"\"version\":\"$TARGET\""*) L2_ALREADY=1 ;;
    esac
fi

if [ "$L2_ALREADY" -eq 1 ]; then
    log "L2 already at $TARGET; skipping to stage 2"
    write_status applying system 40 "前端文件已是目标版本，继续安装系统底层…"
else
    write_status applying app 4 "正在写入新界面文件…"
    NEXT="$ROOT/System/.linkslot-next.$$"
    PREV="$ROOT/System/.linkslot-prev.$$"
    rm -rf "$NEXT" "$PREV"
    mkdir -p "$ROOT/System" || fail_app "无法创建 System 目录"
    if ! cp -R "$STAGE/app/System/linkSlot" "$NEXT"; then
        rm -rf "$NEXT"
        fail_app "写入新界面文件失败"
    fi
    # Pre-swap binary sanity check so a bad binary never lands in System/.
    if [ "${OS_APPLY_SKIP_LINKSAVE_CHECK:-0}" != "1" ]; then
        write_status applying app 30 "正在校验新同步组件…"
        VER=$(/lib/ld-linux-aarch64.so.1 "$NEXT/bin/linksave" version 2>&1 || true)
        case "$VER" in
            *linksave*) ;;
            *) log "linksave precheck failed: $VER"; rm -rf "$NEXT"; fail_app "新的同步组件无法运行" ;;
        esac
    fi
    write_status applying app 36 "正在切换界面文件…"
    sync_fs
    if [ -d "$SYS" ]; then
        mv "$SYS" "$PREV" || { rm -rf "$NEXT"; fail_app "无法暂存原界面目录"; }
    fi
    if ! mv "$NEXT" "$SYS"; then
        [ -d "$PREV" ] && mv "$PREV" "$SYS"
        fail_app "提交新界面目录失败"
    fi
    mkdir -p "$ROOT/linkSlot" || fail_app "无法创建 linkSlot 配置目录"
    if ! cp "$STAGE/app/linkSlot/version.json" "$VJ.os-tmp" || ! mv -f "$VJ.os-tmp" "$VJ"; then
        fail_app "更新 version.json 失败"
    fi
    sync_fs
    rm -rf "$PREV"
    write_status applying app 39 "界面文件已更新，准备安装系统底层…"
    log "L2 installed"
fi

# ---------------------------------------------------------------- Stage 2 (L1)
write_status applying system 40 "开始安装系统底层（写入备用系统分区）…"
if ! mv -f "$STAGE_U" "$U_DEST"; then
    fail_sys "无法移动系统更新文件到 Update 目录"
fi
sync_fs

: > "$UP/.pp.out"
: > "$UP/.pp.err"
"$PPUPDATE" install "$U_DEST" > "$UP/.pp.out" 2> "$UP/.pp.err" &
pp_pid=$!
last_pub=-1

publish_pp_progress() {
    max_p=$(sed -n 's/^progress \([0-9][0-9]*\)$/\1/p' "$UP/.pp.out" 2>/dev/null | sort -n | tail -n 1)
    case "$max_p" in
        ''|*[!0-9]*) return ;;
    esac
    [ "$max_p" -gt 100 ] && max_p=100
    mapped=$((40 + max_p * 58 / 100))
    if [ "$mapped" -ne "$last_pub" ]; then
        last_pub=$mapped
        write_status applying system "$mapped" "正在写入备用系统分区并校验（${max_p}%）…"
    fi
}

while kill -0 "$pp_pid" 2>/dev/null; do
    publish_pp_progress
    sleep 1
done
wait "$pp_pid"
rc=$?
publish_pp_progress

saw_ready=0
if grep -q '^ready$' "$UP/.pp.out" 2>/dev/null; then
    saw_ready=1
fi
err_code=$(sed -n 's/^error \([^ ]*\).*/\1/p' "$UP/.pp.out" 2>/dev/null | tail -n 1)
if [ -z "$err_code" ] && [ -s "$UP/.pp.err" ]; then
    err_code=$(tr ' \n\r' '___' < "$UP/.pp.err" | cut -c1-60)
fi
log "ppupdate install rc=$rc saw_ready=$saw_ready err=$err_code"

if [ "$rc" -ne 0 ] || [ "$saw_ready" -ne 1 ]; then
    if [ -z "$err_code" ]; then
        err_code="exit-$rc"
    fi
    fail_sys "$err_code"
fi

rm -f "$UP/.pp.out" "$UP/.pp.err" 2>/dev/null || true
log "L1 staged on idle slot; marking rebooting"
write_status rebooting finalize 100 "系统更新已写入备用分区，即将重启切换…"
sync_fs
# The running frontend detects state=rebooting and performs a clean PaperPlane
# reboot (backlight off, Wi-Fi unload, request file). Never reboot from here.
exit 0
"#
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upgrade::KIND_APP;

    fn put_kv(dir: &Path, version: &str, min_app: &str) {
        let seq = version_sequence(version).unwrap();
        fs::create_dir_all(dir.join("etc")).unwrap();
        fs::write(
            dir.join("etc/paperplane-release"),
            format!(
                "VERSION={version}\nSEQUENCE={seq}\nDEVICE=rg34xx\nCHIP=h700\nLAYOUT=1\nLOADER=ppslot\n"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("etc/linkslot-os-release"),
            format!("OS=linkslot\nVERSION={version}\nSEQUENCE={seq}\nDEVICE=rg34xx\nMIN_APP={min_app}\nFRONTEND_PROTOCOL=1\n"),
        )
        .unwrap();
    }

    /// Build a tiny valid store-method ZIP (PKZIP stored) in memory for unit tests.
    fn make_store_zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let offset = out.len() as u32;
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
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn fake_update_bytes(version: &str, device: &str, chip: &str, seq: u64) -> Vec<u8> {
        let payload = b"pretend-zstd-payload".to_vec();
        let text = format!(
            "PPUPDATE 1\nformat=1\nversion={version}\nsequence={seq}\ndevices={device}\nchip={chip}\nlayout=1\nloader=ppslot\ncompression=zstd\npayload_bytes={}\npayload_sha256={}\nsystem_bytes=4096\nsystem_sha256={}\nbuild_id=linkslot-{}-test\nsig={} {}\n\n",
            payload.len(),
            sha256_bytes(&payload),
            sha256_bytes(b"ext4fake"),
            version,
            "a".repeat(64),
            "b".repeat(128)
        );
        let mut out = text.into_bytes();
        out.extend_from_slice(&payload);
        out
    }

    struct PkgSpec<'a> {
        version: &'a str,
        os_min: Option<&'a str>,
        min_baseline: Option<&'a str>,
        device: &'a str,
        chip: &'a str,
        l2_override_version: Option<&'a str>,
        corrupt_l1_sha: bool,
        corrupt_app_file: bool,
        drop_required: bool,
    }

    impl<'a> PkgSpec<'a> {
        fn new(version: &'a str) -> Self {
            Self {
                version,
                os_min: None,
                min_baseline: None,
                device: "rg34xx",
                chip: "h700",
                l2_override_version: None,
                corrupt_l1_sha: false,
                corrupt_app_file: false,
                drop_required: false,
            }
        }
    }

    fn build_os_zip(spec: &PkgSpec<'_>) -> Vec<u8> {
        let seq = version_sequence(spec.version).unwrap();
        let l1_rel = format!("system/paperplane-{}-{}.update", spec.device, spec.version);
        let l1_data = fake_update_bytes(spec.version, spec.device, spec.chip, seq);

        let mut app_files = vec![
            ("System/linkSlot/bin/linkslot".to_string(), b"bin-linkslot".to_vec()),
            ("System/linkSlot/bin/linksave".to_string(), b"bin-linksave".to_vec()),
            ("System/linkSlot/bin/linksave_ext".to_string(), b"bin-linksave-ext".to_vec()),
            ("System/linkSlot/shell/launch.sh".to_string(), b"#!/bin/sh\n".to_vec()),
            ("System/linkSlot/shell/linkslot.sh".to_string(), b"#!/bin/sh\n".to_vec()),
            ("System/linkSlot/lib/libfoo.so".to_string(), vec![7u8; 4096]),
        ];
        if spec.drop_required {
            app_files.retain(|(n, _)| n != "System/linkSlot/bin/linksave");
        }
        let l2_version = spec.l2_override_version.unwrap_or(spec.version);
        let app_os_min = spec
            .os_min
            .unwrap_or(spec.min_baseline.unwrap_or("1.5.2"));
        let mut files_map = BTreeMap::new();
        for (name, data) in &app_files {
            files_map.insert(name.clone(), format!("sha256:{}", sha256_bytes(data)));
        }
        let vj = serde_json::json!({
            "schema": 1,
            "product": "linkslot",
            "version": l2_version,
            "build": "test-build",
            "os_min": app_os_min,
            "files": files_map,
        });
        let vj_bytes = serde_json::to_vec(&vj).unwrap();
        let mut entries = vec![
            (l1_rel.clone(), l1_data.clone()),
            ("app/linkSlot/version.json".to_string(), vj_bytes.clone()),
        ];
        for (name, data) in &app_files {
            entries.push((format!("app/{name}"), data.clone()));
        }
        let l2_bytes: u64 = app_files.iter().map(|(_, d)| d.len() as u64).sum();
        let manifest = serde_json::json!({
            "schema": 1,
            "product": "linkslot-os-update",
            "version": spec.version,
            "sequence": seq,
            "device": spec.device,
            "chip": spec.chip,
            "min_baseline": spec.min_baseline.unwrap_or("1.5.2"),
            "l1": {
                "path": l1_rel,
                "bytes": l1_data.len(),
                "sha256": if spec.corrupt_l1_sha { "0".repeat(64) } else { sha256_bytes(&l1_data) }
            },
            "l2": {
                "dir": "app",
                "manifest_sha256": sha256_bytes(&vj_bytes),
                "files_count": app_files.len(),
                "bytes": l2_bytes
            }
        });
        entries.push((MANIFEST_NAME.to_string(), serde_json::to_vec(&manifest).unwrap()));
        if spec.corrupt_app_file {
            for (name, data) in entries.iter_mut() {
                if name == "app/System/linkSlot/lib/libfoo.so" {
                    data[0] = 99;
                }
            }
        }
        make_store_zip(&entries)
    }

    fn stage(root: &Path, rootfs: &Path, bytes: &[u8]) -> Result<Status, String> {
        let pkg = root.join(format!("upload-{}.zip", unique_temp_tag()));
        fs::write(&pkg, bytes).unwrap();
        let r = stage_file_in(root, &pkg, rootfs, &|| Ok(()));
        let _ = fs::remove_file(&pkg);
        r
    }

    #[test]
    fn stages_full_os_package_and_preserves_previous_stage_on_bad_upload() {
        let card = tempfile::tempdir().unwrap();
        let rootfs = tempfile::tempdir().unwrap();
        put_kv(rootfs.path(), "1.5.2", "1.5.2");
        let root = card.path();

        let st = stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.3"))).unwrap();
        assert_eq!(st.state, "staged");
        assert_eq!(st.kind, KIND_OS);
        assert_eq!(st.target, "1.5.3");
        assert_eq!(st.from_os_version, "1.5.2");
        assert_eq!(st.target_os_sequence, 1_005_003);
        assert!(os_stage_dir(root).join("system/paperplane-rg34xx-1.5.3.update").is_file());
        assert!(os_stage_dir(root).join("app/System/linkSlot/bin/linkslot").is_file());
        // L2 System/ on GAMES must NOT be touched by staging!
        assert!(!root.join("System").exists(), "staging touched live System/");

        // A bad upload (corrupt L1 sha) must NOT destroy the good staged package.
        let mut bad = PkgSpec::new("1.5.4");
        bad.corrupt_l1_sha = true;
        let err = stage(root, rootfs.path(), &build_os_zip(&bad)).unwrap_err();
        assert!(err.contains("SHA-256"), "{err}");
        let st2 = staged(root).unwrap().expect("old staged package still there");
        assert_eq!(st2.target, "1.5.3");
        assert_eq!(crate::upgrade::read_status(root).state, "staged");

        // Corrupt L2 file hash is rejected too.
        let mut bad2 = PkgSpec::new("1.5.5");
        bad2.corrupt_app_file = true;
        assert!(stage(root, rootfs.path(), &build_os_zip(&bad2)).is_err());
        assert_eq!(staged(root).unwrap().unwrap().target, "1.5.3");
    }

    #[test]
    fn rejects_downgrade_wrong_device_os_min_baseline_and_mismatched_l1_l2() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        let rootfs = tempfile::tempdir().unwrap();

        // Not a signed baseline yet -> hard reject.
        fs::create_dir_all(rootfs.path().join("etc")).unwrap();
        fs::write(
            rootfs.path().join("etc/paperplane-release"),
            "VERSION=1.5.1\nSEQUENCE=1005001\nDEVICE=rg34xx\nCHIP=h700\n",
        )
        .unwrap();
        let err = stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.3"))).unwrap_err();
        assert!(err.contains("自签基线"), "{err}");

        put_kv(rootfs.path(), "1.5.2", "1.5.2");

        // Same/lower version rejected.
        let err = stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.2"))).unwrap_err();
        assert!(err.contains("不高于当前系统版本"), "{err}");
        let err = stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.1"))).unwrap_err();
        assert!(err.contains("不高于当前系统版本"), "{err}");

        // Wrong device rejected.
        let mut wrong_dev = PkgSpec::new("1.5.3");
        wrong_dev.device = "rg35xx";
        assert!(stage(root, rootfs.path(), &build_os_zip(&wrong_dev)).is_err());

        // min_baseline > current OS version rejected.
        let mut high_min = PkgSpec::new("1.6.0");
        high_min.min_baseline = Some("1.5.5");
        let err = stage(root, rootfs.path(), &build_os_zip(&high_min)).unwrap_err();
        assert!(err.contains("1.5.5"), "{err}");

        // app.os_min > cur OS (but min_baseline <= cur OS): upload stages it and marks incompatible;
        // compat_error and apply refuse to run it.
        let mut needs_new_app_min = PkgSpec::new("1.5.4");
        needs_new_app_min.os_min = Some("1.5.3");
        assert!(stage(root, rootfs.path(), &build_os_zip(&needs_new_app_min)).is_ok());
        let st = staged(root).unwrap().unwrap();
        assert_eq!(st.os_min, "1.5.3");
        let compat = compat_error_in(&st, rootfs.path()).unwrap();
        assert!(compat.contains("1.5.3"), "{compat}");

        // app.os_min > package target version is a builder bug and must be rejected at upload.
        let mut bad_app_min = PkgSpec::new("1.5.5");
        bad_app_min.os_min = Some("1.5.9");
        assert!(stage(root, rootfs.path(), &build_os_zip(&bad_app_min)).is_err());

        // L1 vs L2 version mismatch rejected.
        let mut mixed = PkgSpec::new("1.5.3");
        mixed.l2_override_version = Some("1.5.4");
        let err = stage(root, rootfs.path(), &build_os_zip(&mixed)).unwrap_err();
        assert!(err.contains("不一致"), "{err}");

        // Missing required file rejected.
        let mut missing = PkgSpec::new("1.5.3");
        missing.drop_required = true;
        assert!(stage(root, rootfs.path(), &build_os_zip(&missing)).is_err());
    }

    #[test]
    fn upgrade_dispatch_routes_os_zip_and_preserves_app_kind_default() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        assert_eq!(crate::upgrade::read_status(root).kind, KIND_APP);
        // Legacy minimal status.json (like old apply.sh writes) parses kind="app".
        fs::create_dir_all(upgrade_dir(root)).unwrap();
        fs::write(
            upgrade_dir(root).join("status.json"),
            b"{\"state\":\"staged\",\"target\":\"1.0.0\",\"message\":\"ok\"}",
        )
        .unwrap();
        assert_eq!(crate::upgrade::read_status(root).kind, KIND_APP);
    }

    #[test]
    fn reconcile_uses_rootfs_release_version_not_project_version() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        let rootfs = tempfile::tempdir().unwrap();
        put_kv(rootfs.path(), "1.5.2", "1.5.2");
        let zip_bytes = build_os_zip(&PkgSpec::new("1.5.3"));
        let st = stage(root, rootfs.path(), &zip_bytes).unwrap();

        // Pretend apply marked rebooting after staging succeeded on GAMES:
        // rootfs is STILL 1.5.2 (old slot) even if L2 version.json were 1.5.3.
        fs::write(root.join("linkSlot/version.json"), br#"{"version":"1.5.3"}"#).unwrap();
        let mut applying = st.clone();
        applying.state = "rebooting".into();
        write_status(root, &applying).unwrap();

        // Case A: old slot running (rootfs 1.5.2 != target 1.5.3) -> rolled_back.
        let mut s = crate::upgrade::read_status(root);
        reconcile_in(root, rootfs.path(), "boot-2", &mut s);
        assert_eq!(s.state, "rolled_back", "{s:?}");
        assert!(s.notice_pending);
        assert!(!os_stage_dir(root).exists());
        // Idempotent: calling reconcile again keeps rolled_back without rewriting.
        let before = fs::read(upgrade_dir(root).join("status.json")).unwrap();
        reconcile_in(root, rootfs.path(), "boot-2", &mut s);
        let after = fs::read(upgrade_dir(root).join("status.json")).unwrap();
        assert_eq!(before, after);

        // Case B: rootfs upgraded to 1.5.3 -> done even though crate::PROJECT_VERSION is 1.5.1.
        put_kv(rootfs.path(), "1.5.3", "1.5.2");
        let mut st2 = stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.4"))).unwrap();
        // target of st2 is 1.5.4; rootfs is 1.5.3 -> rolled_back. Now put rootfs to 1.5.4.
        put_kv(rootfs.path(), "1.5.4", "1.5.2");
        st2.state = "rebooting".into();
        write_status(root, &st2).unwrap();
        let mut s2 = crate::upgrade::read_status(root);
        reconcile_in(root, rootfs.path(), "boot-3", &mut s2);
        assert_eq!(s2.state, "done", "rootfs VERSION 1.5.4 must mark done regardless of PROJECT_VERSION={}", crate::PROJECT_VERSION);
        assert_eq!(s2.progress, 100);
        assert!(s2.notice_pending);
        assert!(!os_stage_dir(root).exists());
        mark_notice_shown(root);
        assert!(!crate::upgrade::read_status(root).notice_pending);
    }

    #[test]
    fn applying_state_is_only_reconciled_after_real_boot_id_change() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        let rootfs = tempfile::tempdir().unwrap();
        put_kv(rootfs.path(), "1.5.2", "1.5.2");
        let st = stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.3"))).unwrap();
        let mut applying = st.clone();
        applying.state = "applying".into();
        write_status(root, &applying).unwrap();
        fs::write(upgrade_dir(root).join(OS_BOOT_ID_NAME), b"boot-A").unwrap();

        // Same boot_id -> helper is still live, must NOT touch status!
        let mut s = crate::upgrade::read_status(root);
        reconcile_in(root, rootfs.path(), "boot-A", &mut s);
        assert_eq!(s.state, "applying");

        // Different boot_id (machine rebooted mid-apply) -> reconcile to rolled_back.
        reconcile_in(root, rootfs.path(), "boot-B", &mut s);
        assert_eq!(s.state, "rolled_back");
    }

    #[test]
    fn check_ppupdate_header_and_free_space_rules() {
        let bytes = fake_update_bytes("1.5.3", "rg34xx", "h700", 1_005_003);
        assert!(check_ppupdate_header(&bytes, "1.5.3", 1_005_003, "rg34xx", "h700").is_ok());
        assert!(check_ppupdate_header(&bytes, "1.5.4", 1_005_004, "rg34xx", "h700").is_err());
        assert!(check_ppupdate_header(&bytes, "1.5.3", 1_005_003, "rg35xx", "h700").is_err());
        assert!(check_ppupdate_header(&bytes, "1.5.3", 1_005_003, "rg34xx", "rk3566").is_err());
        assert!(check_ppupdate_header(b"garbage", "1.5.3", 1_005_003, "rg34xx", "h700").is_err());

        assert!(check_free_space(2 * 1024 * 1024 * 1024, 50 * 1024 * 1024).is_ok());
        assert!(check_free_space(100 * 1024 * 1024, 50 * 1024 * 1024).is_err());
    }

    #[test]
    fn helper_script_is_valid_posix_sh_and_never_reboots_itself() {
        let script = helper_script();
        // Must not call system reboot/poweroff/init or write the paperplane request file.
        for line in script.lines() {
            let t = line.trim();
            if t.starts_with('#') {
                continue;
            }
            assert!(!t.contains("reboot\"") && !t.ends_with(" reboot") && !t.starts_with("reboot "));
            assert!(!t.starts_with("poweroff") && !t.contains("poweroff "));
            assert!(!t.contains("PAPERPLANE_REQUEST") && !t.contains("/sbin/reboot"));
        }
        assert!(script.contains("write_status rebooting finalize 100"));
        assert!(script.contains("cp -R \"$STAGE/app/System/linkSlot\""));
        assert!(script.contains("OS_APPLY_SKIP_LINKSAVE_CHECK"));
    }

    #[test]
    fn helper_script_has_valid_shell_syntax_via_sh_n() {
        if !cfg!(unix) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("os_apply.sh");
        fs::write(&p, helper_script()).unwrap();
        let ok = Command::new("/bin/sh")
            .arg("-n")
            .arg(&p)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "os_apply.sh failed `sh -n` syntax check");
    }

    #[cfg(unix)]
    mod unix_script {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn seed_live_l2(root: &Path, version: &str, marker: &str) {
            let sys = root.join("System/linkSlot");
            fs::create_dir_all(sys.join("bin")).unwrap();
            fs::write(sys.join("bin/linkslot"), format!("old-linkslot-{marker}").as_bytes()).unwrap();
            fs::write(sys.join("bin/linksave"), b"old-linksave").unwrap();
            fs::write(sys.join("version.txt"), marker.as_bytes()).unwrap();
            fs::create_dir_all(root.join("linkSlot")).unwrap();
            fs::write(
                root.join("linkSlot/version.json"),
                format!("{{\"version\":\"{version}\"}}\n"),
            )
            .unwrap();
        }

        fn write_fake_pp(root: &Path, body: &str) -> PathBuf {
            let p = root.join("fake-ppupdate.sh");
            fs::write(&p, body).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        }

        #[test]
        fn full_script_success_updates_l2_stages_l1_and_reconciles_done() {
            let card = tempfile::tempdir().unwrap();
            let rootfs = tempfile::tempdir().unwrap();
            put_kv(rootfs.path(), "1.5.2", "1.5.2");
            let root = card.path();
            seed_live_l2(root, "1.5.2", "before");

            stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.3"))).unwrap();
            let fake_pp = write_fake_pp(
                root,
                "#!/bin/sh\nprintf 'progress 0\\nprogress 50\\nprogress 100\\nready\\n'\nexit 0\n",
            );
            let ok = run_apply_script_for_test(root, &fake_pp, true).unwrap();
            assert!(ok, "os_apply.sh failed");

            let st = crate::upgrade::read_status(root);
            assert_eq!(st.state, "rebooting", "message={}", st.message);
            assert_eq!(st.progress, 100);
            assert_eq!(st.kind, KIND_OS);
            assert!(root.join("Update/paperplane-rg34xx-1.5.3.update").is_file());
            assert!(!os_stage_dir(root).join("system/paperplane-rg34xx-1.5.3.update").exists());
            assert_eq!(fs::read(root.join("System/linkSlot/bin/linkslot")).unwrap(), b"bin-linkslot");
            assert!(fs::read_to_string(root.join("linkSlot/version.json")).unwrap().contains("1.5.3"));
            assert!(upgrade_dir(root).join(BACKUP_DIR).join("backup.meta").is_file());

            put_kv(rootfs.path(), "1.5.3", "1.5.2");
            let mut s = crate::upgrade::read_status(root);
            reconcile_in(root, rootfs.path(), "boot-new", &mut s);
            assert_eq!(s.state, "done", "{}", s.message);
            assert!(!upgrade_dir(root).join(BACKUP_DIR).exists());
            assert!(!os_stage_dir(root).exists());
        }

        #[test]
        fn failed_l1_keeps_old_rootfs_restorable_and_can_retry_without_reupload() {
            let card = tempfile::tempdir().unwrap();
            let rootfs = tempfile::tempdir().unwrap();
            put_kv(rootfs.path(), "1.5.2", "1.5.2");
            let root = card.path();
            seed_live_l2(root, "1.5.2", "before");

            stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.3"))).unwrap();
            let fake_pp_fail = write_fake_pp(
                root,
                "#!/bin/sh\nprintf 'progress 25\\nerror invalid\\n'\nexit 2\n",
            );
            let ok = run_apply_script_for_test(root, &fake_pp_fail, true).unwrap();
            assert!(!ok, "script must exit non-zero on ppupdate failure");
            let st = crate::upgrade::read_status(root);
            assert_eq!(st.state, "failed");
            assert_eq!(st.stage_step, "system");
            assert!(st.message.contains("签名"), "{}", st.message);
            assert!(os_stage_dir(root).join("system/paperplane-rg34xx-1.5.3.update").is_file());
            assert!(!root.join("Update/paperplane-rg34xx-1.5.3.update").exists());

            let fake_pp_ok = write_fake_pp(
                root,
                "#!/bin/sh\nprintf 'progress 100\\nready\\n'\nexit 0\n",
            );
            assert!(run_apply_script_for_test(root, &fake_pp_ok, true).unwrap());
            assert_eq!(crate::upgrade::read_status(root).state, "rebooting");
        }

        #[test]
        fn linksave_precheck_failure_rolls_back_l2_and_never_calls_ppupdate() {
            let card = tempfile::tempdir().unwrap();
            let rootfs = tempfile::tempdir().unwrap();
            put_kv(rootfs.path(), "1.5.2", "1.5.2");
            let root = card.path();
            seed_live_l2(root, "1.5.2", "before");
            fs::write(root.join("System/linkSlot/keep.txt"), b"keep-me").unwrap();

            stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.3"))).unwrap();
            let fake_pp = write_fake_pp(
                root,
                "#!/bin/sh\ntouch \"$0.called\"\necho ready\nexit 0\n",
            );
            let ok = run_apply_script_for_test(root, &fake_pp, false).unwrap();
            assert!(!ok);
            let st = crate::upgrade::read_status(root);
            assert_eq!(st.state, "failed");
            assert_eq!(st.stage_step, "app");
            assert!(!PathBuf::from(format!("{}.called", fake_pp.display())).exists(), "ppupdate must NOT run when L2 fails");
            assert_eq!(fs::read(root.join("System/linkSlot/bin/linkslot")).unwrap(), b"old-linkslot-before");
            assert_eq!(fs::read(root.join("System/linkSlot/keep.txt")).unwrap(), b"keep-me");
            assert!(fs::read_to_string(root.join("linkSlot/version.json")).unwrap().contains("1.5.2"));
            assert!(os_stage_dir(root).join("app/System/linkSlot/bin/linkslot").is_file(), "os-stage kept for retry");
        }

        #[test]
        fn rolled_back_reconcile_restores_l2_and_removes_new_only_files_and_stray_update() {
            let card = tempfile::tempdir().unwrap();
            let rootfs = tempfile::tempdir().unwrap();
            put_kv(rootfs.path(), "1.5.2", "1.5.2");
            let root = card.path();
            seed_live_l2(root, "1.5.2", "before");

            stage(root, rootfs.path(), &build_os_zip(&PkgSpec::new("1.5.3"))).unwrap();
            let fake_pp = write_fake_pp(root, "#!/bin/sh\nprintf 'progress 100\\nready\\n'\nexit 0\n");
            assert!(run_apply_script_for_test(root, &fake_pp, true).unwrap());
            assert_eq!(fs::read(root.join("System/linkSlot/bin/linkslot")).unwrap(), b"bin-linkslot");

            let mut s = crate::upgrade::read_status(root);
            reconcile_in(root, rootfs.path(), "boot-reverted", &mut s);
            assert_eq!(s.state, "rolled_back", "{}", s.message);
            assert_eq!(fs::read(root.join("System/linkSlot/bin/linkslot")).unwrap(), b"old-linkslot-before");
            assert!(root.join("System/linkSlot/version.txt").is_file());
            assert!(fs::read_to_string(root.join("linkSlot/version.json")).unwrap().contains("1.5.2"));
            assert!(!root.join("Update/paperplane-rg34xx-1.5.3.update").exists());
        }
    }

    /// Opt-in end-to-end check against a real zip produced by build-os-update.py.
    /// Skips silently unless SLOT_OS_REAL_ZIP_TEST points to a built *-update.zip.
    /// When SLOT_OS_REAL_STAGE_OUT is set, copies the card root produced by stage_file_in
    /// there so shell-level os_apply.sh tests can consume exact staged artifacts.
    #[test]
    fn real_built_zip_stages_cleanly_when_env_set() {
        fn copy_tree(src: &Path, dst: &Path) {
            fs::create_dir_all(dst).unwrap();
            for entry in fs::read_dir(src).unwrap() {
                let entry = entry.unwrap();
                let ty = entry.file_type().unwrap();
                let to = dst.join(entry.file_name());
                if ty.is_dir() {
                    copy_tree(&entry.path(), &to);
                } else if ty.is_file() {
                    fs::copy(entry.path(), &to).unwrap();
                }
            }
        }

        let Ok(zip) = std::env::var("SLOT_OS_REAL_ZIP_TEST") else {
            return;
        };
        let card = tempfile::tempdir().unwrap();
        let rootfs = tempfile::tempdir().unwrap();
        let cur_version = std::env::var("SLOT_OS_REAL_CUR_VERSION").unwrap_or_else(|_| "0.0.1".into());
        put_kv(rootfs.path(), &cur_version, "0.0.1");
        fs::create_dir_all(card.path().join("System/linkSlot/bin")).unwrap();
        fs::create_dir_all(card.path().join("linkSlot")).unwrap();
        fs::write(card.path().join("System/linkSlot/bin/linkslot"), b"old-linkslot").unwrap();
        fs::write(
            card.path().join("linkSlot/version.json"),
            format!("{{\"version\":\"{cur_version}\"}}"),
        )
        .unwrap();

        let st = stage_file_in(card.path(), Path::new(&zip), rootfs.path(), &|| Ok(()))
            .expect("real build-os-update.py zip must pass stage_file_in");
        assert_eq!(st.kind, KIND_OS);
        assert_eq!(st.state, "staged");
        assert_eq!(st.from_os_version, cur_version);
        assert_eq!(st.os_min, "0.0.1");
        assert!(
            compat_error_in(&st, rootfs.path()).is_none(),
            "expected compatible package from {cur_version}: {:?}",
            compat_error_in(&st, rootfs.path())
        );
        assert!(staged(card.path()).unwrap().is_some());
        assert!(os_stage_dir(card.path()).join("app/linkSlot/version.json").is_file());
        assert!(os_stage_dir(card.path()).join(&st.l1_path).is_file());

        if let Ok(out) = std::env::var("SLOT_OS_REAL_STAGE_OUT") {
            let out_path = PathBuf::from(out);
            if out_path.exists() {
                fs::remove_dir_all(&out_path).unwrap();
            }
            copy_tree(card.path(), &out_path);
        }
    }
}
