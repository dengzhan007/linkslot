use std::fs;
use std::path::Path;

use slot::input::evdev::{
    analog_axis, analog_value, decode, has_bit, node_identity, normalize_analog, pick_devices,
    to_raw, AbsInfo, EVENT_BYTES,
};
use slot_input::{Btn, RawEvent};

fn packet(kind: u16, code: u16, value: i32) -> [u8; EVENT_BYTES] {
    let mut b = [0x11u8; EVENT_BYTES];
    b[16] = kind as u8;
    b[17] = (kind >> 8) as u8;
    b[18] = code as u8;
    b[19] = (code >> 8) as u8;
    b[20..24].copy_from_slice(&value.to_le_bytes());
    b
}

const EV_KEY: u16 = 0x01;
const EV_SW: u16 = 0x05;
const EV_SYN: u16 = 0x00;
const CODE_R1: u16 = 0x135;
const KEY_VOLUMEUP: u16 = 115;
const SW_LID: u16 = 0x00;

#[test]
fn a_key_press_decodes_from_the_evdev_byte_layout() {
    let down = decode(&packet(EV_KEY, CODE_R1, 1)).and_then(to_raw);
    assert_eq!(down, Some(RawEvent::Down(Btn::R1)));
    let up = decode(&packet(EV_KEY, CODE_R1, 0)).and_then(to_raw);
    assert_eq!(up, Some(RawEvent::Up(Btn::R1)));
    let vol = decode(&packet(EV_KEY, KEY_VOLUMEUP, 1)).and_then(to_raw);
    assert_eq!(vol, Some(RawEvent::Down(Btn::VolUp)));
}

#[test]
fn autorepeat_is_not_a_press() {
    assert_eq!(decode(&packet(EV_KEY, CODE_R1, 2)).and_then(to_raw), None);
}

#[test]
fn the_lid_arrives_as_a_switch_rather_than_a_key() {
    let shut = decode(&packet(EV_SW, SW_LID, 1)).and_then(to_raw);
    assert_eq!(shut, Some(RawEvent::Down(Btn::Lid)));
    let open = decode(&packet(EV_SW, SW_LID, 0)).and_then(to_raw);
    assert_eq!(open, Some(RawEvent::Up(Btn::Lid)));
    assert_ne!(
        decode(&packet(EV_KEY, SW_LID, 1)).and_then(to_raw),
        Some(RawEvent::Down(Btn::Lid))
    );
}

#[test]
fn frame_markers_and_unmapped_codes_are_dropped() {
    assert_eq!(decode(&packet(EV_SYN, 0, 0)).and_then(to_raw), None);
    assert_eq!(decode(&packet(EV_KEY, 0x2ff, 1)).and_then(to_raw), None);
}

#[test]
fn a_short_read_decodes_to_nothing_rather_than_panicking() {
    assert!(decode(&[0u8; EVENT_BYTES - 1]).is_none());
    assert!(decode(&[]).is_none());
}

#[test]
fn a_capability_bitmask_is_indexed_from_the_last_word() {
    assert!(has_bit("10 0", 68));
    assert!(!has_bit("10 0", 4));
    assert!(has_bit("8", 3));
    assert!(!has_bit("", 0));
    assert!(!has_bit("0 0 0", 300));
}

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

fn input_tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    for node in ["event0", "event1", "event2", "mice"] {
        write(&dev.join(node), "");
    }
    write(&sys.join("event0/device/name"), "axp2202-pek\n");
    write(&sys.join("event0/device/capabilities/key"), "0\n");
    write(&sys.join("event1/device/name"), "gpio-keys\n");
    write(
        &sys.join("event1/device/capabilities/key"),
        "1000000000000 0 0 0 0\n",
    );
    write(&sys.join("event2/device/name"), "gpio-keys-lid\n");
    write(&sys.join("event2/device/capabilities/key"), "0\n");
    write(&sys.join("event2/device/capabilities/sw"), "1\n");
    d
}

#[test]
fn devices_are_picked_by_capability_and_never_by_position() {
    let d = input_tree();
    let picked = pick_devices(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
    );
    let names: Vec<_> = picked
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["event1", "event2"]);
}

#[test]
fn an_internal_analog_stick_without_face_buttons_is_opened() {
    let d = tempfile::tempdir().unwrap();
    let dev = d.path().join("dev/input");
    let sys = d.path().join("sys/class/input");
    write(&dev.join("event0"), "");
    write(&sys.join("event0/device/name"), "adc-joystick\n");
    write(&sys.join("event0/device/capabilities/key"), "0\n");
    write(&sys.join("event0/device/capabilities/abs"), "3\n");

    assert_eq!(
        pick_devices(&dev, &sys),
        [dev.join("event0")],
        "the built-in stick node was skipped"
    );
}

#[test]
fn motion_sensors_are_not_mistaken_for_a_built_in_stick() {
    let d = tempfile::tempdir().unwrap();
    let dev = d.path().join("dev/input");
    let sys = d.path().join("sys/class/input");
    write(&dev.join("event0"), "");
    write(&sys.join("event0/device/name"), "accel_3d\n");
    write(&sys.join("event0/device/capabilities/key"), "0\n");
    write(&sys.join("event0/device/capabilities/abs"), "3\n");

    assert!(pick_devices(&dev, &sys).is_empty());
}

#[test]
fn an_external_avrcp_remote_does_not_steal_a_gamepad_slot() {
    let d = input_tree();
    let sys = d.path().join("sys/class/input");
    let device = sys.join("event3/device");
    write(&d.path().join("dev/input/event3"), "");
    write(&device.join("name"), "客厅电视 (AVRCP)\n");
    write(&device.join("phys"), "cc:98:8b:11:22:33\n");
    // KEY_VOLUMEUP (115), not one of the gamepad key bits.
    write(&device.join("capabilities/key"), "0 8000000000000\n");

    let picked = pick_devices(&d.path().join("dev/input"), &sys);
    assert!(
        !picked.iter().any(|path| path.ends_with("event3")),
        "the AVRCP node was opened as a gamepad: {picked:?}"
    );
}

#[test]
fn an_input_node_with_no_sysfs_entry_is_skipped_rather_than_opened() {
    let d = tempfile::tempdir().unwrap();
    write(&d.path().join("dev/input/event0"), "");
    let picked = pick_devices(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
    );
    assert!(picked.is_empty(), "{picked:?}");
}

#[test]
fn the_survey_reports_the_nodes_that_were_not_opened_too() {
    let d = input_tree();
    let lines = slot::input::trace::survey(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
    );
    let line = |node: &str| {
        lines
            .iter()
            .find(|l| l.contains(node))
            .unwrap_or_else(|| panic!("{node} was left out of the survey: {lines:?}"))
            .clone()
    };
    assert!(line("event0").contains("skipped"), "{}", line("event0"));
    assert!(
        line("event0").contains("axp2202-pek"),
        "the survey did not name the node: {}",
        line("event0")
    );
    assert!(line("event1").contains("opened"), "{}", line("event1"));
    assert!(line("event2").contains("opened"), "{}", line("event2"));
}

#[test]
fn an_unmapped_code_is_traced_by_number_rather_than_dropped() {
    let ev = |code| slot::input::evdev::Ev {
        kind: EV_KEY,
        code,
        value: 1,
    };
    let mapped = slot::input::trace::event_line("event1", 12, ev(CODE_R1));
    assert!(mapped.contains("R1"), "{mapped}");
    let unmapped = slot::input::trace::event_line("event1", 13, ev(0x2ff));
    assert!(unmapped.contains("0x2ff"), "{unmapped}");
    assert!(
        unmapped.contains("unmapped"),
        "an unknown code has to say so, or it looks like nothing arrived: {unmapped}"
    );
}

#[test]
fn a_trace_writes_the_survey_to_the_card() {
    let d = input_tree();
    let card = tempfile::tempdir().unwrap();
    let input = slot::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
        card.path(),
        true,
    );
    drop(input);
    let log = std::fs::read_to_string(card.path().join("linkSlot/Logs/input-trace.log"))
        .expect("no trace file reached the card");
    assert!(log.contains("event0 skipped"), "{log}");
    assert!(log.contains("event1 opened"), "{log}");
    assert!(log.contains("gpio-keys-lid"), "{log}");
}

#[test]
fn no_trace_file_is_written_unless_one_was_asked_for() {
    let d = input_tree();
    let card = tempfile::tempdir().unwrap();
    let input = slot::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
        card.path(),
        false,
    );
    drop(input);
    assert!(!card.path().join("linkSlot/Logs/input-trace.log").exists());
}

#[test]
fn the_pad_is_polled_as_fast_as_the_kernel_tick_allows() {
    let d = input_tree();
    let sys = d.path().join("sys/class/input");
    write(&sys.join("event1/device/poll"), "20\n");
    write(&sys.join("event0/device/poll"), "20\n");
    let card = tempfile::tempdir().unwrap();
    let input =
        slot::input::DeviceInput::open_in(&d.path().join("dev/input"), &sys, card.path(), false);
    drop(input);
    let poll = |node: &str| std::fs::read_to_string(sys.join(node).join("device/poll")).unwrap();
    assert_eq!(
        poll("event1").trim(),
        "10",
        "the pad is still polled at 20 ms"
    );
    assert_eq!(
        poll("event0").trim(),
        "20",
        "a node slot does not read was changed"
    );
}

#[test]
fn a_pad_already_polled_faster_is_left_alone() {
    let d = input_tree();
    let sys = d.path().join("sys/class/input");
    write(&sys.join("event1/device/poll"), "5\n");
    let card = tempfile::tempdir().unwrap();
    drop(slot::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &sys,
        card.path(),
        false,
    ));
    let poll = std::fs::read_to_string(sys.join("event1/device/poll")).unwrap();
    assert_eq!(poll.trim(), "5");
}

#[test]
fn the_pad_maps_by_the_codes_the_device_sends() {
    let expected = [
        (0x130, Btn::A),
        (0x131, Btn::B),
        (0x132, Btn::Y),
        (0x133, Btn::X),
        (0x134, Btn::L1),
        (0x135, Btn::R1),
        (0x136, Btn::Select),
        (0x137, Btn::Start),
        (0x138, Btn::Menu),
        (0x13a, Btn::L2),
        (0x13b, Btn::R2),
        (115, Btn::VolUp),
        (114, Btn::VolDown),
        (116, Btn::Power),
    ];
    for (code, want) in expected {
        assert_eq!(
            slot::input::evdev::code_to_btn(code),
            Some(want),
            "code {code:#x}"
        );
    }
}

#[test]
fn the_menu_buttons_second_code_is_swallowed() {
    assert_eq!(slot::input::evdev::code_to_btn(0x162), None);
}

#[test]
fn the_d_pad_arrives_as_a_hat_rather_than_as_keys() {
    let mut hat = slot::input::evdev::Hat::default();
    let ev = |code, value| slot::input::evdev::Ev {
        kind: slot::input::evdev::EV_ABS,
        code,
        value,
    };
    assert_eq!(hat.feed(ev(0x11, -1)), vec![RawEvent::Down(Btn::Up)]);
    assert_eq!(hat.feed(ev(0x11, 0)), vec![RawEvent::Up(Btn::Up)]);
    assert_eq!(hat.feed(ev(0x11, 1)), vec![RawEvent::Down(Btn::Down)]);
    assert_eq!(hat.feed(ev(0x11, 0)), vec![RawEvent::Up(Btn::Down)]);
    assert_eq!(hat.feed(ev(0x10, -1)), vec![RawEvent::Down(Btn::Left)]);
    assert_eq!(hat.feed(ev(0x10, 0)), vec![RawEvent::Up(Btn::Left)]);
    assert_eq!(hat.feed(ev(0x10, 1)), vec![RawEvent::Down(Btn::Right)]);
    assert_eq!(hat.feed(ev(0x10, 0)), vec![RawEvent::Up(Btn::Right)]);
}

#[test]
fn a_hat_swung_end_to_end_releases_before_it_presses() {
    let mut hat = slot::input::evdev::Hat::default();
    let ev = |code, value| slot::input::evdev::Ev {
        kind: slot::input::evdev::EV_ABS,
        code,
        value,
    };
    assert_eq!(hat.feed(ev(0x10, -1)), vec![RawEvent::Down(Btn::Left)]);
    assert_eq!(
        hat.feed(ev(0x10, 1)),
        vec![RawEvent::Up(Btn::Left), RawEvent::Down(Btn::Right)]
    );
    assert!(hat.feed(ev(0x10, 1)).is_empty());
}

#[test]
fn an_external_gamepad_is_opened_with_the_standard_mapping() {
    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    write(&dev.join("event0"), "");
    write(
        &sys.join("event0/device/name"),
        "Xbox Wireless Controller\n",
    );
    // 0x130 is BTN_SOUTH; the bitmask is indexed from the last word, so put
    // the bit in the last word the same way the kernel prints it.
    write(
        &sys.join("event0/device/capabilities/key"),
        "1000000000000 0 0 0 0\n",
    );
    write(&sys.join("event0/device/uniq"), "aa:bb:cc:dd:ee:ff\n");
    assert_eq!(
        pick_devices(&dev, &sys).len(),
        1,
        "an external HID gamepad must be opened now"
    );
    assert_eq!(
        slot::input::evdev::node_map(&sys, &dev.join("event0")),
        slot::input::evdev::PadMap::Standard
    );
}

#[test]
fn a_bluetooth_pad_and_the_internal_pad_are_both_opened() {
    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    for node in ["event0", "event1"] {
        write(&dev.join(node), "");
        write(&sys.join(node).join("device/name"), "gpio-keys\n");
        write(
            &sys.join(node).join("device/capabilities/key"),
            "1000000000000 0 0 0 0\n",
        );
    }
    write(&sys.join("event0/device/uniq"), "aa:bb:cc:dd:ee:ff\n");
    let names: Vec<_> = pick_devices(&dev, &sys)
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["event0", "event1"], "a pad node was skipped");
}

#[test]
fn the_standard_map_uses_linux_west_and_north_for_x_and_y() {
    use slot::input::evdev::{code_to_btn, code_to_btn_standard, to_raw_map, Ev, PadMap};
    use slot_input::{Btn, RawEvent};

    // Vendor layout: 0x132 is Y and 0x133 is X.
    assert_eq!(code_to_btn(0x132), Some(Btn::Y));
    assert_eq!(code_to_btn(0x133), Some(Btn::X));
    // Linux HID layout: WEST (0x134) is X and NORTH (0x133) is Y.
    assert_eq!(code_to_btn_standard(0x134), Some(Btn::X));
    assert_eq!(code_to_btn_standard(0x133), Some(Btn::Y));
    assert_eq!(code_to_btn_standard(0x136), Some(Btn::L1));
    assert_eq!(code_to_btn_standard(0x137), Some(Btn::R1));
    assert_eq!(code_to_btn_standard(0x13a), Some(Btn::Select));
    assert_eq!(code_to_btn_standard(0x13b), Some(Btn::Start));
    assert_eq!(code_to_btn_standard(0x13c), Some(Btn::Menu));
    assert_eq!(code_to_btn_standard(0x138), Some(Btn::L2));
    assert_eq!(code_to_btn_standard(0x139), Some(Btn::R2));
    assert_eq!(code_to_btn_standard(0x220), Some(Btn::Up));
    assert_eq!(
        to_raw_map(
            Ev {
                kind: slot::input::evdev::EV_KEY,
                code: 0x133,
                value: 1,
            },
            PadMap::Standard
        ),
        Some(RawEvent::Down(Btn::Y))
    );
}

#[test]
fn the_paperplane_h700_builtin_map_follows_the_printed_labels() {
    use slot::input::evdev::{to_raw_map, Ev, PadMap, EV_KEY};
    use slot_input::{Btn, RawEvent};

    // PaperPlane's H700 mainline device tree and the official menu's
    // PP_KEY_MAP: the printed labels, not the old vendor or Xbox positions.
    let map = [
        (544, Btn::Up),
        (545, Btn::Down),
        (546, Btn::Left),
        (547, Btn::Right),
        (305, Btn::A),
        (304, Btn::B),
        (308, Btn::X),
        (307, Btn::Y),
        (310, Btn::L1),
        (311, Btn::R1),
        (312, Btn::L2),
        (313, Btn::R2),
        (314, Btn::Select),
        (315, Btn::Start),
        (316, Btn::Menu),
        (115, Btn::VolUp),
        (114, Btn::VolDown),
        (116, Btn::Power),
    ];
    for (code, btn) in map {
        let raw = |value| {
            to_raw_map(
                Ev {
                    kind: EV_KEY,
                    code,
                    value,
                },
                PadMap::PaperPlane,
            )
        };
        assert_eq!(raw(1), Some(RawEvent::Down(btn)), "code {code} press");
        assert_eq!(raw(0), Some(RawEvent::Up(btn)), "code {code} release");
        assert_eq!(raw(2), None, "code {code} autorepeat");
    }

    // The old vendor layout has no direction keys at all and different
    // meanings for most face/shoulder keys.  It must never be selected for
    // PaperPlane's built-in gamepad.
    assert_eq!(
        to_raw_map(
            Ev {
                kind: EV_KEY,
                code: 0x220,
                value: 1,
            },
            PadMap::Vendor
        ),
        None
    );
    assert_eq!(
        to_raw_map(
            Ev {
                kind: EV_KEY,
                code: 308,
                value: 1,
            },
            PadMap::PaperPlane
        ),
        Some(RawEvent::Down(Btn::X))
    );
}

#[test]
fn paperplane_builtin_nodes_use_the_new_map_but_external_pads_stay_standard() {
    use slot::input::evdev::{node_map_for, PadMap};

    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    write(&dev.join("event0"), "");
    write(&sys.join("event0/device/name"), "gpio-keys-gamepad\n");
    write(&dev.join("event1"), "");
    write(
        &sys.join("event1/device/name"),
        "Xbox Wireless Controller\n",
    );
    write(&sys.join("event1/device/uniq"), "aa:bb:cc:dd:ee:ff\n");

    let builtin = dev.join("event0");
    let external = dev.join("event1");
    assert_eq!(
        node_map_for(&sys, &builtin, true),
        PadMap::PaperPlane,
        "PaperPlane's mainline built-in gamepad still received the BaseOS vendor table"
    );
    assert_eq!(
        node_map_for(&sys, &builtin, false),
        PadMap::Vendor,
        "BaseOS's internal gamepad mapping changed"
    );
    for paperplane in [false, true] {
        assert_eq!(
            node_map_for(&sys, &external, paperplane),
            PadMap::Standard,
            "an external HID pad must keep the standard table"
        );
    }
}

#[test]
fn the_node_carrying_only_the_power_key_is_opened() {
    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    write(&dev.join("event0"), "");
    write(&sys.join("event0/device/name"), "axp2202-pek\n");
    write(
        &sys.join("event0/device/capabilities/key"),
        "10000000000000 0\n",
    );
    assert_eq!(
        pick_devices(&dev, &sys).len(),
        1,
        "the power node was skipped"
    );
}

#[test]
fn a_hat_axis_is_traced_as_the_axis_it_is() {
    let line = slot::input::trace::event_line(
        "event1",
        9,
        slot::input::evdev::Ev {
            kind: slot::input::evdev::EV_ABS,
            code: 0x11,
            value: -1,
        },
    );
    assert!(line.contains("hat0y"), "{line}");
    assert!(!line.contains("ignored"), "{line}");
}

#[test]
fn analog_triggers_become_l2_and_r2_with_hysteresis() {
    use slot::input::evdev::{Triggers, ABS_BRAKE, ABS_GAS, ABS_RZ, ABS_Z};
    use slot_input::{Btn, RawEvent};

    let ev = |code: u16, value: i32| slot::input::evdev::Ev {
        kind: slot::input::evdev::EV_ABS,
        code,
        value,
    };
    let mut triggers = Triggers::default();
    assert_eq!(triggers.feed(ev(ABS_Z, 200)), vec![RawEvent::Down(Btn::L2)]);
    assert!(triggers.feed(ev(ABS_Z, 201)).is_empty());
    assert!(
        triggers.feed(ev(ABS_Z, 24)).is_empty(),
        "release needs hysteresis"
    );
    assert_eq!(triggers.feed(ev(ABS_Z, 0)), vec![RawEvent::Up(Btn::L2)]);
    assert_eq!(
        triggers.feed(ev(ABS_RZ, 255)),
        vec![RawEvent::Down(Btn::R2)]
    );
    assert_eq!(triggers.feed(ev(ABS_RZ, 0)), vec![RawEvent::Up(Btn::R2)]);
    assert_eq!(
        triggers.feed(ev(ABS_BRAKE, 200)),
        vec![RawEvent::Down(Btn::L2)]
    );
    assert_eq!(
        triggers.feed(ev(ABS_GAS, 200)),
        vec![RawEvent::Down(Btn::R2)]
    );
}

#[test]
fn controller_identity_prefers_the_bluetooth_mac_over_event_number() {
    let d = tempfile::tempdir().unwrap();
    let sys = d.path().join("sys/class/input");
    let device = sys.join("event9/device");
    fs::create_dir_all(device.join("id")).unwrap();
    fs::write(device.join("name"), "Xbox Wireless Controller\n").unwrap();
    fs::write(device.join("uniq"), "B1:3B:A9:BE:7B:4A\n").unwrap();
    fs::write(device.join("phys"), "cc:98:8b:11:22:33\n").unwrap();
    fs::write(device.join("id/vendor"), "045e\n").unwrap();
    fs::write(device.join("id/product"), "0b13\n").unwrap();
    let alias = sys.join("event3/device");
    fs::create_dir_all(alias.join("id")).unwrap();
    for file in ["name", "uniq", "phys", "id/vendor", "id/product"] {
        fs::copy(device.join(file), alias.join(file)).unwrap();
    }

    let one = node_identity(&sys, &sys.join("event9"));
    let two = node_identity(&sys, &sys.join("event3"));
    assert_eq!(one.id, two.id);
    assert_eq!(one.id.as_str(), "bt:B1:3B:A9:BE:7B:4A");
    assert!(one.external);
}

#[test]
fn the_builtin_pad_has_one_fixed_identity() {
    let d = tempfile::tempdir().unwrap();
    let sys = d.path().join("sys/class/input");
    let device = sys.join("event1/device");
    fs::create_dir_all(&device).unwrap();
    fs::write(device.join("name"), "ANBERNIC-keys\n").unwrap();
    let identity = node_identity(&sys, &sys.join("event1"));
    assert!(identity.id.is_builtin());
    assert!(!identity.external);
}

#[test]
fn analog_sticks_map_to_the_four_libretro_axes() {
    use slot::input::evdev::{ABS_RX, ABS_RY, ABS_X, ABS_Y};
    use slot_input::AnalogAxis;

    assert_eq!(analog_axis(ABS_X), Some(AnalogAxis::LeftX));
    assert_eq!(analog_axis(ABS_Y), Some(AnalogAxis::LeftY));
    assert_eq!(analog_axis(ABS_RX), Some(AnalogAxis::RightX));
    assert_eq!(analog_axis(ABS_RY), Some(AnalogAxis::RightY));
    assert_eq!(analog_axis(0x02), None, "the left trigger is not a stick");
    assert_eq!(analog_value(-40_000), i16::MIN);
    assert_eq!(analog_value(40_000), i16::MAX);
    assert_eq!(analog_value(1234), 1234);
}

#[test]
fn unsigned_pad_axes_are_centred_before_reaching_libretro() {
    let unsigned = AbsInfo {
        minimum: 0,
        maximum: 255,
        flat: 0,
    };
    assert_eq!(normalize_analog(127, unsigned), 0);
    assert_eq!(normalize_analog(128, unsigned), 255);
    assert_eq!(normalize_analog(129, unsigned), 511);
    assert_eq!(normalize_analog(255, unsigned), i16::MAX);
    assert_eq!(normalize_analog(0, unsigned), -32511);

    let dead = AbsInfo {
        flat: 2,
        ..unsigned
    };
    assert_eq!(normalize_analog(129, dead), 0);
    assert_eq!(normalize_analog(130, dead), 767);

    let signed = AbsInfo {
        minimum: -32768,
        maximum: 32767,
        flat: 0,
    };
    assert_eq!(normalize_analog(0, signed), 0);
    assert_eq!(normalize_analog(32767, signed), i16::MAX);
    assert_eq!(normalize_analog(-32768, signed), i16::MIN);
}

#[test]
fn h700_rotated_and_single_stick_layouts_are_resolved_from_capabilities() {
    use slot::input::evdev::{AxisMap, PadMap, ABS_RX, ABS_RY, ABS_RZ, ABS_X, ABS_Y, ABS_Z};
    use slot_input::AnalogAxis;

    // RG34XXSP / CubeXX-style rotated order: raw Z/RX/RY/RZ = left X/Y, right X/Y.
    let rotated = AxisMap::for_node(PadMap::Vendor, "3c");
    assert_eq!(rotated.analog(ABS_Z), Some(AnalogAxis::LeftX));
    assert_eq!(rotated.analog(ABS_RX), Some(AnalogAxis::LeftY));
    assert_eq!(rotated.analog(ABS_RY), Some(AnalogAxis::RightX));
    assert_eq!(rotated.analog(ABS_RZ), Some(AnalogAxis::RightY));
    assert_eq!(rotated.analog(ABS_X), None);
    assert_eq!(rotated.raw_for(AnalogAxis::LeftX), Some(ABS_Z));
    assert_eq!(rotated.raw_for(AnalogAxis::LeftY), Some(ABS_RX));
    assert_eq!(rotated.raw_for(AnalogAxis::RightX), Some(ABS_RY));
    assert_eq!(rotated.raw_for(AnalogAxis::RightY), Some(ABS_RZ));
    assert_eq!(rotated.available_axes("3c"), 4);

    // Another vendor order: raw Y/Z/RY/RZ.
    let shifted = AxisMap::for_node(PadMap::Vendor, "36");
    assert_eq!(shifted.analog(ABS_Y), Some(AnalogAxis::LeftX));
    assert_eq!(shifted.analog(ABS_Z), Some(AnalogAxis::LeftY));
    assert_eq!(shifted.analog(ABS_RY), Some(AnalogAxis::RightX));
    assert_eq!(shifted.analog(ABS_RZ), Some(AnalogAxis::RightY));
    assert_eq!(shifted.available_axes("36"), 4);

    // An ABS-only stick node that only advertises RX/RY is still the primary stick.
    let single = AxisMap::for_node(PadMap::Vendor, "18");
    assert_eq!(single.analog(ABS_RX), Some(AnalogAxis::LeftX));
    assert_eq!(single.analog(ABS_RY), Some(AnalogAxis::LeftY));
    assert_eq!(single.analog(ABS_X), None);
    assert_eq!(single.raw_for(AnalogAxis::LeftX), Some(ABS_RX));
    assert_eq!(single.raw_for(AnalogAxis::RightX), None);
    assert_eq!(single.available_axes("18"), 2);

    // Only Z/RX present: a left-stick pair, not two unpaired axes.
    let pair = AxisMap::for_node(PadMap::Vendor, "c");
    assert_eq!(pair.analog(ABS_Z), Some(AnalogAxis::LeftX));
    assert_eq!(pair.analog(ABS_RX), Some(AnalogAxis::LeftY));
    assert_eq!(pair.available_axes("c"), 2);

    // External pads keep the standard layout, so Z/RZ stay analog triggers.
    let external = AxisMap::for_node(PadMap::Standard, "3f");
    assert_eq!(external.analog(ABS_X), Some(AnalogAxis::LeftX));
    assert_eq!(external.analog(ABS_Y), Some(AnalogAxis::LeftY));
    assert_eq!(external.analog(ABS_RX), Some(AnalogAxis::RightX));
    assert_eq!(external.analog(ABS_RY), Some(AnalogAxis::RightY));
    assert_eq!(external.analog(ABS_Z), None);
    assert_eq!(external.analog(ABS_RZ), None);

    // Conventional built-in sticks remain unchanged.
    let standard = AxisMap::for_node(PadMap::Vendor, "1b");
    assert_eq!(standard, AxisMap::STANDARD);
}

#[test]
fn abs_only_stick_nodes_with_nonstandard_axis_pairs_are_opened() {
    for mask in ["3c", "36", "18", "c", "30"] {
        let d = tempfile::tempdir().unwrap();
        let dev = d.path().join("dev/input");
        let sys = d.path().join("sys/class/input");
        write(&dev.join("event0"), "");
        write(&sys.join("event0/device/name"), "adc-joystick\n");
        write(&sys.join("event0/device/capabilities/key"), "0\n");
        write(&sys.join("event0/device/capabilities/abs"), mask);

        assert_eq!(
            pick_devices(&dev, &sys),
            [dev.join("event0")],
            "ABS-only stick node with abs mask {mask} was skipped"
        );
    }
}

#[test]
fn inverted_h700_adc_ranges_are_normalized_around_their_centre() {
    // ROCKNIX/H700 DTS uses `<4096 0>` for inverted axes; evdev reports
    // minimum > maximum and expects userspace to flip the sign.
    let inverted = AbsInfo {
        minimum: 4096,
        maximum: 0,
        flat: 32,
    };
    assert_eq!(inverted.centre(), 2048);
    assert_eq!(normalize_analog(2048, inverted), 0);
    assert_eq!(normalize_analog(2048 - 32, inverted), 0);
    assert_eq!(normalize_analog(4096, inverted), -i16::MAX);
    assert_eq!(normalize_analog(0, inverted), i16::MAX);
    assert!(normalize_analog(3072, inverted) < 0);
    assert!(normalize_analog(1024, inverted) > 0);

    // The vendor ADC driver instead reports signed ±4096 centred on zero.
    let signed_h700 = AbsInfo {
        minimum: -4096,
        maximum: 4096,
        flat: 32,
    };
    assert_eq!(signed_h700.centre(), 0);
    assert_eq!(normalize_analog(0, signed_h700), 0);
    assert_eq!(normalize_analog(4096, signed_h700), i16::MAX);
    assert_eq!(normalize_analog(-4096, signed_h700), -i16::MAX);
}

#[test]
fn all_abs_axes_are_named_in_the_input_trace() {
    let line = |code: u16| {
        slot::input::trace::event_line(
            "event3",
            10,
            slot::input::evdev::Ev {
                kind: slot::input::evdev::EV_ABS,
                code,
                value: 2048,
            },
        )
    };
    for (code, name) in [
        (0x00, "abs_x"),
        (0x01, "abs_y"),
        (0x02, "abs_z"),
        (0x03, "abs_rx"),
        (0x04, "abs_ry"),
        (0x05, "abs_rz"),
    ] {
        let text = line(code);
        assert!(text.contains(name), "{text}");
        assert!(!text.contains("ignored"), "{text}");
    }
    let unknown = line(0x3f);
    assert!(unknown.contains("abs_0x3f"), "{unknown}");
    assert!(!unknown.contains("ignored"), "{unknown}");
}

#[test]
fn the_survey_records_abs_capabilities_for_diagnostics() {
    let d = tempfile::tempdir().unwrap();
    let dev = d.path().join("dev/input");
    let sys = d.path().join("sys/class/input");
    write(&dev.join("event3"), "");
    write(&sys.join("event3/device/name"), "adc-joystick\n");
    write(&sys.join("event3/device/capabilities/key"), "0\n");
    write(&sys.join("event3/device/capabilities/abs"), "3c\n");

    let lines = slot::input::trace::survey(&dev, &sys);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("opened"), "{}", lines[0]);
    assert!(lines[0].contains("abs=[3c]"), "{}", lines[0]);
}
