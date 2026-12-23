//! Host-mode handoff protocol inside the unified `linkslot` binary.
//!
//! linkSlot owns two small pieces of the contract:
//! - a read-only in-process `probe` before leaving the shelf for host mode;
//! - the request file that tells `launch.sh` to run `linkslot --host`.
//!
//! `launch.sh` runs the same `linkslot` executable with `--host`; the host
//! desktop and games share one process, so no action handoff file is needed
//! for normal play.  The action parser stays for compatibility with action
//! files written by older versions or diagnostics.

use std::path::{Path, PathBuf};
use std::time::Duration;

use slot_model::Platform;

pub const EXIT_HOSTMODE_REQUEST: i32 = 75;
pub const REQUEST_SCHEMA: u32 = 1;
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(1200);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostModeProbe {
    Ready,
    NotReady { code: String },
    Unavailable { code: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostActionKind {
    Launch,
    Options,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostAction {
    pub kind: HostActionKind,
    pub platform: Platform,
    pub stem: String,
    pub rom: String,
    /// Skip the automatic quick-save resume for this launch (headless/desktop
    /// "从头开始" launch mode).
    pub clean: bool,
}

/// Platform names accepted from legacy `action.json` handoffs and the
/// in-process host desktop.  Keep aliases in sync with `HostPlatform`.
pub fn parse_action_platform(value: &str) -> Option<Platform> {
    match value.trim().to_ascii_lowercase().as_str() {
        "gba" => Some(Platform::Gba),
        "gb" | "dmg" | "gameboy" => Some(Platform::Gb),
        "gbc" | "cgb" | "gameboycolor" => Some(Platform::Gbc),
        "fc" | "nes" | "famicom" => Some(Platform::Fc),
        "sfc" | "snes" | "superfamicom" | "super-famicom" => Some(Platform::Sfc),
        "md" | "genesis" | "megadrive" | "mega-drive" => Some(Platform::Md),
        "arcade" => Some(Platform::Arcade),
        "neogeo" | "neo-geo" | "neo" => Some(Platform::Neogeo),
        "ons" => Some(Platform::Ons),
        _ => None,
    }
}

#[derive(Debug)]
pub struct RequestDraft {
    tmp: PathBuf,
    final_path: PathBuf,
}

pub fn linkdock_run_dir() -> PathBuf {
    run_dir()
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|s| !s.trim().is_empty())
}

fn run_root_from(ags_run: Option<String>) -> PathBuf {
    non_empty(ags_run)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run"))
}

fn run_dir_from(linkdock_run_dir: Option<String>, ags_run: Option<String>) -> PathBuf {
    non_empty(linkdock_run_dir)
        .map(PathBuf::from)
        .unwrap_or_else(|| run_root_from(ags_run).join("linkdock"))
}

pub fn run_root() -> PathBuf {
    run_root_from(std::env::var("AGS_RUN").ok())
}

pub fn run_dir() -> PathBuf {
    run_dir_from(
        std::env::var("LINKDOCK_RUN_DIR").ok(),
        std::env::var("AGS_RUN").ok(),
    )
}

pub fn request_path() -> PathBuf {
    run_root().join("linkdock.request")
}

pub fn action_path() -> PathBuf {
    run_dir().join("action.json")
}

pub fn reason_key(code: &str) -> &'static str {
    match code {
        "not_h700" => "device.app.hostmode.reason.not_h700",
        "unsupported_target" => "device.app.hostmode.reason.unsupported_target",
        "profile_not_calibrated" => "device.app.hostmode.reason.profile_not_calibrated",
        "hdmi_disconnected" => "device.app.hostmode.reason.hdmi_disconnected",
        "hdmi_unknown" => "device.app.hostmode.reason.hdmi_unknown",
        "external_power_missing" => "device.app.hostmode.reason.external_power_missing",
        "output_unknown" => "device.app.hostmode.reason.output_unknown",
        "output_already_hdmi" => "device.app.hostmode.reason.output_already_hdmi",
        "debugfs_missing" => "device.app.hostmode.reason.debugfs_missing",
        "fb0_missing" => "device.app.hostmode.reason.fb0_missing",
        "disp_missing" => "device.app.hostmode.reason.disp_missing",
        "backlight_missing" => "device.app.hostmode.reason.backlight_missing",
        "stale_state" => "device.app.hostmode.reason.stale_state",
        "busy" => "device.app.hostmode.reason.busy",
        "not_on_shelf" => "device.app.hostmode.reason.not_on_shelf",
        "detecting" => "device.app.hostmode.reason.detecting",
        "failed" => "device.app.hostmode.reason.failed",
        "unavailable" => "device.app.hostmode.reason.unavailable",
        "generic" => "device.app.hostmode.reason.generic",
        _ => "device.app.hostmode.reason.generic",
    }
}

#[derive(serde::Deserialize)]
struct RawProbe {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    reasons: Vec<String>,
    #[serde(default)]
    message: Option<String>,
}

pub fn parse_probe_json(text: &str, exit_code: Option<i32>) -> HostModeProbe {
    let raw = match serde_json::from_str::<RawProbe>(text.trim()) {
        Ok(raw) => raw,
        Err(err) => {
            eprintln!("slot: linkdock probe: invalid JSON: {err}");
            return HostModeProbe::Unavailable {
                code: "unavailable".into(),
            };
        }
    };
    if raw.schema != 1 {
        eprintln!(
            "slot: linkdock probe: unsupported schema {} (exit {:?})",
            raw.schema, exit_code
        );
        return HostModeProbe::Unavailable {
            code: "unavailable".into(),
        };
    }
    match (exit_code, raw.ready) {
        (Some(0), true) => HostModeProbe::Ready,
        (Some(2), false) => HostModeProbe::NotReady {
            code: raw
                .reasons
                .first()
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "generic".into()),
        },
        _ => {
            eprintln!(
                "slot: linkdock probe: unexpected result exit={exit_code:?} ready={} message={:?}",
                raw.ready, raw.message
            );
            HostModeProbe::Unavailable {
                code: "unavailable".into(),
            }
        }
    }
}

#[cfg(not(unix))]
pub fn probe(_root: &Path) -> HostModeProbe {
    HostModeProbe::Unavailable {
        code: "unavailable".into(),
    }
}

/// Convert a probe report into linkSlot's presentation type.
pub fn probe_result(report: &slot_host::probe::ProbeReport) -> HostModeProbe {
    if report.ready {
        HostModeProbe::Ready
    } else {
        HostModeProbe::NotReady {
            code: report
                .reasons
                .first()
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "generic".into()),
        }
    }
}

#[cfg(unix)]
pub fn probe(_root: &Path) -> HostModeProbe {
    // PaperPlane: no vendor disp0/fb0/debugfs nodes; the TV is the DRM HDMI
    // connector and host mode runs on a KMS surface (begin_host_drm).
    if slot_device::paperplane::is_paperplane() {
        use slot_host::hw::Device as _;
        let paths = slot_host::state::Paths::new(run_dir());
        let mut dev = slot_host::hw::sys::SystemDevice::new(paths);
        if slot_host::hw::drm::hdmi_connected() != Some(true) {
            return HostModeProbe::NotReady {
                code: "no_hdmi".into(),
            };
        }
        if !dev.external_power() {
            return HostModeProbe::NotReady {
                code: "no_power".into(),
            };
        }
        return HostModeProbe::Ready;
    }
    // The host-mode core now lives in this process (slot-host crate): probe
    // hardware/sysfs directly instead of spawning a separate linkdock binary.
    let paths = slot_host::state::Paths::new(run_dir());
    let mut dev = slot_host::hw::sys::SystemDevice::new(paths.clone());
    let report = slot_host::probe::evaluate(&mut dev, &paths, false, false);
    probe_result(&report)
}

fn write_request_tmp_in(root: &Path, ui: &str) -> std::io::Result<RequestDraft> {
    if !matches!(ui, "auto" | "gba" | "testcard") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid host-mode ui '{ui}'"),
        ));
    }
    use std::io::Write as _;
    std::fs::create_dir_all(root)?;
    let tmp = root.join("linkdock.request.tmp");
    let final_path = root.join("linkdock.request");
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let body = format!(
        "schema={}\nui={}\nrequest_id={}-{}\n",
        REQUEST_SCHEMA,
        ui,
        std::process::id(),
        millis
    );
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(body.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(RequestDraft { tmp, final_path })
}

pub fn write_request_tmp(ui: &str) -> std::io::Result<RequestDraft> {
    write_request_tmp_in(&run_root(), ui)
}

impl RequestDraft {
    pub fn commit(self) -> std::io::Result<()> {
        let RequestDraft { tmp, final_path } = self;
        if let Err(first_err) = std::fs::rename(&tmp, &final_path) {
            if final_path.exists() {
                if let Err(remove_err) = std::fs::remove_file(&final_path) {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(std::io::Error::new(
                        remove_err.kind(),
                        format!(
                            "rename {} -> {}: {first_err}; remove old request: {remove_err}",
                            tmp.display(),
                            final_path.display()
                        ),
                    ));
                }
                if let Err(rename_err) = std::fs::rename(&tmp, &final_path) {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(rename_err);
                }
            } else {
                let _ = std::fs::remove_file(&tmp);
                return Err(first_err);
            }
        }
        if let Some(parent) = final_path.parent() {
            let _ = std::fs::File::open(parent).and_then(|dir| dir.sync_all());
        }
        Ok(())
    }

    pub fn discard(self) {
        let _ = std::fs::remove_file(&self.tmp);
    }
}

pub fn discard_request() {
    let root = run_root();
    let _ = std::fs::remove_file(root.join("linkdock.request.tmp"));
    let _ = std::fs::remove_file(root.join("linkdock.request"));
}

#[derive(serde::Deserialize)]
struct RawAction {
    schema: u32,
    action: String,
    platform: String,
    stem: String,
    #[serde(default)]
    rom: String,
    #[serde(default)]
    clean: bool,
}

pub fn parse_action_json(text: &str) -> Option<HostAction> {
    let raw = match serde_json::from_str::<RawAction>(text.trim()) {
        Ok(raw) => raw,
        Err(err) => {
            eprintln!("slot: linkdock action ignored: invalid JSON: {err}");
            return None;
        }
    };
    if raw.schema != 1 {
        eprintln!(
            "slot: linkdock action ignored: unsupported schema {}",
            raw.schema
        );
        return None;
    }
    let kind = match raw.action.as_str() {
        "launch" => HostActionKind::Launch,
        "options" => HostActionKind::Options,
        other => {
            eprintln!("slot: linkdock action ignored: unknown action '{other}'");
            return None;
        }
    };
    let Some(platform) = parse_action_platform(&raw.platform) else {
        eprintln!(
            "slot: linkdock action ignored: unsupported platform '{}'",
            raw.platform
        );
        return None;
    };
    if raw.stem.trim().is_empty() {
        eprintln!("slot: linkdock action ignored: empty stem");
        return None;
    }
    Some(HostAction {
        kind,
        platform,
        stem: raw.stem,
        rom: raw.rom,
        clean: raw.clean,
    })
}

pub fn take_action_at(path: &Path) -> Option<HostAction> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "slot: linkdock action: cannot read {}: {err}",
                    path.display()
                );
            }
            let _ = std::fs::remove_file(path);
            return None;
        }
    };
    let action = parse_action_json(&text);
    if let Err(err) = std::fs::remove_file(path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            eprintln!(
                "slot: linkdock action: cannot remove {}: {err}",
                path.display()
            );
        }
    }
    action
}

pub fn take_action() -> Option<HostAction> {
    take_action_at(&action_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe_json(ready: bool, reasons: &[&str], schema: u32) -> String {
        serde_json::json!({
            "schema": schema,
            "ready": ready,
            "platform": "h700",
            "reasons": reasons,
            "message": "ignored"
        })
        .to_string()
    }

    #[test]
    fn probe_json_ready_and_not_ready() {
        assert_eq!(
            parse_probe_json(&probe_json(true, &[], 1), Some(0)),
            HostModeProbe::Ready
        );
        assert_eq!(
            parse_probe_json(
                &probe_json(false, &["hdmi_disconnected", "busy"], 1),
                Some(2)
            ),
            HostModeProbe::NotReady {
                code: "hdmi_disconnected".into()
            }
        );
        assert_eq!(
            parse_probe_json(&probe_json(false, &[], 1), Some(2)),
            HostModeProbe::NotReady {
                code: "generic".into()
            }
        );
    }

    #[test]
    fn probe_json_malformed_or_inconsistent_is_unavailable() {
        let unavailable = HostModeProbe::Unavailable {
            code: "unavailable".into(),
        };
        assert_eq!(parse_probe_json("not json", Some(0)), unavailable);
        assert_eq!(
            parse_probe_json(&probe_json(true, &[], 2), Some(0)),
            unavailable
        );
        assert_eq!(
            parse_probe_json(&probe_json(true, &[], 1), Some(64)),
            unavailable
        );
        assert_eq!(
            parse_probe_json(&probe_json(true, &[], 1), Some(2)),
            unavailable
        );
        assert_eq!(
            parse_probe_json(&probe_json(false, &["busy"], 1), Some(0)),
            unavailable
        );
        assert_eq!(
            parse_probe_json(&probe_json(true, &[], 1), None),
            unavailable
        );
    }

    #[test]
    fn reason_keys_cover_every_known_code_and_fall_back_to_generic() {
        for code in [
            "not_h700",
            "unsupported_target",
            "profile_not_calibrated",
            "hdmi_disconnected",
            "hdmi_unknown",
            "external_power_missing",
            "output_unknown",
            "output_already_hdmi",
            "debugfs_missing",
            "fb0_missing",
            "disp_missing",
            "backlight_missing",
            "stale_state",
            "busy",
            "not_on_shelf",
            "detecting",
            "failed",
            "unavailable",
            "generic",
        ] {
            assert_eq!(
                reason_key(code),
                format!("device.app.hostmode.reason.{code}")
            );
        }
        assert_eq!(
            reason_key("some_future_code"),
            "device.app.hostmode.reason.generic"
        );
    }

    #[test]
    fn path_helpers_follow_the_shared_contract() {
        assert_eq!(run_root_from(None), PathBuf::from("/run"));
        assert_eq!(run_root_from(Some(String::new())), PathBuf::from("/run"));
        assert_eq!(
            run_root_from(Some("/tmp/run".into())),
            PathBuf::from("/tmp/run")
        );
        assert_eq!(run_dir_from(None, None), PathBuf::from("/run/linkdock"));
        assert_eq!(
            run_dir_from(None, Some("/tmp/run".into())),
            PathBuf::from("/tmp/run/linkdock")
        );
        assert_eq!(
            run_dir_from(Some("/tmp/custom".into()), Some("/tmp/run".into())),
            PathBuf::from("/tmp/custom")
        );
    }

    #[test]
    fn request_tmp_is_two_step_and_discard_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("run");
        let draft = write_request_tmp_in(&root, "auto").unwrap();
        let tmp = root.join("linkdock.request.tmp");
        let final_path = root.join("linkdock.request");
        assert!(tmp.exists());
        assert!(!final_path.exists());
        let body = std::fs::read_to_string(&tmp).unwrap();
        assert!(body.contains("schema=1\n"));
        assert!(body.contains("ui=auto\n"));
        assert!(body.contains("request_id="));
        draft.commit().unwrap();
        assert!(final_path.exists());
        assert!(!tmp.exists());
        assert_eq!(std::fs::read_to_string(&final_path).unwrap(), body);

        let draft = write_request_tmp_in(&root, "testcard").unwrap();
        assert!(root.join("linkdock.request.tmp").exists());
        draft.discard();
        assert!(!root.join("linkdock.request.tmp").exists());
        assert!(final_path.exists(), "discard only removes the temp draft");

        let draft = write_request_tmp_in(&root, "gba").unwrap();
        draft.commit().unwrap();
        assert!(std::fs::read_to_string(&final_path)
            .unwrap()
            .contains("ui=gba\n"));
    }

    #[test]
    fn request_writer_rejects_unknown_ui() {
        let dir = tempfile::tempdir().unwrap();
        let err = write_request_tmp_in(dir.path(), "tv").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!dir.path().join("linkdock.request.tmp").exists());
    }

    #[test]
    fn action_json_accepts_host_platforms_launch_or_options() {
        let launch = r#"{"schema":1,"action":"launch","platform":"GBA","stem":"ct","rom":"Roms/GBA/CT.gba"}"#;
        assert_eq!(
            parse_action_json(launch),
            Some(HostAction {
                kind: HostActionKind::Launch,
                platform: Platform::Gba,
                stem: "ct".into(),
                rom: "Roms/GBA/CT.gba".into(),
                clean: false,
            })
        );
        let clean = parse_action_json(
            r#"{"schema":1,"action":"launch","platform":"GBA","stem":"ct","rom":"Roms/GBA/CT.gba","clean":true}"#,
        )
        .expect("clean launch action");
        assert!(clean.clean);
        for (text, expected) in [
            (
                r#"{"schema":1,"action":"options","platform":"GBA","stem":"ct"}"#,
                Platform::Gba,
            ),
            (
                r#"{"schema":1,"action":"launch","platform":"GB","stem":"tetris","rom":"Roms/GB/Tetris.gb"}"#,
                Platform::Gb,
            ),
            (
                r#"{"schema":1,"action":"launch","platform":"GBC","stem":"crystal","rom":"Roms/GBC/Crystal.gbc"}"#,
                Platform::Gbc,
            ),
            (
                r#"{"schema":1,"action":"launch","platform":"FC","stem":"mario","rom":"Roms/FC/Mario.nes"}"#,
                Platform::Fc,
            ),
            (
                r#"{"schema":1,"action":"launch","platform":"SFC","stem":"smw","rom":"Roms/SFC/SMW.sfc"}"#,
                Platform::Sfc,
            ),
            (
                r#"{"schema":1,"action":"launch","platform":"MD","stem":"sonic","rom":"Roms/MD/Sonic.md"}"#,
                Platform::Md,
            ),
            (
                r#"{"schema":1,"action":"launch","platform":"Arcade","stem":"sf2","rom":"Roms/Arcade/sf2.zip"}"#,
                Platform::Arcade,
            ),
            (
                r#"{"schema":1,"action":"launch","platform":"NeoGeo","stem":"kof","rom":"Roms/NeoGeo/kof.zip"}"#,
                Platform::Neogeo,
            ),
        ] {
            let action = parse_action_json(text).expect(text);
            assert_eq!(action.platform, expected, "{text}");
            assert!(!action.stem.is_empty(), "{text}");
        }
        for (alias, expected) in [
            ("snes", Platform::Sfc),
            ("genesis", Platform::Md),
            ("dmg", Platform::Gb),
            ("cgb", Platform::Gbc),
        ] {
            assert_eq!(parse_action_platform(alias), Some(expected), "{alias}");
        }
        for bad in [
            r#"{"schema":1,"action":"delete","platform":"GBA","stem":"ct"}"#,
            r#"{"schema":1,"action":"launch","platform":"PSP","stem":"ct"}"#,
            r#"{"schema":1,"action":"launch","platform":"GBA","stem":"  "}"#,
            r#"{"schema":2,"action":"launch","platform":"GBA","stem":"ct"}"#,
            r#"{"schema":1,"action":"launch","platform":"GBA"}"#,
            "not json",
        ] {
            assert_eq!(parse_action_json(bad), None, "{bad}");
        }
    }

    #[test]
    fn take_action_reads_and_deletes_once_even_when_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("action.json");
        assert_eq!(take_action_at(&path), None, "missing file is silent");

        std::fs::write(
            &path,
            r#"{"schema":1,"action":"launch","platform":"GBA","stem":"ct","rom":"CT.gba"}"#,
        )
        .unwrap();
        let action = take_action_at(&path).expect("valid action");
        assert_eq!(action.kind, HostActionKind::Launch);
        assert_eq!(action.stem, "ct");
        assert!(!path.exists(), "take_action removes the file");
        assert_eq!(take_action_at(&path), None, "second take sees nothing");

        std::fs::write(&path, "corrupt").unwrap();
        assert_eq!(take_action_at(&path), None);
        assert!(!path.exists(), "malformed action is consumed too");
    }

    #[test]
    fn probe_report_maps_ready_and_first_reason() {
        let mut report = slot_host::probe::ProbeReport {
            schema: 1,
            ready: true,
            platform: "h700".into(),
            target: Some("rg34xx".into()),
            profile_status: "calibrated".into(),
            panel: Some([720, 480]),
            hdmi_connected: Some(true),
            external_power: true,
            output: "lcd".into(),
            backlight: Some("class".into()),
            state: "clean".into(),
            reasons: Vec::new(),
            message: None,
        };
        assert_eq!(probe_result(&report), HostModeProbe::Ready);
        report.ready = false;
        report.reasons = vec!["hdmi_disconnected".into(), "busy".into()];
        assert_eq!(
            probe_result(&report),
            HostModeProbe::NotReady {
                code: "hdmi_disconnected".into()
            }
        );
        report.reasons.clear();
        assert_eq!(
            probe_result(&report),
            HostModeProbe::NotReady {
                code: "generic".into()
            }
        );
    }
}
