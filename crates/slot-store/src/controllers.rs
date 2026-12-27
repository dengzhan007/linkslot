//! Per-controller button profiles and P1–P4 player assignment.
//!
//! The handheld's built-in pad is always P1 and cannot be reassigned.  Each
//! external controller gets its own profile directory so changing one pad's
//! mapping can never touch another pad's controls.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::bindings::{
    read_controls, read_controls_file, read_shortcuts, read_shortcuts_file, write_controls_file,
    write_shortcuts_file,
};
use crate::{read_slot_state, ButtonLayout, Controls, ShortcutKeys};

pub const CONTROLLERS_DIR: &str = "linkSlot/Config/controllers";
pub const BUILTIN_ID: &str = "builtin";
const PROFILE_FILE: &str = "profile.txt";
const CONTROLS_FILE: &str = "controls.txt";
const SHORTCUTS_FILE: &str = "shortcuts.txt";

/// A logical player slot.  P1 is always present (the built-in pad); P2–P4 may
/// be empty.  `None` means the controller is saved but does not feed a game
/// port.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum PlayerSlot {
    P1,
    P2,
    P3,
    P4,
    None,
}

impl PlayerSlot {
    pub const ALL: [PlayerSlot; 5] = [
        PlayerSlot::P1,
        PlayerSlot::P2,
        PlayerSlot::P3,
        PlayerSlot::P4,
        PlayerSlot::None,
    ];

    pub fn key(self) -> &'static str {
        match self {
            PlayerSlot::P1 => "p1",
            PlayerSlot::P2 => "p2",
            PlayerSlot::P3 => "p3",
            PlayerSlot::P4 => "p4",
            PlayerSlot::None => "none",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PlayerSlot::P1 => "P1",
            PlayerSlot::P2 => "P2",
            PlayerSlot::P3 => "P3",
            PlayerSlot::P4 => "P4",
            PlayerSlot::None => "未分配",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "p1" | "1" => Some(PlayerSlot::P1),
            "p2" | "2" => Some(PlayerSlot::P2),
            "p3" | "3" => Some(PlayerSlot::P3),
            "p4" | "4" => Some(PlayerSlot::P4),
            "none" | "off" | "unassigned" | "" => Some(PlayerSlot::None),
            _ => None,
        }
    }

    /// Libretro input port for this player, if it has one.
    pub fn port(self) -> Option<usize> {
        match self {
            PlayerSlot::P1 => Some(0),
            PlayerSlot::P2 => Some(1),
            PlayerSlot::P3 => Some(2),
            PlayerSlot::P4 => Some(3),
            PlayerSlot::None => None,
        }
    }

    pub fn is_player(self) -> bool {
        self != PlayerSlot::None
    }
}

/// Stable controller identity.  `eventN` is deliberately not part of this:
/// Bluetooth reconnects move the node but keep the MAC (uniq).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ControllerId(String);

impl ControllerId {
    pub fn builtin() -> Self {
        ControllerId(BUILTIN_ID.to_string())
    }

    /// `key` is already a stable description, for example `bt:B1:3B:...` or
    /// `usb:045e:0b13:usb-1-1/input0`.
    pub fn external(key: impl Into<String>) -> Self {
        let mut key = key.into();
        if key.trim().is_empty() {
            key = "hid:unknown".to_string();
        }
        ControllerId(key)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_builtin(&self) -> bool {
        self.0 == BUILTIN_ID
    }

    /// Whether this is the saved profile of the Bluetooth device at `addr`
    /// (BlueZ addresses and evdev `uniq` values can differ in letter case).
    pub fn matches_bluetooth_addr(&self, addr: &str) -> bool {
        let addr = addr.trim();
        let addr = addr.strip_prefix("bt:").unwrap_or(addr);
        !addr.is_empty()
            && self
                .0
                .strip_prefix("bt:")
                .is_some_and(|mac| mac.eq_ignore_ascii_case(addr))
    }

    /// Directory name under `controllers/`.  Hex suffix keeps two different
    /// ids that sanitize to the same text apart.
    pub fn slug(&self) -> String {
        if self.is_builtin() {
            return BUILTIN_ID.to_string();
        }
        let mut base: String = self
            .0
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        while base.contains("--") {
            base = base.replace("--", "-");
        }
        let base = base.trim_matches('-');
        let base = if base.is_empty() { "hid" } else { base };
        format!("{base}-{:08x}", fnv1a(self.0.as_bytes()))
    }
}

impl fmt::Display for ControllerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn fnv1a(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Everything that is independent per physical controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerProfile {
    pub id: ControllerId,
    pub name: String,
    pub vendor: u16,
    pub product: u16,
    pub player: PlayerSlot,
    pub layout: ButtonLayout,
    pub controls: Controls,
    pub shortcuts: ShortcutKeys,
}

impl ControllerProfile {
    pub fn builtin(controls: Controls, shortcuts: ShortcutKeys, layout: ButtonLayout) -> Self {
        ControllerProfile {
            id: ControllerId::builtin(),
            name: "内置手柄".to_string(),
            vendor: 0,
            product: 0,
            player: PlayerSlot::P1,
            layout,
            controls,
            shortcuts,
        }
    }

    pub fn external(
        id: ControllerId,
        name: impl Into<String>,
        vendor: u16,
        product: u16,
        player: PlayerSlot,
    ) -> Self {
        ControllerProfile {
            id,
            name: name.into(),
            vendor,
            product,
            player,
            layout: ButtonLayout::Off,
            controls: Controls::default(),
            shortcuts: ShortcutKeys::default(),
        }
    }

    fn profile_text(&self) -> String {
        format!(
            "id={}\nname={}\nvendor={:04x}\nproduct={:04x}\nplayer={}\nlayout={}\n",
            self.id,
            self.name.replace(['\r', '\n'], " "),
            self.vendor,
            self.product,
            self.player.key(),
            self.layout.name()
        )
    }

    fn from_text(text: &str, fallback: ControllerId) -> Option<Self> {
        let mut id = fallback;
        let mut name = String::new();
        let mut vendor = 0u16;
        let mut product = 0u16;
        let mut player = PlayerSlot::None;
        let mut layout = ButtonLayout::Off;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim().to_ascii_lowercase().as_str() {
                "id" => {
                    let raw = value.trim();
                    if !raw.is_empty() {
                        id = ControllerId(raw.to_string());
                    }
                }
                "name" => name = value.trim().to_string(),
                "vendor" => {
                    vendor = u16::from_str_radix(value.trim(), 16).unwrap_or(0);
                }
                "product" => {
                    product = u16::from_str_radix(value.trim(), 16).unwrap_or(0);
                }
                "player" => player = PlayerSlot::parse(value).unwrap_or(PlayerSlot::None),
                "layout" => layout = ButtonLayout::parse(value),
                _ => {}
            }
        }
        if id.is_builtin() {
            return None;
        }
        if name.is_empty() {
            name = id.to_string();
        }
        Some(ControllerProfile {
            id,
            name,
            vendor,
            product,
            player,
            layout,
            controls: Controls::default(),
            shortcuts: ShortcutKeys::default(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssignError {
    BuiltinFixed,
    UnknownController,
    SlotTaken(PlayerSlot),
    Io(String),
}

impl fmt::Display for AssignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssignError::BuiltinFixed => f.write_str("内置手柄固定为 P1，不能修改"),
            AssignError::UnknownController => f.write_str("手柄配置不存在"),
            AssignError::SlotTaken(slot) => write!(f, "{} 已被另一个外接手柄占用", slot.label()),
            AssignError::Io(error) => f.write_str(error),
        }
    }
}

impl std::error::Error for AssignError {}

/// All saved controller profiles, keyed by stable identity.
#[derive(Clone)]
pub struct ControllerRegistry {
    root: PathBuf,
    profiles: BTreeMap<ControllerId, ControllerProfile>,
}

impl ControllerRegistry {
    /// Load profiles, creating/migrating the built-in profile on first use.
    ///
    /// Existing global `controls.txt` / `shortcuts.txt` become the built-in
    /// pad's mapping; an external controller starts from the standard map and
    /// never inherits the built-in remap.
    pub fn load(root: &Path) -> Self {
        let root = root.to_path_buf();
        let dir = root.join(CONTROLLERS_DIR);
        let _ = std::fs::create_dir_all(&dir);
        let mut profiles = BTreeMap::new();

        let builtin_dir = dir.join(BUILTIN_ID);
        let builtin_profile = builtin_dir.join(PROFILE_FILE);
        let builtin = if builtin_profile.is_file() {
            let controls = read_controls_file(&builtin_dir.join(CONTROLS_FILE));
            let shortcuts = read_shortcuts_file(&builtin_dir.join(SHORTCUTS_FILE));
            let layout = std::fs::read_to_string(&builtin_profile)
                .ok()
                .and_then(|text| {
                    text.lines().find_map(|line| {
                        let (key, value) = line.split_once('=')?;
                        (key.trim() == "layout").then(|| ButtonLayout::parse(value))
                    })
                })
                .unwrap_or(ButtonLayout::Off);
            ControllerProfile {
                id: ControllerId::builtin(),
                name: "内置手柄".to_string(),
                vendor: 0,
                product: 0,
                player: PlayerSlot::P1,
                layout,
                controls,
                shortcuts,
            }
        } else {
            let controls = read_controls(&root);
            let shortcuts = read_shortcuts(&root);
            let layout = read_slot_state(&root).button_layout;
            let profile = ControllerProfile::builtin(controls, shortcuts, layout);
            let _ = std::fs::create_dir_all(&builtin_dir);
            let _ = std::fs::write(&builtin_profile, profile.profile_text());
            let _ = write_controls_file(&builtin_dir.join(CONTROLS_FILE), &controls);
            let _ = write_shortcuts_file(&builtin_dir.join(SHORTCUTS_FILE), &shortcuts);
            profile
        };
        profiles.insert(ControllerId::builtin(), builtin);

        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.filter_map(|entry| entry.ok()) {
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let path = entry.path();
                if path.file_name().is_some_and(|name| name == BUILTIN_ID) {
                    continue;
                }
                let profile_path = path.join(PROFILE_FILE);
                let Ok(text) = std::fs::read_to_string(&profile_path) else {
                    continue;
                };
                let fallback = ControllerId(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                );
                let Some(mut profile) = ControllerProfile::from_text(&text, fallback) else {
                    continue;
                };
                profile.controls = read_controls_file(&path.join(CONTROLS_FILE));
                profile.shortcuts = read_shortcuts_file(&path.join(SHORTCUTS_FILE));
                profiles.insert(profile.id.clone(), profile);
            }
        }

        let mut registry = ControllerRegistry { root, profiles };
        registry.normalise_slots();
        registry
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn get(&self, id: &ControllerId) -> Option<&ControllerProfile> {
        self.profiles.get(id)
    }

    pub fn get_mut(&mut self, id: &ControllerId) -> Option<&mut ControllerProfile> {
        self.profiles.get_mut(id)
    }

    pub fn profiles(&self) -> impl Iterator<Item = &ControllerProfile> {
        self.profiles.values()
    }

    pub fn builtin(&self) -> &ControllerProfile {
        // load() always inserts it.
        self.profiles
            .get(&ControllerId::builtin())
            .expect("builtin profile")
    }

    pub fn external(&self) -> impl Iterator<Item = &ControllerProfile> {
        self.profiles
            .values()
            .filter(|profile| !profile.id.is_builtin())
    }

    pub fn next_free_slot(&self) -> PlayerSlot {
        // P1 belongs to the built-in pad.  An external pad joins P1 only when
        // the user assigns it explicitly; auto-assignment starts at P2 so
        // built-in + two pads really means three players, not two pads sharing
        // P1 and P2.
        for slot in [PlayerSlot::P2, PlayerSlot::P3, PlayerSlot::P4] {
            if !self.external().any(|profile| profile.player == slot) {
                return slot;
            }
        }
        PlayerSlot::None
    }

    /// Create a default profile for a controller seen for the first time.
    pub fn ensure_external(
        &mut self,
        id: ControllerId,
        name: impl Into<String>,
        vendor: u16,
        product: u16,
    ) -> &ControllerProfile {
        let name = name.into();
        if !self.profiles.contains_key(&id) {
            let player = self.next_free_slot();
            let profile = ControllerProfile::external(id.clone(), name, vendor, product, player);
            self.profiles.insert(id.clone(), profile);
            let _ = self.persist(&id);
        } else {
            let mut changed = false;
            if let Some(profile) = self.profiles.get_mut(&id) {
                // `bt:...` / `usb:...` / `hid:...` are stable internal keys,
                // not display names. A fallback registration must never erase
                // the kernel name already saved for this controller.
                if !name.is_empty() && name != id.as_str() && profile.name != name {
                    profile.name = name;
                    changed = true;
                }
                if profile.vendor != vendor || profile.product != product {
                    profile.vendor = vendor;
                    profile.product = product;
                    changed = true;
                }
            }
            if changed {
                let _ = self.persist(&id);
            }
        }
        self.profiles.get(&id).expect("profile was inserted")
    }

    pub fn can_assign(&self, id: &ControllerId, slot: PlayerSlot) -> Result<(), AssignError> {
        let profile = self
            .profiles
            .get(id)
            .ok_or(AssignError::UnknownController)?;
        if profile.id.is_builtin() {
            return if slot == PlayerSlot::P1 {
                Ok(())
            } else {
                Err(AssignError::BuiltinFixed)
            };
        }
        if slot == PlayerSlot::None {
            return Ok(());
        }
        let taken = self
            .external()
            .any(|other| other.id != *id && other.player == slot);
        if taken {
            Err(AssignError::SlotTaken(slot))
        } else {
            Ok(())
        }
    }

    pub fn assign(&mut self, id: &ControllerId, slot: PlayerSlot) -> Result<(), AssignError> {
        self.can_assign(id, slot)?;
        let profile = self
            .profiles
            .get_mut(id)
            .ok_or(AssignError::UnknownController)?;
        if profile.id.is_builtin() {
            profile.player = PlayerSlot::P1;
        } else {
            profile.player = slot;
        }
        self.persist(id)
            .map_err(|error| AssignError::Io(error.to_string()))
    }

    pub fn save_controls(&mut self, id: &ControllerId, controls: Controls) -> std::io::Result<()> {
        if let Some(profile) = self.profiles.get_mut(id) {
            profile.controls = controls;
        }
        self.persist(id)
    }

    pub fn save_shortcuts(
        &mut self,
        id: &ControllerId,
        shortcuts: ShortcutKeys,
    ) -> std::io::Result<()> {
        if let Some(profile) = self.profiles.get_mut(id) {
            profile.shortcuts = shortcuts;
        }
        self.persist(id)
    }

    pub fn save_layout(&mut self, id: &ControllerId, layout: ButtonLayout) -> std::io::Result<()> {
        if let Some(profile) = self.profiles.get_mut(id) {
            profile.layout = layout;
        }
        self.persist(id)
    }

    /// Reload only the per-controller files touched by the settings UI.  This
    /// keeps a hot-plug profile and an edited profile in sync without rebuilding
    /// the whole registry.
    pub fn reload(&mut self) {
        *self = ControllerRegistry::load(&self.root);
    }

    /// Remove the saved controller profile belonging to a Bluetooth address:
    /// player assignment, button controls, shortcuts and shoulder layout are
    /// all stored in its profile directory.  The address comparison ignores
    /// case so BlueZ and evdev `uniq` spellings both match.  Returns whether a
    /// saved profile was found and removed.
    pub fn forget_bluetooth(&mut self, addr: &str) -> std::io::Result<bool> {
        let addr = addr.trim();
        let addr = addr.strip_prefix("bt:").unwrap_or(addr);
        if addr.is_empty() {
            return Ok(false);
        }
        let ids: Vec<ControllerId> = self
            .profiles
            .keys()
            .filter(|id| {
                id.0.strip_prefix("bt:")
                    .is_some_and(|mac| mac.eq_ignore_ascii_case(addr))
            })
            .cloned()
            .collect();
        if ids.is_empty() {
            return Ok(false);
        }
        for id in ids {
            let dir = self.root.join(CONTROLLERS_DIR).join(id.slug());
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            self.profiles.remove(&id);
        }
        Ok(true)
    }

    pub fn persist(&self, id: &ControllerId) -> std::io::Result<()> {
        let Some(profile) = self.profiles.get(id) else {
            return Ok(());
        };
        let dir = self.root.join(CONTROLLERS_DIR).join(id.slug());
        std::fs::create_dir_all(&dir)?;
        crate::atomic_write(&dir.join(PROFILE_FILE), profile.profile_text().as_bytes())?;
        write_controls_file(&dir.join(CONTROLS_FILE), &profile.controls)?;
        write_shortcuts_file(&dir.join(SHORTCUTS_FILE), &profile.shortcuts)?;
        Ok(())
    }

    fn normalise_slots(&mut self) {
        let mut p1 = false;
        let mut p2 = false;
        let mut p3 = false;
        let mut p4 = false;
        for profile in self.profiles.values_mut() {
            if profile.id.is_builtin() {
                profile.player = PlayerSlot::P1;
                continue;
            }
            let slot = match profile.player {
                PlayerSlot::P1 if !p1 => {
                    p1 = true;
                    PlayerSlot::P1
                }
                PlayerSlot::P2 if !p2 => {
                    p2 = true;
                    PlayerSlot::P2
                }
                PlayerSlot::P3 if !p3 => {
                    p3 = true;
                    PlayerSlot::P3
                }
                PlayerSlot::P4 if !p4 => {
                    p4 = true;
                    PlayerSlot::P4
                }
                _ => PlayerSlot::None,
            };
            profile.player = slot;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_stable_and_distinct() {
        let a = ControllerId::external("bt:B1:3B:A9:BE:7B:4A");
        let b = ControllerId::external("bt:B1:3B:A9:BE:7B:4A");
        assert_eq!(a.slug(), b.slug());
        assert_ne!(a.slug(), ControllerId::external("bt:other").slug());
        assert_eq!(ControllerId::builtin().slug(), "builtin");
    }

    #[test]
    fn builtin_is_always_p1() {
        assert_eq!(
            ControllerProfile::builtin(
                Controls::default(),
                ShortcutKeys::default(),
                ButtonLayout::Off
            )
            .player,
            PlayerSlot::P1
        );
    }

    #[test]
    fn an_internal_source_key_never_overwrites_the_display_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let id = ControllerId::external("bt:7c:66:ef:81:46:82");
        let mut registry = ControllerRegistry::load(root);
        let profile = registry.ensure_external(
            id.clone(),
            "DualSense Wireless Controller",
            0x054c,
            0x0ce6,
        );
        assert_eq!(profile.name, "DualSense Wireless Controller");

        // A later fallback registration carries only the stable internal key.
        let profile = registry.ensure_external(id.clone(), id.as_str(), 0x054c, 0x0ce6);
        assert_eq!(profile.name, "DualSense Wireless Controller");

        // A profile already tainted by the old host bug recovers on the next
        // real metadata announcement.
        let tainted_id = ControllerId::external("usb:abc123");
        let tainted = registry.ensure_external(tainted_id.clone(), "usb:abc123", 0, 0);
        assert_eq!(tainted.name, "usb:abc123");
        let healed = registry.ensure_external(
            tainted_id.clone(),
            "Xbox Wireless Controller",
            0x045e,
            0x0b13,
        );
        assert_eq!(healed.name, "Xbox Wireless Controller");
        let reloaded = ControllerRegistry::load(root);
        let stored = reloaded.external().find(|p| p.id == tainted_id).unwrap();
        assert_eq!(stored.name, "Xbox Wireless Controller");
        let stored = reloaded.external().find(|p| p.id == id).unwrap();
        assert_eq!(stored.name, "DualSense Wireless Controller");
    }

    #[test]
    fn forgetting_a_bluetooth_pad_removes_its_profile_and_assignment() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let pad = ControllerId::external("bt:B1:3B:A9:BE:7B:4A");
        let usb = ControllerId::external("usb:045e-0b13");
        let mut registry = ControllerRegistry::load(root);
        registry.ensure_external(usb.clone(), "USB Pad", 0x045e, 0x0b13);
        registry.assign(&usb, PlayerSlot::P4).unwrap();
        registry.ensure_external(pad.clone(), "Xbox Wireless Controller", 0x045e, 0x0b13);
        registry.assign(&pad, PlayerSlot::P3).unwrap();
        let pad_dir = root.join(CONTROLLERS_DIR).join(pad.slug());
        assert!(pad_dir.join(CONTROLS_FILE).is_file());

        // BlueZ may report the address in another letter case than evdev.
        assert!(registry.forget_bluetooth("b1:3b:a9:be:7b:4a").unwrap());
        assert!(!pad_dir.exists(), "profile directory was not removed");
        assert!(registry.get(&pad).is_none());
        assert!(registry.get(&usb).is_some());
        assert!(!registry.forget_bluetooth("B1:3B:A9:BE:7B:4A").unwrap());

        // A later re-pair starts from a clean default profile, not the old P3.
        let reloaded = ControllerRegistry::load(root);
        assert!(reloaded.get(&pad).is_none());
        assert_eq!(
            registry
                .ensure_external(pad.clone(), "Xbox Wireless Controller", 0x045e, 0x0b13)
                .player,
            PlayerSlot::P2
        );
    }
}
