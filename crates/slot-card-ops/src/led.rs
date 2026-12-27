//! BaseOS multi-LED scene controller for linkOS.
//!
//! Drives `/usr/sbin/baseos-led` (`work` green, `lowpwr` red, `chg` orange)
//! according to user-editable profiles and optional daily schedules stored in
//! `linkSlot/Config/led.json`.
//!
//! Design goals:
//! - Zero impact on 60fps rendering: evaluation runs on a ~1s tick (or on
//!   explicit scene transitions) with pure integer comparisons, deduplicates
//!   against the last applied state, and dispatches `/usr/sbin/baseos-led`
//!   calls on a dedicated worker thread so the UI thread never blocks.
//! - Independent per-LED arbitration: green, red, and orange are resolved
//!   separately by priority so simultaneous states (e.g. in-game + charging +
//!   low battery) compose cleanly without fighting.
//! - Clean fallback & cleanup: if `/usr/sbin/baseos-led` is absent (non-BaseOS
//!   or desktop host), the controller is a no-op; on disable or shutdown it
//!   restores all three LEDs to `auto`.

use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
#[cfg(unix)]
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const FILE_REL: &str = "linkSlot/Config/led.json";
pub const BASEOS_LED_BIN: &str = "/usr/sbin/baseos-led";

pub const MIN_BREATHE_MS: u32 = 300;
pub const MAX_BREATHE_MS: u32 = 20000;
pub const MIN_BLINK_MS: u32 = 100;
pub const MAX_BLINK_MS: u32 = 20000;
pub const DEFAULT_BREATHE_MS: u32 = 2400;
pub const DEFAULT_BLINK_SLOW_MS: u32 = 1000;
pub const DEFAULT_BLINK_FAST_MS: u32 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedAction {
    Keep,
    Auto,
    On,
    Off,
    BlinkSlow,
    BlinkFast,
    Breathe,
}

impl Default for LedAction {
    fn default() -> Self {
        Self::Keep
    }
}

impl LedAction {
    pub fn cli_name(self) -> Option<&'static str> {
        match self {
            Self::Keep => None,
            Self::Auto => Some("auto"),
            Self::On => Some("on"),
            Self::Off => Some("off"),
            Self::BlinkSlow => Some("blink-slow"),
            Self::BlinkFast => Some("blink-fast"),
            Self::Breathe => Some("breathe"),
        }
    }

    pub fn supports_period(self) -> bool {
        matches!(self, Self::BlinkSlow | Self::BlinkFast | Self::Breathe)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedSlotConfig {
    #[serde(default)]
    pub action: LedAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_ms: Option<u32>,
}

impl Default for LedSlotConfig {
    fn default() -> Self {
        Self {
            action: LedAction::Keep,
            period_ms: None,
        }
    }
}

impl LedSlotConfig {
    pub const fn keep() -> Self {
        Self {
            action: LedAction::Keep,
            period_ms: None,
        }
    }

    pub const fn simple(action: LedAction) -> Self {
        Self {
            action,
            period_ms: None,
        }
    }

    pub const fn timed(action: LedAction, period_ms: u32) -> Self {
        Self {
            action,
            period_ms: Some(period_ms),
        }
    }

    pub fn sanitize(&mut self, allow_period: bool) {
        if !allow_period || !self.action.supports_period() {
            self.period_ms = None;
            return;
        }
        let (min_ms, max_ms, default_ms) = match self.action {
            LedAction::Breathe => (MIN_BREATHE_MS, MAX_BREATHE_MS, DEFAULT_BREATHE_MS),
            LedAction::BlinkSlow => (MIN_BLINK_MS, MAX_BLINK_MS, DEFAULT_BLINK_SLOW_MS),
            LedAction::BlinkFast => (MIN_BLINK_MS, MAX_BLINK_MS, DEFAULT_BLINK_FAST_MS),
            _ => {
                self.period_ms = None;
                return;
            }
        };
        let v = self.period_ms.unwrap_or(default_ms);
        self.period_ms = Some(v.clamp(min_ms, max_ms));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneRule {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub work: LedSlotConfig,
    #[serde(default)]
    pub lowpwr: LedSlotConfig,
    #[serde(default)]
    pub chg: LedSlotConfig,
}

impl Default for SceneRule {
    fn default() -> Self {
        Self {
            enabled: false,
            work: LedSlotConfig::keep(),
            lowpwr: LedSlotConfig::keep(),
            chg: LedSlotConfig::keep(),
        }
    }
}

impl SceneRule {
    pub fn sanitize(&mut self) {
        self.work.sanitize(true);
        self.lowpwr.sanitize(true);
        self.chg.sanitize(false);
    }
}

fn default_true() -> bool {
    true
}
fn default_low_bat_1() -> u8 {
    20
}
fn default_low_bat_2() -> u8 {
    10
}
fn default_low_bat_3() -> u8 {
    5
}

pub const BUILTIN_SCENE_KEYS: [&str; 14] = [
    "achievement",
    "save_state",
    "sleep",
    "low_bat_3",
    "low_bat_2",
    "low_bat_1",
    "charge_full",
    "charging",
    "link_active",
    "syncing",
    "web_active",
    "quick_menu",
    "in_game",
    "shelf",
];

pub fn default_scene_order() -> Vec<String> {
    BUILTIN_SCENE_KEYS.iter().map(|s| (*s).to_string()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LedRuleViewMode {
    #[default]
    ByLed,
    ByScene,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CustomStateCond {
    #[default]
    Any,
    Shelf,
    InGame,
    QuickMenu,
    Sleep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CustomPowerCond {
    #[default]
    Any,
    Charging,
    Discharging,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomSceneRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub state: CustomStateCond,
    #[serde(default)]
    pub power: CustomPowerCond,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bat_min: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bat_max: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_start_min: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_end_min: Option<u16>,
    #[serde(default)]
    pub work: LedSlotConfig,
    #[serde(default)]
    pub lowpwr: LedSlotConfig,
    #[serde(default)]
    pub chg: LedSlotConfig,
}

impl CustomSceneRule {
    pub fn sanitize(&mut self) {
        if let Some(v) = self.bat_min.as_mut() {
            *v = (*v).min(100);
        }
        if let Some(v) = self.bat_max.as_mut() {
            *v = (*v).min(100);
        }
        if let (Some(lo), Some(hi)) = (self.bat_min, self.bat_max) {
            if lo > hi {
                self.bat_min = Some(hi);
                self.bat_max = Some(lo);
            }
        }
        match (self.time_start_min, self.time_end_min) {
            (Some(s), Some(e)) => {
                self.time_start_min = Some(s.min(1439));
                self.time_end_min = Some(e.min(1439));
            }
            _ => {
                self.time_start_min = None;
                self.time_end_min = None;
            }
        }
        self.work.sanitize(true);
        self.lowpwr.sanitize(true);
        self.chg.sanitize(false);
    }

    pub fn matches(&self, ctx: &LedContext, now_local_min: Option<u16>) -> bool {
        if !self.enabled {
            return false;
        }
        let state_ok = match self.state {
            CustomStateCond::Any => true,
            CustomStateCond::Shelf => !ctx.in_game && !ctx.sleeping && !ctx.quick_menu,
            CustomStateCond::InGame => ctx.in_game && !ctx.sleeping,
            CustomStateCond::QuickMenu => ctx.quick_menu && !ctx.sleeping,
            CustomStateCond::Sleep => ctx.sleeping,
        };
        if !state_ok {
            return false;
        }
        let power_ok = match self.power {
            CustomPowerCond::Any => true,
            CustomPowerCond::Charging => ctx.charging && !ctx.charge_full,
            CustomPowerCond::Discharging => !ctx.charging && !ctx.charge_full,
            CustomPowerCond::Full => ctx.charge_full,
        };
        if !power_ok {
            return false;
        }
        if self.bat_min.is_some() || self.bat_max.is_some() {
            let Some(pct) = ctx.battery_percent else {
                return false;
            };
            if let Some(lo) = self.bat_min {
                if pct < lo {
                    return false;
                }
            }
            if let Some(hi) = self.bat_max {
                if pct > hi {
                    return false;
                }
            }
        }
        if let (Some(start), Some(end)) = (self.time_start_min, self.time_end_min) {
            let Some(now) = now_local_min else {
                return false;
            };
            let in_window = if start <= end {
                now >= start && now <= end
            } else {
                now >= start || now <= end
            };
            if !in_window {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BgmRhythmLedMode {
    #[default]
    Off,
    Green,
    Red,
    Alternate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedRules {
    #[serde(default = "default_true")]
    pub suppress_low_battery_while_charging: bool,
    #[serde(default)]
    pub suppress_orange_in_game: bool,
    #[serde(default = "default_low_bat_1")]
    pub low_bat_1_pct: u8,
    #[serde(default = "default_low_bat_2")]
    pub low_bat_2_pct: u8,
    #[serde(default = "default_low_bat_3")]
    pub low_bat_3_pct: u8,

    #[serde(default)]
    pub shelf: SceneRule,
    #[serde(default)]
    pub in_game: SceneRule,
    #[serde(default)]
    pub quick_menu: SceneRule,
    #[serde(default)]
    pub sleep: SceneRule,

    #[serde(default)]
    pub charging: SceneRule,
    #[serde(default)]
    pub charge_full: SceneRule,
    #[serde(default)]
    pub low_bat_1: SceneRule,
    #[serde(default)]
    pub low_bat_2: SceneRule,
    #[serde(default)]
    pub low_bat_3: SceneRule,

    #[serde(default)]
    pub syncing: SceneRule,
    #[serde(default)]
    pub link_active: SceneRule,
    #[serde(default)]
    pub achievement: SceneRule,
    #[serde(default)]
    pub save_state: SceneRule,
    #[serde(default)]
    pub web_active: SceneRule,

    #[serde(default = "default_scene_order")]
    pub scene_order: Vec<String>,
    #[serde(default)]
    pub custom_scenes: Vec<CustomSceneRule>,
    #[serde(default)]
    pub bgm_rhythm_led: BgmRhythmLedMode,
}

impl LedRules {
    pub fn daily_default() -> Self {
        Self {
            suppress_low_battery_while_charging: true,
            suppress_orange_in_game: false,
            low_bat_1_pct: 20,
            low_bat_2_pct: 10,
            low_bat_3_pct: 5,
            shelf: SceneRule {
                enabled: true,
                work: LedSlotConfig::simple(LedAction::On),
                lowpwr: LedSlotConfig::simple(LedAction::Off),
                chg: LedSlotConfig::keep(),
            },
            in_game: SceneRule {
                enabled: true,
                work: LedSlotConfig::simple(LedAction::Off),
                lowpwr: LedSlotConfig::simple(LedAction::Off),
                chg: LedSlotConfig::keep(),
            },
            quick_menu: SceneRule {
                enabled: false,
                work: LedSlotConfig::timed(LedAction::Breathe, 2400),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::keep(),
            },
            sleep: SceneRule {
                enabled: true,
                work: LedSlotConfig::simple(LedAction::Off),
                lowpwr: LedSlotConfig::simple(LedAction::Off),
                chg: LedSlotConfig::keep(),
            },
            charging: SceneRule {
                enabled: true,
                work: LedSlotConfig::keep(),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::simple(LedAction::Breathe),
            },
            charge_full: SceneRule {
                enabled: true,
                work: LedSlotConfig::keep(),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::simple(LedAction::On),
            },
            low_bat_1: SceneRule {
                enabled: true,
                work: LedSlotConfig::keep(),
                lowpwr: LedSlotConfig::timed(LedAction::Breathe, 3000),
                chg: LedSlotConfig::keep(),
            },
            low_bat_2: SceneRule {
                enabled: true,
                work: LedSlotConfig::keep(),
                lowpwr: LedSlotConfig::timed(LedAction::Breathe, 1000),
                chg: LedSlotConfig::keep(),
            },
            low_bat_3: SceneRule {
                enabled: true,
                work: LedSlotConfig::keep(),
                lowpwr: LedSlotConfig::timed(LedAction::BlinkFast, 250),
                chg: LedSlotConfig::keep(),
            },
            syncing: SceneRule {
                enabled: false,
                work: LedSlotConfig::timed(LedAction::Breathe, 1600),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::keep(),
            },
            link_active: SceneRule {
                enabled: false,
                work: LedSlotConfig::timed(LedAction::Breathe, 1000),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::keep(),
            },
            achievement: SceneRule {
                enabled: false,
                work: LedSlotConfig::timed(LedAction::BlinkFast, 250),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::keep(),
            },
            save_state: SceneRule {
                enabled: false,
                work: LedSlotConfig::timed(LedAction::BlinkFast, 200),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::keep(),
            },
            web_active: SceneRule {
                enabled: false,
                work: LedSlotConfig::timed(LedAction::BlinkSlow, 2000),
                lowpwr: LedSlotConfig::keep(),
                chg: LedSlotConfig::keep(),
            },
            scene_order: default_scene_order(),
            custom_scenes: Vec::new(),
            bgm_rhythm_led: BgmRhythmLedMode::Off,
        }
    }

    pub fn night_default() -> Self {
        let mut r = Self::daily_default();
        r.shelf = SceneRule {
            enabled: true,
            work: LedSlotConfig::simple(LedAction::Off),
            lowpwr: LedSlotConfig::simple(LedAction::Off),
            chg: LedSlotConfig::simple(LedAction::Off),
        };
        r.in_game = SceneRule {
            enabled: true,
            work: LedSlotConfig::simple(LedAction::Off),
            lowpwr: LedSlotConfig::simple(LedAction::Off),
            chg: LedSlotConfig::simple(LedAction::Off),
        };
        r.sleep = SceneRule {
            enabled: true,
            work: LedSlotConfig::simple(LedAction::Off),
            lowpwr: LedSlotConfig::simple(LedAction::Off),
            chg: LedSlotConfig::simple(LedAction::Off),
        };
        r.charging.enabled = false;
        r.charge_full.enabled = false;
        r.low_bat_1.enabled = false;
        r.low_bat_2.enabled = false;
        r.low_bat_3.enabled = true;
        r
    }

    pub fn native_default() -> Self {
        let mut r = Self::daily_default();
        r.shelf = SceneRule {
            enabled: true,
            work: LedSlotConfig::simple(LedAction::Auto),
            lowpwr: LedSlotConfig::simple(LedAction::Auto),
            chg: LedSlotConfig::simple(LedAction::Auto),
        };
        r.in_game.enabled = false;
        r.quick_menu.enabled = false;
        r.sleep.enabled = false;
        r.charging.enabled = false;
        r.charge_full.enabled = false;
        r.low_bat_1.enabled = false;
        r.low_bat_2.enabled = false;
        r.low_bat_3.enabled = false;
        r
    }

    pub fn sanitize(&mut self) {
        self.low_bat_1_pct = self.low_bat_1_pct.clamp(1, 99);
        self.low_bat_2_pct = self.low_bat_2_pct.clamp(1, 99);
        self.low_bat_3_pct = self.low_bat_3_pct.clamp(1, 99);
        // Keep thresholds descending: 1 >= 2 >= 3
        if self.low_bat_2_pct > self.low_bat_1_pct {
            self.low_bat_2_pct = self.low_bat_1_pct;
        }
        if self.low_bat_3_pct > self.low_bat_2_pct {
            self.low_bat_3_pct = self.low_bat_2_pct;
        }
        self.shelf.sanitize();
        self.in_game.sanitize();
        self.quick_menu.sanitize();
        self.sleep.sanitize();
        self.charging.sanitize();
        self.charge_full.sanitize();
        self.low_bat_1.sanitize();
        self.low_bat_2.sanitize();
        self.low_bat_3.sanitize();
        self.syncing.sanitize();
        self.link_active.sanitize();
        self.achievement.sanitize();
        self.save_state.sanitize();
        self.web_active.sanitize();

        let mut seen_custom: Vec<String> = Vec::new();
        for (idx, c) in self.custom_scenes.iter_mut().enumerate() {
            let trimmed = c.id.trim();
            if trimmed.is_empty()
                || BUILTIN_SCENE_KEYS.contains(&trimmed)
                || seen_custom.iter().any(|s| s == trimmed)
            {
                c.id = format!("custom_{}", idx + 1);
            } else {
                c.id = trimmed.to_string();
            }
            seen_custom.push(c.id.clone());
            if c.name.trim().is_empty() {
                c.name = format!("自定义场景 {}", idx + 1);
            }
            c.sanitize();
        }

        let mut normalized: Vec<String> = Vec::new();
        for key in &self.scene_order {
            let valid = BUILTIN_SCENE_KEYS.contains(&key.as_str())
                || self.custom_scenes.iter().any(|c| c.id == *key);
            if valid && !normalized.iter().any(|k| k == key) {
                normalized.push(key.clone());
            }
        }
        for key in BUILTIN_SCENE_KEYS {
            if !normalized.iter().any(|k| k == key) {
                normalized.push(key.to_string());
            }
        }
        for c in &self.custom_scenes {
            if !normalized.iter().any(|k| k == &c.id) {
                normalized.push(c.id.clone());
            }
        }
        self.scene_order = normalized;
    }
}

impl Default for LedRules {
    fn default() -> Self {
        Self::daily_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub rules: LedRules,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedScheduleItem {
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub hour: u8,
    pub minute: u8,
    pub profile_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub rule_view_mode: LedRuleViewMode,
    #[serde(default)]
    pub active_profile_id: String,
    #[serde(default)]
    pub schedule_enabled: bool,
    #[serde(default)]
    pub schedules: Vec<LedScheduleItem>,
    #[serde(default)]
    pub profiles: Vec<LedProfile>,
}

impl Default for LedConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            rule_view_mode: LedRuleViewMode::ByLed,
            active_profile_id: "daily".to_string(),
            schedule_enabled: false,
            schedules: vec![
                LedScheduleItem {
                    id: "sched_night".to_string(),
                    enabled: false,
                    hour: 22,
                    minute: 30,
                    profile_id: "night".to_string(),
                },
                LedScheduleItem {
                    id: "sched_day".to_string(),
                    enabled: false,
                    hour: 8,
                    minute: 0,
                    profile_id: "daily".to_string(),
                },
            ],
            profiles: vec![
                LedProfile {
                    id: "daily".to_string(),
                    name: "日常模式".to_string(),
                    rules: LedRules::daily_default(),
                },
                LedProfile {
                    id: "night".to_string(),
                    name: "夜间静音".to_string(),
                    rules: LedRules::night_default(),
                },
                LedProfile {
                    id: "native".to_string(),
                    name: "系统原生".to_string(),
                    rules: LedRules::native_default(),
                },
            ],
        }
    }
}

impl LedConfig {
    pub fn sanitize(&mut self) {
        if self.profiles.is_empty() {
            *self = Self::default();
            return;
        }
        for (idx, p) in self.profiles.iter_mut().enumerate() {
            if p.id.trim().is_empty() {
                p.id = format!("mode_{}", idx + 1);
            }
            if p.name.trim().is_empty() {
                p.name = p.id.clone();
            }
            p.rules.sanitize();
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile_id) {
            self.active_profile_id = self.profiles[0].id.clone();
        }
        let valid_ids: Vec<String> = self.profiles.iter().map(|p| p.id.clone()).collect();
        self.schedules.retain(|s| valid_ids.contains(&s.profile_id));
        for (idx, s) in self.schedules.iter_mut().enumerate() {
            if s.id.trim().is_empty() {
                s.id = format!("sched_{}", idx + 1);
            }
            s.hour = s.hour.min(23);
            s.minute = s.minute.min(59);
        }
    }

    pub fn active_profile(&self) -> Option<&LedProfile> {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .or_else(|| self.profiles.first())
    }
}

/// Read the persisted LED settings without changing them. Runtime/Web must
/// use [`effective_config`] so stock BaseOS without `baseos-led` sees defaults.
pub fn read_config(root: &Path) -> LedConfig {
    let path = root.join(FILE_REL);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return LedConfig::default();
    };
    let mut cfg: LedConfig = serde_json::from_str(&text).unwrap_or_default();
    cfg.sanitize();
    cfg
}

/// Non-destructive BaseOS capability gate. The customised profile/schedule
/// file stays on the card for a later modified BaseOS, but it has no effect
/// and is not shown as active while `baseos-led` is unavailable.
pub fn effective_config_with_availability(root: &Path, available: bool) -> LedConfig {
    if available {
        read_config(root)
    } else {
        LedConfig::default()
    }
}

pub fn effective_config(root: &Path) -> LedConfig {
    effective_config_with_availability(root, baseos_led_available())
}

pub fn write_config(root: &Path, cfg: &LedConfig) -> Result<LedConfig, String> {
    let mut clean = cfg.clone();
    clean.sanitize();
    let path = root.join(FILE_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建 LED 配置目录：{e}"))?;
    }
    let body = serde_json::to_string_pretty(&clean)
        .map_err(|e| format!("序列化 LED 配置失败：{e}"))?;
    slot_store::atomic_write(&path, body.as_bytes())
        .map_err(|e| format!("无法写入 LED 配置：{e}"))?;
    Ok(clean)
}

pub fn baseos_led_available() -> bool {
    let p = Path::new(BASEOS_LED_BIN);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        false
    }
}

const LEDS_CLASS: &str = "/sys/class/leds";

/// Sysfs LED nodes for the H700's three LED functions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SysfsLeds {
    pub work: Option<PathBuf>,
    pub lowpwr: Option<PathBuf>,
    pub chg: Option<PathBuf>,
}

/// Discover LED class devices by name: `work`/green, `lowpwr`/red and
/// `chg`/charge/orange.  PaperPlane's mainline kernel exposes LEDs through the
/// LED class; BaseOS's `baseos-led` tool does not exist there.
/// Parse the currently active kernel LED trigger from `<node>/trigger`
/// (format: `none mmc0 [heartbeat] default-on`).
pub fn read_active_trigger(node: &Path) -> Option<String> {
    let text = std::fs::read_to_string(node.join("trigger")).ok()?;
    let start = text.find('[')?;
    let rest = &text[start + 1..];
    let end = rest.find(']')?;
    let name = rest[..end].trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn is_non_indicator_sysfs_led(name: &str) -> bool {
    name.contains("mmc")
        || name.contains("kbd")
        || name.contains("rfkill")
        || name.contains("phy")
        || name.contains("wlan")
        || name.contains("bt")
}

pub fn discover_sysfs_leds(dir: &Path) -> SysfsLeds {
    let mut out = SysfsLeds::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().join("brightness").is_file())
        .map(|e| {
            (
                e.file_name().to_string_lossy().to_ascii_lowercase(),
                e.path(),
            )
        })
        .filter(|(name, _)| !is_non_indicator_sysfs_led(name))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path) in &found {
        let slot = if name.contains("work")
            || name.contains("power")
            || (name.contains("green") && !name.contains("status"))
        {
            &mut out.work
        } else if name.contains("lowpwr") || name.contains("red") {
            &mut out.lowpwr
        } else if name.contains("chg")
            || name.contains("charge")
            || name.contains("orange")
            || name.contains("amber")
            || name.contains("yellow")
        {
            &mut out.chg
        } else {
            continue;
        };
        if slot.is_none() {
            *slot = Some(path.clone());
        }
    }
    if out.work.is_none() {
        for (name, path) in &found {
            if name.contains("status")
                && out.lowpwr.as_deref() != Some(path.as_path())
                && out.chg.as_deref() != Some(path.as_path())
            {
                out.work = Some(path.clone());
                break;
            }
        }
    }
    if out.lowpwr.is_none() {
        for (name, path) in &found {
            if name.contains("status")
                && out.work.as_deref() != Some(path.as_path())
                && out.chg.as_deref() != Some(path.as_path())
            {
                out.lowpwr = Some(path.clone());
                break;
            }
        }
    }
    out
}

impl SysfsLeds {
    fn any(&self) -> bool {
        self.work.is_some() || self.lowpwr.is_some() || self.chg.is_some()
    }

    fn node(&self, target: &str) -> Option<&Path> {
        match target {
            "work" => self.work.as_deref(),
            "lowpwr" => self.lowpwr.as_deref(),
            "chg" => self.chg.as_deref(),
            _ => None,
        }
    }

    fn max_brightness(node: &Path) -> u32 {
        std::fs::read_to_string(node.join("max_brightness"))
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .filter(|v| *v > 0)
            .unwrap_or(255)
    }

    /// Write one LED's steady state.  sysfs LEDs have no breathe/blink
    /// primitive we drive from here, so Blink/Breathe stay steady on; the
    /// BaseOS `baseos-led` backend keeps full pattern support.  `Auto` is
    /// the hardware default: the green work LED on, the red/charge LEDs left
    /// to the kernel's own trigger.
    pub fn set(&self, target: &str, led: AppliedLed) -> bool {
        let Some(node) = self.node(target) else {
            return false;
        };
        let on = match led.action {
            LedAction::Keep => return false,
            LedAction::Off => false,
            LedAction::On | LedAction::BlinkSlow | LedAction::BlinkFast | LedAction::Breathe => {
                true
            }
            LedAction::Auto => target == "work",
        };
        let value = if on {
            Self::max_brightness(node)
        } else {
            0
        };
        std::fs::write(node.join("brightness"), format!("{value}\n")).is_ok()
    }
}

pub fn sysfs_leds_available() -> bool {
    discover_sysfs_leds(Path::new(LEDS_CLASS)).any()
}

/// Any LED output backend: BaseOS's `baseos-led`, else sysfs LEDs.
pub fn led_available() -> bool {
    baseos_led_available() || sysfs_leds_available()
}

/// Brightness (0..=max) of a sysfs LED for a steady / blink / breathe action
/// at `elapsed_ms` since the action started.  sysfs LEDs only take a
/// brightness value, so the pattern is a software PWM done by [`SysfsPwm`].
pub fn sysfs_pattern_brightness(led: AppliedLed, target: &str, elapsed_ms: u64, max: u32) -> u32 {
    if max == 0 {
        return 0;
    }
    let pattern_period = |default_ms: u32| -> u64 {
        led.period_ms
            .unwrap_or(default_ms)
            .clamp(100, 10_000)
            .min(10_000) as u64
    };
    match led.action {
        LedAction::Keep | LedAction::Off => 0,
        LedAction::On => max,
        LedAction::Auto => {
            if target == "work" {
                max
            } else {
                0
            }
        }
        LedAction::BlinkSlow => {
            let period = pattern_period(1000);
            if elapsed_ms % period < period / 2 {
                max
            } else {
                0
            }
        }
        LedAction::BlinkFast => {
            let period = pattern_period(250);
            if elapsed_ms % period < period / 2 {
                max
            } else {
                0
            }
        }
        LedAction::Breathe => {
            let period = pattern_period(2000);
            let t = (elapsed_ms % period) as f32 / period as f32;
            let tri = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
            ((tri * max as f32).round() as u32).min(max)
        }
    }
}

/// 100 Hz BGM rhythm envelope mapped to a brightness value with the same
/// gamma curve as the BaseOS GPIO PWM (`gamma_duty_us`).
pub fn sysfs_bgm_brightness(level: f32, max: u32) -> u32 {
    let duty = gamma_duty_us(level) as f32 / 10_000.0;
    ((duty * max as f32).round() as u32).min(max)
}

const SYSFS_TARGETS: [&str; 3] = ["work", "lowpwr", "chg"];

/// Software pattern engine for sysfs LEDs: 10 ms tick driving steady, blink
/// and breathe actions and, while BGM rhythm is active, the green/red work
/// LEDs from the decoded audio envelope (PaperPlane's mainline kernel exposes
/// the LEDs only through `/sys/class/leds`, and `baseos-led` does not exist).
struct SysfsPwm {
    leds: SysfsLeds,
    max: [u32; 3],
    saved_triggers: [Option<String>; 3],
    controlled: [bool; 3],
    brightness_files: [Option<std::fs::File>; 3],
    active: [Option<(AppliedLed, Instant)>; 3],
    last: [Option<bool>; 3],
    bgm_mode: BgmRhythmLedMode,
    bgm_source: Option<Arc<AtomicU32>>,
    bgm_smooth: [f32; 2],
}

impl SysfsPwm {
    fn new() -> Self {
        Self::from_leds(discover_sysfs_leds(Path::new(LEDS_CLASS)))
    }

    fn from_leds(leds: SysfsLeds) -> Self {
        let max = [
            leds.work
                .as_deref()
                .map(SysfsLeds::max_brightness)
                .unwrap_or(255),
            leds.lowpwr
                .as_deref()
                .map(SysfsLeds::max_brightness)
                .unwrap_or(255),
            leds.chg
                .as_deref()
                .map(SysfsLeds::max_brightness)
                .unwrap_or(255),
        ];
        SysfsPwm {
            leds,
            max,
            saved_triggers: [None, None, None],
            controlled: [false, false, false],
            brightness_files: [None, None, None],
            active: [None, None, None],
            last: [None, None, None],
            bgm_mode: BgmRhythmLedMode::Off,
            bgm_source: None,
            bgm_smooth: [0.0, 0.0],
        }
    }

    fn index(target: &str) -> Option<usize> {
        SYSFS_TARGETS.iter().position(|name| *name == target)
    }

    fn take_control(&mut self, idx: usize) {
        let Some(node) = self.leds.node(SYSFS_TARGETS[idx]) else {
            return;
        };
        if self.controlled[idx] {
            return;
        }
        self.saved_triggers[idx] = read_active_trigger(node);
        let trigger_path = node.join("trigger");
        if trigger_path.exists() {
            let _ = std::fs::write(trigger_path, b"none\n");
        }
        self.controlled[idx] = true;
        self.last[idx] = None;
    }

    fn release_control(&mut self, idx: usize) {
        self.brightness_files[idx] = None;
        self.last[idx] = None;
        if !self.controlled[idx] {
            return;
        }
        self.controlled[idx] = false;
        let Some(node) = self.leds.node(SYSFS_TARGETS[idx]) else {
            self.saved_triggers[idx] = None;
            return;
        };
        let saved = self.saved_triggers[idx].take();
        if let Some(trig) = saved.as_deref().filter(|t| *t != "none") {
            let _ = std::fs::write(node.join("trigger"), format!("{trig}\n"));
        } else {
            let default_val = if idx == 0 { self.max[0] } else { 0 };
            let _ = std::fs::write(node.join("brightness"), format!("{default_val}\n"));
        }
    }

    fn write_on(&mut self, idx: usize, on: bool) {
        if self.last[idx] == Some(on) {
            return;
        }
        let Some(node) = self.leds.node(SYSFS_TARGETS[idx]) else {
            return;
        };
        if self.brightness_files[idx].is_none() {
            self.brightness_files[idx] = std::fs::OpenOptions::new()
                .write(true)
                .open(node.join("brightness"))
                .ok();
        }
        let val = if on { self.max[idx] } else { 0 };
        let ok = if let Some(file) = self.brightness_files[idx].as_mut() {
            file.seek(SeekFrom::Start(0)).is_ok()
                && write!(file, "{val}\n").is_ok()
                && file.flush().is_ok()
        } else {
            std::fs::write(node.join("brightness"), format!("{val}\n")).is_ok()
        };
        if ok {
            self.last[idx] = Some(on);
        } else {
            self.brightness_files[idx] = None;
        }
    }

    fn set(&mut self, target: &str, led: AppliedLed) {
        if led.action == LedAction::Keep {
            return;
        }
        let Some(idx) = Self::index(target) else {
            return;
        };
        if self.leds.node(target).is_none() {
            return;
        }
        if led.action == LedAction::Auto {
            self.active[idx] = None;
            self.release_control(idx);
            return;
        }
        self.take_control(idx);
        self.active[idx] = Some((led, Instant::now()));
        match led.action {
            LedAction::Off => self.write_on(idx, false),
            LedAction::On | LedAction::BlinkSlow | LedAction::BlinkFast => self.write_on(idx, true),
            LedAction::Breathe | LedAction::Keep | LedAction::Auto => {}
        }
    }

    fn set_bgm_mode(&mut self, mode: BgmRhythmLedMode) {
        if mode != BgmRhythmLedMode::Off {
            self.take_control(0);
            self.take_control(1);
        } else if self.bgm_mode != BgmRhythmLedMode::Off {
            self.bgm_smooth = [0.0, 0.0];
            if self.controlled[0] && self.active[0].is_none() {
                self.write_on(0, false);
            }
            if self.controlled[1] && self.active[1].is_none() {
                self.write_on(1, false);
            }
        }
        self.bgm_mode = mode;
    }

    fn set_bgm_source(&mut self, src: Arc<AtomicU32>) {
        self.bgm_source = Some(src);
    }

    fn restore_all_auto(&mut self) {
        self.bgm_mode = BgmRhythmLedMode::Off;
        self.bgm_smooth = [0.0, 0.0];
        for idx in 0..3 {
            self.active[idx] = None;
            self.release_control(idx);
        }
    }

    fn needs_pwm(&self) -> bool {
        if self.bgm_mode != BgmRhythmLedMode::Off
            && (self.leds.work.is_some() || self.leds.lowpwr.is_some())
        {
            return true;
        }
        for idx in 0..3 {
            if self.leds.node(SYSFS_TARGETS[idx]).is_some()
                && matches!(self.active[idx], Some((l, _)) if l.action == LedAction::Breathe)
            {
                return true;
            }
        }
        false
    }

    fn needs_blink(&self) -> bool {
        for idx in 0..3 {
            if self.leds.node(SYSFS_TARGETS[idx]).is_some()
                && matches!(
                    self.active[idx],
                    Some((l, _)) if matches!(l.action, LedAction::BlinkSlow | LedAction::BlinkFast)
                )
            {
                return true;
            }
        }
        false
    }

    fn blink_on(led: AppliedLed, since: Instant) -> bool {
        let default_ms = match led.action {
            LedAction::BlinkFast => DEFAULT_BLINK_FAST_MS,
            _ => DEFAULT_BLINK_SLOW_MS,
        };
        let period = led
            .period_ms
            .unwrap_or(default_ms)
            .clamp(MIN_BLINK_MS, MAX_BLINK_MS) as u64;
        (since.elapsed().as_millis() as u64) % period < period / 2
    }

    fn tick_blink(&mut self) {
        for idx in 0..3 {
            if !self.controlled[idx] {
                continue;
            }
            if let Some((led, since)) = self.active[idx] {
                if matches!(led.action, LedAction::BlinkSlow | LedAction::BlinkFast) {
                    let on = Self::blink_on(led, since);
                    self.write_on(idx, on);
                }
            }
        }
    }

    /// Execute one 100 Hz (10 ms) software PWM frame on binary `leds-gpio`
    /// sysfs nodes so `Breathe` and `BGM rhythm` produce genuine smooth dimming
    /// instead of staying stuck at 100% brightness for any value >= 1.
    fn run_pwm_frame(&mut self) {
        const FRAME_US: u64 = 10_000;
        let mut duty_us = [0u64; 3];
        let mut drive = [false; 3];

        let (bgm_g, bgm_r) = if self.bgm_mode != BgmRhythmLedMode::Off {
            let (env, alt_mix) = self
                .bgm_source
                .as_ref()
                .and_then(|src| crate::audio_rhythm::unpack_rhythm_sample(src.load(Ordering::Relaxed)))
                .unwrap_or((0.0, 0.0));
            let (gt, rt) = match self.bgm_mode {
                BgmRhythmLedMode::Green => (env, 0.0),
                BgmRhythmLedMode::Red => (0.0, env),
                BgmRhythmLedMode::Alternate => (env * (1.0 - alt_mix), env * alt_mix),
                BgmRhythmLedMode::Off => (0.0, 0.0),
            };
            self.bgm_smooth[0] += (gt - self.bgm_smooth[0]) * 0.35;
            self.bgm_smooth[1] += (rt - self.bgm_smooth[1]) * 0.35;
            (
                Some(gamma_duty_us(self.bgm_smooth[0])),
                Some(gamma_duty_us(self.bgm_smooth[1])),
            )
        } else {
            (None, None)
        };

        for idx in 0..3 {
            if !self.controlled[idx] || self.leds.node(SYSFS_TARGETS[idx]).is_none() {
                continue;
            }
            if idx == 0 {
                if let Some(d) = bgm_g {
                    duty_us[0] = d;
                    drive[0] = true;
                    continue;
                }
            } else if idx == 1 {
                if let Some(d) = bgm_r {
                    duty_us[1] = d;
                    drive[1] = true;
                    continue;
                }
            }
            let Some((led, since)) = self.active[idx] else {
                continue;
            };
            drive[idx] = true;
            duty_us[idx] = match led.action {
                LedAction::Off | LedAction::Keep | LedAction::Auto => 0,
                LedAction::On => FRAME_US,
                LedAction::BlinkSlow | LedAction::BlinkFast => {
                    if Self::blink_on(led, since) {
                        FRAME_US
                    } else {
                        0
                    }
                }
                LedAction::Breathe => {
                    let period = led
                        .period_ms
                        .unwrap_or(DEFAULT_BREATHE_MS)
                        .clamp(MIN_BREATHE_MS, MAX_BREATHE_MS) as u64;
                    let t = (since.elapsed().as_millis() as u64 % period) as f32 / period as f32;
                    let tri = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
                    gamma_duty_us(tri)
                }
            };
        }

        let frame_start = Instant::now();
        let mut off_events: [(u64, usize); 3] = [(0, 0); 3];
        let mut off_len = 0usize;

        for idx in 0..3 {
            if !drive[idx] {
                continue;
            }
            let d = duty_us[idx];
            self.write_on(idx, d > 0);
            if d > 0 && d < FRAME_US {
                off_events[off_len] = (d, idx);
                off_len += 1;
            }
        }

        off_events[..off_len].sort_unstable_by_key(|&(d, _)| d);
        for &(d, idx) in &off_events[..off_len] {
            sleep_until_us(frame_start, d);
            self.write_on(idx, false);
        }
        sleep_until_us(frame_start, FRAME_US);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedLed {
    pub action: LedAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_ms: Option<u32>,
}

impl AppliedLed {
    pub const fn auto() -> Self {
        Self {
            action: LedAction::Auto,
            period_ms: None,
        }
    }

    pub fn from_slot(slot: LedSlotConfig, allow_period: bool) -> Option<Self> {
        if slot.action == LedAction::Keep {
            return None;
        }
        let mut s = slot;
        s.sanitize(allow_period);
        Some(Self {
            action: s.action,
            period_ms: s.period_ms,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LedContext {
    pub in_game: bool,
    pub quick_menu: bool,
    pub sleeping: bool,
    pub battery_percent: Option<u8>,
    pub charging: bool,
    pub charge_full: bool,
    pub syncing: bool,
    pub link_active: bool,
    pub web_active: bool,
    pub utc_offset_min: i16,
    pub bgm_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PulseKind {
    Achievement,
    SaveState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewRequest {
    #[serde(default)]
    pub stop: bool,
    #[serde(default)]
    pub work: LedSlotConfig,
    #[serde(default)]
    pub lowpwr: LedSlotConfig,
    #[serde(default)]
    pub chg: LedSlotConfig,
    #[serde(default = "default_preview_secs")]
    pub duration_secs: u8,
}

fn default_preview_secs() -> u8 {
    5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedRuntimeSnapshot {
    pub available: bool,
    pub active_profile_id: String,
    pub battery_percent: Option<u8>,
    pub charging: bool,
    pub charge_full: bool,
    pub preview_active: bool,
    pub effective_work: AppliedLed,
    pub effective_lowpwr: AppliedLed,
    pub effective_chg: AppliedLed,
}

impl Default for LedRuntimeSnapshot {
    fn default() -> Self {
        Self {
            available: led_available(),
            active_profile_id: "daily".to_string(),
            battery_percent: None,
            charging: false,
            charge_full: false,
            preview_active: false,
            effective_work: AppliedLed::auto(),
            effective_lowpwr: AppliedLed::auto(),
            effective_chg: AppliedLed::auto(),
        }
    }
}

enum WorkerMsg {
    Set {
        target: &'static str,
        led: AppliedLed,
    },
    BgmPwmSet(BgmRhythmLedMode),
    BgmPwmSetSource(Arc<AtomicU32>),
    RestoreAuto(Sender<()>),
}

fn run_baseos_led_cmd(target: &str, led: AppliedLed) {
    let Some(action) = led.action.cli_name() else {
        return;
    };
    let mut cmd = Command::new(BASEOS_LED_BIN);
    cmd.arg(target).arg(action);
    if target != "chg" {
        if let Some(ms) = led.period_ms {
            if led.action.supports_period() {
                cmd.arg(ms.to_string());
            }
        }
    }
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}


// ---------------------------------------------------------------------------
// Real-time 100 Hz Allwinner H700 GPIO software PWM for shelf BGM rhythm LED
// ---------------------------------------------------------------------------

// The PWM driver below is Unix-only; these two helpers stay under `test` too
// so the pin-number parsing can still be exercised on a Windows dev host.
#[cfg(any(unix, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GpioPin {
    phys_base: usize,
    cfg_offset: usize,
    shift: u32,
}

#[cfg(any(unix, test))]
fn parse_baseos_led_status_pin(stdout: &str) -> Option<GpioPin> {
    let mut bank: Option<u32> = None;
    let mut pin: Option<u32> = None;
    for tok in stdout.split_whitespace() {
        if let Some(v) = tok.strip_prefix("bank=") {
            bank = v.parse::<u32>().ok();
        } else if let Some(v) = tok.strip_prefix("pin=") {
            pin = v.parse::<u32>().ok();
        }
    }
    let bank = bank?;
    let pin = pin?;
    if pin > 31 {
        return None;
    }
    let (phys_base, bank_offset) = if bank <= 8 {
        // Allwinner H700/H616 main PIO controller (PA..=PI)
        (0x0300_B000_usize, (bank as usize) * 0x24)
    } else if (11..=13).contains(&bank) {
        // R_PIO controller (PL..=PN)
        (0x0702_2000_usize, ((bank - 11) as usize) * 0x24)
    } else {
        return None;
    };
    let cfg_offset = bank_offset + ((pin as usize) / 8) * 4;
    let shift = (pin % 8) * 4;
    Some(GpioPin {
        phys_base,
        cfg_offset,
        shift,
    })
}

fn gamma_duty_us(level: f32) -> u64 {
    let clamped = level.clamp(0.0, 1.0);
    if clamped <= 0.008 {
        return 0;
    }
    let curved = clamped.powf(2.2);
    let us = (curved * 10_000.0).round() as u64;
    us.clamp(80, 10_000)
}

#[cfg(unix)]
struct PioMap {
    phys_base: usize,
    ptr: *mut libc::c_void,
    len: usize,
}

#[cfg(unix)]
unsafe impl Send for PioMap {}

#[cfg(unix)]
impl PioMap {
    fn open(phys_base: usize) -> Option<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;

        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_SYNC)
            .open("/dev/mem")
            .ok()?;
        let len = 4096_usize;
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                phys_base as libc::off_t,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        Some(Self {
            phys_base,
            ptr,
            len,
        })
    }

    #[inline]
    fn set_pin(&self, pin: GpioPin, on: bool) {
        if pin.phys_base != self.phys_base || pin.cfg_offset + 4 > self.len {
            return;
        }
        unsafe {
            let reg = (self.ptr as *mut u8).add(pin.cfg_offset) as *mut u32;
            let cur = std::ptr::read_volatile(reg);
            let mode: u32 = if on { 0x1 } else { 0x7 };
            let next = (cur & !(0xF_u32 << pin.shift)) | (mode << pin.shift);
            std::ptr::write_volatile(reg, next);
        }
    }
}

#[cfg(unix)]
impl Drop for PioMap {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}

#[cfg(unix)]
fn probe_baseos_led_pin(target: &str) -> Option<GpioPin> {
    let out = Command::new(BASEOS_LED_BIN)
        .arg(target)
        .arg("status")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    parse_baseos_led_status_pin(&text)
}

#[cfg(unix)]
fn prepare_pin_for_pwm(target: &str) {
    // Calling `on` then `off` kills any baseos-led daemon and latches the board's
    // exact active DAT polarity while leaving CFG=0x7 (IO_DISABLE).
    run_baseos_led_cmd(
        target,
        AppliedLed {
            action: LedAction::On,
            period_ms: None,
        },
    );
    run_baseos_led_cmd(
        target,
        AppliedLed {
            action: LedAction::Off,
            period_ms: None,
        },
    );
}

#[cfg(unix)]
struct BgmPwmShared {
    mode: BgmRhythmLedMode,
    running: bool,
    shutdown: bool,
    source: Arc<AtomicU32>,
}

#[cfg(unix)]
struct BgmPwmEngine {
    shared: Arc<(Mutex<BgmPwmShared>, Condvar)>,
    thread_started: bool,
    active: bool,
}

#[cfg(unix)]
impl BgmPwmEngine {
    fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(BgmPwmShared {
                    mode: BgmRhythmLedMode::Off,
                    running: false,
                    shutdown: false,
                    source: Arc::new(AtomicU32::new(0)),
                }),
                Condvar::new(),
            )),
            thread_started: false,
            active: false,
        }
    }

    fn set_source(&mut self, src: Arc<AtomicU32>) {
        let (lock, _) = &*self.shared;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.source = src;
    }

    fn set_mode(&mut self, mode: BgmRhythmLedMode) {
        if mode == BgmRhythmLedMode::Off {
            self.stop_sync();
            return;
        }
        if !self.active {
            // Stop baseos-led daemons and latch DAT polarity before PWM takes over.
            prepare_pin_for_pwm("work");
            prepare_pin_for_pwm("lowpwr");
            self.ensure_thread();
            self.active = true;
        }
        let (lock, cv) = &*self.shared;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.mode = mode;
        cv.notify_all();
    }

    fn stop_sync(&mut self) {
        if !self.active {
            return;
        }
        let (lock, cv) = &*self.shared;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.mode = BgmRhythmLedMode::Off;
        cv.notify_all();
        // Wait briefly (<= 30ms) for the PWM loop to park and release the pins
        // so subsequent baseos-led commands never race with /dev/mem writes.
        let deadline = Instant::now() + Duration::from_millis(40);
        while s.running && Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            let (guard, _) = cv.wait_timeout(s, rem).unwrap_or_else(|e| e.into_inner());
            s = guard;
        }
        self.active = false;
    }

    fn ensure_thread(&mut self) {
        if self.thread_started {
            return;
        }
        self.thread_started = true;
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new()
            .name("slot-led-bgm".into())
            .spawn(move || bgm_pwm_loop(shared));
    }
}

#[cfg(unix)]
impl Drop for BgmPwmEngine {
    fn drop(&mut self) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut s) = lock.lock() {
            s.mode = BgmRhythmLedMode::Off;
            s.shutdown = true;
            cv.notify_all();
        }
    }
}

#[cfg(unix)]
fn bgm_pwm_loop(shared: Arc<(Mutex<BgmPwmShared>, Condvar)>) {
    let mut work_pin: Option<GpioPin> = None;
    let mut red_pin: Option<GpioPin> = None;
    let mut pio_work: Option<PioMap> = None;
    let mut pio_red: Option<PioMap> = None;
    let mut probed = false;
    let mut g_cur = 0.0_f32;
    let mut r_cur = 0.0_f32;

    loop {
        let (mode, source) = {
            let (lock, cv) = &*shared;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if s.shutdown {
                    s.running = false;
                    cv.notify_all();
                    return;
                }
                if s.mode != BgmRhythmLedMode::Off {
                    s.running = true;
                    break (s.mode, s.source.clone());
                }
                if s.running {
                    s.running = false;
                    cv.notify_all();
                }
                g_cur = 0.0;
                r_cur = 0.0;
                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };

        if !probed {
            probed = true;
            work_pin = probe_baseos_led_pin("work");
            red_pin = probe_baseos_led_pin("lowpwr");
            if let Some(wp) = work_pin {
                pio_work = PioMap::open(wp.phys_base);
            }
            if let Some(rp) = red_pin {
                if work_pin.is_some_and(|wp| wp.phys_base == rp.phys_base) {
                    // Reuse pio_work via Option::or below
                    pio_red = None;
                } else {
                    pio_red = PioMap::open(rp.phys_base);
                }
            }
        }

        let set_work = |on: bool| {
            if let (Some(map), Some(pin)) = (pio_work.as_ref(), work_pin) {
                map.set_pin(pin, on);
            }
        };
        let set_red = |on: bool| {
            let map = pio_red.as_ref().or(pio_work.as_ref());
            if let (Some(map), Some(pin)) = (map, red_pin) {
                map.set_pin(pin, on);
            }
        };

        if pio_work.is_none() && pio_red.is_none() {
            // /dev/mem unavailable (non-root / desktop): park quietly.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        // Run 100 Hz (10 ms) software PWM frames until mode switches to Off.
        let mut cur_mode = mode;
        loop {
            let (env, alt_mix) = crate::audio_rhythm::unpack_rhythm_sample(
                source.load(Ordering::Relaxed),
            )
            .unwrap_or((0.0, 0.0));

            let (g_target, r_target) = match cur_mode {
                BgmRhythmLedMode::Green => (env, 0.0),
                BgmRhythmLedMode::Red => (0.0, env),
                BgmRhythmLedMode::Alternate => (env * (1.0 - alt_mix), env * alt_mix),
                BgmRhythmLedMode::Off => (0.0, 0.0),
            };

            // 2nd-stage smoothing at 100 Hz removes any staircase stepping.
            g_cur += (g_target - g_cur) * 0.35;
            r_cur += (r_target - r_cur) * 0.35;

            let g_us = gamma_duty_us(g_cur);
            let r_us = gamma_duty_us(r_cur);

            const FRAME_US: u64 = 10_000;
            if g_us == 0 && r_us == 0 {
                set_work(false);
                set_red(false);
                std::thread::sleep(Duration::from_micros(FRAME_US));
            } else if g_us >= FRAME_US && r_us == 0 {
                set_red(false);
                set_work(true);
                std::thread::sleep(Duration::from_micros(FRAME_US));
            } else if r_us >= FRAME_US && g_us == 0 {
                set_work(false);
                set_red(true);
                std::thread::sleep(Duration::from_micros(FRAME_US));
            } else {
                let frame_start = Instant::now();
                set_work(g_us > 0);
                set_red(r_us > 0);

                // Schedule turn-off events in ascending time order (at most 2 sleeps).
                if g_us > 0 && r_us > 0 {
                    if g_us <= r_us {
                        if g_us < FRAME_US {
                            sleep_until_us(frame_start, g_us);
                            set_work(false);
                        }
                        if r_us < FRAME_US {
                            sleep_until_us(frame_start, r_us);
                            set_red(false);
                        }
                    } else {
                        if r_us < FRAME_US {
                            sleep_until_us(frame_start, r_us);
                            set_red(false);
                        }
                        if g_us < FRAME_US {
                            sleep_until_us(frame_start, g_us);
                            set_work(false);
                        }
                    }
                } else if g_us > 0 && g_us < FRAME_US {
                    sleep_until_us(frame_start, g_us);
                    set_work(false);
                } else if r_us > 0 && r_us < FRAME_US {
                    sleep_until_us(frame_start, r_us);
                    set_red(false);
                }
                sleep_until_us(frame_start, FRAME_US);
            }

            let (lock, _) = &*shared;
            let s = lock.lock().unwrap_or_else(|e| e.into_inner());
            if s.shutdown || s.mode == BgmRhythmLedMode::Off {
                set_work(false);
                set_red(false);
                break;
            }
            cur_mode = s.mode;
        }
    }
}

#[inline]
fn sleep_until_us(start: Instant, target_us: u64) {
    let elapsed = start.elapsed().as_micros() as u64;
    if target_us > elapsed {
        std::thread::sleep(Duration::from_micros(target_us - elapsed));
    }
}

#[cfg(not(unix))]
struct BgmPwmEngine;

#[cfg(not(unix))]
impl BgmPwmEngine {
    fn new() -> Self {
        Self
    }
    fn set_source(&mut self, _src: Arc<AtomicU32>) {}
    fn set_mode(&mut self, _mode: BgmRhythmLedMode) {}
    fn stop_sync(&mut self) {}
}

pub struct LedController {
    available: bool,
    config: LedConfig,
    last_applied: [Option<AppliedLed>; 3],
    preview: Option<([Option<AppliedLed>; 3], Instant)>,
    pulse: Option<(PulseKind, Instant)>,
    last_schedule_key: Option<i64>,
    bgm_pwm_mode: BgmRhythmLedMode,
    ever_controlled: bool,
    tx: Option<Sender<WorkerMsg>>,
}

impl LedController {
    pub fn new(root: Option<&Path>) -> Self {
        let available = led_available();
        let config = root
            .map(|root| effective_config_with_availability(root, available))
            .unwrap_or_default();
        let tx = if available {
            let (tx, rx) = mpsc::channel::<WorkerMsg>();
            let _ = std::thread::Builder::new()
                .name("slot-led".into())
                .spawn(move || {
                    let baseos = baseos_led_available();
                    let mut bgm_pwm = BgmPwmEngine::new();
                    let mut sysfs_pwm = if baseos { None } else { Some(SysfsPwm::new()) };
                    let handle = |msg: WorkerMsg,
                                      bgm_pwm: &mut BgmPwmEngine,
                                      sysfs_pwm: &mut Option<SysfsPwm>| {
                        match msg {
                            WorkerMsg::Set { target, led } => {
                                if baseos {
                                    run_baseos_led_cmd(target, led);
                                } else if let Some(pwm) = sysfs_pwm.as_mut() {
                                    pwm.set(target, led);
                                }
                            }
                            WorkerMsg::BgmPwmSet(mode) => {
                                if baseos {
                                    bgm_pwm.set_mode(mode);
                                } else if let Some(pwm) = sysfs_pwm.as_mut() {
                                    pwm.set_bgm_mode(mode);
                                }
                            }
                            WorkerMsg::BgmPwmSetSource(src) => {
                                if baseos {
                                    bgm_pwm.set_source(src);
                                } else if let Some(pwm) = sysfs_pwm.as_mut() {
                                    pwm.set_bgm_source(src);
                                }
                            }
                            WorkerMsg::RestoreAuto(ack) => {
                                if baseos {
                                    bgm_pwm.stop_sync();
                                    let auto = AppliedLed::auto();
                                    for target in SYSFS_TARGETS {
                                        run_baseos_led_cmd(target, auto);
                                    }
                                } else if let Some(pwm) = sysfs_pwm.as_mut() {
                                    pwm.restore_all_auto();
                                }
                                let _ = ack.send(());
                            }
                        }
                    };

                    if baseos {
                        while let Ok(msg) = rx.recv() {
                            handle(msg, &mut bgm_pwm, &mut sysfs_pwm);
                        }
                        bgm_pwm.stop_sync();
                    } else {
                        'sysfs: loop {
                            let needs_pwm =
                                sysfs_pwm.as_ref().is_some_and(SysfsPwm::needs_pwm);
                            if needs_pwm {
                                loop {
                                    match rx.try_recv() {
                                        Ok(msg) => handle(msg, &mut bgm_pwm, &mut sysfs_pwm),
                                        Err(mpsc::TryRecvError::Empty) => break,
                                        Err(mpsc::TryRecvError::Disconnected) => break 'sysfs,
                                    }
                                }
                                if let Some(pwm) = sysfs_pwm.as_mut() {
                                    if pwm.needs_pwm() {
                                        pwm.run_pwm_frame();
                                    }
                                }
                                continue;
                            }
                            let needs_blink =
                                sysfs_pwm.as_ref().is_some_and(SysfsPwm::needs_blink);
                            if needs_blink {
                                match rx.recv_timeout(Duration::from_millis(25)) {
                                    Ok(msg) => handle(msg, &mut bgm_pwm, &mut sysfs_pwm),
                                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                                    Err(mpsc::RecvTimeoutError::Disconnected) => break 'sysfs,
                                }
                                if let Some(pwm) = sysfs_pwm.as_mut() {
                                    pwm.tick_blink();
                                }
                            } else {
                                match rx.recv() {
                                    Ok(msg) => handle(msg, &mut bgm_pwm, &mut sysfs_pwm),
                                    Err(_) => break 'sysfs,
                                }
                            }
                        }
                        if let Some(pwm) = sysfs_pwm.as_mut() {
                            pwm.restore_all_auto();
                        }
                    }
                });
            Some(tx)
        } else {
            None
        };
        Self {
            available,
            config,
            last_applied: [None, None, None],
            preview: None,
            pulse: None,
            last_schedule_key: None,
            bgm_pwm_mode: BgmRhythmLedMode::Off,
            ever_controlled: false,
            tx,
        }
    }

    pub fn available(&self) -> bool {
        self.available
    }

    pub fn config(&self) -> &LedConfig {
        &self.config
    }

    pub fn set_bgm_rhythm_source(&mut self, src: Arc<AtomicU32>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(WorkerMsg::BgmPwmSetSource(src));
        }
    }

    pub fn reload(&mut self, root: &Path) {
        self.config = effective_config_with_availability(root, self.available);
        // Reset schedule latch only if active profile changed manually
        self.last_applied = [None, None, None];
    }

    pub fn trigger_pulse(&mut self, kind: PulseKind) {
        let dur = match kind {
            PulseKind::Achievement => Duration::from_millis(2500),
            PulseKind::SaveState => Duration::from_millis(500),
        };
        self.pulse = Some((kind, Instant::now() + dur));
    }

    pub fn set_preview(&mut self, req: PreviewRequest) {
        if req.stop {
            self.preview = None;
            return;
        }
        let secs = req.duration_secs.clamp(1, 30);
        let slots = [
            AppliedLed::from_slot(req.work, true),
            AppliedLed::from_slot(req.lowpwr, true),
            AppliedLed::from_slot(req.chg, false),
        ];
        self.preview = Some((slots, Instant::now() + Duration::from_secs(secs as u64)));
    }

    /// Check daily schedules against current local time. Returns `true` if the
    /// active profile switched (caller should persist to disk if desired).
    pub fn check_schedule(&mut self, utc_offset_min: i16, root: Option<&Path>) -> bool {
        if !self.config.enabled || !self.config.schedule_enabled || self.config.schedules.is_empty()
        {
            return false;
        }
        let Ok(dur) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return false;
        };
        let unix_secs = dur.as_secs() as i64;
        // Guard against uninitialized epoch clock (pre-2023)
        if unix_secs < 1_672_531_200 {
            return false;
        }
        let local_mins = (unix_secs + (utc_offset_min as i64) * 60).div_euclid(60);
        if self.last_schedule_key == Some(local_mins) {
            return false;
        }
        let minute_of_day = local_mins.rem_euclid(1440) as u16;
        let hour = (minute_of_day / 60) as u8;
        let minute = (minute_of_day % 60) as u8;

        for sched in &self.config.schedules {
            if sched.enabled && sched.hour == hour && sched.minute == minute {
                self.last_schedule_key = Some(local_mins);
                if self.config.active_profile_id != sched.profile_id
                    && self.config.profiles.iter().any(|p| p.id == sched.profile_id)
                {
                    self.config.active_profile_id = sched.profile_id.clone();
                    if let Some(r) = root {
                        let _ = write_config(r, &self.config);
                    }
                    return true;
                }
                return false;
            }
        }
        false
    }

    pub fn evaluate(&mut self, ctx: &LedContext) -> [AppliedLed; 3] {
        let now = Instant::now();
        if let Some((_, until)) = self.pulse {
            if now >= until {
                self.pulse = None;
            }
        }
        if let Some((_, until)) = self.preview {
            if now >= until {
                self.preview = None;
            }
        }

        let mut base = if !self.config.enabled {
            [AppliedLed::auto(), AppliedLed::auto(), AppliedLed::auto()]
        } else if let Some(profile) = self.config.active_profile() {
            let now_min = current_local_minute_of_day(ctx.utc_offset_min);
            evaluate_rules_at(&profile.rules, ctx, self.pulse.map(|(k, _)| k), now_min)
        } else {
            [AppliedLed::auto(), AppliedLed::auto(), AppliedLed::auto()]
        };

        let bgm_mode = self.active_bgm_rhythm_mode(ctx);
        if bgm_mode != BgmRhythmLedMode::Off {
            let breathe = AppliedLed {
                action: LedAction::Breathe,
                period_ms: None,
            };
            let off = AppliedLed {
                action: LedAction::Off,
                period_ms: None,
            };
            match bgm_mode {
                BgmRhythmLedMode::Green => {
                    base[0] = breathe;
                    base[1] = off;
                }
                BgmRhythmLedMode::Red => {
                    base[0] = off;
                    base[1] = breathe;
                }
                BgmRhythmLedMode::Alternate => {
                    base[0] = breathe;
                    base[1] = breathe;
                }
                BgmRhythmLedMode::Off => {}
            }
        }

        if let Some((preview_slots, _)) = self.preview {
            [
                preview_slots[0].unwrap_or(base[0]),
                preview_slots[1].unwrap_or(base[1]),
                preview_slots[2].unwrap_or(base[2]),
            ]
        } else {
            base
        }
    }

    fn active_bgm_rhythm_mode(&self, ctx: &LedContext) -> BgmRhythmLedMode {
        if !self.config.enabled
            || self.preview.is_some()
            || self.pulse.is_some()
            || ctx.in_game
            || ctx.sleeping
            || !ctx.bgm_active
        {
            return BgmRhythmLedMode::Off;
        }
        let Some(profile) = self.config.active_profile() else {
            return BgmRhythmLedMode::Off;
        };
        if profile.rules.bgm_rhythm_led == BgmRhythmLedMode::Off
            || is_low_bat_active(&profile.rules, ctx)
        {
            return BgmRhythmLedMode::Off;
        }
        profile.rules.bgm_rhythm_led
    }

    pub fn tick(&mut self, ctx: &LedContext, root: Option<&Path>) -> LedRuntimeSnapshot {
        self.check_schedule(ctx.utc_offset_min, root);
        let desired = self.evaluate(ctx);
        if self.available {
            let active_control = self.config.enabled || self.preview.is_some();
            if !active_control {
                if self.ever_controlled {
                    if self.bgm_pwm_mode != BgmRhythmLedMode::Off {
                        self.bgm_pwm_mode = BgmRhythmLedMode::Off;
                        if let Some(tx) = &self.tx {
                            let _ = tx.send(WorkerMsg::BgmPwmSet(BgmRhythmLedMode::Off));
                        }
                    }
                    let auto = AppliedLed::auto();
                    for (i, target) in SYSFS_TARGETS.iter().enumerate() {
                        self.last_applied[i] = Some(auto);
                        if let Some(tx) = &self.tx {
                            let _ = tx.send(WorkerMsg::Set { target, led: auto });
                        }
                    }
                    self.ever_controlled = false;
                }
            } else {
                self.ever_controlled = true;
                let want_bgm = self.active_bgm_rhythm_mode(ctx);
                if want_bgm != self.bgm_pwm_mode {
                    let was_active = self.bgm_pwm_mode != BgmRhythmLedMode::Off;
                    self.bgm_pwm_mode = want_bgm;
                    if let Some(tx) = &self.tx {
                        let _ = tx.send(WorkerMsg::BgmPwmSet(want_bgm));
                    }
                    if was_active && want_bgm == BgmRhythmLedMode::Off {
                        // Force backend to re-apply work/lowpwr now that PWM released them.
                        self.last_applied[0] = None;
                        self.last_applied[1] = None;
                    }
                }

                let start_idx = if self.bgm_pwm_mode != BgmRhythmLedMode::Off {
                    // Real-time PWM owns work (0) and lowpwr (1); chg (2) still uses normal rules.
                    2
                } else {
                    0
                };
                for i in start_idx..3 {
                    if self.last_applied[i] != Some(desired[i]) {
                        self.last_applied[i] = Some(desired[i]);
                        if let Some(tx) = &self.tx {
                            let _ = tx.send(WorkerMsg::Set {
                                target: SYSFS_TARGETS[i],
                                led: desired[i],
                            });
                        }
                    }
                }
            }
        }
        LedRuntimeSnapshot {
            available: self.available,
            active_profile_id: self.config.active_profile_id.clone(),
            battery_percent: ctx.battery_percent,
            charging: ctx.charging,
            charge_full: ctx.charge_full,
            preview_active: self.preview.is_some(),
            effective_work: desired[0],
            effective_lowpwr: desired[1],
            effective_chg: desired[2],
        }
    }

    /// Synchronously restore all three LEDs to kernel `auto` (for shutdown/exit).
    pub fn restore_auto_sync(&mut self) {
        if !self.available || !self.ever_controlled {
            return;
        }
        self.ever_controlled = false;
        let auto = AppliedLed::auto();
        for slot in &mut self.last_applied {
            *slot = Some(auto);
        }
        if baseos_led_available() {
            if self.bgm_pwm_mode != BgmRhythmLedMode::Off {
                self.bgm_pwm_mode = BgmRhythmLedMode::Off;
                if let Some(tx) = &self.tx {
                    let _ = tx.send(WorkerMsg::BgmPwmSet(BgmRhythmLedMode::Off));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            for target in SYSFS_TARGETS {
                run_baseos_led_cmd(target, auto);
            }
        } else {
            self.bgm_pwm_mode = BgmRhythmLedMode::Off;
            if let Some(tx) = &self.tx {
                let (ack_tx, ack_rx) = mpsc::channel();
                let _ = tx.send(WorkerMsg::RestoreAuto(ack_tx));
                let _ = ack_rx.recv_timeout(Duration::from_millis(200));
            }
        }
    }
}

fn is_low_bat_active(rules: &LedRules, ctx: &LedContext) -> bool {
    let is_plugged = ctx.charging || ctx.charge_full;
    if rules.suppress_low_battery_while_charging && is_plugged {
        return false;
    }
    let Some(pct) = ctx.battery_percent else {
        return false;
    };
    (rules.low_bat_3.enabled && pct <= rules.low_bat_3_pct)
        || (rules.low_bat_2.enabled && pct <= rules.low_bat_2_pct)
        || (rules.low_bat_1.enabled && pct <= rules.low_bat_1_pct)
}

fn current_local_minute_of_day(utc_offset_min: i16) -> Option<u16> {
    let dur = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let unix_secs = dur.as_secs() as i64;
    if unix_secs < 1_672_531_200 {
        return None;
    }
    let local_mins = (unix_secs + (utc_offset_min as i64) * 60).div_euclid(60);
    Some(local_mins.rem_euclid(1440) as u16)
}

pub fn evaluate_rules(
    rules: &LedRules,
    ctx: &LedContext,
    pulse: Option<PulseKind>,
) -> [AppliedLed; 3] {
    evaluate_rules_at(rules, ctx, pulse, None)
}

pub fn evaluate_rules_at(
    rules: &LedRules,
    ctx: &LedContext,
    pulse: Option<PulseKind>,
    now_local_min: Option<u16>,
) -> [AppliedLed; 3] {
    let mut out: [Option<AppliedLed>; 3] = [None, None, None];

    let apply_slots = |out: &mut [Option<AppliedLed>; 3],
                       work: LedSlotConfig,
                       lowpwr: LedSlotConfig,
                       chg: LedSlotConfig| {
        if out[0].is_none() {
            out[0] = AppliedLed::from_slot(work, true);
        }
        if out[1].is_none() {
            out[1] = AppliedLed::from_slot(lowpwr, true);
        }
        if out[2].is_none() {
            out[2] = AppliedLed::from_slot(chg, false);
        }
    };

    let apply_rule = |out: &mut [Option<AppliedLed>; 3], rule: &SceneRule| {
        if !rule.enabled {
            return;
        }
        apply_slots(out, rule.work, rule.lowpwr, rule.chg);
    };

    let is_plugged = ctx.charging || ctx.charge_full;
    let suppress_low = rules.suppress_low_battery_while_charging && is_plugged;
    let suppress_chg = rules.suppress_orange_in_game && ctx.in_game && !ctx.sleeping;

    let order: Vec<&str> = if rules.scene_order.is_empty() {
        BUILTIN_SCENE_KEYS.to_vec()
    } else {
        rules.scene_order.iter().map(|s| s.as_str()).collect()
    };

    for key in order {
        match key {
            "achievement" => {
                if pulse == Some(PulseKind::Achievement) {
                    apply_rule(&mut out, &rules.achievement);
                }
            }
            "save_state" => {
                if pulse == Some(PulseKind::SaveState) {
                    apply_rule(&mut out, &rules.save_state);
                }
            }
            "sleep" => {
                if ctx.sleeping {
                    apply_rule(&mut out, &rules.sleep);
                }
            }
            "low_bat_3" => {
                if !suppress_low {
                    if let Some(pct) = ctx.battery_percent {
                        if pct <= rules.low_bat_3_pct {
                            apply_rule(&mut out, &rules.low_bat_3);
                        }
                    }
                }
            }
            "low_bat_2" => {
                if !suppress_low {
                    if let Some(pct) = ctx.battery_percent {
                        if pct <= rules.low_bat_2_pct && pct > rules.low_bat_3_pct {
                            apply_rule(&mut out, &rules.low_bat_2);
                        }
                    }
                }
            }
            "low_bat_1" => {
                if !suppress_low {
                    if let Some(pct) = ctx.battery_percent {
                        if pct <= rules.low_bat_1_pct && pct > rules.low_bat_2_pct {
                            apply_rule(&mut out, &rules.low_bat_1);
                        }
                    }
                }
            }
            "charge_full" => {
                if ctx.charge_full {
                    if suppress_chg {
                        if rules.charge_full.enabled {
                            apply_slots(
                                &mut out,
                                rules.charge_full.work,
                                rules.charge_full.lowpwr,
                                LedSlotConfig::simple(LedAction::Off),
                            );
                        }
                    } else {
                        apply_rule(&mut out, &rules.charge_full);
                    }
                }
            }
            "charging" => {
                if ctx.charging && !ctx.charge_full {
                    if suppress_chg {
                        if rules.charging.enabled {
                            apply_slots(
                                &mut out,
                                rules.charging.work,
                                rules.charging.lowpwr,
                                LedSlotConfig::simple(LedAction::Off),
                            );
                        }
                    } else {
                        apply_rule(&mut out, &rules.charging);
                    }
                }
            }
            "link_active" => {
                if ctx.link_active {
                    apply_rule(&mut out, &rules.link_active);
                }
            }
            "syncing" => {
                if ctx.syncing {
                    apply_rule(&mut out, &rules.syncing);
                }
            }
            "web_active" => {
                if ctx.web_active {
                    apply_rule(&mut out, &rules.web_active);
                }
            }
            "quick_menu" => {
                if ctx.quick_menu {
                    apply_rule(&mut out, &rules.quick_menu);
                }
            }
            "in_game" => {
                if ctx.in_game {
                    apply_rule(&mut out, &rules.in_game);
                }
            }
            "shelf" => {
                if !ctx.in_game {
                    apply_rule(&mut out, &rules.shelf);
                }
            }
            other => {
                if let Some(custom) = rules.custom_scenes.iter().find(|c| c.id == other) {
                    if custom.matches(ctx, now_local_min) {
                        apply_slots(&mut out, custom.work, custom.lowpwr, custom.chg);
                    }
                }
            }
        }
    }

    if suppress_chg && out[2].is_none() {
        out[2] = Some(AppliedLed {
            action: LedAction::Off,
            period_ms: None,
        });
    }

    [
        out[0].unwrap_or_else(AppliedLed::auto),
        out[1].unwrap_or_else(AppliedLed::auto),
        out[2].unwrap_or_else(AppliedLed::auto),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_defaults_shelf_and_game() {
        let rules = LedRules::daily_default();
        let shelf = evaluate_rules(
            &rules,
            &LedContext {
                in_game: false,
                battery_percent: Some(80),
                ..Default::default()
            },
            None,
        );
        assert_eq!(shelf[0].action, LedAction::On);
        assert_eq!(shelf[1].action, LedAction::Off);
        assert_eq!(shelf[2].action, LedAction::Auto);

        let game = evaluate_rules(
            &rules,
            &LedContext {
                in_game: true,
                battery_percent: Some(80),
                ..Default::default()
            },
            None,
        );
        assert_eq!(game[0].action, LedAction::Off);
        assert_eq!(game[1].action, LedAction::Off);
    }

    #[test]
    fn low_battery_tiers_and_charging_suppression() {
        let rules = LedRules::daily_default();

        let bat20 = evaluate_rules(
            &rules,
            &LedContext {
                in_game: true,
                battery_percent: Some(20),
                ..Default::default()
            },
            None,
        );
        assert_eq!(bat20[0].action, LedAction::Off);
        assert_eq!(bat20[1].action, LedAction::Breathe);
        assert_eq!(bat20[1].period_ms, Some(3000));

        let bat10 = evaluate_rules(
            &rules,
            &LedContext {
                in_game: true,
                battery_percent: Some(10),
                ..Default::default()
            },
            None,
        );
        assert_eq!(bat10[1].action, LedAction::Breathe);
        assert_eq!(bat10[1].period_ms, Some(1000));

        let bat5 = evaluate_rules(
            &rules,
            &LedContext {
                in_game: true,
                battery_percent: Some(5),
                ..Default::default()
            },
            None,
        );
        assert_eq!(bat5[1].action, LedAction::BlinkFast);
        assert_eq!(bat5[1].period_ms, Some(250));

        // Charging suppresses low-battery red while enabling orange breathe
        let charging_low = evaluate_rules(
            &rules,
            &LedContext {
                in_game: true,
                battery_percent: Some(8),
                charging: true,
                ..Default::default()
            },
            None,
        );
        assert_eq!(charging_low[0].action, LedAction::Off);
        assert_eq!(charging_low[1].action, LedAction::Off);
        assert_eq!(charging_low[2].action, LedAction::Breathe);
    }

    #[test]
    fn config_sanitize_keeps_valid_bounds() {
        let mut cfg = LedConfig::default();
        cfg.active_profile_id = "missing".into();
        cfg.profiles[0].rules.low_bat_1_pct = 15;
        cfg.profiles[0].rules.low_bat_2_pct = 25;
        cfg.profiles[0].rules.low_bat_1.lowpwr = LedSlotConfig::timed(LedAction::Breathe, 50);
        cfg.sanitize();
        assert_eq!(cfg.active_profile_id, "daily");
        assert_eq!(cfg.profiles[0].rules.low_bat_2_pct, 15);
        assert_eq!(
            cfg.profiles[0].rules.low_bat_1.lowpwr.period_ms,
            Some(MIN_BREATHE_MS)
        );
    }

    #[test]
    fn default_config_starts_disabled() {
        let cfg = LedConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.rule_view_mode, LedRuleViewMode::ByLed);
    }

    #[test]
    fn stock_baseos_sees_default_led_and_keeps_the_custom_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut custom = LedConfig::default();
        custom.enabled = true;
        custom.schedule_enabled = true;
        custom.active_profile_id = "night".to_string();
        custom.profiles[0].name = "我的场景".to_string();
        let saved = write_config(dir.path(), &custom).unwrap();
        let path = dir.path().join(FILE_REL);
        let persisted = std::fs::read(&path).unwrap();

        assert_eq!(
            effective_config_with_availability(dir.path(), false),
            LedConfig::default(),
            "stock BaseOS must see LED takeover disabled with the factory profiles"
        );
        assert_eq!(std::fs::read(&path).unwrap(), persisted, "led.json was modified");
        assert_eq!(read_config(dir.path()), saved);
        assert_eq!(
            effective_config_with_availability(dir.path(), true),
            saved,
            "returning to modified BaseOS must restore the custom LED setup"
        );
    }

    #[test]
    fn custom_priority_order_and_custom_scene() {
        let mut rules = LedRules::daily_default();
        // Move in_game above charging and set orange Off in_game
        rules.in_game.chg = LedSlotConfig::simple(LedAction::Off);
        rules.scene_order.retain(|k| k != "in_game");
        rules.scene_order.insert(0, "in_game".to_string());

        let ctx = LedContext {
            in_game: true,
            charging: true,
            battery_percent: Some(50),
            ..Default::default()
        };
        let res = evaluate_rules_at(&rules, &ctx, None, Some(23 * 60 + 30));
        assert_eq!(res[2].action, LedAction::Off);

        // Add custom overnight scene at top priority
        rules.custom_scenes.push(CustomSceneRule {
            id: "custom_night_game".to_string(),
            name: "深夜游戏充电".to_string(),
            enabled: true,
            state: CustomStateCond::InGame,
            power: CustomPowerCond::Charging,
            bat_min: None,
            bat_max: Some(60),
            time_start_min: Some(23 * 60),
            time_end_min: Some(7 * 60),
            work: LedSlotConfig::simple(LedAction::Off),
            lowpwr: LedSlotConfig::simple(LedAction::On),
            chg: LedSlotConfig::simple(LedAction::BlinkSlow),
        });
        rules.scene_order.insert(0, "custom_night_game".to_string());
        rules.sanitize();

        let res_night = evaluate_rules_at(&rules, &ctx, None, Some(23 * 60 + 30));
        assert_eq!(res_night[1].action, LedAction::On);
        assert_eq!(res_night[2].action, LedAction::BlinkSlow);

        // Outside time window (12:00), custom scene should not match
        let res_noon = evaluate_rules_at(&rules, &ctx, None, Some(12 * 60));
        assert_eq!(res_noon[1].action, LedAction::Off);
        assert_eq!(res_noon[2].action, LedAction::Off);
    }

    #[test]
    fn bgm_rhythm_led_colors_and_low_battery_yield() {
        let mut ctrl = LedController::new(None);
        ctrl.config.enabled = true;
        ctrl.config.profiles[0].rules.bgm_rhythm_led = BgmRhythmLedMode::Green;

        let shelf_bgm = LedContext {
            in_game: false,
            battery_percent: Some(80),
            bgm_active: true,
            ..Default::default()
        };
        let green = ctrl.evaluate(&shelf_bgm);
        assert_eq!(green[0].action, LedAction::Breathe);
        assert_eq!(green[1].action, LedAction::Off);

        ctrl.config.profiles[0].rules.bgm_rhythm_led = BgmRhythmLedMode::Red;
        let red = ctrl.evaluate(&shelf_bgm);
        assert_eq!(red[0].action, LedAction::Off);
        assert_eq!(red[1].action, LedAction::Breathe);

        ctrl.config.profiles[0].rules.bgm_rhythm_led = BgmRhythmLedMode::Alternate;
        let alt = ctrl.evaluate(&shelf_bgm);
        assert_eq!(alt[0].action, LedAction::Breathe);
        assert_eq!(alt[1].action, LedAction::Breathe);

        // Low battery warning must take precedence over BGM rhythm LED.
        let low_bat_bgm = LedContext {
            in_game: false,
            battery_percent: Some(10),
            bgm_active: true,
            ..Default::default()
        };
        let low = ctrl.evaluate(&low_bat_bgm);
        assert_eq!(low[1].action, LedAction::Breathe);
        assert_eq!(low[1].period_ms, Some(1000));
        assert_eq!(low[0].action, LedAction::On);

        // Parse real RG34XX baseos-led status output
        let work = parse_baseos_led_status_pin(
            "led=work bank=8 pin=12 cfg=0x1 dat=1 pull=0 daemon=none",
        )
        .unwrap();
        assert_eq!(work.phys_base, 0x0300_B000);
        assert_eq!(work.cfg_offset, 0x124);
        assert_eq!(work.shift, 16);
        let lowpwr = parse_baseos_led_status_pin(
            "led=lowpwr bank=8 pin=11 cfg=0x7 dat=1 pull=0 daemon=none",
        )
        .unwrap();
        assert_eq!(lowpwr.phys_base, 0x0300_B000);
        assert_eq!(lowpwr.cfg_offset, 0x124);
        assert_eq!(lowpwr.shift, 12);
    }

    #[test]
    fn sysfs_leds_are_discovered_and_driven_without_baseos_tool() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["work-green", "lowpwr-red", "chg-orange", "unrelated"] {
            let node = dir.path().join(name);
            std::fs::create_dir_all(&node).unwrap();
            std::fs::write(node.join("brightness"), "0\n").unwrap();
            std::fs::write(node.join("max_brightness"), "255\n").unwrap();
        }
        let leds = discover_sysfs_leds(dir.path());
        assert_eq!(
            leds.work.as_deref(),
            Some(dir.path().join("work-green").as_path())
        );
        assert_eq!(
            leds.lowpwr.as_deref(),
            Some(dir.path().join("lowpwr-red").as_path())
        );
        assert_eq!(
            leds.chg.as_deref(),
            Some(dir.path().join("chg-orange").as_path())
        );
        assert!(leds.any());
        let on = AppliedLed {
            action: LedAction::On,
            period_ms: None,
        };
        let off = AppliedLed {
            action: LedAction::Off,
            period_ms: None,
        };
        assert!(leds.set("work", on));
        assert_eq!(
            std::fs::read_to_string(leds.work.as_ref().unwrap().join("brightness")).unwrap(),
            "255\n"
        );
        assert!(leds.set("lowpwr", off));
        assert_eq!(
            std::fs::read_to_string(leds.lowpwr.as_ref().unwrap().join("brightness")).unwrap(),
            "0\n"
        );
        assert!(!leds.set(
            "chg",
            AppliedLed {
                action: LedAction::Keep,
                period_ms: None,
            },
        ));
        assert_eq!(
            std::fs::read_to_string(leds.chg.as_ref().unwrap().join("brightness")).unwrap(),
            "0\n"
        );
        // Auto: the green work LED is on, the red/charge LEDs stay off.
        assert!(leds.set("chg", AppliedLed::auto()));
        assert_eq!(
            std::fs::read_to_string(leds.chg.as_ref().unwrap().join("brightness")).unwrap(),
            "0\n"
        );
        // Breathe falls back to steady on for a sysfs node.
        assert!(leds.set(
            "lowpwr",
            AppliedLed {
                action: LedAction::Breathe,
                period_ms: Some(1000),
            }
        ));
        assert_eq!(
            std::fs::read_to_string(leds.lowpwr.as_ref().unwrap().join("brightness")).unwrap(),
            "255\n"
        );
    }

    #[test]
    fn missing_leds_dir_is_not_available() {
        let empty = discover_sysfs_leds(Path::new("/nonexistent/sys/class/leds"));
        assert!(!empty.any());
        assert!(!empty.set("work", AppliedLed::auto()));
    }

    #[test]
    fn sysfs_patterns_drive_blink_breathe_and_bgm_brightness() {
        let on = AppliedLed {
            action: LedAction::On,
            period_ms: None,
        };
        assert_eq!(sysfs_pattern_brightness(on, "work", 0, 255), 255);
        let off = AppliedLed {
            action: LedAction::Off,
            period_ms: None,
        };
        assert_eq!(sysfs_pattern_brightness(off, "work", 500, 255), 0);
        let blink = AppliedLed {
            action: LedAction::BlinkSlow,
            period_ms: Some(1000),
        };
        assert_eq!(sysfs_pattern_brightness(blink, "lowpwr", 100, 255), 255);
        assert_eq!(sysfs_pattern_brightness(blink, "lowpwr", 700, 255), 0);
        let fast = AppliedLed {
            action: LedAction::BlinkFast,
            period_ms: None,
        };
        assert_eq!(sysfs_pattern_brightness(fast, "lowpwr", 0, 255), 255);
        assert_eq!(sysfs_pattern_brightness(fast, "lowpwr", 130, 255), 0);
        let breathe = AppliedLed {
            action: LedAction::Breathe,
            period_ms: Some(2000),
        };
        assert_eq!(sysfs_pattern_brightness(breathe, "lowpwr", 0, 255), 0);
        assert_eq!(sysfs_pattern_brightness(breathe, "lowpwr", 500, 255), 128);
        assert_eq!(sysfs_pattern_brightness(breathe, "lowpwr", 1000, 255), 255);
        assert_eq!(sysfs_pattern_brightness(breathe, "lowpwr", 1500, 255), 128);
        // Auto: the work LED is on, the other targets are off.
        assert_eq!(sysfs_pattern_brightness(AppliedLed::auto(), "work", 0, 255), 255);
        assert_eq!(sysfs_pattern_brightness(AppliedLed::auto(), "chg", 0, 255), 0);
        // BGM envelope uses the gamma curve and clamps to max.
        assert_eq!(sysfs_bgm_brightness(0.0, 255), 0);
        assert_eq!(sysfs_bgm_brightness(1.0, 255), 255);
        let mid = sysfs_bgm_brightness(0.5, 255);
        assert!(mid > 0 && mid < 128, "gamma curve should dim the midpoint: {mid}");
        assert_eq!(sysfs_bgm_brightness(1.0, 0), 0);
    }

    #[test]
    fn discover_sysfs_leds_skips_mmc_and_matches_amber_and_status() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["mmc0::", "phy0led", "amber:charging", "red:lowpwr", "status"] {
            let node = dir.path().join(name);
            std::fs::create_dir_all(&node).unwrap();
            std::fs::write(node.join("brightness"), "0\n").unwrap();
        }
        let leds = discover_sysfs_leds(dir.path());
        assert_eq!(leds.work.as_deref(), Some(dir.path().join("status").as_path()));
        assert_eq!(leds.lowpwr.as_deref(), Some(dir.path().join("red:lowpwr").as_path()));
        assert_eq!(leds.chg.as_deref(), Some(dir.path().join("amber:charging").as_path()));
    }

    #[test]
    fn discover_sysfs_leds_maps_rg34xx_green_power_and_green_status() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["green:power", "green:status", "rtw88-mmc2:0001:1"] {
            let node = dir.path().join(name);
            std::fs::create_dir_all(&node).unwrap();
            std::fs::write(node.join("brightness"), "0\n").unwrap();
        }
        let leds = discover_sysfs_leds(dir.path());
        assert_eq!(leds.work.as_deref(), Some(dir.path().join("green:power").as_path()));
        assert_eq!(leds.lowpwr.as_deref(), Some(dir.path().join("green:status").as_path()));
        assert_eq!(leds.chg, None);
    }

    #[test]
    fn sysfs_pwm_saves_and_restores_kernel_trigger() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("green:work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("brightness"), "1\n").unwrap();
        std::fs::write(work.join("max_brightness"), "1\n").unwrap();
        std::fs::write(work.join("trigger"), "none [heartbeat] default-on\n").unwrap();

        assert_eq!(read_active_trigger(&work).as_deref(), Some("heartbeat"));

        let mut pwm = SysfsPwm::from_leds(discover_sysfs_leds(dir.path()));
        pwm.set(
            "work",
            AppliedLed {
                action: LedAction::Off,
                period_ms: None,
            },
        );
        assert_eq!(std::fs::read_to_string(work.join("trigger")).unwrap(), "none\n");
        assert_eq!(std::fs::read_to_string(work.join("brightness")).unwrap(), "0\n");

        pwm.set("work", AppliedLed::auto());
        assert_eq!(
            std::fs::read_to_string(work.join("trigger")).unwrap(),
            "heartbeat\n"
        );
    }

}
