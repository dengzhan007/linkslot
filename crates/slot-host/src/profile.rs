//! H700 device profiles and the display-engine parameters shared by v0.1.
//!
//! Every known `BASEOS_TARGET` has an entry and every listed profile is
//! allowed to enter host mode.  [`Calibration`] only records whether the
//! model passed the original on-device acceptance checklist and is reported
//! as informational status; it no longer blocks the host-mode probe.  The
//! values were ported from the RG SP reference implementation and are kept
//! in one place so a per-model fix only has to touch the table.

/// Host-mode framebuffer geometry (panel-independent).
pub const HOST_FB: (u32, u32) = (1280, 720);
/// `yres_virtual` is twice the visible height in host mode.
pub const HOST_FB_VIRTUAL: (u32, u32) = (1280, 1440);
/// DE layer output window / HDMI timing the reference implementation commits.
pub const HOST_OUTPUT: (u32, u32) = (1920, 1080);

/// `dispdbg` switch parameter that routes `disp0` to the HDMI transmitter.
pub const DISP_SWITCH_HDMI: &str = "4 10 0 0 0x4 0x101 0 0 0 8";
/// `dispdbg` switch parameter that routes `disp0` back to the LCD.
pub const DISP_SWITCH_LCD: &str = "1 0";

/// FBIO blank levels (linux/fb.h).
pub const FB_BLANK_UNBLANK: u32 = 0;
pub const FB_BLANK_POWERDOWN: u32 = 4;

/// `FB_ACTIVATE_NOW | FB_ACTIVATE_FORCE`.
pub const FB_ACTIVATE_NOW_FORCE: u32 = 0x80;

/// fb0 is bound to channel 1, layer 0 by the kernel's fbdev glue.
pub const FB_LAYER_CHANNEL: u32 = 1;
pub const FB_LAYER_ID: u32 = 0;

/// Fixed sysfs / device paths on the target.
pub const BASEOS_RELEASE: &str = "/etc/baseos-release";
pub const DISPDBG_DIR: &str = "/sys/kernel/debug/dispdbg";
pub const FB_DEV: &str = "/dev/fb0";
pub const FB_BLANK: &str = "/sys/class/graphics/fb0/blank";
pub const DISP_DEV: &str = "/dev/disp";
pub const DISP_STATUS: &str = "/sys/class/disp/disp/attr/sys";
pub const EXTCON_HDMI: [&str; 3] = [
    "/sys/class/extcon/hdmi/state",
    "/sys/class/extcon/hdmi/cable.0/state",
    "/sys/class/extcon/hdmi/cable.1/state",
];
pub const BACKLIGHT_CLASS: &str = "/sys/class/backlight";
pub const POWER_SUPPLY: &str = "/sys/class/power_supply";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Calibration {
    Calibrated,
    Candidate,
}

impl Calibration {
    pub fn as_str(self) -> &'static str {
        match self {
            Calibration::Calibrated => "calibrated",
            Calibration::Candidate => "candidate",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceProfile {
    pub target: &'static str,
    /// Physical panel resolution in handheld mode.
    pub panel: (u32, u32),
    pub host_fb: (u32, u32),
    pub host_fb_virtual: (u32, u32),
    pub host_output: (u32, u32),
    pub hdmi_param: &'static str,
    pub lcd_param: &'static str,
    pub calibration: Calibration,
}

const fn profile(
    target: &'static str,
    panel: (u32, u32),
    calibration: Calibration,
) -> DeviceProfile {
    DeviceProfile {
        target,
        panel,
        host_fb: HOST_FB,
        host_fb_virtual: HOST_FB_VIRTUAL,
        host_output: HOST_OUTPUT,
        hdmi_param: DISP_SWITCH_HDMI,
        lcd_param: DISP_SWITCH_LCD,
        calibration,
    }
}

/// All H700 targets.  The calibration flag is historical acceptance status
/// only: every known target is unlocked for host mode, and the table supplies
/// the panel geometry each model needs to restore the handheld display.
pub static PROFILES: &[DeviceProfile] = &[
    profile("rgsp", (720, 480), Calibration::Calibrated),
    profile("rg34xx", (720, 480), Calibration::Calibrated),
    profile("rg34xxsp", (720, 480), Calibration::Candidate),
    profile("rg35xxplus", (640, 480), Calibration::Candidate),
    profile("rg35xxh", (640, 480), Calibration::Candidate),
    profile("rg35xxpro", (640, 480), Calibration::Candidate),
    profile("rg35xxsp", (640, 480), Calibration::Candidate),
    profile("rg40xxh", (640, 480), Calibration::Candidate),
    profile("rg40xxv", (640, 480), Calibration::Candidate),
    profile("rgcubexx", (720, 720), Calibration::Candidate),
    profile("rg28xx", (480, 640), Calibration::Candidate),
];

/// Look up a target by its `BASEOS_TARGET` string.
pub fn lookup(target: &str) -> Option<&'static DeviceProfile> {
    PROFILES.iter().find(|p| p.target == target)
}

/// Panel size for a target (calibrated or candidate — `leave` uses this to
/// restore a machine whose state snapshot is missing).
pub fn panel_size(target: &str) -> Option<(u32, u32)> {
    lookup(target).map(|p| p.panel)
}

/// Choose the panel framebuffer size when returning from HDMI.
///
/// The display driver reports the real panel timing in its sysfs summary
/// (`lcd output ... 720x 480`), which can differ from the device list that
/// produced `listed` (e.g. two RG SP revisions).  Prefer the driver-reported
/// size, but only when its orientation agrees with `listed`: portrait panels
/// (rg28xx) are sometimes reported turned by the driver, and the handheld
/// restore must keep the orientation BaseOS expects.
pub fn panel_to_restore(reported: Option<(u32, u32)>, listed: (u32, u32)) -> (u32, u32) {
    match reported {
        Some((w, h)) if (w >= h) == (listed.0 >= listed.1) => (w, h),
        _ => listed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_targets_hit_the_table() {
        assert_eq!(lookup("rgsp").map(|p| p.panel), Some((720, 480)));
        assert_eq!(lookup("rg28xx").map(|p| p.panel), Some((480, 640)));
        assert_eq!(lookup("rgcubexx").map(|p| p.panel), Some((720, 720)));
        assert_eq!(lookup("rg40xxv").map(|p| p.panel), Some((640, 480)));
        assert_eq!(lookup("rg34xxsp").map(|p| p.panel), Some((720, 480)));
    }

    #[test]
    fn unknown_targets_are_rejected() {
        assert!(lookup("unknown").is_none());
        assert!(lookup("").is_none());
        assert!(lookup("rg3566").is_none());
        assert_eq!(panel_size("kms"), None);
    }

    #[test]
    fn known_targets_record_their_original_acceptance_status() {
        let calibrated: Vec<&str> = PROFILES
            .iter()
            .filter(|p| p.calibration == Calibration::Calibrated)
            .map(|p| p.target)
            .collect();
        assert_eq!(calibrated, ["rgsp", "rg34xx"]);
        for p in PROFILES {
            if !matches!(p.target, "rgsp" | "rg34xx") {
                assert_eq!(p.calibration, Calibration::Candidate, "{}", p.target);
            }
        }
    }

    #[test]
    fn every_known_h700_target_is_unlocked_for_host_mode() {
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
            let profile = lookup(target).unwrap_or_else(|| panic!("missing profile for {target}"));
            assert_ne!(profile.panel.0, 0, "{target}");
            assert_ne!(profile.panel.1, 0, "{target}");
        }
    }

    #[test]
    fn host_parameters_are_shared() {
        for p in PROFILES {
            assert_eq!(p.host_fb, (1280, 720));
            assert_eq!(p.host_fb_virtual, (1280, 1440));
            assert_eq!(p.host_output, (1920, 1080));
            assert_eq!(p.hdmi_param, "4 10 0 0 0x4 0x101 0 0 0 8");
            assert_eq!(p.lcd_param, "1 0");
        }
    }

    #[test]
    fn calibration_strings_are_stable() {
        assert_eq!(Calibration::Calibrated.as_str(), "calibrated");
        assert_eq!(Calibration::Candidate.as_str(), "candidate");
    }

    #[test]
    fn panel_restore_prefers_reported_size_but_keeps_orientation() {
        assert_eq!(panel_to_restore(Some((720, 480)), (640, 480)), (720, 480));
        assert_eq!(panel_to_restore(Some((640, 480)), (720, 480)), (640, 480));
        assert_eq!(panel_to_restore(None, (640, 480)), (640, 480));
        // A portrait panel keeps the device-list orientation.
        assert_eq!(panel_to_restore(Some((640, 480)), (480, 640)), (480, 640));
        assert_eq!(panel_to_restore(Some((480, 640)), (480, 640)), (480, 640));
        // Square panels accept the reported size.
        assert_eq!(panel_to_restore(Some((720, 720)), (720, 720)), (720, 720));
    }
}
