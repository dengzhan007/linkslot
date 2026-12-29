//! The hardware identity on PaperPlane.
//!
//! PaperPlane publishes `PP_DEVICE_NAME='Anbernic RG34XX'` in
//! `/etc/paperplane-device`, and `start.sh` exports `SLOT_DEVICE` plus
//! `PAPERPLANE_BUILD_ID`.  This small crate is shared by the Slot frontend
//! and the linkSlot CLI so both use the same model id.

use std::sync::OnceLock;

pub mod paperplane;

const HOSTNAME_PATH: &str = "/etc/hostname";
const TARGET_ENV: &str = "LINKSLOT_DEVICE_TARGET";
const MODEL_ENV: &str = "LINKSLOT_DEVICE_MODEL";

static CURRENT: OnceLock<DeviceInfo> = OnceLock::new();

/// The exact hardware target and the name shown to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    target: String,
    model: String,
    /// `PAPERPLANE_BUILD_ID` when running as a PaperPlane frontend.
    paperplane_build: Option<String>,
}

impl DeviceInfo {
    pub fn new(target: impl Into<String>, model: impl Into<String>) -> Self {
        let target = slug(&target.into());
        let model = model.into().trim().to_string();
        let model = if model.is_empty() {
            target.clone()
        } else {
            model
        };
        DeviceInfo {
            target,
            model,
            paperplane_build: None,
        }
    }

    pub(crate) fn set_paperplane_build(&mut self, build: Option<String>) {
        self.paperplane_build = build.filter(|b| !b.trim().is_empty());
    }

    /// PaperPlane image build id (`PAPERPLANE_BUILD_ID`), for the About page
    /// and the Web status.
    pub fn paperplane_build(&self) -> Option<&str> {
        self.paperplane_build.as_deref()
    }

    /// Exact machine target, e.g. `rg34xxsp`.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Safe prefix for persistent IDs, e.g. `rg34xxsp`.
    pub fn slug(&self) -> String {
        slug(&self.target)
    }

    /// Human-readable name, e.g. `Anbernic RG34XX SP`.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Read the current machine, with environment overrides for tests and
    /// recovery. The answer is cached for the life of the process; hardware
    /// does not change at runtime.
    pub fn current() -> DeviceInfo {
        CURRENT.get_or_init(read_current).clone()
    }
}

fn read_current() -> DeviceInfo {
    let env_target = std::env::var(TARGET_ENV).ok();
    let env_model = std::env::var(MODEL_ENV).ok();
    if env_target.is_some() || env_model.is_some() {
        let target = env_target.unwrap_or_else(|| "device".into());
        let model = env_model.unwrap_or_else(|| target.clone());
        return DeviceInfo::new(target, model);
    }
    // `start.sh` exports SLOT_DEVICE from the PaperPlane image (the device is
    // fixed at build time), which is more specific than the facts file.
    if let Ok(word) = std::env::var(paperplane::ENV_DEVICE) {
        if let Some(target) = paperplane::normalize_target(&word) {
            let model = paperplane::model_for_target(target).unwrap_or(target);
            let mut info = DeviceInfo::new(target, model);
            info.set_paperplane_build(paperplane::build_id());
            return info;
        }
    }
    if let Ok(text) = std::fs::read_to_string(paperplane::DEVICE_FACTS_PATH) {
        if let Some(info) =
            paperplane::device_info_from_facts(&text, paperplane::build_id().as_deref())
        {
            return info;
        }
    }
    if let Some(hostname) = read_hostname() {
        return DeviceInfo::new(hostname.clone(), hostname);
    }
    DeviceInfo::new("device", "未知设备")
}

fn slug(value: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "device".into()
    } else {
        out
    }
}

fn read_hostname() -> Option<String> {
    let text = std::fs::read_to_string(HOSTNAME_PATH).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if !line.is_empty() && !line.starts_with('#') {
            return Some(line.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_falls_back_to_the_target_when_missing() {
        let info = DeviceInfo::new("rg35xxh", "   ");
        assert_eq!(info.target(), "rg35xxh");
        assert_eq!(info.slug(), "rg35xxh");
        assert_eq!(info.model(), "rg35xxh");
    }

    #[test]
    fn punctuation_is_safe_for_json_and_webdav_names() {
        let info = DeviceInfo::new("Anbernic RG34XX SP!", "Anbernic RG34XX SP");
        assert_eq!(info.slug(), "anbernic-rg34xx-sp");
        assert_eq!(info.model(), "Anbernic RG34XX SP");
    }

    #[test]
    fn empty_target_still_yields_a_usable_identity() {
        let info = DeviceInfo::new("", "");
        assert!(!info.slug().is_empty());
        assert!(!info.model().is_empty());
    }
}
