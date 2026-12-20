//! Minimal read-only controller input for the host-mode menu.
//!
//! linkDock only needs navigation/menu actions while it owns the display.
//! On Linux it opens `/dev/input/event*` non-blockingly and decodes key/hat
//! events; the built-in H700 vendor pad uses the same vendor face-button code
//! layout as linkSlot, while external HID pads use the standard Linux codes.
//! Tests drive the pure [`InputDecoder`] directly.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Up,
    Down,
    Confirm,
    Back,
    Search,
    ToggleView,
    SwitchCore,
    PrevPlatform,
    NextPlatform,
    Exit,
}

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

// Standard Linux input key codes.
const KEY_BACKSPACE: u16 = 14;
const KEY_TAB: u16 = 15;
const KEY_ENTER: u16 = 28;
const KEY_UP: u16 = 103;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;
const KEY_DOWN: u16 = 108;

// Gamepad face/start codes (vendor layout on the built-in H700 pad).
const BTN_A: u16 = 0x130;
const BTN_B: u16 = 0x131;
const BTN_X_VENDOR: u16 = 0x133;
const BTN_Y_STANDARD: u16 = 0x133;
const BTN_X_STANDARD: u16 = 0x134;
const BTN_L1_VENDOR: u16 = 0x134;
const BTN_R1_VENDOR: u16 = 0x135;
const BTN_L1_STANDARD: u16 = 0x136;
const BTN_R1_STANDARD: u16 = 0x137;
const BTN_Y_VENDOR: u16 = 0x132;
const BTN_START_VENDOR: u16 = 0x137;
const BTN_MENU_VENDOR: u16 = 0x138;
const BTN_START_STANDARD: u16 = 0x13b;
const BTN_MENU_STANDARD: u16 = 0x13c;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;

#[derive(Debug, Default)]
pub struct InputDecoder {
    hat_x: i32,
    hat_y: i32,
}

impl InputDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn emit_hat_x(&mut self, value: i32, out: &mut Vec<Button>) {
        if value == self.hat_x {
            return;
        }
        self.hat_x = value;
        match value {
            v if v < 0 => out.push(Button::Left),
            v if v > 0 => out.push(Button::Right),
            _ => {}
        }
    }

    fn emit_hat_y(&mut self, value: i32, out: &mut Vec<Button>) {
        if value == self.hat_y {
            return;
        }
        self.hat_y = value;
        match value {
            v if v < 0 => out.push(Button::Up),
            v if v > 0 => out.push(Button::Down),
            _ => {}
        }
    }

    /// Decode one `input_event` (24 bytes on 64-bit Linux) from `bytes`.
    /// Incomplete trailing bytes are ignored.
    pub fn decode(&mut self, bytes: &[u8], external_pad: bool, out: &mut Vec<Button>) {
        for chunk in bytes.chunks_exact(24) {
            let kind = u16::from_le_bytes([chunk[16], chunk[17]]);
            let code = u16::from_le_bytes([chunk[18], chunk[19]]);
            let value = i32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
            match kind {
                EV_KEY if value == 1 => {
                    if let Some(btn) = map_key(code, external_pad) {
                        out.push(btn);
                    }
                }
                EV_ABS if code == ABS_HAT0X => self.emit_hat_x(value, out),
                EV_ABS if code == ABS_HAT0Y => self.emit_hat_y(value, out),
                _ => {}
            }
        }
    }
}

fn map_key(code: u16, external_pad: bool) -> Option<Button> {
    let button = match code {
        BTN_A => Button::Confirm,
        BTN_B => Button::Back,
        BTN_DPAD_UP | KEY_UP => Button::Up,
        BTN_DPAD_DOWN | KEY_DOWN => Button::Down,
        BTN_DPAD_LEFT | KEY_LEFT => Button::Left,
        BTN_DPAD_RIGHT | KEY_RIGHT => Button::Right,
        KEY_ENTER => Button::Exit,
        KEY_BACKSPACE => Button::Back,
        KEY_TAB => Button::Exit,
        // Keyboard testing layout mirrors linkSlot (Z=A, X=B, C=X, V=Y),
        // with Q/E as the shoulder buttons for switching platforms.
        44 => Button::Confirm,
        45 => Button::Back,
        46 => Button::Search,
        47 => Button::ToggleView,
        16 => Button::PrevPlatform,
        18 => Button::NextPlatform,
        c if external_pad => match c {
            BTN_Y_STANDARD => Button::ToggleView,
            BTN_X_STANDARD => Button::Search,
            BTN_L1_STANDARD => Button::PrevPlatform,
            BTN_R1_STANDARD => Button::NextPlatform,
            BTN_START_STANDARD => Button::SwitchCore,
            BTN_MENU_STANDARD => Button::Exit,
            _ => return None,
        },
        c => match c {
            BTN_Y_VENDOR => Button::ToggleView,
            BTN_X_VENDOR => Button::Search,
            BTN_L1_VENDOR => Button::PrevPlatform,
            BTN_R1_VENDOR => Button::NextPlatform,
            BTN_START_VENDOR => Button::SwitchCore,
            BTN_MENU_VENDOR => Button::Exit,
            _ => return None,
        },
    };
    Some(button)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::fs::{self, File};
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::path::{Path, PathBuf};

    struct Node {
        file: File,
        decoder: InputDecoder,
        pending: Vec<u8>,
        external: bool,
    }

    pub struct EvdevInput {
        nodes: Vec<Node>,
    }

    impl EvdevInput {
        pub fn open() -> Self {
            let mut paths: Vec<PathBuf> = Vec::new();
            if let Ok(override_path) = std::env::var("LINKDOCK_INPUT_DEVICE") {
                if !override_path.trim().is_empty() {
                    paths.push(PathBuf::from(override_path));
                }
            }
            if paths.is_empty() {
                if let Ok(entries) = fs::read_dir("/dev/input") {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        if name.starts_with("event") {
                            paths.push(entry.path());
                        }
                    }
                }
            }
            paths.sort();
            let mut nodes = Vec::new();
            for path in paths {
                let Ok(file) = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&path)
                else {
                    continue;
                };
                nodes.push(Node {
                    file,
                    decoder: InputDecoder::new(),
                    pending: Vec::new(),
                    external: is_external_node(&path),
                });
            }
            EvdevInput { nodes }
        }

        pub fn is_connected(&self) -> bool {
            !self.nodes.is_empty()
        }

        pub fn take_buttons(&mut self) -> Vec<Button> {
            let mut out = Vec::new();
            let mut buf = [0u8; 24 * 64];
            for node in &mut self.nodes {
                loop {
                    match node.file.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            node.pending.extend_from_slice(&buf[..n]);
                            let complete = node.pending.len() / 24 * 24;
                            if complete > 0 {
                                let bytes = node.pending[..complete].to_vec();
                                node.pending.drain(..complete);
                                node.decoder.decode(&bytes, node.external, &mut out);
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            }
            out
        }
    }

    fn is_external_node(path: &Path) -> bool {
        let Some(name) = path.file_name() else {
            return false;
        };
        let device = Path::new("/sys/class/input").join(name).join("device");
        let read = |file: &str| fs::read_to_string(device.join(file)).unwrap_or_default();
        let phys = read("phys");
        let uniq = read("uniq");
        uniq.contains(':') || phys.contains(':') || phys.contains("usb")
    }

    #[allow(dead_code)]
    fn _fd(file: &File) -> i32 {
        file.as_raw_fd()
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;

    pub struct EvdevInput;

    impl EvdevInput {
        pub fn open() -> Self {
            EvdevInput
        }
        pub fn is_connected(&self) -> bool {
            false
        }
        pub fn take_buttons(&mut self) -> Vec<Button> {
            Vec::new()
        }
    }
}

pub use platform::EvdevInput;

/// Build one 64-bit Linux `struct input_event` record for tests.
pub fn test_event(kind: u16, code: u16, value: i32) -> [u8; 24] {
    let mut bytes = [0u8; 24];
    bytes[16..18].copy_from_slice(&kind.to_le_bytes());
    bytes[18..20].copy_from_slice(&code.to_le_bytes());
    bytes[20..24].copy_from_slice(&value.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_pad_maps_face_buttons_and_hat() {
        let mut d = InputDecoder::new();
        let mut out = Vec::new();
        d.decode(&test_event(EV_KEY, BTN_A, 1), false, &mut out);
        d.decode(&test_event(EV_KEY, BTN_B, 1), false, &mut out);
        d.decode(&test_event(EV_KEY, BTN_Y_VENDOR, 1), false, &mut out);
        d.decode(&test_event(EV_KEY, BTN_X_VENDOR, 1), false, &mut out);
        d.decode(&test_event(EV_KEY, BTN_L1_VENDOR, 1), false, &mut out);
        d.decode(&test_event(EV_KEY, BTN_R1_VENDOR, 1), false, &mut out);
        d.decode(&test_event(EV_KEY, BTN_START_VENDOR, 1), false, &mut out);
        d.decode(&test_event(EV_KEY, BTN_MENU_VENDOR, 1), false, &mut out);
        assert_eq!(
            out,
            vec![
                Button::Confirm,
                Button::Back,
                Button::ToggleView,
                Button::Search,
                Button::PrevPlatform,
                Button::NextPlatform,
                Button::SwitchCore,
                Button::Exit
            ]
        );
        out.clear();
        d.decode(&test_event(EV_ABS, ABS_HAT0X, -1), false, &mut out);
        assert_eq!(out, vec![Button::Left]);
        out.clear();
        // Repeating the same hat value does not emit another navigation step.
        d.decode(&test_event(EV_ABS, ABS_HAT0X, -1), false, &mut out);
        assert!(out.is_empty());
        d.decode(&test_event(EV_ABS, ABS_HAT0X, 0), false, &mut out);
        d.decode(&test_event(EV_ABS, ABS_HAT0X, 1), false, &mut out);
        assert_eq!(out, vec![Button::Right]);
    }

    #[test]
    fn standard_pad_uses_standard_x_y_codes() {
        let mut d = InputDecoder::new();
        let mut out = Vec::new();
        d.decode(&test_event(EV_KEY, BTN_Y_STANDARD, 1), true, &mut out);
        d.decode(&test_event(EV_KEY, BTN_X_STANDARD, 1), true, &mut out);
        d.decode(&test_event(EV_KEY, BTN_L1_STANDARD, 1), true, &mut out);
        d.decode(&test_event(EV_KEY, BTN_R1_STANDARD, 1), true, &mut out);
        d.decode(&test_event(EV_KEY, BTN_START_STANDARD, 1), true, &mut out);
        d.decode(&test_event(EV_KEY, BTN_MENU_STANDARD, 1), true, &mut out);
        assert_eq!(
            out,
            vec![
                Button::ToggleView,
                Button::Search,
                Button::PrevPlatform,
                Button::NextPlatform,
                Button::SwitchCore,
                Button::Exit
            ]
        );
    }

    #[test]
    fn keyboard_and_dpad_keys_work() {
        let mut d = InputDecoder::new();
        let mut out = Vec::new();
        for (code, expected) in [
            (KEY_LEFT, Button::Left),
            (KEY_RIGHT, Button::Right),
            (BTN_DPAD_LEFT, Button::Left),
            (KEY_ENTER, Button::Exit),
            (44, Button::Confirm),
            (46, Button::Search),
            (16, Button::PrevPlatform),
            (18, Button::NextPlatform),
        ] {
            out.clear();
            d.decode(&test_event(EV_KEY, code, 1), false, &mut out);
            assert_eq!(out, vec![expected]);
        }
    }
}
