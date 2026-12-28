//! Read-only pre-flight probe and status snapshot.
//!
//! Neither function creates directories, takes locks, writes state or
//! touches sysfs/debugfs; they only inspect.

use crate::hw::{BacklightHandle, Device};
use crate::profile;
use crate::state::{self, Paths, StateError};
use serde::Serialize;

pub mod reason {
    pub const NOT_H700: &str = "not_h700";
    pub const UNSUPPORTED_TARGET: &str = "unsupported_target";
    /// Legacy reason kept for wire/UI compatibility. Every known H700
    /// profile is now unlocked, so `evaluate` no longer emits this.
    pub const PROFILE_NOT_CALIBRATED: &str = "profile_not_calibrated";
    pub const HDMI_DISCONNECTED: &str = "hdmi_disconnected";
    pub const HDMI_UNKNOWN: &str = "hdmi_unknown";
    pub const EXTERNAL_POWER_MISSING: &str = "external_power_missing";
    pub const OUTPUT_UNKNOWN: &str = "output_unknown";
    pub const OUTPUT_ALREADY_HDMI: &str = "output_already_hdmi";
    pub const DEBUGFS_MISSING: &str = "debugfs_missing";
    pub const FB0_MISSING: &str = "fb0_missing";
    pub const DISP_MISSING: &str = "disp_missing";
    pub const BACKLIGHT_MISSING: &str = "backlight_missing";
    pub const STALE_STATE: &str = "stale_state";
    pub const BUSY: &str = "busy";
}

/// Short human message for a stable reason code.
pub fn reason_text(code: &str) -> &'static str {
    match code {
        reason::NOT_H700 => "当前平台不是 H700 / BaseOS",
        reason::UNSUPPORTED_TARGET => "未识别的机型",
        reason::PROFILE_NOT_CALIBRATED => "机型尚未完成真机校准",
        reason::HDMI_DISCONNECTED => "未检测到 HDMI",
        reason::HDMI_UNKNOWN => "无法读取 HDMI 状态",
        reason::EXTERNAL_POWER_MISSING => "未连接外接电源",
        reason::OUTPUT_UNKNOWN => "无法读取当前显示输出",
        reason::OUTPUT_ALREADY_HDMI => "显示输出已是 HDMI，请先运行 linkdock leave",
        reason::DEBUGFS_MISSING => "dispdbg 节点不可用",
        reason::FB0_MISSING => "/dev/fb0 或 blank 节点不可用",
        reason::DISP_MISSING => "/dev/disp 不可用",
        reason::BACKLIGHT_MISSING => "未找到可控背光",
        reason::STALE_STATE => "存在残留会话状态",
        reason::BUSY => "已有 linkdock 会话正在运行",
        _ => "未知原因",
    }
}

/// Join reasons into the UI-facing `message` string.
pub fn describe_reasons(reasons: &[String]) -> String {
    reasons
        .iter()
        .map(|code| reason_text(code))
        .collect::<Vec<_>>()
        .join("；")
}

/// Classification of `/run/linkdock` runtime residue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeState {
    Clean,
    Active,
    Stale,
    Corrupt,
}

impl RuntimeState {
    pub fn as_str(self) -> &'static str {
        match self {
            RuntimeState::Clean => "clean",
            RuntimeState::Active => "active",
            RuntimeState::Stale => "stale",
            RuntimeState::Corrupt => "corrupt",
        }
    }
}

/// Decide whether runtime state is clean, owned by a live session, stale
/// (snapshot left behind with no lock holder) or corrupt.
pub fn classify_state(paths: &Paths, holding_lock: bool) -> RuntimeState {
    let lock_busy = !holding_lock && state::probe_lock_busy(&paths.lock);
    match state::load_state(&paths.state) {
        Err(StateError::Corrupt(_)) => RuntimeState::Corrupt,
        Err(StateError::Io(_)) => RuntimeState::Stale,
        Ok(Some(_)) => {
            if lock_busy && !holding_lock {
                RuntimeState::Active
            } else {
                RuntimeState::Stale
            }
        }
        Ok(None) => {
            if lock_busy && !holding_lock {
                RuntimeState::Active
            } else if state::active_exists(&paths.active) {
                RuntimeState::Stale
            } else {
                RuntimeState::Clean
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeReport {
    pub schema: u32,
    pub ready: bool,
    pub platform: String,
    pub target: Option<String>,
    pub profile_status: String,
    pub panel: Option<[u32; 2]>,
    pub hdmi_connected: Option<bool>,
    pub external_power: bool,
    pub output: String,
    pub backlight: Option<String>,
    pub state: String,
    pub reasons: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Evaluate all entry preconditions without side effects.
///
/// `holding_lock` is true when called from `enter` after it has already
/// acquired the session lock (so its own lock must not be reported as busy).
/// `allow_battery` waives the external-power requirement (bench only).
pub fn evaluate(
    dev: &mut dyn Device,
    paths: &Paths,
    holding_lock: bool,
    allow_battery: bool,
) -> ProbeReport {
    let platform = dev.platform();
    let target = dev.target();
    let profile = target.as_deref().and_then(profile::lookup);
    let profile_status = match (&target, profile) {
        (Some(_), Some(p)) => p.calibration.as_str(),
        _ => "unknown",
    }
    .to_string();
    let panel = profile.map(|p| [p.panel.0, p.panel.1]);
    let runtime = classify_state(paths, holding_lock);

    // Non-H700 hosts fail closed on the platform check alone: do not probe
    // (or even rely on) H700-specific sysfs nodes there.
    if platform != "h700" {
        let reasons = vec![reason::NOT_H700.to_string()];
        return ProbeReport {
            schema: crate::PROTOCOL_SCHEMA,
            ready: false,
            platform,
            target,
            profile_status,
            panel,
            hdmi_connected: None,
            external_power: false,
            output: "unknown".into(),
            backlight: None,
            state: runtime.as_str().into(),
            message: Some(describe_reasons(&reasons)),
            reasons,
        };
    }

    let hdmi = dev.hdmi_connected();
    let external_power = dev.external_power();
    let output_is_hdmi = dev.output_is_hdmi();
    let debugfs_ready = dev.debugfs_ready();
    let fb0_ready = dev.fb0_ready();
    let disp_ready = dev.disp_ready();
    let backlight: Option<BacklightHandle> = dev.detect_backlight();

    let mut reasons = Vec::new();
    // All known H700 profiles are allowed to enter host mode. Calibration is
    // reported through `profile_status` for diagnostics only; an unknown
    // target has no panel/display profile and is still rejected.
    if profile.is_none() {
        reasons.push(reason::UNSUPPORTED_TARGET.to_string());
    }
    if !holding_lock && state::probe_lock_busy(&paths.lock) {
        reasons.push(reason::BUSY.to_string());
    }
    if matches!(runtime, RuntimeState::Stale | RuntimeState::Corrupt) {
        reasons.push(reason::STALE_STATE.to_string());
    }
    match hdmi {
        None => reasons.push(reason::HDMI_UNKNOWN.to_string()),
        Some(false) => reasons.push(reason::HDMI_DISCONNECTED.to_string()),
        Some(true) => {}
    }
    if !external_power && !allow_battery {
        reasons.push(reason::EXTERNAL_POWER_MISSING.to_string());
    }
    match output_is_hdmi {
        None => reasons.push(reason::OUTPUT_UNKNOWN.to_string()),
        Some(true) => reasons.push(reason::OUTPUT_ALREADY_HDMI.to_string()),
        Some(false) => {}
    }
    if !debugfs_ready {
        reasons.push(reason::DEBUGFS_MISSING.to_string());
    }
    if !fb0_ready {
        reasons.push(reason::FB0_MISSING.to_string());
    }
    if !disp_ready {
        reasons.push(reason::DISP_MISSING.to_string());
    }
    if backlight.is_none() {
        reasons.push(reason::BACKLIGHT_MISSING.to_string());
    }

    let ready = reasons.is_empty();
    let output = match output_is_hdmi {
        Some(true) => "hdmi",
        Some(false) => "lcd",
        None => "unknown",
    };
    let message = if ready {
        None
    } else {
        Some(describe_reasons(&reasons))
    };
    ProbeReport {
        schema: crate::PROTOCOL_SCHEMA,
        ready,
        platform,
        target,
        profile_status,
        panel,
        hdmi_connected: hdmi,
        external_power,
        output: output.into(),
        backlight: backlight.map(|handle| handle.label),
        state: runtime.as_str().into(),
        reasons,
        message,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StatusReport {
    pub schema: u32,
    pub platform: String,
    pub target: Option<String>,
    pub output: String,
    pub fb: Option<[u32; 2]>,
    pub fb_blank: Option<u32>,
    pub backlight: Option<String>,
    pub backlight_value: Option<String>,
    pub state: String,
    pub phase: Option<String>,
    pub owner_pid: Option<u32>,
    pub owner_alive: Option<bool>,
    pub lock_busy: bool,
    pub active: bool,
    pub last_error: Option<String>,
}

impl StatusReport {
    pub fn collect(dev: &mut dyn Device, paths: &Paths) -> StatusReport {
        let runtime = classify_state(paths, false);
        let state = state::load_state(&paths.state).ok().flatten();
        let lock_busy = state::probe_lock_busy(&paths.lock);
        let handle = dev.detect_backlight();
        let backlight_value = handle
            .as_ref()
            .and_then(|handle| dev.backlight_value(handle));
        let output = match dev.output_is_hdmi() {
            Some(true) => "hdmi",
            Some(false) => "lcd",
            None => "unknown",
        };
        let fb = dev.fb_geometry().map(|(w, h)| [w, h]);
        let fb_blank = dev.fb_blank();
        let owner_pid = state.as_ref().map(|s| s.owner_pid);
        let owner_alive = owner_pid.map(|pid| dev.process_alive(pid));
        StatusReport {
            schema: crate::PROTOCOL_SCHEMA,
            platform: dev.platform(),
            target: dev.target(),
            output: output.into(),
            fb,
            fb_blank,
            backlight: handle.as_ref().map(|h| h.label.clone()),
            backlight_value,
            state: runtime.as_str().into(),
            phase: state.as_ref().map(|s| s.phase.as_str().to_string()),
            owner_pid,
            owner_alive,
            lock_busy,
            active: state::active_exists(&paths.active),
            last_error: state.and_then(|s| s.last_error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_has_a_message() {
        for code in [
            reason::NOT_H700,
            reason::UNSUPPORTED_TARGET,
            reason::PROFILE_NOT_CALIBRATED,
            reason::HDMI_DISCONNECTED,
            reason::HDMI_UNKNOWN,
            reason::EXTERNAL_POWER_MISSING,
            reason::OUTPUT_UNKNOWN,
            reason::OUTPUT_ALREADY_HDMI,
            reason::DEBUGFS_MISSING,
            reason::FB0_MISSING,
            reason::DISP_MISSING,
            reason::BACKLIGHT_MISSING,
            reason::STALE_STATE,
            reason::BUSY,
        ] {
            assert_ne!(reason_text(code), "未知原因", "{code}");
        }
        assert_eq!(reason_text("something_new"), "未知原因");
    }

    #[test]
    fn describe_reasons_joins_messages() {
        let text = describe_reasons(&[
            reason::HDMI_DISCONNECTED.to_string(),
            reason::EXTERNAL_POWER_MISSING.to_string(),
        ]);
        assert!(text.contains("HDMI"));
        assert!(text.contains("外接电源"));
        assert!(describe_reasons(&[]).is_empty());
    }

    #[test]
    fn ready_probe_omits_message_but_keeps_null_fields() {
        let report = ProbeReport {
            schema: 1,
            ready: true,
            platform: "h700".into(),
            target: Some("rgsp".into()),
            profile_status: "calibrated".into(),
            panel: Some([720, 480]),
            hdmi_connected: Some(true),
            external_power: true,
            output: "lcd".into(),
            backlight: Some("class:/sys/class/backlight/backlight-lcd0".into()),
            state: "clean".into(),
            reasons: vec![],
            message: None,
        };
        let value: serde_json::Value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["schema"], 1);
        assert_eq!(value["ready"], true);
        assert_eq!(value["profile_status"], "calibrated");
        assert_eq!(value["panel"], serde_json::json!([720, 480]));
        assert_eq!(
            value["backlight"],
            "class:/sys/class/backlight/backlight-lcd0"
        );
        assert_eq!(value["reasons"], serde_json::json!([]));
        assert!(value.get("message").is_none());
    }

    /// Healthy H700 fake used to exercise the profile gate without touching
    /// real sysfs nodes or the display stack.
    struct HealthyH700 {
        target: &'static str,
    }

    impl HealthyH700 {
        fn paths(tag: &str) -> Paths {
            let dir =
                std::env::temp_dir().join(format!("slot-host-probe-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Paths::new(dir)
        }
    }

    impl Device for HealthyH700 {
        fn platform(&self) -> String {
            "h700".into()
        }
        fn target(&self) -> Option<String> {
            Some(self.target.into())
        }
        fn hdmi_connected(&mut self) -> Option<bool> {
            Some(true)
        }
        fn output_is_hdmi(&mut self) -> Option<bool> {
            Some(false)
        }
        fn external_power(&mut self) -> bool {
            true
        }
        fn debugfs_ready(&mut self) -> bool {
            true
        }
        fn fb0_ready(&mut self) -> bool {
            true
        }
        fn disp_ready(&mut self) -> bool {
            true
        }
        fn detect_backlight(&mut self) -> Option<BacklightHandle> {
            Some(BacklightHandle {
                kind: "class".into(),
                path: None,
                label: "class:test".into(),
                raw: "255".into(),
            })
        }
        fn backlight_value(&mut self, _handle: &BacklightHandle) -> Option<String> {
            Some("255".into())
        }
        fn fb_geometry(&mut self) -> Option<(u32, u32)> {
            Some((1280, 720))
        }
        fn fb_screen_info(&mut self) -> Option<crate::hw::FbScreenInfo> {
            None
        }
        fn fb_blank(&mut self) -> Option<u32> {
            Some(0)
        }
        fn set_fb_blank(&mut self, _value: u32) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn clear_framebuffer(&mut self) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn switch_disp0(&mut self, _param: &str) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn set_fb_geometry(&mut self, _w: u32, _h: u32) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn commit_layer(
            &mut self,
            _fb_w: u32,
            _fb_h: u32,
            _out_w: u32,
            _out_h: u32,
        ) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn write_fb(&mut self, _offset: u64, _bytes: &[u8]) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn pan_fb(&mut self, _yoffset: u32) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn set_backlight(&mut self, _value: &str) -> crate::hw::HwResult<()> {
            Ok(())
        }
        fn sleep_ms(&mut self, _ms: u64) {}
        fn now_ms(&mut self) -> u64 {
            0
        }
        fn pid(&self) -> u32 {
            std::process::id()
        }
        fn process_alive(&mut self, _pid: u32) -> bool {
            true
        }
        fn terminate(&mut self, _pid: u32) {}
    }

    #[test]
    fn every_known_profile_enters_host_mode_including_former_candidates() {
        for target in [
            "rgsp",
            "rg34xx",
            "rg34xxsp",
            "rg35xxplus",
            "rg35xxh",
            "rg35xxpro",
            "rg35xxsp",
            "rg40xxh",
            "rg40xxv",
            "rgcubexx",
            "rg28xx",
        ] {
            let paths = HealthyH700::paths(target);
            let report = evaluate(&mut HealthyH700 { target }, &paths, false, false);
            assert!(report.ready, "{target}: {:?}", report.reasons);
            assert!(report.reasons.is_empty(), "{target}: {:?}", report.reasons);
            assert_eq!(report.target.as_deref(), Some(target));
            let expected_status = profile::lookup(target).unwrap().calibration.as_str();
            assert_eq!(report.profile_status, expected_status, "{target}");
            assert!(
                !report
                    .reasons
                    .iter()
                    .any(|r| r == reason::PROFILE_NOT_CALIBRATED),
                "{target} must not be blocked on calibration"
            );
        }
    }

    #[test]
    fn unknown_targets_remain_rejected_without_a_profile() {
        let paths = HealthyH700::paths("unknown");
        let report = evaluate(&mut HealthyH700 { target: "rg3566" }, &paths, false, false);
        assert!(!report.ready);
        assert_eq!(report.profile_status, "unknown");
        assert_eq!(report.reasons, vec![reason::UNSUPPORTED_TARGET.to_string()]);
    }
}
