//! Sysfs parsers for HDMI hotplug and external power.

/// Parse one extcon `state` file.
///
/// Kernels write either a bare integer (`1` when the cable is plugged, `0`
/// when unplugged, as `/sys/class/extcon/hdmi/state` does) or a `KEY=value`
/// line such as `HDMI=1`.  Any line whose value parses to a positive number
/// counts as plugged; all-zero lines count as unplugged; content with no
/// numeric value is unknown (`None`), never "unplugged".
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
///
/// Callers must only pass non-battery supplies (`type` != `Battery`); the
/// battery node itself exposes `online=1` and `Full` while on battery power.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extcon_state_accepts_bare_integers_and_key_value_forms() {
        assert_eq!(parse_extcon_state("1\n"), Some(true));
        assert_eq!(parse_extcon_state("0\n"), Some(false));
        assert_eq!(parse_extcon_state("2"), Some(true));
        assert_eq!(parse_extcon_state(" 0 "), Some(false));
        assert_eq!(parse_extcon_state("HDMI=1\n"), Some(true));
        assert_eq!(parse_extcon_state("HDMI=0\n"), Some(false));
        assert_eq!(parse_extcon_state("EXTCON_HDMI=1\n"), Some(true));
        assert_eq!(parse_extcon_state("USB=1\n"), Some(true));
        assert_eq!(parse_extcon_state(""), None);
        assert_eq!(parse_extcon_state("HDMI=yes\n"), None);
        assert_eq!(parse_extcon_state("not a state"), None);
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
    }
}
