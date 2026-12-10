//! Minimal unit model for the mods runtime.
//!
//! The machine/core whitelist lives in LinkSave (`model/`); the extension only
//! needs FAT-safe path segments and the two unit kinds. Validation here is
//! therefore **structural** (no empty/`. `-like/illegal characters), not a
//! whitelist: the caller is the frontend, which already picked a real machine
//! and core.

use std::path::{Path, PathBuf};

use crate::error::{LinkError, Result};

pub const GAME_MAX_BYTES: usize = 200;
const CORE_MAX_BYTES: usize = 32;
const FAT_ILLEGAL: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

pub const STATES_DIR: &str = "States";
pub const SAVES_DIR: &str = "Saves";
pub const SAFE_EXT: &str = "sav";
pub const SRM_EXT: &str = "srm";

/// One sync unit kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    State,
    Sav,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::State, Kind::Sav];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::State => "state",
            Kind::Sav => "sav",
        }
    }

    pub fn dir_name(self) -> &'static str {
        self.as_str()
    }

    pub fn parse(value: &str) -> Option<Kind> {
        match value {
            "state" => Some(Kind::State),
            "sav" => Some(Kind::Sav),
            _ => None,
        }
    }
}

/// Identity of one save unit (the cloud identity is the ROM SHA-256).
#[derive(Clone, Debug)]
pub struct Unit {
    pub platform: String,
    pub emulator: String,
    pub game: String,
    pub rom_sha256: Option<String>,
}

impl Unit {
    pub fn new(platform: &str, emulator: &str, game: &str) -> Result<Unit> {
        validate_platform(platform)?;
        validate_emulator(platform, emulator)?;
        validate_game(game)?;
        Ok(Unit {
            platform: platform.to_string(),
            emulator: emulator.to_string(),
            game: game.to_string(),
            rom_sha256: None,
        })
    }

    /// `States/<platform>/<emulator>/<game>`.
    pub fn local_dir(&self, root: &Path) -> PathBuf {
        root.join(STATES_DIR)
            .join(&self.platform)
            .join(&self.emulator)
            .join(&self.game)
    }

    /// `Saves/<platform>/<game>.sav`.
    pub fn local_sav_path(&self, root: &Path) -> PathBuf {
        root.join(SAVES_DIR)
            .join(&self.platform)
            .join(format!("{}.{}", self.game, SAFE_EXT))
    }

    /// `Saves/<platform>/<game>.srm` (the battery-save fallback).
    pub fn local_srm_path(&self, root: &Path) -> PathBuf {
        root.join(SAVES_DIR)
            .join(&self.platform)
            .join(format!("{}.{}", self.game, SRM_EXT))
    }
}

/// A platform directory name (`Games/<platform>/`, `States/<platform>/`).
pub fn validate_platform(platform: &str) -> Result<()> {
    validate_segment(platform, "platform", GAME_MAX_BYTES)
}

/// A core id (`state/<core>/`).
pub fn validate_emulator(_platform: &str, emulator: &str) -> Result<()> {
    validate_core(emulator)
}

pub fn validate_core(core: &str) -> Result<()> {
    if core.is_empty() {
        return Err(LinkError::config("--emulator 不能为空"));
    }
    if core.len() > CORE_MAX_BYTES {
        return Err(LinkError::config(format!(
            "--emulator 过长（{} 字节，上限 {CORE_MAX_BYTES}）",
            core.len()
        )));
    }
    for ch in core.chars() {
        if ch.is_control() || !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')) {
            return Err(LinkError::config(format!(
                "--emulator 只允许 ASCII 字母数字和 - _，收到 {ch:?}"
            )));
        }
    }
    if core == "." || core == ".." {
        return Err(LinkError::config("--emulator 不能是 . 或 .."));
    }
    Ok(())
}

/// A game directory name / battery-save stem.
pub fn validate_game(game: &str) -> Result<()> {
    validate_segment(game, "--game", GAME_MAX_BYTES)?;
    if game.ends_with(' ') || game.ends_with('.') {
        return Err(LinkError::config("--game 不能以空格或点结尾"));
    }
    Ok(())
}

fn validate_segment(value: &str, label: &str, max: usize) -> Result<()> {
    if value.is_empty() {
        return Err(LinkError::config(format!("{label} 不能为空")));
    }
    if value == "." || value == ".." {
        return Err(LinkError::config(format!("{label} 不能是 . 或 ..")));
    }
    if value.len() > max {
        return Err(LinkError::config(format!(
            "{label} 过长（{} 字节，上限 {max}）",
            value.len()
        )));
    }
    for ch in value.chars() {
        if ch.is_control() {
            return Err(LinkError::config(format!("{label} 不能包含控制字符")));
        }
        if FAT_ILLEGAL.contains(&ch) {
            return Err(LinkError::config(format!(
                "{label} 包含 FAT 非法字符 {ch:?}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_segments_are_fat_safe() {
        assert!(validate_game("合金弹头").is_ok());
        for bad in ["", ".", "..", "a/b", "a\\b", "a:", "a?"] {
            assert!(validate_game(bad).is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn cores_are_ascii_identifiers() {
        assert!(validate_emulator("GBA", "mgba").is_ok());
        for bad in ["", "mg ba", "mg/ba", "mgba.exe"] {
            assert!(validate_emulator("GBA", bad).is_err(), "{bad:?}");
        }
    }
}
