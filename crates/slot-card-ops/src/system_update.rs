//! PaperPlane system updates through `/usr/sbin/ppupdate`
//! (doc/paperplane-port-design.md §4.10).
//!
//! linkSlot's own zip upgrade (`upgrade.rs`) keeps replacing the card's
//! `System/linkSlot/**`.  On PaperPlane the base system itself lives in the
//! A/B `SYSTEM-A` / `SYSTEM-B` partitions and is installed by PaperPlane's
//! `ppupdate`: `check` looks for a signed `GAMES/Update/paperplane-*.update`,
//! `install` writes the idle slot and puts it on trial, `download` fetches the
//! newest update of a channel.  This module runs ppupdate and parses its line
//! protocol so the Web layer can expose the result.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

pub const PPUPDATE_BIN: &str = "/usr/sbin/ppupdate";
pub const UPDATE_DIR: &str = "Update";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    None,
    Found { version: String, path: String },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnlineOutcome {
    Current,
    Available { version: String, bytes: u64 },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadOutcome {
    Current,
    Done(String),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    Ready,
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Beta,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
        }
    }

    pub fn parse(word: &str) -> Option<Channel> {
        match word.trim() {
            "stable" => Some(Channel::Stable),
            "beta" => Some(Channel::Beta),
            _ => None,
        }
    }
}

pub fn ppupdate_path() -> PathBuf {
    std::env::var_os("PP_PPUPDATE")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from(PPUPDATE_BIN))
}

/// True when `path` is an executable regular file.
pub fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// PaperPlane system updates are available inside a PaperPlane session whose
/// image ships ppupdate.
pub fn available() -> bool {
    slot_device::paperplane::is_paperplane()
        && slot_device::paperplane::is_linkslot_os()
        && executable(&ppupdate_path())
}

pub fn parse_check_output(text: &str) -> CheckOutcome {
    let mut outcome = CheckOutcome::None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("found ") {
            let mut parts = rest.splitn(2, ' ');
            if let (Some(version), Some(path)) = (parts.next(), parts.next()) {
                outcome = CheckOutcome::Found {
                    version: version.trim().to_string(),
                    path: path.trim().to_string(),
                };
            }
        } else if line == "none" {
            outcome = CheckOutcome::None;
        } else if let Some(reason) = line.strip_prefix("error ") {
            outcome = CheckOutcome::Error(reason.trim().to_string());
        }
    }
    outcome
}

pub fn parse_online_output(text: &str) -> OnlineOutcome {
    let mut outcome = OnlineOutcome::Current;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("available ") {
            let mut parts = rest.split_whitespace();
            if let Some(version) = parts.next() {
                let bytes = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                outcome = OnlineOutcome::Available {
                    version: version.to_string(),
                    bytes,
                };
            }
        } else if line == "current" {
            outcome = OnlineOutcome::Current;
        } else if let Some(reason) = line.strip_prefix("error ") {
            outcome = OnlineOutcome::Error(reason.trim().to_string());
        }
    }
    outcome
}

pub fn parse_download_output(text: &str) -> DownloadOutcome {
    let mut outcome = DownloadOutcome::Current;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("done ") {
            outcome = DownloadOutcome::Done(rest.trim().to_string());
        } else if line == "current" {
            outcome = DownloadOutcome::Current;
        } else if let Some(reason) = line.strip_prefix("error ") {
            outcome = DownloadOutcome::Error(reason.trim().to_string());
        }
    }
    outcome
}

pub fn parse_install_output(text: &str) -> InstallOutcome {
    let mut outcome = InstallOutcome::Error("no result".into());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line == "ready" {
            outcome = InstallOutcome::Ready;
        } else if let Some(reason) = line.strip_prefix("error ") {
            outcome = InstallOutcome::Error(reason.trim().to_string());
        }
    }
    outcome
}

fn run_ppupdate(args: &[&str]) -> Result<String, String> {
    let bin = ppupdate_path();
    let output = Command::new(&bin)
        .args(args)
        .output()
        .map_err(|e| format!("无法运行 {}：{e}", bin.display()))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Run `ppupdate check <root>`: look for a newer signed update on GAMES.
pub fn check(root: &Path) -> Result<CheckOutcome, String> {
    let root = root.to_string_lossy();
    Ok(parse_check_output(&run_ppupdate(&["check", &root])?))
}

/// Run `ppupdate online --channel <channel> <root>`.
pub fn online(channel: Channel, root: &Path) -> Result<OnlineOutcome, String> {
    let root = root.to_string_lossy();
    Ok(parse_online_output(&run_ppupdate(&[
        "online",
        "--channel",
        channel.as_str(),
        &root,
    ])?))
}

/// Run `ppupdate download --channel <channel> <root>`.
pub fn download(channel: Channel, root: &Path) -> Result<DownloadOutcome, String> {
    let root = root.to_string_lossy();
    Ok(parse_download_output(&run_ppupdate(&[
        "download",
        "--channel",
        channel.as_str(),
        &root,
    ])?))
}

/// Run `ppupdate install <path>`: write the idle system slot and put it on
/// trial.  The caller then requests `reboot` through `$PAPERPLANE_REQUEST`.
pub fn install(path: &Path) -> Result<InstallOutcome, String> {
    Ok(install_with_progress(path, |_| {}))
}

/// Stream `ppupdate install <path>` stdout line by line so `progress N`
/// callbacks fire *while* the flash is running (not after `wait()` returns).
/// stderr is drained concurrently on a helper thread so a chatty binary never
/// fills its stderr pipe buffer and deadlocks. Only exit status 0 together with
/// the `ready` line counts as `InstallOutcome::Ready`.
pub fn install_with_progress<F>(path: &Path, on_progress: F) -> InstallOutcome
where
    F: FnMut(u32),
{
    install_with_bin_and_progress(&ppupdate_path(), path, on_progress)
}

pub fn install_with_bin_and_progress<F>(
    bin: &Path,
    path: &Path,
    mut on_progress: F,
) -> InstallOutcome
where
    F: FnMut(u32),
{
    let mut child = match Command::new(bin)
        .arg("install")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return InstallOutcome::Error(format!("无法运行 {}：{error}", bin.display()));
        }
    };

    let stderr_tail = Arc::new(Mutex::new(String::new()));
    if let Some(mut stderr) = child.stderr.take() {
        let sink = Arc::clone(&stderr_tail);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
                        guard.push_str(&String::from_utf8_lossy(&buf[..n]));
                        let len = guard.len();
                        if len > 4096 {
                            let drop_to = len - 2048;
                            guard.drain(..drop_to);
                        }
                    }
                }
            }
        });
    }

    let mut saw_ready = false;
    let mut error_reason: Option<String> = None;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            let trimmed = line.trim();
            if trimmed == "ready" {
                saw_ready = true;
            } else if let Some(rest) = trimmed.strip_prefix("progress ") {
                if let Ok(value) = rest.trim().parse::<u32>() {
                    on_progress(value.min(100));
                }
            } else if let Some(rest) = trimmed.strip_prefix("error") {
                let reason = rest.trim();
                error_reason = Some(if reason.is_empty() {
                    "unknown".to_string()
                } else {
                    reason.to_string()
                });
            }
        }
    }

    let status = child.wait();
    let stderr_text = stderr_tail
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .trim()
        .to_string();
    match status {
        Ok(status) if status.success() && saw_ready => InstallOutcome::Ready,
        Ok(status) => {
            let reason = error_reason
                .or_else(|| (!stderr_text.is_empty()).then_some(stderr_text))
                .unwrap_or_else(|| match status.code() {
                    Some(code) => format!("ppupdate exit {code}"),
                    None => "ppupdate terminated by signal".to_string(),
                });
            InstallOutcome::Error(reason)
        }
        Err(error) => InstallOutcome::Error(format!("等待 ppupdate 结束失败：{error}")),
    }
}

/// Resolve an update file requested from the Web UI: it must be a real file
/// under `<root>/Update/` whose name ends in `.update`.  Nothing outside that
/// folder is ever handed to `ppupdate install`.
pub fn installable_path(root: &Path, requested: &str) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("缺少更新文件路径".into());
    }
    let update_dir = root.join(UPDATE_DIR);
    let update_dir = std::fs::canonicalize(&update_dir)
        .map_err(|e| format!("更新目录 {} 不可用：{e}", update_dir.display()))?;
    let requested_path = PathBuf::from(requested);
    let candidate = if requested_path.is_absolute() {
        requested_path
    } else {
        root.join(requested_path)
    };
    let candidate = std::fs::canonicalize(&candidate)
        .map_err(|e| format!("更新文件不可用：{e}"))?;
    if !candidate.starts_with(&update_dir) {
        return Err("更新文件必须位于 GAMES/Update/ 内".into());
    }
    let is_update = candidate
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".update"));
    if !is_update {
        return Err("更新文件必须以 .update 结尾".into());
    }
    if !candidate.is_file() {
        return Err("更新文件不是普通文件".into());
    }
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_output_parses_found_none_and_error() {
        assert_eq!(parse_check_output("none\n"), CheckOutcome::None);
        assert_eq!(
            parse_check_output("ready\nfound 0.2.0 /mnt/games/Update/paperplane-rg34xx-0.2.0.update\n"),
            CheckOutcome::Found {
                version: "0.2.0".into(),
                path: "/mnt/games/Update/paperplane-rg34xx-0.2.0.update".into(),
            }
        );
        assert_eq!(
            parse_check_output("error not_newer\n"),
            CheckOutcome::Error("not_newer".into())
        );
    }

    #[test]
    fn online_download_and_install_outputs_parse() {
        assert_eq!(
            parse_online_output("progress 50\navailable 0.2.0 123456\n"),
            OnlineOutcome::Available {
                version: "0.2.0".into(),
                bytes: 123456
            }
        );
        assert_eq!(parse_online_output("current\n"), OnlineOutcome::Current);
        assert_eq!(
            parse_online_output("error network\n"),
            OnlineOutcome::Error("network".into())
        );
        assert_eq!(
            parse_download_output("progress 100\ndone /mnt/games/Update/u.update\n"),
            DownloadOutcome::Done("/mnt/games/Update/u.update".into())
        );
        assert_eq!(parse_download_output("current\n"), DownloadOutcome::Current);
        assert_eq!(
            parse_download_output("error offline\n"),
            DownloadOutcome::Error("offline".into())
        );
        assert_eq!(
            parse_install_output("progress 10\nready\n"),
            InstallOutcome::Ready
        );
        assert_eq!(
            parse_install_output("progress 10\nerror bad_signature\n"),
            InstallOutcome::Error("bad_signature".into())
        );
        assert_eq!(parse_install_output(""), InstallOutcome::Error("no result".into()));
    }

    #[test]
    fn channel_words_map_to_ppupdates_flags() {
        assert_eq!(Channel::parse("stable"), Some(Channel::Stable));
        assert_eq!(Channel::parse("beta"), Some(Channel::Beta));
        assert_eq!(Channel::parse("nightly"), None);
        assert_eq!(Channel::Stable.as_str(), "stable");
        assert_eq!(Channel::Beta.as_str(), "beta");
    }

    #[test]
    fn installable_path_only_accepts_update_files_under_update_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let updates = root.join("Update");
        std::fs::create_dir_all(&updates).unwrap();
        let good = updates.join("paperplane-rg34xx-0.2.0.update");
        std::fs::write(&good, b"data").unwrap();
        let other = root.join("evil.update");
        std::fs::write(&other, b"data").unwrap();
        let wrong_ext = updates.join("notes.txt");
        std::fs::write(&wrong_ext, b"data").unwrap();

        let resolved = installable_path(root, &good.to_string_lossy()).unwrap();
        assert_eq!(resolved.file_name(), good.file_name());
        assert!(resolved.starts_with(std::fs::canonicalize(&updates).unwrap()));
        assert_eq!(
            installable_path(root, "Update/paperplane-rg34xx-0.2.0.update")
                .unwrap()
                .file_name(),
            good.file_name()
        );
        assert!(installable_path(root, &other.to_string_lossy()).is_err());
        assert!(installable_path(root, &wrong_ext.to_string_lossy()).is_err());
        assert!(installable_path(root, "Update/../evil.update").is_err());
        assert!(installable_path(root, "").is_err());
        assert!(installable_path(root, "Update/missing.update").is_err());
    }

    #[cfg(unix)]
    fn write_fake_ppupdate(script: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-ppupdate");
        let pkg = dir.path().join("paperplane-rg34xx-1.5.2.update");
        std::fs::write(&pkg, b"PPUPDATE 1\n").unwrap();
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, bin, pkg)
    }

    #[cfg(unix)]
    #[test]
    fn streaming_install_reports_progress_before_process_exits() {
        let (_dir, bin, pkg) = write_fake_ppupdate(
            "#!/bin/sh\n\
             printf 'progress 0\\n'\n\
             sleep 0.3\n\
             printf 'progress 45\\n'\n\
             sleep 0.3\n\
             printf 'progress 100\\nready\\n'\n\
             sleep 0.3\n\
             exit 0\n",
        );
        let events = Arc::new(Mutex::new(Vec::<(u32, std::time::Instant)>::new()));
        let start = std::time::Instant::now();
        let events_writer = Arc::clone(&events);
        let outcome = install_with_bin_and_progress(&bin, &pkg, move |pct| {
            events_writer
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((pct, std::time::Instant::now()));
        });
        let elapsed = start.elapsed();
        assert_eq!(outcome, InstallOutcome::Ready);
        let events = events.lock().unwrap_or_else(|e| e.into_inner());
        let pcts: Vec<u32> = events.iter().map(|(p, _)| *p).collect();
        assert_eq!(pcts, vec![0, 45, 100], "progress stream lost or reordered");
        assert!(elapsed.as_millis() >= 850);
        assert!(
            events[1].1.duration_since(start).as_millis() < 550,
            "progress 45 was delivered only after the process exited (elapsed {elapsed:?})"
        );
    }

    #[cfg(unix)]
    #[test]
    fn streaming_install_rejects_ready_without_zero_exit_and_drains_stderr() {
        let (_dir, bin, pkg) = write_fake_ppupdate(
            "#!/bin/sh\n\
             i=0; while [ $i -lt 200 ]; do echo 'stderr noise line to fill pipe buffer' >&2; i=$((i+1)); done\n\
             printf 'progress 10\\nerror invalid\\nready\\n'\n\
             exit 3\n",
        );
        let outcome = install_with_bin_and_progress(&bin, &pkg, |_| {});
        match outcome {
            InstallOutcome::Error(reason) => assert_eq!(reason, "invalid"),
            InstallOutcome::Ready => panic!("non-zero exit with 'ready' line must not be Ready"),
        }

        let (_dir2, bin2, pkg2) =
            write_fake_ppupdate("#!/bin/sh\nprintf 'progress 100\\n'\nexit 0\n");
        assert!(matches!(
            install_with_bin_and_progress(&bin2, &pkg2, |_| {}),
            InstallOutcome::Error(_)
        ));
    }
}
