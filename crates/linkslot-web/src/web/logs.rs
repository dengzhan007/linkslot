//! `GET /api/logs/export`: one stored zip with every log the device has, so a
//! crash or a failed boot can be handed over in a single file. The name
//! carries the machine and the local time, e.g. `rg34xx_20261029223000_log.zip`.
//!
//! The archive holds:
//! * `linkSlot/Logs/**` — all linkSlot logs (the one log directory);
//! * `linkSlot/version.json` — the version manifest (which build reported it);

//! * `PaperPlane/logs/**` — PaperPlane's own boot records on GAMES (system
//!   owned, written by `/lib/paperplane/logger.sh` / `boot-record.sh`);
//! * `PaperPlane/run/**` — PaperPlane's per-boot runtime files from
//!   `$PAPERPLANE_RUN` (`/run/paperplane`: `frontend.log`, `frontend_reason`,
//!   `*.err`, ...), which live in tmpfs and would otherwise be lost on power
//!   off;
//! * `linkSlot/apps-data/<id>/logs/**` — the app cartridges' own logs
//!   (`app.log`: supervisor session header, app stdout/stderr), so a cartridge
//!   that hangs or fails at launch brings its evidence along.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::web::http::{self, Response};
use crate::web::Shared;

/// One huge log is still worth its tail, but not its whole size on a card that
/// is also the game library.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Whole-archive cap; the browser has to hold this in memory.
const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;

/// PaperPlane's per-boot runtime directory (`PAPERPLANE_RUN`, `/run/paperplane`
/// on the handheld).  The frontend exports `PAPERPLANE_RUN`; without it, use
/// the standard mount point when it exists.
fn paperplane_run_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PAPERPLANE_RUN") {
        let path = PathBuf::from(dir);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    let default = PathBuf::from("/run/paperplane");
    default.is_dir().then_some(default)
}

pub(crate) fn export(shared: &Shared) -> Response {
    export_with(shared, paperplane_run_dir().as_deref())
}

fn export_with(shared: &Shared, paperplane_run: Option<&Path>) -> Response {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total = 0u64;
    collect(&shared.root.join("linkSlot/Logs"), "linkSlot/Logs", &mut files, &mut total);

    // The version manifest places the logs (which build reported the crash).
    if let Ok(bytes) = std::fs::read(shared.root.join("linkSlot/version.json")) {
        if bytes.len() as u64 <= MAX_FILE_BYTES {
            files.push(("linkSlot/version.json".to_string(), bytes));
        }
    }
    // PaperPlane's own boot records on GAMES (system owned).
    collect(
        &shared.root.join("PaperPlane/logs"),
        "PaperPlane/logs",
        &mut files,
        &mut total,
    );
    // PaperPlane's per-boot runtime logs in tmpfs (`/run/paperplane`).
    if let Some(run) = paperplane_run {
        collect(run, "PaperPlane/run", &mut files, &mut total);
    }
    // 应用卡带自己的日志（`linkSlot/apps-data/<id>/logs/`，如 app.log）。
    let apps_data = shared.root.join("linkSlot/apps-data");
    if let Ok(entries) = std::fs::read_dir(&apps_data) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let id = entry.file_name().to_string_lossy().to_string();
            collect(
                &entry.path().join("logs"),
                &format!("linkSlot/apps-data/{id}/logs"),
                &mut files,
                &mut total,
            );
        }
    }
    if files.is_empty() {
        return Response::error(404, "没有可导出的日志");
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let body = zip_stored(&files);
    let name = format!(
        "{}_{}_log.zip",
        slot_device::DeviceInfo::current().slug(),
        stamp(shared)
    );
    Response::new(200, "application/zip", body)
        .with_header(
            "Content-Disposition",
            http::content_disposition("attachment", &name),
        )
        .with_header("Cache-Control", "no-store")
}

/// `POST /api/logs/clear`: truncate every regular file under `Logs/` (including
/// `crash/`) in place. The files stay so the processes that already write them
/// keep appending (`diag` opens with `append`, stderr is redirected with `>>`);
/// symlinks and non-files are left alone. `freed` is the size before truncation.
pub(crate) fn clear(shared: &Shared) -> Response {
    let mut cleared = 0u64;
    let mut freed = 0u64;
    let mut failed = 0u64;
    clear_dir(
        &shared.root.join("linkSlot/Logs"),
        &mut cleared,
        &mut freed,
        &mut failed,
    );
    Response::json(
        200,
        json!({
            "cleared": cleared,
            "freed": freed,
            "failed": failed,
        }),
    )
}

fn clear_dir(dir: &Path, cleared: &mut u64, freed: &mut u64, failed: &mut u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            clear_dir(&path, cleared, freed, failed);
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let before = meta.len();
        let truncated = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(0));
        match truncated {
            Ok(()) => {
                *cleared += 1;
                *freed += before;
            }
            Err(_) => *failed += 1,
        }
    }
}

fn collect(dir: &Path, prefix: &str, files: &mut Vec<(String, Vec<u8>)>, total: &mut u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let relative = format!("{prefix}/{name}");
        if meta.is_dir() {
            collect(&path, &relative, files, total);
            continue;
        }
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES || *total + meta.len() > MAX_TOTAL_BYTES
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if *total + bytes.len() as u64 > MAX_TOTAL_BYTES {
            continue;
        }
        *total += bytes.len() as u64;
        files.push((relative, bytes));
    }
}

/// `YYYYMMDDHHMMSS` in the card's local time (`linkSlot/Config/slot.state` carries the
/// offset), the same convention the log file names use.
fn stamp(shared: &Shared) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let offset = i64::from(slot_store::read_slot_state(&shared.root).utc_offset_min);
    slot_store::format_stamp(secs + offset * 60)
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}

/// A zip without compression: logs are text and the archive is stored once, so
/// a tiny writer beats pulling in a compressor for this one button.
fn zip_stored(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let crc = crc32fast::hash(data);
        let size = data.len() as u32;
        let name_bytes = name.as_bytes();
        let offset = out.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        // extra length, comment length, disk start, internal attributes
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        // External attributes are four bytes; the old two-byte field shifted
        // every following central header by two bytes and made the archive
        // unreadable for standard zip tools.
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use crate::web::test_support::{request, test_shared};
    use crate::web::http::Method;

    #[test]
    fn the_exported_archive_parses_with_a_standard_zip_reader() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot/Logs/crash")).unwrap();
        std::fs::write(dir.path().join("linkSlot/Logs/linkSlot.log"), b"link line\n").unwrap();
        std::fs::write(dir.path().join("linkSlot/Logs/crash/cores.log"), b"signal 11\n").unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot")).unwrap();
        std::fs::write(dir.path().join("linkSlot/version.json"), b"{\"version\":\"0.1.25\"}").unwrap();
        let shared = test_shared(dir.path().to_path_buf());
        // No PaperPlane directories here: only linkSlot logs and the manifest.
        let response = super::export_with(&shared, None);
        assert_eq!(response.status, 200);

        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(response.body))
            .expect("the log archive is not a valid zip");
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "linkSlot/Logs/crash/cores.log".to_string(),
                "linkSlot/Logs/linkSlot.log".to_string(),
                "linkSlot/version.json".to_string(),
            ]
        );
        let mut text = String::new();
        use std::io::Read;
        archive
            .by_name("linkSlot/Logs/linkSlot.log")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "link line\n");
    }

    #[test]
    fn the_archive_is_a_zip_named_after_the_machine_and_the_time() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot/Logs/crash")).unwrap();
        std::fs::write(dir.path().join("linkSlot/Logs/linkSlot.log"), b"link line\n").unwrap();
        std::fs::write(dir.path().join("linkSlot/Logs/crash/cores.log"), b"signal 11\n").unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot")).unwrap();
        std::fs::write(dir.path().join("linkSlot/version.json"), b"{\"version\":\"0.1.25\"}").unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot/Config")).unwrap();
        std::fs::write(dir.path().join("linkSlot/Config/config.toml"), b"secret").unwrap();
        let shared = test_shared(dir.path().to_path_buf());

        let response = super::export_with(&shared, None);
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..4], b"PK\x03\x04", "not a zip");
        let disposition = response
            .headers
            .iter()
            .find(|(name, _)| name == "Content-Disposition")
            .map(|(_, value)| value.clone())
            .expect("no Content-Disposition");
        assert!(
            disposition.contains("_log.zip"),
            "the name lost the suffix: {disposition}"
        );
        assert!(
            disposition.contains(&format!("_{}_", super::stamp(&shared))),
            "the name lost the timestamp: {disposition}"
        );
        for name in ["linkSlot/Logs/linkSlot.log", "linkSlot/Logs/crash/cores.log", "linkSlot/version.json"] {
            assert!(
                response
                    .body
                    .windows(name.len())
                    .any(|window| window == name.as_bytes()),
                "the archive is missing {name}"
            );
        }
        assert!(
            !response
                .body
                .windows(b"secret".len())
                .any(|window| window == b"secret"),
            "the WebDAV config leaked into the archive"
        );

        // And it really is a readable zip: count the central directory entries.
        let entries = u16::from_le_bytes([
            response.body[response.body.len() - 12],
            response.body[response.body.len() - 11],
        ]);
        assert_eq!(entries, 3, "unexpected entry count");
        let _ = request(Method::Get, "/api/logs/export", "");
    }

    #[test]
    fn the_export_includes_paperplane_boot_records_and_runtime_logs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot/Logs")).unwrap();
        std::fs::write(dir.path().join("linkSlot/Logs/slot.log"), b"slot line\n").unwrap();
        // PaperPlane's boot record on GAMES (system owned).
        std::fs::create_dir_all(dir.path().join("PaperPlane/logs")).unwrap();
        std::fs::write(dir.path().join("PaperPlane/logs/boot-1.txt"), b"boot record\n").unwrap();
        // PaperPlane's per-boot runtime files (tmpfs /run/paperplane).
        let run = tempfile::tempdir().unwrap();
        std::fs::write(run.path().join("frontend.log"), b"frontend out\n").unwrap();
        std::fs::write(run.path().join("frontend_reason"), b"display: failed\n").unwrap();
        std::fs::write(run.path().join("modules.err"), b"insmod: failed\n").unwrap();
        std::fs::create_dir_all(run.path().join("readers")).unwrap();
        std::fs::write(run.path().join("readers/1"), b"reader\n").unwrap();
        let shared = test_shared(dir.path().to_path_buf());

        let response = super::export_with(&shared, Some(run.path()));
        assert_eq!(response.status, 200);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(response.body))
            .expect("the log archive is not a valid zip");
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "PaperPlane/logs/boot-1.txt".to_string(),
                "PaperPlane/run/frontend.log".to_string(),
                "PaperPlane/run/frontend_reason".to_string(),
                "PaperPlane/run/modules.err".to_string(),
                "PaperPlane/run/readers/1".to_string(),
                "linkSlot/Logs/slot.log".to_string(),
            ]
        );
        let mut boot = String::new();
        use std::io::Read;
        archive
            .by_name("PaperPlane/logs/boot-1.txt")
            .unwrap()
            .read_to_string(&mut boot)
            .unwrap();
        assert_eq!(boot, "boot record\n");
        let mut reason = String::new();
        archive
            .by_name("PaperPlane/run/frontend_reason")
            .unwrap()
            .read_to_string(&mut reason)
            .unwrap();
        assert_eq!(reason, "display: failed\n");
    }

    #[test]
    fn the_export_includes_app_cartridge_logs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot/Logs")).unwrap();
        std::fs::write(dir.path().join("linkSlot/Logs/slot.log"), b"slot line\n").unwrap();
        let app_logs = dir.path().join("linkSlot/apps-data/poketool/logs");
        std::fs::create_dir_all(&app_logs).unwrap();
        std::fs::write(app_logs.join("app.log"), b"--- poketool ---\nstart 0.2.0\n").unwrap();
        // 应用数据目录里除 logs 以外的文件（存档、银行数据）不进日志包
        let bank = dir.path().join("linkSlot/apps-data/poketool/bank");
        std::fs::create_dir_all(&bank).unwrap();
        std::fs::write(bank.join("boxes.json"), b"{\"names\":[\"secret\"]}").unwrap();
        let shared = test_shared(dir.path().to_path_buf());

        let response = super::export_with(&shared, None);
        assert_eq!(response.status, 200);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(response.body))
            .expect("the log archive is not a valid zip");
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "linkSlot/Logs/slot.log".to_string(),
                "linkSlot/apps-data/poketool/logs/app.log".to_string(),
            ]
        );
        let mut text = String::new();
        use std::io::Read;
        archive
            .by_name("linkSlot/apps-data/poketool/logs/app.log")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "--- poketool ---\nstart 0.2.0\n");
    }

    #[test]
    fn an_export_with_only_paperplane_logs_is_not_empty() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("PaperPlane/logs")).unwrap();
        std::fs::write(dir.path().join("PaperPlane/logs/boot.txt"), b"only\n").unwrap();
        let shared = test_shared(dir.path().to_path_buf());
        let response = super::export_with(&shared, None);
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..4], b"PK\x03\x04", "not a zip");
    }

    #[test]
    fn clearing_truncates_every_log_and_keeps_the_files_and_the_config() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("linkSlot/Logs");
        std::fs::create_dir_all(logs.join("crash")).unwrap();
        std::fs::write(logs.join("linkSlot.log"), b"link line\n").unwrap();
        std::fs::write(logs.join("slot.log"), b"second\n").unwrap();
        std::fs::write(logs.join("crash/cores.log"), b"signal\n").unwrap();
        std::fs::create_dir_all(dir.path().join("linkSlot/Config")).unwrap();
        std::fs::write(
            dir.path().join("linkSlot/Config/config.toml"),
            b"secret",
        )
        .unwrap();
        let shared = test_shared(dir.path().to_path_buf());

        let response = super::clear(&shared);
        assert_eq!(response.status, 200);
        let value: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(value["cleared"].as_u64(), Some(3));
        assert_eq!(value["failed"].as_u64(), Some(0));
        assert!(value["freed"].as_u64().unwrap() > 0);
        for path in [
            logs.join("linkSlot.log"),
            logs.join("slot.log"),
            logs.join("crash/cores.log"),
        ] {
            assert!(path.is_file(), "{} was removed", path.display());
            assert_eq!(
                std::fs::metadata(&path).unwrap().len(),
                0,
                "{} was not truncated",
                path.display()
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("linkSlot/Config/config.toml")).unwrap(),
            "secret",
            "a file outside Logs/ was touched"
        );
    }

    #[test]
    fn clearing_without_a_logs_directory_reports_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let shared = test_shared(dir.path().to_path_buf());
        let response = super::clear(&shared);
        assert_eq!(response.status, 200);
        let value: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(value["cleared"].as_u64(), Some(0));
        assert_eq!(value["failed"].as_u64(), Some(0));
    }
}
