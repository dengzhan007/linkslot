//! PaperPlane device profiles (panel geometry and host geometry).

/// Host-mode canvas geometry.
pub const HOST_FB: (u32, u32) = (1280, 720);
/// HDMI output timing metadata recorded in session state.
pub const HOST_OUTPUT: (u32, u32) = (1920, 1080);

/// Optional legacy extcon state nodes (PaperPlane falls back to DRM connectors).
pub const EXTCON_HDMI: [&str; 3] = [
    "/sys/class/extcon/hdmi/state",
    "/sys/class/extcon/hdmi/cable.0/state",
    "/sys/class/extcon/hdmi/cable.1/state",
];
/// Sysfs directory holding power supplies for external-power checks.
pub const POWER_SUPPLY: &str = "/sys/class/power_supply";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceProfile {
    pub target: &'static str,
    /// Physical panel resolution in handheld mode.
    pub panel: (u32, u32),
    pub host_fb: (u32, u32),
    pub host_output: (u32, u32),
}

const fn profile(target: &'static str, panel: (u32, u32)) -> DeviceProfile {
    DeviceProfile {
        target,
        panel,
        host_fb: HOST_FB,
        host_output: HOST_OUTPUT,
    }
}

/// Supported PaperPlane H700 models and their handheld panel geometry.
pub static PROFILES: &[DeviceProfile] = &[
    profile("rgsp", (720, 480)),
    profile("rg34xx", (720, 480)),
    profile("rg34xxsp", (720, 480)),
    profile("rg35xxplus", (640, 480)),
    profile("rg35xxh", (640, 480)),
    profile("rg35xxpro", (640, 480)),
    profile("rg35xxsp", (640, 480)),
    profile("rg40xxh", (640, 480)),
    profile("rg40xxv", (640, 480)),
    profile("rgcubexx", (720, 720)),
    profile("rg28xx", (480, 640)),
];

/// Look up a target profile by its `DeviceInfo::target()` identifier.
pub fn lookup(target: &str) -> Option<&'static DeviceProfile> {
    PROFILES.iter().find(|p| p.target == target)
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
    }

    #[test]
    fn every_known_target_has_panel_and_host_geometry() {
        for p in PROFILES {
            assert_ne!(p.panel.0, 0, "{}", p.target);
            assert_ne!(p.panel.1, 0, "{}", p.target);
            assert_eq!(p.host_fb, (1280, 720));
            assert_eq!(p.host_output, (1920, 1080));
        }
    }
}
