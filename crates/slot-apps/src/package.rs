//! `.lsa` 应用包（ZIP）的安装 / 更新 / 卸载。
//!
//! 安装流程：校验条目名与体积上限 → 流式解压到 `linkSlot/apps/.tmp-*` →
//! 复核清单、入口 ELF 与封面 → 旧目录改名 `.old-*` → 新目录 rename 到
//! `<id>` → 删除 `.old-*`。任何一步失败都清理临时目录并恢复旧版本；
//! `linkSlot/apps-data/<id>/`（用户数据）全程不碰。

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::catalog::{app_dir, app_data_dir, apps_root};
use crate::manifest::{validate_id, validate_rel_path, AppManifest, MANIFEST_FILE, MAX_MANIFEST_BYTES};

pub const LS_EXTENSION: &str = "lsa";
pub const MAX_ENTRIES: usize = 4096;
/// 解压后总大小上限（与 Web 上传的应用包硬上限 2 GiB 一致）。
pub const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// 单文件解压上限。
pub const MAX_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// 封面大小上限。
pub const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;

/// 数据目录在包里的保留名：这些目录落在 `linkSlot/apps-data/<id>/`，包里出现即拒绝。
const RESERVED_TOP_LEVEL: [&str; 3] = ["saves", "logs", "home"];

const COPY_BUFFER: usize = 64 * 1024;

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfKind {
    /// 带 `PT_INTERP`：经系统动态加载器（`/lib/ld-linux-aarch64.so.1`）启动。
    Dynamic,
    /// 静态链接：直接 exec。
    Static,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub manifest: AppManifest,
    /// 是否覆盖了旧版本（应用数据不受影响）。
    pub updated: bool,
    pub elf: ElfKind,
    /// 实际解压写入的字节数。
    pub installed_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallOutcome {
    pub id: String,
    pub removed_app: bool,
    pub removed_data: bool,
}

struct PlannedEntry {
    index: usize,
    name: String,
    is_dir: bool,
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tick = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{}", std::process::id(), nanos, tick)
}

/// 从磁盘上的 `.lsa` 文件安装（Web 上传 spool 后的正式路径）。
pub fn install_from_file(root: &Path, lsa_path: &Path, current_version: &str) -> Result<InstallOutcome, String> {
    let file = File::open(lsa_path).map_err(|e| format!("无法打开应用包：{e}"))?;
    install_from_reader(root, file, current_version)
}

/// 从任意可 seek 的流安装（测试用 `Cursor<Vec<u8>>`）。
pub fn install_from_reader<R: Read + Seek>(
    root: &Path,
    reader: R,
    current_version: &str,
) -> Result<InstallOutcome, String> {
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| format!("不是有效的 .lsa 应用包：{e}"))?;
    let plan = preflight(&mut archive)?;

    let apps = apps_root(root);
    fs::create_dir_all(&apps).map_err(|e| format!("无法创建应用目录：{e}"))?;
    let tmp = apps.join(format!(".tmp-{}", unique_suffix()));
    fs::create_dir(&tmp).map_err(|e| format!("无法创建临时目录：{e}"))?;

    let result = extract_and_swap(root, &apps, &tmp, &mut archive, &plan, current_version);
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}

fn preflight<R: Read + Seek>(archive: &mut zip::ZipArchive<R>) -> Result<Vec<PlannedEntry>, String> {
    let count = archive.len();
    if count == 0 {
        return Err("应用包为空".into());
    }
    if count > MAX_ENTRIES {
        return Err(format!("应用包条目超过 {MAX_ENTRIES} 个限制"));
    }

    let mut plan = Vec::with_capacity(count);
    let mut seen_names: HashMap<String, ()> = HashMap::new();
    let mut file_paths: HashSet<String> = HashSet::new();
    let mut dir_paths: HashSet<String> = HashSet::new();
    let mut declared_total: u64 = 0;
    let mut has_manifest = false;

    for index in 0..count {
        let file = archive
            .by_index(index)
            .map_err(|e| format!("读取应用包条目失败：{e}"))?;
        let raw_name = file.name().to_string();
        let is_dir = file.is_dir();
        if file.encrypted() {
            return Err(format!("应用包不能包含加密条目：{raw_name}"));
        }
        let name = if is_dir {
            raw_name.strip_suffix('/').unwrap_or(&raw_name).to_string()
        } else {
            raw_name.clone()
        };
        validate_rel_path(&name).map_err(|e| format!("应用包条目不合法：{e}"))?;

        let lower = name.to_lowercase();
        if seen_names.insert(lower.clone(), ()).is_some() {
            return Err(format!("应用包包含重复条目或大小写冲突：{name}"));
        }
        // `saves` / `logs` / `home` 只能出现在 apps-data，不能随包携带。
        let top = lower.split('/').next().unwrap_or("");
        if RESERVED_TOP_LEVEL.contains(&top) {
            return Err(format!("应用包不能包含保留目录或名称：{name}"));
        }

        if is_dir {
            dir_paths.insert(lower);
        } else {
            if lower == "app.json" {
                let size = file.size();
                if size > MAX_MANIFEST_BYTES {
                    return Err(format!(
                        "app.json 超过 {} KiB 限制",
                        MAX_MANIFEST_BYTES / 1024
                    ));
                }
                has_manifest = true;
            }
            let size = file.size();
            if size > MAX_SINGLE_FILE_BYTES {
                return Err(format!(
                    "应用包内单文件超过 {} MiB：{name}",
                    MAX_SINGLE_FILE_BYTES / (1024 * 1024)
                ));
            }
            declared_total = declared_total.saturating_add(size);
            if declared_total > MAX_TOTAL_BYTES {
                return Err(format!(
                    "应用包解压后超过 {} MiB 限制",
                    MAX_TOTAL_BYTES / (1024 * 1024)
                ));
            }
            file_paths.insert(lower);
        }
        plan.push(PlannedEntry {
            index,
            name,
            is_dir,
        });
    }

    if !has_manifest {
        return Err(format!("应用包缺少 {MANIFEST_FILE}"));
    }

    // 文件与目录不能同名（含大小写不敏感），也不能出现"文件当目录用"。
    let mut prefixes: HashSet<String> = dir_paths.clone();
    for path in &file_paths {
        let mut cursor = path.as_str();
        while let Some(pos) = cursor.rfind('/') {
            cursor = &cursor[..pos];
            prefixes.insert(cursor.to_string());
        }
    }
    for file in &file_paths {
        if dir_paths.contains(file) || prefixes.contains(file) {
            return Err(format!("应用包路径冲突：{file}"));
        }
    }

    Ok(plan)
}

fn extract_and_swap<R: Read + Seek>(
    root: &Path,
    apps: &Path,
    tmp: &Path,
    archive: &mut zip::ZipArchive<R>,
    plan: &[PlannedEntry],
    current_version: &str,
) -> Result<InstallOutcome, String> {
    let mut buffer = vec![0u8; COPY_BUFFER];
    let mut written_total: u64 = 0;

    for item in plan {
        let mut file = archive
            .by_index(item.index)
            .map_err(|e| format!("读取应用包条目失败（{}）：{e}", item.name))?;
        let dest = tmp.join(&item.name);
        if item.is_dir {
            fs::create_dir_all(&dest).map_err(|e| format!("创建目录失败（{}）：{e}", item.name))?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建目录失败（{}）：{e}", item.name))?;
        }
        let mut out = File::create(&dest).map_err(|e| format!("写入失败（{}）：{e}", item.name))?;
        let mut written_here: u64 = 0;
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|e| format!("解压失败（{}）：{e}", item.name))?;
            if read == 0 {
                break;
            }
            written_here = written_here.saturating_add(read as u64);
            if written_here > MAX_SINGLE_FILE_BYTES {
                return Err(format!(
                    "应用包内单文件超过 {} MiB：{}",
                    MAX_SINGLE_FILE_BYTES / (1024 * 1024),
                    item.name
                ));
            }
            if item.name == MANIFEST_FILE && written_here > MAX_MANIFEST_BYTES {
                return Err(format!(
                    "app.json 超过 {} KiB 限制",
                    MAX_MANIFEST_BYTES / 1024
                ));
            }
            written_total = written_total.saturating_add(read as u64);
            if written_total > MAX_TOTAL_BYTES {
                return Err(format!(
                    "应用包解压后超过 {} MiB 限制",
                    MAX_TOTAL_BYTES / (1024 * 1024)
                ));
            }
            out.write_all(&buffer[..read])
                .map_err(|e| format!("写入失败（{}）：{e}", item.name))?;
        }
        out.flush().map_err(|e| format!("写入失败（{}）：{e}", item.name))?;
    }

    // 清单复核。
    let manifest_bytes = fs::read(tmp.join(MANIFEST_FILE))
        .map_err(|e| format!("读取 {MANIFEST_FILE} 失败：{e}"))?;
    let manifest = AppManifest::parse(&manifest_bytes)?;
    let id = manifest.id.clone();
    if manifest.needs_newer_app(current_version) {
        return Err(format!(
            "应用要求 linkSlot v{}，当前 v{}",
            manifest.min_app_version.as_deref().unwrap_or(""),
            current_version
        ));
    }

    // 入口 ELF 复核。
    let program_path = tmp.join(&manifest.entry.program);
    if !program_path.is_file() {
        return Err(format!("入口程序不存在：{}", manifest.entry.program));
    }
    let elf = probe_aarch64_elf(&program_path)?;

    // 封面复核。
    if manifest.declares_cover() {
        let cover = tmp.join(manifest.cover_rel());
        let meta = fs::metadata(&cover)
            .map_err(|_| format!("封面文件不存在：{}", manifest.cover_rel()))?;
        if !meta.is_file() {
            return Err(format!("封面不是普通文件：{}", manifest.cover_rel()));
        }
        if meta.len() > MAX_COVER_BYTES {
            return Err(format!(
                "封面超过 {} MiB：{}",
                MAX_COVER_BYTES / (1024 * 1024),
                manifest.cover_rel()
            ));
        }
    }

    // 配置页复核（可选；声明了就必须是应用目录内的普通文件）。
    if let Some(rel) = manifest.config_page_rel() {
        let page = tmp.join(rel);
        let meta = fs::symlink_metadata(&page)
            .map_err(|_| format!("配置页不存在：{rel}"))?;
        if !meta.is_file() {
            return Err(format!("配置页不是普通文件：{rel}"));
        }
    }

    // 原子替换：旧目录先让位，新目录 rename 上位；失败恢复旧目录。
    let target = apps.join(&id);
    let old = apps.join(format!(".old-{id}-{}", unique_suffix()));
    let updated = target.exists();
    if updated {
        fs::rename(&target, &old).map_err(|e| format!("备份旧版本失败：{e}"))?;
    }
    if let Err(error) = fs::rename(tmp, &target) {
        if updated {
            let _ = fs::rename(&old, &target);
        }
        return Err(format!("安装失败（写入应用目录）：{error}"));
    }
    if updated {
        let _ = fs::remove_dir_all(&old);
    }

    // 让 `catalog::scan` 之后立即生效（不需要额外缓存）。
    let _ = root;

    Ok(InstallOutcome {
        manifest,
        updated,
        elf,
        installed_bytes: written_total,
    })
}

/// 卸载应用：只删 `linkSlot/apps/<id>/`；`delete_data` 时同时删 `linkSlot/apps-data/<id>/`。
pub fn uninstall(root: &Path, id: &str, delete_data: bool) -> Result<UninstallOutcome, String> {
    validate_id(id)?;
    let app = app_dir(root, id);
    let data = app_data_dir(root, id);
    let had_app = app.exists();
    let had_data = data.exists();
    if !had_app && !had_data {
        return Err(format!("应用未安装：{id}"));
    }
    if !had_app && !delete_data {
        return Err(format!("应用未安装：{id}"));
    }
    let mut removed_app = false;
    let mut removed_data = false;
    if had_app {
        fs::remove_dir_all(&app).map_err(|e| format!("卸载应用失败：{e}"))?;
        removed_app = true;
    }
    if delete_data && had_data {
        fs::remove_dir_all(&data).map_err(|e| format!("删除应用数据失败：{e}"))?;
        removed_data = true;
    }
    Ok(UninstallOutcome {
        id: id.to_string(),
        removed_app,
        removed_data,
    })
}

/// 清掉 `linkSlot/apps/` 下由崩溃/断电残留的 `.tmp-*` / `.old-*` 目录。
pub fn cleanup_stale(root: &Path) -> usize {
    let apps = apps_root(root);
    let Ok(reader) = fs::read_dir(&apps) else {
        return 0;
    };
    let mut removed = 0;
    for entry in reader.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !(name.starts_with(".tmp-") || name.starts_with(".old-")) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() && fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 探测入口程序：必须是 64 位小端 aarch64 ELF。
/// 带 `PT_INTERP` 返回 [`ElfKind::Dynamic`]（经加载器启动），否则 [`ElfKind::Static`]。
pub fn probe_aarch64_elf(path: &Path) -> Result<ElfKind, String> {
    let mut file = File::open(path).map_err(|e| format!("无法打开入口程序：{e}"))?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)
        .map_err(|_| "入口程序不是有效的 ELF 文件（文件过短）".to_string())?;
    if &header[0..4] != b"\x7fELF" {
        return Err("入口程序不是 ELF 可执行文件".into());
    }
    if header[4] != 2 {
        return Err("仅支持 64 位 ELF 应用".into());
    }
    if header[5] != 1 {
        return Err("仅支持小端 ELF 应用".into());
    }
    let machine = u16::from_le_bytes([header[18], header[19]]);
    if machine != 183 {
        return Err(format!("仅支持 aarch64 应用（入口 e_machine={machine}）"));
    }
    let phoff = u64::from_le_bytes(header[32..40].try_into().unwrap());
    let phentsize = u16::from_le_bytes([header[54], header[55]]) as usize;
    let phnum = u16::from_le_bytes([header[56], header[57]]) as usize;
    if phnum == 0 {
        return Err("ELF 缺少程序头".into());
    }
    if phnum > 128 {
        return Err("ELF 程序头数量异常".into());
    }
    if phentsize < 56 {
        return Err("ELF 程序头尺寸异常".into());
    }
    let header_len = phentsize
        .checked_mul(phnum)
        .ok_or_else(|| "ELF 程序头表过大".to_string())?;
    if header_len > 128 * 256 {
        return Err("ELF 程序头表过大".into());
    }
    file.seek(SeekFrom::Start(phoff))
        .map_err(|e| format!("读取 ELF 程序头失败：{e}"))?;
    let mut table = vec![0u8; header_len];
    file.read_exact(&mut table)
        .map_err(|_| "ELF 程序头表不完整".to_string())?;
    for i in 0..phnum {
        let base = i * phentsize;
        let p_type = u32::from_le_bytes(table[base..base + 4].try_into().unwrap());
        if p_type == 3 {
            // PT_INTERP
            return Ok(ElfKind::Dynamic);
        }
    }
    Ok(ElfKind::Static)
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::catalog;
    use std::io::Cursor;

    /// 最小 aarch64 ELF：64 字节头 + 若干 56 字节程序头。
    pub(crate) fn elf_bytes(machine: u16, dynamic: bool) -> Vec<u8> {
        let mut out = vec![0u8; 64];
        out[0..4].copy_from_slice(b"\x7fELF");
        out[4] = 2; // 64-bit
        out[5] = 1; // little-endian
        out[6] = 1;
        out[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
        out[18..20].copy_from_slice(&machine.to_le_bytes());
        out[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
        out[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
        out[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
        out[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum
        // PT_LOAD 程序头
        let mut load = [0u8; 56];
        load[0..4].copy_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&load);
        // PT_INTERP（仅动态）或第二个 PT_LOAD（静态）
        let mut second = [0u8; 56];
        second[0..4].copy_from_slice(&(if dynamic { 3u32 } else { 1u32 }).to_le_bytes());
        out.extend_from_slice(&second);
        out
    }

    pub(crate) fn app_manifest(id: &str, extra: &str) -> String {
        format!(
            r#"{{"schema":1,"id":"{id}","name":"App {id}","version":"1.0.0","entry":{{"program":"bin/run"}}{extra}}}"#
        )
    }

    pub(crate) fn build_lsa(files: &[(&str, &[u8])]) -> Vec<u8> {
        use zip::write::SimpleFileOptions;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in files {
            if let Some(dir) = name.strip_suffix('/') {
                writer.add_directory(dir.to_string(), options).unwrap();
            } else {
                writer.start_file((*name).to_string(), options).unwrap();
                writer.write_all(bytes).unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    pub(crate) fn valid_lsa(id: &str) -> Vec<u8> {
        let manifest = app_manifest(id, "");
        let elf = elf_bytes(183, true);
        build_lsa(&[
            ("app.json", manifest.as_bytes()),
            ("bin/run", &elf),
        ])
    }

    fn install(root: &Path, bytes: Vec<u8>) -> Result<InstallOutcome, String> {
        install_from_reader(root, Cursor::new(bytes), "1.5.0")
    }

    #[test]
    fn installs_a_package_and_catalog_sees_it() {
        let root = tempfile::tempdir().unwrap();
        let outcome = install(root.path(), valid_lsa("demo")).unwrap();
        assert_eq!(outcome.manifest.id, "demo");
        assert_eq!(outcome.elf, ElfKind::Dynamic);
        assert!(!outcome.updated);
        assert!(outcome.installed_bytes > 0);
        let catalog = catalog::scan(root.path(), "1.5.0");
        assert_eq!(catalog.apps.len(), 1);
        assert_eq!(catalog.apps[0].id, "demo");
        assert!(catalog.broken.is_empty());
        assert!(catalog.apps[0].data_dir.ends_with("linkSlot/apps-data/demo"));
        // 临时目录已清理。
        let leftovers: Vec<_> = fs::read_dir(apps_root(root.path()))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp dirs: {leftovers:?}");
    }

    #[test]
    fn update_replaces_payload_but_keeps_user_data() {
        let root = tempfile::tempdir().unwrap();
        install(root.path(), valid_lsa("demo")).unwrap();
        let saves = catalog::saves_dir(root.path(), "demo");
        fs::create_dir_all(&saves).unwrap();
        fs::write(saves.join("slot.sol"), b"save").unwrap();

        let manifest_v2 = app_manifest("demo", "").replace("1.0.0", "2.0.0");
        let elf = elf_bytes(183, true);
        let outcome = install(
            root.path(),
            build_lsa(&[
                ("app.json", manifest_v2.as_bytes()),
                ("bin/run", &elf),
                ("res/new.txt", b"new"),
            ]),
        )
        .unwrap();
        assert!(outcome.updated);
        assert_eq!(outcome.manifest.version, "2.0.0");
        assert_eq!(
            fs::read(saves.join("slot.sol")).unwrap(),
            b"save",
            "app data must survive updates"
        );
        let entry = catalog::load(root.path(), "demo", "1.5.0").unwrap();
        assert_eq!(entry.manifest.version, "2.0.0");
        assert!(entry.has_data);
    }

    #[test]
    fn rejects_zip_slip_and_bad_paths() {
        let root = tempfile::tempdir().unwrap();
        let elf = elf_bytes(183, true);
        for bad in ["../evil", "bin/../../evil", "/abs/evil", "bin\\evil", ".hidden/x", "C:/evil"] {
            let manifest = app_manifest("demo", "");
            let bytes = build_lsa(&[("app.json", manifest.as_bytes()), ("bin/run", &elf), (bad, b"x")]);
            let err = install(root.path(), bytes).unwrap_err();
            assert!(
                err.contains("不合法") || err.contains("保留"),
                "unexpected error for {bad:?}: {err}"
            );
            assert!(!app_dir(root.path(), "demo").exists());
        }
    }

    #[test]
    fn rejects_case_collisions_and_duplicates() {
        let root = tempfile::tempdir().unwrap();
        let elf = elf_bytes(183, true);
        let manifest = app_manifest("demo", "");
        let bytes = build_lsa(&[
            ("app.json", manifest.as_bytes()),
            ("bin/run", &elf),
            ("bin/RUN", b"other"),
        ]);
        let err = install(root.path(), bytes).unwrap_err();
        assert!(err.contains("重复") || err.contains("大小写"), "{err}");
    }

    #[test]
    fn rejects_reserved_data_dirs_in_package() {
        let root = tempfile::tempdir().unwrap();
        let elf = elf_bytes(183, true);
        let manifest = app_manifest("demo", "");
        for reserved in ["saves/slot.sol", "logs/app.log", "home/cfg"] {
            let bytes = build_lsa(&[
                ("app.json", manifest.as_bytes()),
                ("bin/run", &elf),
                (reserved, b"x"),
            ]);
            let err = install(root.path(), bytes).unwrap_err();
            assert!(err.contains("保留"), "{err}");
        }
    }

    #[test]
    fn rejects_missing_or_wrong_arch_entry() {
        let root = tempfile::tempdir().unwrap();
        let manifest = app_manifest("demo", "");
        // 缺 app.json
        let err = install(root.path(), build_lsa(&[("bin/run", &elf_bytes(183, true))])).unwrap_err();
        assert!(err.contains("app.json"), "{err}");
        // 缺入口
        let err = install(root.path(), build_lsa(&[("app.json", manifest.as_bytes())])).unwrap_err();
        assert!(err.contains("入口程序不存在"), "{err}");
        // x86_64 ELF
        let x86 = elf_bytes(62, true);
        let err = install(
            root.path(),
            build_lsa(&[("app.json", manifest.as_bytes()), ("bin/run", &x86)]),
        )
        .unwrap_err();
        assert!(err.contains("aarch64"), "{err}");
        // 不是 ELF
        let err = install(
            root.path(),
            build_lsa(&[("app.json", manifest.as_bytes()), ("bin/run", b"#!/bin/sh\n")]),
        )
        .unwrap_err();
        assert!(err.contains("ELF"), "{err}");
    }

    #[test]
    fn rejects_min_app_version_above_current() {
        let root = tempfile::tempdir().unwrap();
        let manifest = app_manifest("future", r#","min_app_version":"9.0.0""#);
        let bytes = build_lsa(&[
            ("app.json", manifest.as_bytes()),
            ("bin/run", &elf_bytes(183, true)),
        ]);
        let err = install(root.path(), bytes).unwrap_err();
        assert!(err.contains("要求 linkSlot"), "{err}");
        assert!(!app_dir(root.path(), "future").exists());
    }

    #[test]
    fn config_page_is_validated_when_declared() {
        let root = tempfile::tempdir().unwrap();
        let manifest = app_manifest("cfg", r#","config_page":"web/config.html""#);
        let missing = build_lsa(&[
            ("app.json", manifest.as_bytes()),
            ("bin/run", &elf_bytes(183, true)),
        ]);
        let err = install(root.path(), missing).unwrap_err();
        assert!(err.contains("配置页不存在"), "{err}");
        assert!(!app_dir(root.path(), "cfg").exists());

        let with_page = build_lsa(&[
            ("app.json", manifest.as_bytes()),
            ("bin/run", &elf_bytes(183, true)),
            ("web/config.html", b"<!doctype html><title>cfg</title>"),
            ("web/app.js", b"console.log('ok')"),
        ]);
        let outcome = install(root.path(), with_page).unwrap();
        assert_eq!(outcome.manifest.config_page_rel(), Some("web/config.html"));
        assert!(app_dir(root.path(), "cfg").join("web/config.html").is_file());
    }

    #[test]
    fn failed_update_keeps_previous_version() {
        let root = tempfile::tempdir().unwrap();
        install(root.path(), valid_lsa("demo")).unwrap();
        // 坏包（入口不是 ELF）覆盖同 id：旧版本必须原样保留。
        let manifest = app_manifest("demo", "").replace("1.0.0", "2.0.0");
        let err = install(
            root.path(),
            build_lsa(&[("app.json", manifest.as_bytes()), ("bin/run", b"junk")]),
        )
        .unwrap_err();
        assert!(err.contains("ELF"), "{err}");
        let entry = catalog::load(root.path(), "demo", "1.5.0").unwrap();
        assert_eq!(entry.manifest.version, "1.0.0");
    }

    #[test]
    fn uninstall_keeps_or_deletes_data() {
        let root = tempfile::tempdir().unwrap();
        install(root.path(), valid_lsa("demo")).unwrap();
        let saves = catalog::saves_dir(root.path(), "demo");
        fs::create_dir_all(&saves).unwrap();
        fs::write(saves.join("slot.sol"), b"save").unwrap();

        let outcome = uninstall(root.path(), "demo", false).unwrap();
        assert!(outcome.removed_app);
        assert!(!outcome.removed_data);
        assert!(!app_dir(root.path(), "demo").exists());
        assert!(saves.join("slot.sol").is_file(), "data kept by default");
        assert!(catalog::scan(root.path(), "1.5.0").apps.is_empty());

        // 只删数据（应用已不在）。
        let outcome = uninstall(root.path(), "demo", true).unwrap();
        assert!(!outcome.removed_app);
        assert!(outcome.removed_data);
        assert!(!app_data_dir(root.path(), "demo").exists());
        assert!(uninstall(root.path(), "demo", false).is_err());
        assert!(uninstall(root.path(), "../x", true).is_err());
    }

    #[test]
    fn package_size_caps_are_two_gib_total_and_256_mib_per_file() {
        assert_eq!(MAX_TOTAL_BYTES, 2 * 1024 * 1024 * 1024);
        assert_eq!(MAX_SINGLE_FILE_BYTES, 256 * 1024 * 1024);
    }

    #[test]
    fn rejects_big_packages() {
        let root = tempfile::tempdir().unwrap();
        // 声明一个超过单文件上限的条目：用超大零缓冲区会占内存，这里直接构造
        // 一个超限清单大小的 app.json 即可触发 manifest 限制。
        let manifest = app_manifest("demo", "");
        let big_manifest = format!("{}{}", manifest, " ".repeat((MAX_MANIFEST_BYTES as usize) + 1));
        let err = install(
            root.path(),
            build_lsa(&[
                ("app.json", big_manifest.as_bytes()),
                ("bin/run", &elf_bytes(183, true)),
            ]),
        )
        .unwrap_err();
        assert!(err.contains("app.json"), "{err}");
    }

    #[test]
    fn cleanup_stale_removes_hidden_temp_dirs_only() {
        let root = tempfile::tempdir().unwrap();
        install(root.path(), valid_lsa("demo")).unwrap();
        fs::create_dir_all(apps_root(root.path()).join(".tmp-1")).unwrap();
        fs::create_dir_all(apps_root(root.path()).join(".old-demo-2")).unwrap();
        fs::create_dir_all(apps_root(root.path()).join(".incoming")).unwrap();
        assert_eq!(cleanup_stale(root.path()), 2);
        assert!(app_dir(root.path(), "demo").is_dir());
        assert!(apps_root(root.path()).join(".incoming").is_dir());
    }

    #[test]
    fn probes_static_and_dynamic_elf() {
        let dir = tempfile::tempdir().unwrap();
        let dyn_path = dir.path().join("dyn");
        fs::write(&dyn_path, elf_bytes(183, true)).unwrap();
        assert_eq!(probe_aarch64_elf(&dyn_path).unwrap(), ElfKind::Dynamic);
        let stat_path = dir.path().join("stat");
        fs::write(&stat_path, elf_bytes(183, false)).unwrap();
        assert_eq!(probe_aarch64_elf(&stat_path).unwrap(), ElfKind::Static);
    }
}