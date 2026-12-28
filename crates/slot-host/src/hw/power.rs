//! Sysfs parsers for HDMI hotplug, external power and the display output state.

/// Parse one extcon `state` file.
///
/// The H700 kernels write either a bare integer (`1` when the cable is
/// plugged, `0` when unplugged, as `/sys/class/extcon/hdmi/state` does) or a
/// `KEY=value` line such as `HDMI=1`.  Any line whose value parses to a
/// positive number counts as plugged; all-zero lines count as unplugged;
/// content with no numeric value is unknown (`None`), never "unplugged".
/// This mirrors the reference `reads_on` implementation (`slotPlus-main
/// crates/slot-gfx/src/hdmi.rs`).
pub fn parse_extcon_state(text: &str) -> Option<bool> {
    let mut saw_value = false;
    for line in text.lines() {
        let value = line.rsplit('=').next().unwrap_or("").trim();
        if let Ok(state) = value.parse::<u32>() {
            saw_value = true;
            if state > 0 {
                return Some(true);
            }
        }
    }
    saw_value.then_some(false)
}

/// Interpret one file inside `/sys/class/power_supply/<supply>/`.
///
/// Sysfs attribute files hold raw values: `status` is `Charging` / `Full` /
/// `Discharging`, and `online` is `1` or `0`.  External power is present on
/// `online == 1` or `status` in {`Charging`, `Full`}.
pub fn parse_supply_file(name: &str, text: &str) -> bool {
    let value = text.trim();
    match name {
        "online" => value
            .parse::<i64>()
            .map(|online| online != 0)
            .unwrap_or(false),
        "status" => value.eq_ignore_ascii_case("Charging") || value.eq_ignore_ascii_case("Full"),
        _ => false,
    }
}

/// `output` sysfs text describes the active display pipeline.
pub fn parse_disp_status(text: &str) -> Option<bool> {
    let lower = text.to_ascii_lowercase();
    if lower.trim().is_empty() {
        return None;
    }
    Some(lower.contains("hdmi output"))
}

/// Parse the panel timing from the driver's `output` sysfs summary.
///
/// The 4.9 sunxi driver prints a line like
/// `lcd output  backlight( 50)  fps:60.0   720x 480`; the width ends the
/// token before `x` and the height starts after it (spaces are allowed on
/// either side).  Returns `None` when no `lcd output` line with a size is
/// present.
pub fn parse_lcd_size(sys: &str) -> Option<(u32, u32)> {
    let line = sys.lines().find(|line| line.contains("lcd output"))?;
    let (left, right) = line.rsplit_once('x')?;
    let width: String = left
        .trim_end()
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let height: String = right
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let (w, h) = (width.parse::<u32>().ok()?, height.parse::<u32>().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// `/etc/baseos-release` style `KEY=value` with optional quotes.
pub fn parse_baseos_release(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            let unquoted = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            Some((key.trim().to_string(), unquoted.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extcon_state_accepts_bare_integers_and_key_value_forms() {
        // H700 BaseOS format: a bare integer in /sys/class/extcon/hdmi/state.
        assert_eq!(parse_extcon_state("1\n"), Some(true));
        assert_eq!(parse_extcon_state("0\n"), Some(false));
        assert_eq!(parse_extcon_state("2"), Some(true));
        assert_eq!(parse_extcon_state(" 0 "), Some(false));
        // KEY=value fallback.
        assert_eq!(parse_extcon_state("HDMI=1\n"), Some(true));
        assert_eq!(parse_extcon_state("HDMI=0\n"), Some(false));
        assert_eq!(parse_extcon_state("EXTCON_HDMI=1\n"), Some(true));
        assert_eq!(parse_extcon_state("USB=1\n"), Some(true));
        // Unknown content is never treated as unplugged.
        assert_eq!(parse_extcon_state(""), None);
        assert_eq!(parse_extcon_state("HDMI=yes\n"), None);
        assert_eq!(parse_extcon_state("not a state"), None);
    }

    #[test]
    fn lcd_size_reads_the_driver_lcd_line() {
        let sys = "screen 0:\nde_rate 696000000 hz, ref_fps:60\nmgr0: 720x480 fmt[rgb] cs[0x204] range[full] eotf[0x4] bits[8bits] err[0] force_sync[0] unblank direct_show[false] iommu[1]\n\tlcd output\tbacklight( 50)\tfps:60.0\t 720x 480\n\terr:0\tskip:0\tirq:1234\tvsync:0\tvsync_skip:0\t\n";
        assert_eq!(parse_lcd_size(sys), Some((720, 480)));
        assert_eq!(
            parse_lcd_size("lcd output backlight( 50) fps:60.9 1280x 800"),
            Some((1280, 800))
        );
        assert_eq!(
            parse_lcd_size("lcd output backlight( 50) fps:60.0 640x480"),
            Some((640, 480))
        );
        assert_eq!(
            parse_lcd_size("screen 0:\nhdmi output mode(10)\tfps:60.0\t1920x1080\n"),
            None
        );
        assert_eq!(parse_lcd_size(""), None);
    }

    #[test]
    fn power_supply_files_are_parsed_by_attribute_name() {
        assert!(parse_supply_file("online", "1\n"));
        assert!(!parse_supply_file("online", "0\n"));
        assert!(!parse_supply_file("online", "garbage"));
        assert!(parse_supply_file("status", "Charging\n"));
        assert!(parse_supply_file("status", "Full\n"));
        assert!(parse_supply_file("status", "charging"));
        assert!(!parse_supply_file("status", "Discharging\n"));
        assert!(!parse_supply_file("status", "Not charging\n"));
        // Files that are not online/status never count.
        assert!(!parse_supply_file("capacity", "100\n"));
        assert!(!parse_supply_file("type", "Mains\n"));
    }

    #[test]
    fn disp_status_detects_hdmi_output() {
        assert_eq!(parse_disp_status("device: HDMI output\n"), Some(true));
        assert_eq!(parse_disp_status("device: LCD output\n"), Some(false));
        assert_eq!(parse_disp_status("  \n"), None);
    }

    #[test]
    fn baseos_release_strips_quotes_and_comments() {
        let pairs = parse_baseos_release(
            "# comment\nBASEOS_PLATFORM=\"h700\"\nBASEOS_TARGET='rgsp'\nEMPTY=\n",
        );
        assert_eq!(
            pairs,
            vec![
                ("BASEOS_PLATFORM".to_string(), "h700".to_string()),
                ("BASEOS_TARGET".to_string(), "rgsp".to_string()),
                ("EMPTY".to_string(), "".to_string()),
            ]
        );
    }
}
