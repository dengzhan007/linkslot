use std::path::{Path, PathBuf};

use slot_input::{AnalogAxis, Btn, RawEvent, SourceId, SourceInfo};
use slot_store::ControllerId;

pub const EVENT_BYTES: usize = 24;

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_SW: u16 = 0x05;
pub const SW_LID: u16 = 0x00;

pub const EV_ABS: u16 = 0x03;
pub const ABS_X: u16 = 0x00;
pub const ABS_Y: u16 = 0x01;
pub const ABS_RX: u16 = 0x03;
pub const ABS_RY: u16 = 0x04;
pub const ABS_HAT0X: u16 = 0x10;
pub const ABS_HAT0Y: u16 = 0x11;
/// Analog triggers on standard HID pads.  Xbox/DualSense-class controllers
/// usually report L2/R2 here rather than as BTN_TL2/BTN_TR2.
pub const ABS_Z: u16 = 0x02;
pub const ABS_RZ: u16 = 0x05;
pub const ABS_GAS: u16 = 0x09;
pub const ABS_BRAKE: u16 = 0x0a;

const TRIGGER_PRESS: i32 = 32;
const TRIGGER_RELEASE: i32 = 16;

/// The four analog stick axes libretro consumes.  Triggers (Z/RZ) and the
/// d-pad hat stay on their existing button paths.
pub fn analog_axis(code: u16) -> Option<AnalogAxis> {
    match code {
        ABS_X => Some(AnalogAxis::LeftX),
        ABS_Y => Some(AnalogAxis::LeftY),
        ABS_RX => Some(AnalogAxis::RightX),
        ABS_RY => Some(AnalogAxis::RightY),
        _ => None,
    }
}

const AXIS_NONE: u16 = u16::MAX;

/// How one evdev node's raw `ABS_*` codes map onto libretro's four stick axes.
///
/// Most H700 boards and every external HID pad use `ABS_X/Y` for the left
/// stick and `ABS_RX/RY` for the right one.  Some built-in H700 ADC sticks
/// instead expose the two sticks in a rotated order (`Z/RX` and `RY/RZ`), or
/// only one `RX/RY` pair.  The layout is chosen from the node's capability
/// bits: external pads always keep the standard layout so `ABS_Z/RZ` remain
/// analog triggers, while a built-in node without `ABS_X` can be rearranged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisMap {
    /// Raw `ABS_*` code 0..=5 -> normalized stick code (`ABS_X/Y/RX/RY`) or
    /// `AXIS_NONE`.
    code: [u16; 6],
}

impl AxisMap {
    /// Standard gamepad layout: X/Y = left stick, RX/RY = right stick.
    pub const STANDARD: Self = Self {
        code: [ABS_X, ABS_Y, AXIS_NONE, ABS_RX, ABS_RY, AXIS_NONE],
    };

    /// No stick axes on this node.
    pub const NONE: Self = Self {
        code: [AXIS_NONE; 6],
    };

    /// Resolve a node's raw axis layout from its transport and `abs`
    /// capability bitmap.  Never remaps an external HID controller.
    pub fn for_node(pad_map: PadMap, abs_caps: &str) -> Self {
        let has = |code: u16| has_bit(abs_caps, code);
        if pad_map == PadMap::Standard || has(ABS_X) {
            return Self::STANDARD;
        }
        let mut map = Self::NONE;
        // H700 variant A: raw Z/RX = left stick, raw RY/RZ = right stick.
        // RG34XXSP reports this order, and CubeXX variants have also been
        // seen using the same four ADC channels without ABS_X/Y.
        if has(ABS_Z) && has(ABS_RX) {
            map.code[ABS_Z as usize] = ABS_X;
            map.code[ABS_RX as usize] = ABS_Y;
            if has(ABS_RY) {
                map.code[ABS_RY as usize] = ABS_RX;
            }
            if has(ABS_RZ) {
                map.code[ABS_RZ as usize] = ABS_RY;
            }
            return map;
        }
        // H700 variant B: raw Y/Z = left stick, raw RY/RZ = right stick.
        // Some vendor kernels renumber the same four ADC channels this way.
        if has(ABS_Y) && has(ABS_Z) {
            map.code[ABS_Y as usize] = ABS_X;
            map.code[ABS_Z as usize] = ABS_Y;
            if has(ABS_RY) {
                map.code[ABS_RY as usize] = ABS_RX;
            }
            if has(ABS_RZ) {
                map.code[ABS_RZ as usize] = ABS_RY;
            }
            return map;
        }
        // A single built-in stick exposed as an RX/RY (or RY/RZ) pair is
        // still the primary stick for menus and digital games.
        if has(ABS_RX) && has(ABS_RY) {
            map.code[ABS_RX as usize] = ABS_X;
            map.code[ABS_RY as usize] = ABS_Y;
            return map;
        }
        if has(ABS_RY) && has(ABS_RZ) {
            map.code[ABS_RY as usize] = ABS_X;
            map.code[ABS_RZ as usize] = ABS_Y;
            return map;
        }
        Self::NONE
    }

    /// Logical stick axis for one raw `EV_ABS` code, if this node uses it as a stick.
    pub fn analog(&self, raw: u16) -> Option<AnalogAxis> {
        let mapped = *self.code.get(raw as usize)?;
        if mapped == AXIS_NONE {
            None
        } else {
            analog_axis(mapped)
        }
    }

    /// Raw evdev axis code carrying one logical stick axis, if present.
    pub fn raw_for(&self, axis: AnalogAxis) -> Option<u16> {
        let wanted = match axis {
            AnalogAxis::LeftX => ABS_X,
            AnalogAxis::LeftY => ABS_Y,
            AnalogAxis::RightX => ABS_RX,
            AnalogAxis::RightY => ABS_RY,
        };
        self.code
            .iter()
            .position(|&code| code == wanted)
            .map(|i| i as u16)
    }

    /// Number of stick axes this layout maps that the node actually advertises.
    pub fn available_axes(&self, abs_caps: &str) -> usize {
        self.code
            .iter()
            .enumerate()
            .filter(|(raw, &mapped)| mapped != AXIS_NONE && has_bit(abs_caps, *raw as u16))
            .count()
    }
}

/// Axis names used by the input trace and diagnostics.
pub fn abs_axis_name(code: u16) -> Option<&'static str> {
    Some(match code {
        ABS_X => "abs_x",
        ABS_Y => "abs_y",
        ABS_Z => "abs_z",
        ABS_RX => "abs_rx",
        ABS_RY => "abs_ry",
        ABS_RZ => "abs_rz",
        0x10 => "hat0x",
        0x11 => "hat0y",
        0x12 => "hat1x",
        0x13 => "hat1y",
        0x14 => "hat2x",
        0x15 => "hat2y",
        0x16 => "hat3x",
        0x17 => "hat3y",
        _ => return None,
    })
}

/// libretro analog values are signed 16-bit.  Most evdev gamepads already use
/// that range; clamping keeps odd vendor ranges from wrapping.
pub fn analog_value(value: i32) -> i16 {
    value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// The kernel's calibrated range for one analog axis.  Some pads report sticks
/// as `0..255` with centre 127; passing 127 straight to libretro means "right/
/// down forever".  Normalising around the real centre fixes that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbsInfo {
    pub minimum: i32,
    pub maximum: i32,
    pub flat: i32,
}

impl Default for AbsInfo {
    fn default() -> Self {
        AbsInfo {
            minimum: i32::from(i16::MIN),
            maximum: i32::from(i16::MAX),
            flat: 0,
        }
    }
}

impl AbsInfo {
    pub fn centre(self) -> i32 {
        let low = self.minimum.min(self.maximum);
        let high = self.minimum.max(self.maximum);
        if low < 0 && high > 0 {
            // Signed sticks are centred at 0 even when the range is the
            // asymmetric `-32768..32767` (integer midpoint -1 is not centre).
            0
        } else {
            low + (high - low) / 2
        }
    }
}

/// Convert one evdev axis sample to libretro's signed 16-bit range.  The flat
/// window is the kernel's own centre dead zone; it is deliberately small.
/// `minimum > maximum` is legal in evdev and means the axis is inverted;
/// those axes are flipped here while keeping their centre at zero.
pub fn normalize_analog(value: i32, info: AbsInfo) -> i16 {
    let centre = info.centre();
    let span = (info.maximum - centre).abs();
    if span <= 0 {
        return analog_value(value);
    }
    let delta = value - centre;
    if delta.abs() <= info.flat.max(0) {
        return 0;
    }
    let oriented = if info.maximum >= info.minimum {
        delta
    } else {
        -delta
    };
    let scaled = i64::from(oriented) * i64::from(i16::MAX) / i64::from(span);
    scaled.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
}

pub fn axis_ordinal(axis: AnalogAxis) -> usize {
    match axis {
        AnalogAxis::LeftX => 0,
        AnalogAxis::LeftY => 1,
        AnalogAxis::RightX => 2,
        AnalogAxis::RightY => 3,
    }
}

/// Read `EVIOCGABS` for one axis on Linux.  On other hosts the standard signed
/// 16-bit range is assumed (the Windows host does not use evdev in production).
#[cfg(target_os = "linux")]
pub fn abs_info_raw(file: &std::fs::File, code: u16) -> Option<AbsInfo> {
    use std::os::unix::io::AsRawFd;

    #[repr(C)]
    struct InputAbsInfo {
        value: i32,
        minimum: i32,
        maximum: i32,
        fuzz: i32,
        flat: i32,
        resolution: i32,
    }

    let mut info = InputAbsInfo {
        value: 0,
        minimum: 0,
        maximum: 0,
        fuzz: 0,
        flat: 0,
        resolution: 0,
    };
    let size = std::mem::size_of::<InputAbsInfo>() as u64;
    let request = (2u64 << 30) | (size << 16) | (u64::from(b'E') << 8) | (0x40 + u64::from(code));
    // SAFETY: `info` is the exact input_absinfo layout and the fd is an open
    // evdev node; ioctl only writes that structure.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), request, &mut info) };
    // Reversed ranges (`minimum > maximum`) are how the kernel describes an
    // inverted axis, so only a zero-width range is unusable.
    (rc == 0 && info.minimum != info.maximum).then_some(AbsInfo {
        minimum: info.minimum,
        maximum: info.maximum,
        flat: info.flat,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn abs_info_raw(_file: &std::fs::File, _code: u16) -> Option<AbsInfo> {
    None
}

#[cfg(target_os = "linux")]
pub fn abs_info(file: &std::fs::File, axis: AnalogAxis) -> Option<AbsInfo> {
    let code = match axis {
        AnalogAxis::LeftX => ABS_X,
        AnalogAxis::LeftY => ABS_Y,
        AnalogAxis::RightX => ABS_RX,
        AnalogAxis::RightY => ABS_RY,
    };
    abs_info_raw(file, code)
}

#[cfg(not(target_os = "linux"))]
pub fn abs_info(_file: &std::fs::File, _axis: AnalogAxis) -> Option<AbsInfo> {
    None
}

#[derive(Default)]
pub struct Hat {
    x: i32,
    y: i32,
}

impl Hat {
    pub fn feed(&mut self, ev: Ev) -> Vec<RawEvent> {
        let (held, ends) = match ev.code {
            ABS_HAT0X => (&mut self.x, [Btn::Left, Btn::Right]),
            ABS_HAT0Y => (&mut self.y, [Btn::Up, Btn::Down]),
            _ => return Vec::new(),
        };
        let (was, now) = (*held, ev.value.signum());
        if now == was {
            return Vec::new();
        }
        *held = now;
        let btn = |v: i32| ends[usize::from(v > 0)];
        let mut out = Vec::new();
        if was != 0 {
            out.push(RawEvent::Up(btn(was)));
        }
        if now != 0 {
            out.push(RawEvent::Down(btn(now)));
        }
        out
    }
}

/// Analog triggers, edge-detected with a small dead zone.
///
/// Xbox and DualSense-class controllers normally expose L2/R2 as ABS_Z/ABS_RZ
/// (0..255), not as BTN_TL2/BTN_TR2.  Without this a trigger press reaches the
/// kernel but never becomes a linkSlot button.
#[derive(Default)]
pub struct Triggers {
    left: bool,
    right: bool,
}

impl Triggers {
    pub fn feed(&mut self, ev: Ev) -> Vec<RawEvent> {
        let (held, btn) = match ev.code {
            ABS_Z | ABS_BRAKE => (&mut self.left, Btn::L2),
            ABS_RZ | ABS_GAS => (&mut self.right, Btn::R2),
            _ => return Vec::new(),
        };
        let was = *held;
        let now = if ev.value >= TRIGGER_PRESS {
            true
        } else if ev.value <= TRIGGER_RELEASE {
            false
        } else {
            was
        };
        if now == was {
            return Vec::new();
        }
        *held = now;
        if now {
            vec![RawEvent::Down(btn)]
        } else {
            vec![RawEvent::Up(btn)]
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Ev {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

pub fn decode(bytes: &[u8]) -> Option<Ev> {
    let packet: &[u8; EVENT_BYTES] = bytes.get(..EVENT_BYTES)?.try_into().ok()?;
    Some(Ev {
        kind: u16::from_le_bytes([packet[16], packet[17]]),
        code: u16::from_le_bytes([packet[18], packet[19]]),
        value: i32::from_le_bytes([packet[20], packet[21], packet[22], packet[23]]),
    })
}

/// Which key table a node uses.
///
/// BaseOS's built-in pad uses a vendor layout where 0x132/0x133 are Y/X.  Every
/// external HID pad (Xbox, DualShock, Switch Pro, 8BitDo) uses the standard
/// Linux gamepad table.  PaperPlane's mainline H700 driver is built-in too,
/// but follows the Linux `BTN_*` names with the buttons as printed on an
/// Anbernic shell, so it needs a table of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PadMap {
    Vendor,
    Standard,
    PaperPlane,
}

pub fn to_raw(ev: Ev) -> Option<RawEvent> {
    to_raw_map(ev, PadMap::Vendor)
}

pub fn to_raw_map(ev: Ev, map: PadMap) -> Option<RawEvent> {
    let btn = match ev.kind {
        EV_KEY => match map {
            PadMap::Vendor => code_to_btn(ev.code)?,
            PadMap::Standard => code_to_btn_standard(ev.code)?,
            PadMap::PaperPlane => code_to_btn_paperplane(ev.code)?,
        },
        EV_SW if ev.code == SW_LID => Btn::Lid,
        _ => return None,
    };
    match ev.value {
        0 => Some(RawEvent::Up(btn)),
        1 => Some(RawEvent::Down(btn)),
        _ => None,
    }
}

/// Whether an evdev key represents MENU on this node's table. Checked before
/// `to_raw_map` so the diagnostic trace can also show autorepeat (value 2),
/// which the raw event converter deliberately drops.
pub fn is_menu_code(code: u16, map: PadMap) -> bool {
    code == match map {
        PadMap::Vendor => 0x138,
        PadMap::Standard => 0x13c,
        PadMap::PaperPlane => 0x13c,
    }
}

pub fn code_to_btn(code: u16) -> Option<Btn> {
    Some(match code {
        0x130 => Btn::A,
        0x131 => Btn::B,
        0x132 => Btn::Y,
        0x133 => Btn::X,
        0x134 => Btn::L1,
        0x135 => Btn::R1,
        0x136 => Btn::Select,
        0x137 => Btn::Start,
        0x138 => Btn::Menu,
        0x13a => Btn::L2,
        0x13b => Btn::R2,
        115 => Btn::VolUp,
        114 => Btn::VolDown,
        116 => Btn::Power,
        _ => return None,
    })
}

/// PaperPlane's built-in H700 gamepad (`gpio-keys-gamepad`, or ROCKNIX's
/// single-ADC `H700 Gamepad` on the stick models).  The mainline device tree
/// sends Linux `BTN_*` codes; A/B/X/Y here follow the labels printed on the
/// shell, as PaperPlane's own menu does (`PP_KEY_MAP` in
/// `paperplane-menu/src/chip/h700/kernel_h700_mainline.h`).
///
/// In particular the printed A sends `BTN_EAST` (305), B sends `BTN_SOUTH`
/// (304), X sends `BTN_WEST` (308) and Y sends `BTN_NORTH` (307).  That is
/// not the BaseOS vendor table, nor the Xbox-style `code_to_btn_standard`
/// table, and all three must stay separate.
pub fn code_to_btn_paperplane(code: u16) -> Option<Btn> {
    Some(match code {
        0x220 => Btn::Up,
        0x221 => Btn::Down,
        0x222 => Btn::Left,
        0x223 => Btn::Right,
        0x131 => Btn::A,
        0x130 => Btn::B,
        0x134 => Btn::X,
        0x133 => Btn::Y,
        0x136 => Btn::L1,
        0x137 => Btn::R1,
        0x138 => Btn::L2,
        0x139 => Btn::R2,
        0x13a => Btn::Select,
        0x13b => Btn::Start,
        0x13c => Btn::Menu,
        115 => Btn::VolUp,
        114 => Btn::VolDown,
        116 => Btn::Power,
        _ => return None,
    })
}

/// Standard Linux gamepad codes.  D-pads on Bluetooth pads commonly arrive as
/// `BTN_DPAD_*` rather than `ABS_HAT0*`, so both paths are covered.
///
/// The face buttons follow the Linux names: SOUTH=A, EAST=B, WEST=X, NORTH=Y;
/// shoulders are TL/TR, select/start are SELECT/START, mode is MODE, and the
/// analog triggers are TL2/TR2.  The built-in pad's vendor table above shifts
/// several of these, which is why the two maps cannot be shared.
pub fn code_to_btn_standard(code: u16) -> Option<Btn> {
    Some(match code {
        0x130 => Btn::A,
        0x131 => Btn::B,
        0x133 => Btn::Y,
        0x134 => Btn::X,
        0x136 => Btn::L1,
        0x137 => Btn::R1,
        0x13a => Btn::Select,
        0x13b => Btn::Start,
        0x13c => Btn::Menu,
        0x138 => Btn::L2,
        0x139 => Btn::R2,
        0x220 => Btn::Up,
        0x221 => Btn::Down,
        0x222 => Btn::Left,
        0x223 => Btn::Right,
        _ => return None,
    })
}

const WANTED: [u16; 15] = [
    0x130, 0x131, 0x132, 0x133, 0x134, 0x135, 0x136, 0x137, 0x138, 0x13a, 0x13b, 0x162, 115, 114,
    116,
];

const BTN_TOUCH: u16 = 0x14a;

/// A capability bitmask is read as a hex string and indexed from the last
/// word, which is how the kernel writes it. The parsing is the same on every
/// host, so it is not behind a platform gate: only picking a real node needs
/// Linux.
pub use slot_power::has_bit;

pub fn pick_devices(dev: &Path, sys: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dev) else {
        return Vec::new();
    };
    let mut nodes: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("event"))
        })
        .collect();
    nodes.sort();
    nodes.retain(|node| {
        let Some(name) = node.file_name() else {
            return false;
        };
        wanted_node(&sys.join(name).join("device"))
    });
    nodes
}

fn wanted_node(device: &Path) -> bool {
    let cap = |file: &str| std::fs::read_to_string(device.join("capabilities").join(file));
    let keys = cap("key").unwrap_or_default();
    let abs = cap("abs").unwrap_or_default();
    let lid = cap("sw").is_ok_and(|sw| has_bit(&sw, SW_LID));
    if lid {
        return true;
    }
    let external = is_external_pad(device);
    let external_gamepad = external && GAMEPAD_BITS.iter().any(|bit| has_bit(&keys, *bit));
    // External HID pads are read with the standard mapping now; the vendor
    // table stays for the built-in GPIO pad.
    if external_gamepad {
        return true;
    }
    // A Bluetooth AVRCP/media remote also exposes volume keys and a uniq/phys,
    // but it is not a pad.  Without this an idle TV remote can steal a player
    // slot from a real controller.
    if external {
        return false;
    }
    // Some H700 variants (RG34XXSP, RG CubeXX) expose their built-in sticks as
    // a separate node with ABS axes and no face-button bits.  Resolve the
    // node's layout from its capability bits and accept it when at least one
    // real stick pair is present; touchscreens and motion sensors are still
    // rejected by the name/touch checks below.
    let axis_count = AxisMap::for_node(PadMap::Vendor, &abs).available_axes(&abs);
    if axis_count >= 2 && !has_bit(&keys, BTN_TOUCH) {
        let name = std::fs::read_to_string(device.join("name"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let sensor = ["accel", "gyro", "magn", "compass", "sensor", "touch"]
            .iter()
            .any(|word| name.contains(word));
        if !sensor {
            return true;
        }
    }
    WANTED.iter().any(|bit| has_bit(&keys, *bit))
}

/// Which key table the node needs, based on the transport that created it and
/// the platform.  External HID pads always use the standard table; on
/// PaperPlane the remaining nodes are the handheld's mainline built-in keys,
/// while BaseOS keeps its vendor table.
pub fn node_map_for(sys: &Path, node: &Path, paperplane: bool) -> PadMap {
    let external = node
        .file_name()
        .map(|name| is_external_pad(&sys.join(name).join("device")))
        .unwrap_or(false);
    if external {
        PadMap::Standard
    } else if paperplane {
        PadMap::PaperPlane
    } else {
        PadMap::Vendor
    }
}

pub fn node_map(sys: &Path, node: &Path) -> PadMap {
    node_map_for(sys, node, slot_device::paperplane::is_paperplane())
}

/// Pick the stick-axis layout for one node from its sysfs capabilities.
pub fn node_axis_map(sys: &Path, node: &Path, pad_map: PadMap) -> AxisMap {
    let caps = node
        .file_name()
        .and_then(|name| {
            std::fs::read_to_string(sys.join(name).join("device/capabilities/abs")).ok()
        })
        .unwrap_or_default();
    AxisMap::for_node(pad_map, &caps)
}

/// The standard Linux gamepad key codes. A node carrying them and an external
/// transport is a controller that the built-in vendor mapping cannot read yet.
const GAMEPAD_BITS: [u16; 16] = [
    0x130, 0x131, 0x132, 0x133, 0x134, 0x135, 0x136, 0x137, 0x138, 0x139, 0x13a, 0x13b, 0x220,
    0x221, 0x222, 0x223,
];

/// True for input devices that belong to an external HID transport (USB or
/// Bluetooth) rather than the handheld's built-in GPIO keys. The kernel fills
/// `phys`/`uniq` for HID devices with the USB path or the peer MAC; the vendor
/// key drivers leave both empty. This is a transport test, not a name list, so
/// it keeps working across H700 models and vendors.
pub fn is_external_pad(device: &Path) -> bool {
    let read = |file: &str| {
        std::fs::read_to_string(device.join(file))
            .ok()
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    };
    let phys = read("phys");
    let uniq = read("uniq");
    uniq.contains(':') || phys.contains(':') || phys.contains("usb")
}

pub fn device_name(sys: &Path, node: &Path) -> String {
    node.file_name()
        .and_then(|n| std::fs::read_to_string(sys.join(n).join("device/name")).ok())
        .map(|n| n.trim().to_string())
        .unwrap_or_else(|| node.display().to_string())
}

/// Stable identity and display metadata for one evdev node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeIdentity {
    pub id: ControllerId,
    pub name: String,
    pub vendor: u16,
    pub product: u16,
    pub external: bool,
}

impl NodeIdentity {
    /// The slot-input source this node feeds.  The built-in vendor nodes all
    /// share the single `builtin` source; every external node carries its
    /// stable key, so two nodes of one Bluetooth pad (or the pad reconnecting
    /// on a different event number) merge into one source.
    pub fn source(&self) -> SourceId {
        if self.external {
            SourceId::external(self.id.as_str())
        } else {
            SourceId::builtin()
        }
    }

    pub fn source_info(&self) -> SourceInfo {
        SourceInfo {
            id: self.source(),
            name: self.name.clone(),
            vendor: self.vendor,
            product: self.product,
        }
    }
}

/// Build a identity from the kernel's sysfs attributes, never from `eventN`.
///
/// Bluetooth pads expose the peer MAC in `uniq`; USB pads expose a serial or a
/// port path.  A node without either falls back to vendor/product/name+phys,
/// which is still better than a number that moves on reconnect.
pub fn node_identity(sys: &Path, node: &Path) -> NodeIdentity {
    let device = node
        .file_name()
        .map(|name| sys.join(name).join("device"))
        .unwrap_or_else(|| sys.join(node).join("device"));
    let read = |file: &str| {
        std::fs::read_to_string(device.join(file))
            .ok()
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    };
    let name = device_name(sys, node);
    let uniq = read("uniq");
    let phys = read("phys");
    let vendor = parse_hex(&read("id/vendor"));
    let product = parse_hex(&read("id/product"));
    let external = is_external_pad(&device);
    let id = if !external {
        ControllerId::builtin()
    } else {
        let key = if uniq.contains(':') {
            format!("bt:{uniq}")
        } else if phys.contains("usb") || !uniq.is_empty() {
            format!("usb:{}", if uniq.is_empty() { &phys } else { &uniq })
        } else {
            format!(
                "hid:{vendor:04x}:{product:04x}:{}:{}",
                phys.replace(['/', ' '], "-"),
                name.replace(['/', ' '], "-")
            )
        };
        ControllerId::external(key)
    };
    NodeIdentity {
        id,
        name,
        vendor,
        product,
        external,
    }
}

fn parse_hex(value: &str) -> u16 {
    let value = value.trim();
    let value = value.strip_prefix("0x").unwrap_or(value);
    u16::from_str_radix(value, 16).unwrap_or(0)
}
