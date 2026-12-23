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

use std::path::{Path, PathBuf};
use std::process::Command;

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
    slot_device::paperplane::is_paperplane() && executable(&ppupdate_path())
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
    let path = path.to_string_lossy();
    Ok(parse_install_output(&run_ppupdate(&["install", &path])?))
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
}
