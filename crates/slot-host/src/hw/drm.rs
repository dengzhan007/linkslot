//! DRM/KMS output state on mainline kernels (PaperPlane).
//!
//! The vendor 4.9 kernel reports HDMI hotplug through extcon and the active
//! output through `/sys/class/disp/...`.  Mainline has neither: the DRM
//! connector class (`/sys/class/drm/card*-HDMI-A-*/status`, `modes`) is the
//! source of truth.  Only pure parsers and sysfs reads live here so the rules
//! are testable on the host.

use std::path::Path;

pub const DRM_CLASS: &str = "/sys/class/drm";

/// `Some(true)` for a connected HDMI connector (`status` = "connected"),
/// `Some(false)` for "disconnected", `None` for anything else.
pub fn hdmi_connector_state(connector_name: &str, status_text: &str) -> Option<bool> {
    if !connector_name.contains("HDMI-A-") {
        return None;
    }
    match status_text.trim() {
        "connected" => Some(true),
        "disconnected" => Some(false),
        _ => None,
    }
}

/// Scan a DRM class directory: `Some(true)` when any HDMI connector is
/// connected, `Some(false)` when HDMI connectors exist but none is connected,
/// `None` when the directory has no readable HDMI connector.
pub fn hdmi_connected_in(dir: &Path) -> Option<bool> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut known = false;
    let mut connected = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.contains("HDMI-A-") {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(entry.path().join("status")) {
            if let Some(state) = hdmi_connector_state(&name, &text) {
                known = true;
                if state {
                    connected = true;
                }
            }
        }
    }
    known.then_some(connected)
}

pub fn hdmi_connected() -> Option<bool> {
    hdmi_connected_in(Path::new(DRM_CLASS))
}

/// Retry budget for entry-time HDMI detection (100 ms interval, up to 0.8 s).
pub const ENTRY_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
pub const ENTRY_MAX_RETRIES: u32 = 8;

/// Sample `read` until HDMI reports connected, retrying up to `max_retries`
/// times with `sleep` before each retry.
///
/// Returns `Some(true)` immediately once connected. When it never connects,
/// preserves the distinction between "at least one definite `disconnected`"
/// (`Some(false)`) and "status never readable" (`None`).
pub fn hdmi_connected_with_retry(
    mut read: impl FnMut() -> Option<bool>,
    max_retries: u32,
    mut sleep: impl FnMut(),
) -> Option<bool> {
    let mut saw_disconnected = false;
    for attempt in 0..=max_retries {
        if attempt > 0 {
            sleep();
        }
        match read() {
            Some(true) => return Some(true),
            Some(false) => saw_disconnected = true,
            None => {}
        }
    }
    if saw_disconnected { Some(false) } else { None }
}

/// Entry-time HDMI check with bounded debounce for transient status flicker.
///
/// Both `linkdock::probe` (before exiting 75) and `session::begin_host_drm`
/// (after `--host` starts) use this. When the handheld DRM fd closes during
/// handoff, or with `video=HDMI-A-1:d` and no HPD IRQ on PaperPlane, a single
/// instantaneous `status` read can catch a transient `disconnected`/`unknown`
/// even while the cable is plugged in.
pub fn hdmi_connected_entry() -> Option<bool> {
    hdmi_connected_with_retry(hdmi_connected, ENTRY_MAX_RETRIES, || {
        std::thread::sleep(ENTRY_RETRY_INTERVAL);
    })
}

/// Parse a connector's `modes` file (one `WxH` per line, extra tokens
/// ignored) into `(w, h)` pairs in file order.
pub fn parse_modes(text: &str) -> Vec<(u32, u32)> {
    let mut modes = Vec::new();
    for line in text.lines() {
        let Some(word) = line.split_whitespace().next() else {
            continue;
        };
        let Some((w, h)) = word.split_once('x') else {
            continue;
        };
        if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) {
            if w > 0 && h > 0 && !modes.contains(&(w, h)) {
                modes.push((w, h));
            }
        }
    }
    modes
}

/// Pick the host output mode: the first preference present in the connector's
/// modes, else the first mode the TV reports.
pub fn pick_host_mode(text: &str, prefer: &[(u32, u32)]) -> Option<(u32, u32)> {
    let modes = parse_modes(text);
    for want in prefer {
        if modes.contains(want) {
            return Some(*want);
        }
    }
    modes.first().copied()
}

/// The HDMI connector's `modes` text from a DRM class directory (first
/// connected HDMI connector with modes).
pub fn hdmi_modes_in(dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut names: Vec<(String, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("HDMI-A-"))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path) in names {
        let status = std::fs::read_to_string(path.join("status")).unwrap_or_default();
        if hdmi_connector_state(&name, &status) == Some(true) {
            if let Ok(modes) = std::fs::read_to_string(path.join("modes")) {
                if !parse_modes(&modes).is_empty() {
                    return Some(modes);
                }
            }
        }
    }
    None
}

/// The best host mode the connected TV offers (`None` without an HDMI TV).
pub fn hdmi_host_mode() -> Option<(u32, u32)> {
    let modes = hdmi_modes_in(Path::new(DRM_CLASS))?;
    pick_host_mode(&modes, &[(1280, 720), (1920, 1080)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_states_parse_only_hdmi_connectors() {
        assert_eq!(hdmi_connector_state("card0-HDMI-A-1", "connected\n"), Some(true));
        assert_eq!(
            hdmi_connector_state("card0-HDMI-A-1", "disconnected\n"),
            Some(false)
        );
        assert_eq!(hdmi_connector_state("card0-DSI-1", "connected\n"), None);
        assert_eq!(hdmi_connector_state("card0-HDMI-A-1", "unknown\n"), None);
    }

    #[test]
    fn sysfs_scan_reports_connected_disconnected_or_missing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(hdmi_connected_in(dir.path()), None);

        let dsi = dir.path().join("card0-DSI-1");
        std::fs::create_dir_all(&dsi).unwrap();
        std::fs::write(dsi.join("status"), "connected\n").unwrap();
        // Only a non-HDMI connector: no HDMI information.
        assert_eq!(hdmi_connected_in(dir.path()), None);

        let hdmi = dir.path().join("card0-HDMI-A-1");
        std::fs::create_dir_all(&hdmi).unwrap();
        std::fs::write(hdmi.join("status"), "disconnected\n").unwrap();
        assert_eq!(hdmi_connected_in(dir.path()), Some(false));
        std::fs::write(hdmi.join("status"), "connected\n").unwrap();
        assert_eq!(hdmi_connected_in(dir.path()), Some(true));
    }

    #[test]
    fn hdmi_entry_retry_tolerates_flicker_and_keeps_unknown_distinct() {
        let mut sleeps = 0;
        // Connected on the first sample: no sleep at all.
        assert_eq!(
            hdmi_connected_with_retry(|| Some(true), 8, || sleeps += 1),
            Some(true)
        );
        assert_eq!(sleeps, 0);

        // Flickers disconnected/unknown then settles connected: returns early.
        let mut seq = [Some(false), None, Some(true)].into_iter();
        sleeps = 0;
        assert_eq!(
            hdmi_connected_with_retry(|| seq.next().unwrap_or(Some(false)), 8, || sleeps += 1),
            Some(true)
        );
        assert_eq!(sleeps, 2);

        // Never connects, sees disconnected at least once: Some(false) with full retries.
        sleeps = 0;
        assert_eq!(
            hdmi_connected_with_retry(|| Some(false), 4, || sleeps += 1),
            Some(false)
        );
        assert_eq!(sleeps, 4);

        // Disconnected once among unknowns still reports disconnected (not unknown).
        let mut seq2 = [None, Some(false)].into_iter();
        assert_eq!(
            hdmi_connected_with_retry(|| seq2.next().unwrap_or(None), 1, || {}),
            Some(false)
        );

        // Never readable: stays None (unknown).
        assert_eq!(hdmi_connected_with_retry(|| None, 2, || {}), None);
    }

    #[test]
    fn host_mode_prefers_720p_then_1080p_then_the_first_mode() {
        let both = "1920x1080\n1280x720\n720x480\n";
        assert_eq!(
            pick_host_mode(both, &[(1280, 720), (1920, 1080)]),
            Some((1280, 720))
        );
        let only_1080 = "1920x1080\n720x480\n";
        assert_eq!(
            pick_host_mode(only_1080, &[(1280, 720), (1920, 1080)]),
            Some((1920, 1080))
        );
        let odd = "1024x768\n800x600\n";
        assert_eq!(
            pick_host_mode(odd, &[(1280, 720), (1920, 1080)]),
            Some((1024, 768))
        );
        assert_eq!(pick_host_mode("", &[(1280, 720)]), None);
    }

    #[test]
    fn modes_file_parses_and_dedupes() {
        assert_eq!(
            parse_modes("1280x720 60 1 2 3\n1280x720\n1920x1080\nbogus\n"),
            vec![(1280, 720), (1920, 1080)]
        );
        let dir = tempfile::tempdir().unwrap();
        let hdmi = dir.path().join("card0-HDMI-A-1");
        std::fs::create_dir_all(&hdmi).unwrap();
        std::fs::write(hdmi.join("status"), "connected\n").unwrap();
        std::fs::write(hdmi.join("modes"), "1920x1080\n1280x720\n").unwrap();
        assert_eq!(
            hdmi_modes_in(dir.path()).as_deref(),
            Some("1920x1080\n1280x720\n")
        );
        assert_eq!(
            pick_host_mode(&hdmi_modes_in(dir.path()).unwrap(), &[(1280, 720)]),
            Some((1280, 720))
        );
    }
}
