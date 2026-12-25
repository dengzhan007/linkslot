//! Platform-switch sound effects: built-in procedural synthesis (mechanical rail
//! click + per-platform retro hardware signatures), custom user profiles with
//! mix-and-match or uploaded WAV/OGG/MP3 clips, and JSON config persistence.

use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::fs;
#[cfg(feature = "media-inprocess")]
use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
#[cfg(feature = "media-inprocess")]
use symphonia::core::audio::SampleBuffer;
#[cfg(feature = "media-inprocess")]
use symphonia::core::codecs::DecoderOptions;
#[cfg(feature = "media-inprocess")]
use symphonia::core::errors::Error as SymphoniaError;
#[cfg(feature = "media-inprocess")]
use symphonia::core::formats::FormatOptions;
#[cfg(feature = "media-inprocess")]
use symphonia::core::io::MediaSourceStream;
#[cfg(feature = "media-inprocess")]
use symphonia::core::meta::MetadataOptions;
#[cfg(feature = "media-inprocess")]
use symphonia::core::probe::Hint;

pub const SWITCH_SFX_HZ: u32 = 48_000;
pub const MAX_UPLOAD_BYTES: usize = 1024 * 1024; // 1 MiB
#[cfg(feature = "media-inprocess")]
const MAX_CLIP_SECS: f32 = 2.0;
const CONFIG_REL: &str = "linkSlot/Config/switch_sfx.json";
const CUSTOM_DIR_REL: &str = "linkSlot/Config/switch_sfx";

pub const PROFILE_MECHANICAL: &str = "mechanical";
pub const PROFILE_PLATFORM: &str = "platform";

/// Cartridge-switch sounds selectable on the handheld, in cycle order.
///
/// One shared sound is used for every platform when the shelf selection moves
/// to another cartridge; `off` silences it.  `(key, 中文名, English name)`.
pub const CART_SFX_CHOICES: &[(&str, &str, &str)] = &[
    ("cart_tick", "轻咔", "Light Tick"),
    ("cart_slide", "轻扫", "Soft Slide"),
    ("cart_blip", "复古轻点", "Retro Blip"),
    ("off", "关闭", "Off"),
];
pub const CART_SFX_DEFAULT: &str = "cart_tick";

/// Ordered list of switchable shelf targets shown in the Web UI.
pub const TARGET_KEYS: &[(&str, &str)] = &[
    ("default", "通用兜底"),
    ("gba", "GBA"),
    ("gb", "GB"),
    ("gbc", "GBC"),
    ("fc", "FC / NES"),
    ("sfc", "SFC / SNES"),
    ("md", "MD / Genesis"),
    ("arcade", "街机 Arcade"),
    ("neogeo", "Neo Geo"),
    ("recents", "最近游玩"),
    ("favorites", "收藏"),
];

/// Built-in sound specs selectable in custom schemes.
pub const BUILTIN_SOUNDS: &[(&str, &str)] = &[
    ("builtin:mechanical", "实体卡槽双段咔哒（方案1）"),
    ("builtin:gba", "GBA · 32位晶莹竖琴流光"),
    ("builtin:gb", "GB · DMG 经典方波叮咚"),
    ("builtin:gbc", "GBC · 灵动滑音气泡闪音"),
    ("builtin:fc", "FC · 8位2A03极速四连跳音"),
    ("builtin:sfc", "SFC · SPC700 温暖弦乐柔铺"),
    ("builtin:md", "MD · YM2612 金属FM Slap重音"),
    ("builtin:arcade", "街机 · 微动开关+金属投币声"),
    ("builtin:neogeo", "Neo Geo · 鼓点重击+铜管和弦"),
    ("builtin:recents", "最近游玩 · 轻质翻卡双点"),
    ("builtin:favorites", "收藏 · 八音盒清脆星铃"),
    ("builtin:cart_tick", "卡带切换 · 轻咔（卡带触点 50 ms）"),
    ("builtin:cart_slide", "卡带切换 · 轻扫（滑入下一槽 102 ms）"),
    ("builtin:cart_blip", "卡带切换 · 复古轻点（C6→G6 70 ms）"),
    ("none", "静音（关闭此项音效）"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchSfxKind {
    Mechanical,
    PlatformSignature,
    Custom,
}

impl Default for SwitchSfxKind {
    fn default() -> Self {
        Self::Custom
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitchSfxProfile {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub kind: SwitchSfxKind,
    pub description: String,
    pub sounds: BTreeMap<String, String>,
}

impl Default for SwitchSfxProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            builtin: false,
            kind: SwitchSfxKind::Custom,
            description: String::new(),
            sounds: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitchSfxConfig {
    pub enabled: bool,
    pub active_profile_id: String,
    pub volume: u8,
    pub profiles: Vec<SwitchSfxProfile>,
    /// Sound played when the shelf moves to another cartridge on the same
    /// rack.  Independent of `enabled`/`active_profile_id` (which belong to
    /// the platform-switch scheme); it shares `volume` with those effects.
    pub cart_sfx: String,
}

impl Default for SwitchSfxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            active_profile_id: PROFILE_PLATFORM.to_string(),
            volume: 75,
            profiles: builtin_profiles(),
            cart_sfx: CART_SFX_DEFAULT.to_string(),
        }
    }
}

pub fn builtin_profiles() -> Vec<SwitchSfxProfile> {
    let mut mech_sounds = BTreeMap::new();
    mech_sounds.insert("default".to_string(), "builtin:mechanical".to_string());

    let mut plat_sounds = BTreeMap::new();
    plat_sounds.insert("default".to_string(), "builtin:mechanical".to_string());
    for &(key, _) in TARGET_KEYS {
        if key != "default" {
            plat_sounds.insert(key.to_string(), format!("builtin:{key}"));
        }
    }

    vec![
        SwitchSfxProfile {
            id: PROFILE_MECHANICAL.to_string(),
            name: "方案 1 · 展柜滑轨机械声".to_string(),
            builtin: true,
            kind: SwitchSfxKind::Mechanical,
            description: "60–90 ms 阻尼木质滑轨轻咔哒，与插拔卡音效风格统一，快切耐听不吵耳。".to_string(),
            sounds: mech_sounds,
        },
        SwitchSfxProfile {
            id: PROFILE_PLATFORM.to_string(),
            name: "方案 2 · 机种特征复古音".to_string(),
            builtin: true,
            kind: SwitchSfxKind::PlatformSignature,
            description: "按各主机真实音源芯片特征定制（FC 2A03 脉冲 / GB 经典方波 / GBA 晶莹泛音 / SFC 高斯竖琴 / MD FM 拨弦 / 街机投币等）。".to_string(),
            sounds: plat_sounds,
        },
    ]
}

pub fn config_path(root: &Path) -> PathBuf {
    root.join(CONFIG_REL)
}

pub fn custom_dir(root: &Path) -> PathBuf {
    root.join(CUSTOM_DIR_REL)
}

pub fn sanitize_config(mut cfg: SwitchSfxConfig) -> SwitchSfxConfig {
    cfg.volume = cfg.volume.clamp(1, 100);
    cfg.cart_sfx = sanitize_cart_sfx(&cfg.cart_sfx);

    // Ensure the two built-in profiles always exist with canonical definitions.
    let builtins = builtin_profiles();
    let mut cleaned: Vec<SwitchSfxProfile> = Vec::new();
    for b in builtins {
        cleaned.push(b);
    }

    for mut p in cfg.profiles {
        if p.id == PROFILE_MECHANICAL || p.id == PROFILE_PLATFORM || p.builtin {
            continue;
        }
        let id = sanitize_id(&p.id);
        if id.is_empty() || cleaned.iter().any(|x| x.id == id) {
            continue;
        }
        p.id = id;
        p.builtin = false;
        p.kind = SwitchSfxKind::Custom;
        p.name = p.name.trim().to_string();
        if p.name.is_empty() {
            p.name = p.id.clone();
        }
        p.description = p.description.trim().to_string();
        // Sanitize sound map keys and values.
        let mut sounds = BTreeMap::new();
        for (k, v) in p.sounds {
            let key = k.trim().to_ascii_lowercase();
            if !TARGET_KEYS.iter().any(|(tk, _)| *tk == key) {
                continue;
            }
            let val = v.trim().to_string();
            if is_valid_spec(&val) {
                sounds.insert(key, val);
            }
        }
        if !sounds.contains_key("default") {
            sounds.insert("default".to_string(), "builtin:mechanical".to_string());
        }
        p.sounds = sounds;
        cleaned.push(p);
    }

    if !cleaned.iter().any(|p| p.id == cfg.active_profile_id) {
        cfg.active_profile_id = PROFILE_PLATFORM.to_string();
    }
    cfg.profiles = cleaned;
    cfg
}

fn sanitize_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out.truncate(40);
    out
}

/// Canonical cartridge-switch key; unknown values fall back to the default.
pub fn sanitize_cart_sfx(raw: &str) -> String {
    let key = raw.trim().to_ascii_lowercase();
    if CART_SFX_CHOICES.iter().any(|(k, _, _)| *k == key) {
        key
    } else {
        CART_SFX_DEFAULT.to_string()
    }
}

/// Built-in render spec for a cartridge-switch key (`None` = off / unknown).
pub fn cart_sfx_spec(key: &str) -> Option<&'static str> {
    match key.trim().to_ascii_lowercase().as_str() {
        "cart_tick" => Some("builtin:cart_tick"),
        "cart_slide" => Some("builtin:cart_slide"),
        "cart_blip" => Some("builtin:cart_blip"),
        _ => None,
    }
}

/// Short label for the handheld QuickMenu value column (`轻咔` / `关闭` …).
pub fn cart_switch_display_name(root: Option<&Path>, is_en: bool) -> String {
    let cfg = root.map(read_config).unwrap_or_default();
    let key = sanitize_cart_sfx(&cfg.cart_sfx);
    CART_SFX_CHOICES
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, zh, en)| if is_en { *en } else { *zh })
        .unwrap_or(if is_en { "Light Tick" } else { "轻咔" })
        .to_string()
}

pub fn is_valid_spec(spec: &str) -> bool {
    if spec == "none" {
        return true;
    }
    if let Some(name) = spec.strip_prefix("builtin:") {
        return matches!(
            name,
            "mechanical"
                | "gba"
                | "gb"
                | "gbc"
                | "fc"
                | "sfc"
                | "md"
                | "arcade"
                | "neogeo"
                | "recents"
                | "favorites"
                | "cart_tick"
                | "cart_slide"
                | "cart_blip"
        );
    }
    if let Some(fname) = spec.strip_prefix("file:") {
        return is_safe_filename(fname);
    }
    false
}

pub fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.starts_with('.')
}

pub fn read_config(root: &Path) -> SwitchSfxConfig {
    let path = config_path(root);
    let Ok(text) = fs::read_to_string(&path) else {
        return SwitchSfxConfig::default();
    };
    let parsed: SwitchSfxConfig = match serde_json::from_str(&text) {
        Ok(c) => c,
        Err(_) => return SwitchSfxConfig::default(),
    };
    sanitize_config(parsed)
}

pub fn write_config(root: &Path, cfg: &SwitchSfxConfig) -> Result<SwitchSfxConfig, String> {
    let clean = sanitize_config(cfg.clone());
    let path = config_path(root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    let body = serde_json::to_string_pretty(&clean).map_err(|e| format!("序列化失败：{e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body).map_err(|e| format!("写入临时文件失败：{e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("保存配置失败：{e}"))?;
    Ok(clean)
}

/// Short display label for the handheld QuickMenu row (`关闭` / profile name).
pub fn active_display_name(root: Option<&Path>, is_en: bool) -> String {
    let cfg = root.map(read_config).unwrap_or_default();
    if !cfg.enabled {
        return if is_en { "Off".to_string() } else { "关闭".to_string() };
    }
    if let Some(p) = cfg.profiles.iter().find(|p| p.id == cfg.active_profile_id) {
        return match p.id.as_str() {
            PROFILE_MECHANICAL => {
                if is_en { "Mechanical".to_string() } else { "机械滑轨".to_string() }
            }
            PROFILE_PLATFORM => {
                if is_en { "Retro Console".to_string() } else { "机种复古".to_string() }
            }
            _ => p.name.clone(),
        };
    }
    if is_en { "Retro Console".to_string() } else { "机种复古".to_string() }
}

/// Cycles between Off (`enabled = false`) and every available profile in order,
/// persisting the updated `switch_sfx.json` immediately.
pub fn cycle_profile(root: &Path, right: bool) -> Result<SwitchSfxConfig, String> {
    let mut cfg = read_config(root);
    // Slots: 0 = Off, 1..=profiles.len() = profiles[idx - 1]
    let total = 1 + cfg.profiles.len();
    let cur = if !cfg.enabled {
        0
    } else {
        cfg.profiles
            .iter()
            .position(|p| p.id == cfg.active_profile_id)
            .map(|i| i + 1)
            .unwrap_or(1)
    };
    let next = if right {
        (cur + 1) % total
    } else {
        (cur + total - 1) % total
    };
    if next == 0 {
        cfg.enabled = false;
    } else {
        cfg.enabled = true;
        cfg.active_profile_id = cfg.profiles[next - 1].id.clone();
    }
    write_config(root, &cfg)
}

/// Cycles the shared cartridge-switch sound on the handheld
/// (`轻咔 → 轻扫 → 复古轻点 → 关闭 → 轻咔`) and persists `switch_sfx.json`.
/// Neither the platform-switch master switch nor its active profile changes.
pub fn cycle_cart_sfx(root: &Path, right: bool) -> Result<SwitchSfxConfig, String> {
    let mut cfg = read_config(root);
    let key = sanitize_cart_sfx(&cfg.cart_sfx);
    let cur = CART_SFX_CHOICES
        .iter()
        .position(|(k, _, _)| *k == key)
        .unwrap_or(0);
    let total = CART_SFX_CHOICES.len();
    let next = if right {
        (cur + 1) % total
    } else {
        (cur + total - 1) % total
    };
    cfg.cart_sfx = CART_SFX_CHOICES[next].0.to_string();
    write_config(root, &cfg)
}

pub fn list_custom_files(root: &Path) -> Vec<String> {
    let dir = custom_dir(root);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| is_safe_filename(n))
        .collect();
    files.sort();
    files
}

/// Validates and stores an uploaded custom audio file (WAV/OGG/MP3).
pub fn save_custom_file(
    root: &Path,
    original_name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("音频文件为空".to_string());
    }
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err("音频文件超过 1 MB 上限，请使用短提示音".to_string());
    }

    let ext = Path::new(original_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "wav" | "ogg" | "mp3"))
        .unwrap_or_else(|| "wav".to_string());

    // Validate decodability before saving to disk.
    let decoded = decode_custom_audio(bytes, Some(&ext))?;
    if decoded.is_empty() {
        return Err("音频文件未能解码出有效采样".to_string());
    }

    let stem_raw = Path::new(original_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("custom");
    let mut safe_stem = String::new();
    for ch in stem_raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            safe_stem.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() {
            safe_stem.push('_');
        }
    }
    if safe_stem.is_empty() {
        safe_stem = "custom".to_string();
    }
    safe_stem.truncate(48);

    let dir = custom_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建音效目录失败：{e}"))?;

    let mut final_name = format!("{safe_stem}.{ext}");
    let mut idx = 2u32;
    while dir.join(&final_name).exists() && idx < 1000 {
        final_name = format!("{safe_stem}_{idx}.{ext}");
        idx += 1;
    }

    let target = dir.join(&final_name);
    let tmp = dir.join(format!(".{final_name}.tmp"));
    fs::write(&tmp, bytes).map_err(|e| format!("写入音频失败：{e}"))?;
    fs::rename(&tmp, &target).map_err(|e| format!("保存音频失败：{e}"))?;
    Ok(final_name)
}

/// Resolves the sound spec for `(profile_id, target)` from config.
pub fn resolve_spec(cfg: &SwitchSfxConfig, profile_id: Option<&str>, target: &str) -> String {
    let pid = profile_id.unwrap_or(&cfg.active_profile_id);
    let Some(profile) = cfg.profiles.iter().find(|p| p.id == pid) else {
        return "builtin:mechanical".to_string();
    };
    let key = target.trim().to_ascii_lowercase();
    if let Some(spec) = profile.sounds.get(&key) {
        return spec.clone();
    }
    if let Some(spec) = profile.sounds.get("default") {
        return spec.clone();
    }
    match profile.kind {
        SwitchSfxKind::Mechanical => "builtin:mechanical".to_string(),
        SwitchSfxKind::PlatformSignature => {
            let candidate = format!("builtin:{key}");
            if is_valid_spec(&candidate) {
                candidate
            } else {
                "builtin:mechanical".to_string()
            }
        }
        SwitchSfxKind::Custom => "builtin:mechanical".to_string(),
    }
}

/// Renders a sound spec into 48 kHz mono `i16` PCM samples.
pub fn render_spec_mono_48k(root: Option<&Path>, spec: &str) -> Vec<i16> {
    if spec == "none" {
        return Vec::new();
    }
    if let Some(name) = spec.strip_prefix("builtin:") {
        return synthesize_builtin(name);
    }
    if let Some(fname) = spec.strip_prefix("file:") {
        if is_safe_filename(fname) {
            if let Some(root) = root {
                let path = custom_dir(root).join(fname);
                if let Ok(bytes) = fs::read(&path) {
                    let ext = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase());
                    if let Ok(pcm) = decode_custom_audio(&bytes, ext.as_deref()) {
                        return pcm;
                    }
                }
            }
        }
        // Fallback if custom file was deleted.
        return synthesize_builtin("mechanical");
    }
    synthesize_builtin("mechanical")
}

/// Renders a sound spec into interleaved stereo `i16` at `sample_rate`, scaled
/// by `gain` (`0.0..=1.0`).
pub fn render_spec_stereo(
    root: Option<&Path>,
    spec: &str,
    sample_rate: u32,
    gain: f32,
) -> Vec<i16> {
    let mono = render_spec_mono_48k(root, spec);
    if mono.is_empty() || sample_rate == 0 || gain <= 0.0 {
        return Vec::new();
    }
    let gain = gain.clamp(0.0, 1.0);
    if sample_rate == SWITCH_SFX_HZ {
        let mut out = Vec::with_capacity(mono.len() * 2);
        for s in mono {
            let v = (s as f32 * gain).clamp(-32768.0, 32767.0) as i16;
            out.push(v);
            out.push(v);
        }
        return out;
    }
    let ratio = sample_rate as f32 / SWITCH_SFX_HZ as f32;
    let n = ((mono.len() as f32 * ratio).round() as usize).max(1);
    let mut out = Vec::with_capacity(n * 2);
    let last = mono.len() - 1;
    for i in 0..n {
        let pos = i as f32 / ratio;
        let a = (pos as usize).min(last);
        let b = (a + 1).min(last);
        let frac = pos - a as f32;
        let interp = mono[a] as f32 * (1.0 - frac) + mono[b] as f32 * frac;
        let v = (interp * gain).clamp(-32768.0, 32767.0) as i16;
        out.push(v);
        out.push(v);
    }
    out
}

/// Encodes 48 kHz mono `i16` samples into a standard RIFF WAV byte buffer for
/// browser auditioning.
pub fn encode_wav_mono_48k(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SWITCH_SFX_HZ.to_le_bytes());
    wav.extend_from_slice(&(SWITCH_SFX_HZ * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

/// Decodes an uploaded WAV/OGG/MP3 clip into 48 kHz mono `i16` (capped at 2s).
#[cfg(feature = "media-inprocess")]
pub fn decode_custom_audio(bytes: &[u8], hint_ext: Option<&str>) -> Result<Vec<i16>, String> {
    let cursor = Cursor::new(bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = hint_ext {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("无法识别音频格式（仅支持 WAV/OGG/MP3）：{e}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "音频文件缺少音轨".to_string())?;
    let track_id = track.id;
    let src_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| "音频文件缺少采样率信息".to_string())?;
    let channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(1)
        .max(1);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("不支持的音频编码：{e}"))?;

    let max_src_frames = (src_rate as f32 * MAX_CLIP_SECS) as usize;
    let mut mono_src: Vec<f32> = Vec::new();

    loop {
        if mono_src.len() >= max_src_frames {
            break;
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let spec = *decoded.spec();
        let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        sbuf.copy_interleaved_ref(decoded);
        let samples = sbuf.samples();
        let ch = spec.channels.count().max(channels);
        for frame in samples.chunks_exact(ch) {
            let sum: f32 = frame.iter().copied().sum();
            mono_src.push(sum / ch as f32);
            if mono_src.len() >= max_src_frames {
                break;
            }
        }
    }

    if mono_src.is_empty() {
        return Err("音频文件未包含有效采样".to_string());
    }

    // Resample to 48 kHz.
    let resampled: Vec<f32> = if src_rate == SWITCH_SFX_HZ {
        mono_src
    } else {
        let ratio = SWITCH_SFX_HZ as f32 / src_rate as f32;
        let out_len = ((mono_src.len() as f32 * ratio).round() as usize).max(1);
        let last = mono_src.len() - 1;
        (0..out_len)
            .map(|i| {
                let x = i as f32 / ratio;
                let a = (x as usize).min(last);
                let b = (a + 1).min(last);
                let f = x - a as f32;
                mono_src[a] * (1.0 - f) + mono_src[b] * f
            })
            .collect()
    };

    // Gentle 15 ms tail fade-out so trimmed clips never pop.
    let mut buf = resampled;
    let fade = (SWITCH_SFX_HZ as usize * 15 / 1000).min(buf.len());
    let start = buf.len() - fade;
    for (i, s) in buf[start..].iter_mut().enumerate() {
        let t = 1.0 - (i as f32 / fade.max(1) as f32);
        *s *= t;
    }

    Ok(buf
        .into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect())
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
pub fn decode_custom_audio(bytes: &[u8], hint_ext: Option<&str>) -> Result<Vec<i16>, String> {
    use crate::media_helper::{idle_timeout, run_helper_input, HelperMessage};
    let mut args: Vec<std::ffi::OsString> = vec!["decode-sfx".into(), "--stdin".into()];
    if let Some(ext) = hint_ext {
        args.push("--hint".into());
        args.push(ext.into());
    }
    let mut pcm: Option<Vec<i16>> = None;
    let result = run_helper_input(&args, bytes, idle_timeout(), |message| match message {
        HelperMessage::Frame(header, payload)
            if header.kind == linkslot_media::proto::KIND_SFX_PCM =>
        {
            if payload.len() % 2 != 0 {
                return Err("media helper bad SFX PCM payload".into());
            }
            pcm = Some(
                payload
                    .chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]]))
                    .collect(),
            );
            Ok(true)
        }
        _ => Ok(true),
    });
    match result {
        Ok(_) => pcm.ok_or_else(|| "音频文件未能解码出有效采样".to_string()),
        Err(err) => {
            if err.contains("media helper missing") || err.contains("failed to start") {
                eprintln!("slot: sfx: {err}");
                Err(format!("音效解码组件缺失（linkslot-media）：{err}"))
            } else {
                Err(err)
            }
        }
    }
}

#[cfg(not(any(feature = "media-inprocess", feature = "media-helper")))]
pub fn decode_custom_audio(_bytes: &[u8], _hint_ext: Option<&str>) -> Result<Vec<i16>, String> {
    Err("当前构建未启用音效解码组件".to_string())
}

// ---------------------------------------------------------------------------
// Procedural 48 kHz Synthesis: Scheme 1 (Mechanical) & Scheme 2 (Platforms)
// ---------------------------------------------------------------------------

fn synthesize_builtin(name: &str) -> Vec<i16> {
    // The shared shelf cartridge-switch sounds sit a little below the
    // platform signatures (0.56) so browsing cartridges never shouts.
    match name {
        "cart_tick" => return normalize_to_i16(synth_cart_tick(), 0.42),
        "cart_slide" => return normalize_to_i16(synth_cart_slide(), 0.44),
        "cart_blip" => return normalize_to_i16(synth_cart_blip(), 0.26),
        _ => {}
    }
    let samples = match name {
        "mechanical" => synth_mechanical(),
        "fc" => synth_fc(),
        "gb" => synth_gb(),
        "gbc" => synth_gbc(),
        "gba" => synth_gba(),
        "sfc" => synth_sfc(),
        "md" => synth_md(),
        "arcade" => synth_arcade(),
        "neogeo" => synth_neogeo(),
        "recents" => synth_recents(),
        "favorites" => synth_favorites(),
        _ => synth_mechanical(),
    };
    normalize_to_i16(samples, 0.56)
}

/// Deterministic LCG noise in [-1, 1] so synthesized mechanical clicks are
/// 100% reproducible without external RNG crates.
struct Noise(u32);
impl Noise {
    fn new(seed: u32) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        let u = (self.0 >> 8) as f32 / ((1u32 << 24) as f32);
        u * 2.0 - 1.0
    }
}

/// Simple 1-pole low-pass filter.
fn lowpass(buf: &mut [f32], cutoff_hz: f32) {
    let rc = 1.0 / (TAU * cutoff_hz);
    let dt = 1.0 / SWITCH_SFX_HZ as f32;
    let alpha = dt / (rc + dt);
    let mut y = 0.0f32;
    for s in buf.iter_mut() {
        y += alpha * (*s - y);
        *s = y;
    }
}

/// Simple 1-pole high-pass filter.
fn highpass(buf: &mut [f32], cutoff_hz: f32) {
    let rc = 1.0 / (TAU * cutoff_hz);
    let dt = 1.0 / SWITCH_SFX_HZ as f32;
    let alpha = rc / (rc + dt);
    let mut prev_x = 0.0f32;
    let mut prev_y = 0.0f32;
    for s in buf.iter_mut() {
        let x = *s;
        let y = alpha * (prev_y + x - prev_x);
        prev_x = x;
        prev_y = y;
        *s = y;
    }
}

fn pulse_wave(phase: f32, duty: f32) -> f32 {
    if phase.fract() < duty { 1.0 } else { -1.0 }
}

fn triangle_wave(phase: f32) -> f32 {
    let p = phase.fract();
    if p < 0.25 {
        4.0 * p
    } else if p < 0.75 {
        2.0 - 4.0 * p
    } else {
        4.0 * p - 4.0
    }
}

fn normalize_to_i16(mut buf: Vec<f32>, target_peak: f32) -> Vec<i16> {
    if buf.is_empty() {
        return Vec::new();
    }
    // Ultra-short 0.25 ms fade-in preserves crisp mechanical click transients;
    // 2.5 ms tail fade-out prevents end clicks.
    let head = (SWITCH_SFX_HZ as usize / 4000).min(buf.len() / 4);
    for i in 0..head {
        buf[i] *= i as f32 / head.max(1) as f32;
    }
    let tail = (SWITCH_SFX_HZ as usize * 25 / 10000).min(buf.len() / 2);
    for i in 0..tail {
        let idx = buf.len() - 1 - i;
        buf[idx] *= i as f32 / tail.max(1) as f32;
    }
    let peak = buf.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
    if peak > 1e-6 {
        let scale = target_peak / peak;
        for s in &mut buf {
            *s *= scale;
        }
    }
    buf.into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect()
}

/// Remove the tiny DC bias of asymmetric noise/pulse transients before the
/// peak normalisation (a DC step would otherwise read as a faint thump).
fn remove_dc(buf: &mut [f32]) {
    if buf.is_empty() {
        return;
    }
    let mean = buf.iter().sum::<f32>() / buf.len() as f32;
    for s in buf {
        *s -= mean;
    }
}

/// Scheme 1: Crisp physical ABS/cartridge-rail mechanical "ka-da" double detent (~65 ms).
/// High-mid transient energy (~3.5-4.5 kHz) matched to `insert.pcm`/`eject.pcm`,
/// with zero low-frequency sine sweep (so it never sounds like a cork pop).
fn synth_mechanical() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.068) as usize;
    let mut rng = Noise::new(0x5107_CA81);

    // Click 1 ("咔", t = 2 ms): crisp latch release snap
    let mut click1 = vec![0.0f32; n];
    // Click 2 ("哒", t = 23 ms): tighter higher-pitched seating detent
    let mut click2 = vec![0.0f32; n];
    for i in 0..n {
        let t = i as f32 / sr;
        let t1 = t - 0.002;
        if t1 >= 0.0 && t1 < 0.012 {
            let env = (-t1 / 0.0014).exp();
            click1[i] = rng.next() * env;
        }
        let t2 = t - 0.023;
        if t2 >= 0.0 && t2 < 0.010 {
            let env = (-t2 / 0.0011).exp();
            click2[i] = rng.next() * env;
        }
    }
    // Band-pass clicks into crisp plastic/switch region (1.8 - 6.2 kHz).
    highpass(&mut click1, 1800.0);
    lowpass(&mut click1, 5800.0);
    highpass(&mut click2, 2400.0);
    lowpass(&mut click2, 6500.0);

    // Tight damped ABS shell modal resonances (ultra-short 1.5-3.2 ms decay, no sweep).
    let mut out = vec![0.0f32; n];
    for i in 0..n {
        let t = i as f32 / sr;
        let mut body = 0.0f32;
        let t1 = t - 0.002;
        if t1 >= 0.0 && t1 < 0.016 {
            body += 0.42 * (TAU * 1550.0 * t1).sin() * (-t1 / 0.0026).exp()
                + 0.30 * (TAU * 3250.0 * t1).sin() * (-t1 / 0.0015).exp()
                + 0.16 * (TAU * 620.0 * t1).sin() * (-t1 / 0.0032).exp();
        }
        let t2 = t - 0.023;
        if t2 >= 0.0 && t2 < 0.014 {
            body += 0.34 * (TAU * 2050.0 * t2).sin() * (-t2 / 0.0022).exp()
                + 0.28 * (TAU * 4150.0 * t2).sin() * (-t2 / 0.0012).exp();
        }
        out[i] = click1[i] * 1.45 + click2[i] * 1.05 + body;
    }
    out
}

/// FC / NES (Ricoh 2A03): raw nasal 12.5% pulse-wave rapid 4-step 8-bit arpeggio blip.
fn synth_fc() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let step = 0.022f32; // snappy 8-bit frame-stepped cadence
    let n = (sr * 0.120) as usize;
    let notes = [392.00f32, 587.33, 783.99, 987.77]; // G4 -> D5 -> G5 -> B5
    let mut out = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let idx = ((t / step) as usize).min(notes.len() - 1);
        let dt = t - idx as f32 * step;
        let env = if idx < 3 {
            if dt < step * 0.85 { 0.82 } else { 0.0 }
        } else {
            (-dt / 0.028).exp() * 0.95
        };
        phase += notes[idx] / sr;
        // 12.5% thin nasal NES pulse + slight triangle sub-octave for classic 2A03 bite
        *s = (0.82 * pulse_wave(phase, 0.125) + 0.18 * triangle_wave(phase * 0.5)) * env;
    }
    lowpass(&mut out, 6500.0);
    out
}

/// Game Boy DMG (Sharp LR35902): iconic pure 50% square-wave "ba-DING!" octave chime
/// with crisp short first note and clean glassy sustain on the high second note.
fn synth_gb() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.210) as usize;
    let mut out = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let (freq, env) = if t < 0.044 {
            // Crisp B5
            let e = if t < 0.040 { 0.78 } else { 0.0 };
            (987.77, e)
        } else {
            // Iconic ringing B6 octave sustain
            let dt = t - 0.044;
            let e = (dt / 0.001).min(1.0) * (-dt / 0.075).exp();
            (1975.53, e * 0.95)
        };
        phase += freq / sr;
        *s = pulse_wave(phase, 0.50) * env;
    }
    lowpass(&mut out, 4800.0);
    out
}

/// Game Boy Color: playful bubbly upward pitch-bend chirp + crisp high sparkle.
fn synth_gbc() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.135) as usize;
    let mut out = vec![0.0f32; n];
    let mut phase = 0.0f32;
    let mut p_spark = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut v = 0.0f32;
        if t < 0.062 {
            // Smooth exponential upward chirp: 460 Hz -> 1580 Hz
            let u = t / 0.062;
            let freq = 460.0 * (1580.0 / 460.0_f32).powf(u);
            phase += freq / sr;
            let env = (t / 0.003).min(1.0) * (1.0 - u * 0.35);
            v += (0.55 * triangle_wave(phase) + 0.45 * pulse_wave(phase, 0.25)) * env * 0.82;
        }
        if t >= 0.054 {
            let dt = t - 0.054;
            p_spark += 1760.0 / sr; // A6 bright twinkle
            let env = (dt / 0.0015).min(1.0) * (-dt / 0.032).exp();
            v += (0.70 * (TAU * p_spark).sin() + 0.30 * pulse_wave(p_spark, 0.50)) * env * 0.90;
        }
        *s = v;
    }
    lowpass(&mut out, 5200.0);
    out
}

/// Game Boy Advance (32-bit DirectSound): glossy 5-note crystalline harp glissando
/// with detuned chorus shimmer.
fn synth_gba() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.210) as usize;
    let mut out = vec![0.0f32; n];
    let notes = [
        (587.33f32, 0.000f32, 0.075f32, 0.55f32), // D5
        (739.99, 0.014, 0.075, 0.62),             // F#5
        (880.00, 0.028, 0.080, 0.72),             // A5
        (1174.66, 0.042, 0.090, 0.85),            // D6
        (1760.00, 0.056, 0.095, 0.75),            // A6
    ];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut acc = 0.0f32;
        for &(freq, start, decay, amp) in &notes {
            if t >= start {
                let dt = t - start;
                let env = (dt / 0.003).min(1.0) * (-dt / decay).exp();
                // Silky chorus-detuned crystal sine + bright bell overtone
                let w = 0.48 * (TAU * freq * dt).sin()
                    + 0.34 * (TAU * (freq + 3.2) * dt).sin()
                    + 0.18 * (TAU * freq * 2.0 * dt).sin() * (-dt / 0.028).exp();
                acc += w * env * amp;
            }
        }
        *s = acc;
    }
    out
}

/// Super Famicom / SNES (Sony SPC700): warm velvety slow-attack orchestral pad swell
/// with gentle vibrato and classic SPC700 Gaussian warmth.
fn synth_sfc() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.250) as usize;
    let mut out = vec![0.0f32; n];
    // Warm Cmaj9 orchestral pad voices
    let voices = [
        (261.63f32, 0.70f32), // C4
        (392.00, 0.75),       // G4
        (493.88, 0.68),       // B4
        (587.33, 0.72),       // D5
        (659.25, 0.65),       // E5
    ];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        // Soft 28 ms swell-in + gentle warm tail
        let attack = (t / 0.028).min(1.0);
        let attack = attack * attack * (3.0 - 2.0 * attack);
        let release = if t > 0.060 { (-(t - 0.060) / 0.085).exp() } else { 1.0 };
        let vib = 1.0 + 0.004 * (TAU * 5.5 * t).sin();
        let mut acc = 0.0f32;
        for &(f, amp) in &voices {
            let ft = f * vib * t;
            // Warm bowed string / velvet pad spectrum
            let w = 0.65 * (TAU * ft).sin()
                + 0.25 * (TAU * 2.0 * ft).sin()
                + 0.10 * triangle_wave(ft);
            acc += w * amp;
        }
        *s = acc * attack * release;
    }
    // Iconic warm SPC700 Gaussian interpolation rolloff
    lowpass(&mut out, 1900.0);
    lowpass(&mut out, 2100.0);
    out
}

/// Mega Drive / Genesis (Yamaha YM2612): gritty, funky 16-bit FM slap-bass/metallic hit.
fn synth_md() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.155) as usize;
    let mut out = vec![0.0f32; n];
    let mut p_c1 = 0.0f32;
    let mut p_m1 = 0.0f32;
    let mut p_c2 = 0.0f32;
    let mut p_m2 = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        // Punchy Sega FM pitch-drop slap (E3 + E4 with metallic C:M = 1:3.5)
        let bend = 1.0 + 0.35 * (-t / 0.008).exp();
        let f1 = 164.81 * bend;
        let f2 = 329.63 * bend;
        p_c1 += f1 / sr;
        p_m1 += (f1 * 3.5) / sr;
        p_c2 += f2 / sr;
        p_m2 += (f2 * 2.0) / sr;

        let mod1 = 0.45 + 4.8 * (-t / 0.022).exp();
        let mod2 = 0.35 + 3.6 * (-t / 0.018).exp();
        let env = (t / 0.001).min(1.0) * (-t / 0.052).exp();

        let v1 = (TAU * p_c1 + mod1 * (TAU * p_m1).sin()).sin();
        let v2 = (TAU * p_c2 + mod2 * (TAU * p_m2).sin()).sin();
        // Slight soft clip adds classic YM2612 grit
        let raw = (0.58 * v1 + 0.52 * v2) * env * 1.35;
        *s = raw.tanh();
    }
    lowpass(&mut out, 5200.0);
    out
}

/// Arcade: authentic physical microswitch click + inharmonic metallic coin-drop ring!
fn synth_arcade() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.195) as usize;
    let mut rng = Noise::new(0xA4CA_DE99);
    let mut click = vec![0.0f32; n];
    for i in 0..n {
        let t = i as f32 / sr;
        if t < 0.006 {
            click[i] = rng.next() * (-t / 0.0012).exp();
        }
    }
    highpass(&mut click, 1600.0);
    lowpass(&mut click, 6000.0);

    // Metallic coin-in-chute inharmonic bell partials (2 hits: initial drop + bounce at 26 ms)
    let partials = [
        (2860.0f32, 0.062f32, 0.55f32),
        (4390.0, 0.052, 0.48),
        (6215.0, 0.036, 0.36),
        (7840.0, 0.022, 0.22),
    ];
    let mut out = vec![0.0f32; n];
    for i in 0..n {
        let t = i as f32 / sr;
        let mut metal = 0.0f32;
        for &(delay, gain) in &[(0.006f32, 0.65f32), (0.030, 1.0)] {
            if t >= delay {
                let dt = t - delay;
                for &(freq, decay, amp) in &partials {
                    // Subtle metallic beating
                    let beat = 1.0 + 0.18 * (TAU * 38.0 * dt).sin();
                    metal += (TAU * freq * dt).sin() * (-dt / decay).exp() * amp * beat * gain;
                }
            }
        }
        out[i] = click[i] * 0.90 + metal;
    }
    out
}

/// Neo Geo (MVS): heavy ADPCM arcade drum thump + bold FM brass power-fifth stab!
fn synth_neogeo() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.180) as usize;
    let mut out = vec![0.0f32; n];
    let mut drum_phase = 0.0f32;
    let chord = [220.0f32, 329.63, 440.0, 659.25]; // A3, E4, A4, E5 power chord
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        // Layer 1: tight arcade kick/tom punch (170 Hz -> 62 Hz in 28 ms)
        let df = 62.0 + 115.0 * (-t / 0.012).exp();
        drum_phase += df / sr;
        let drum = (TAU * drum_phase).sin() * (-t / 0.030).exp() * 0.85;

        // Layer 2: bold brassy FM chord stab at t = 8 ms
        let brass = if t >= 0.008 {
            let dt = t - 0.008;
            let env = (dt / 0.004).min(1.0) * (-dt / 0.068).exp();
            let mod_idx = 0.4 + 2.9 * (-dt / 0.030).exp();
            let mut acc = 0.0f32;
            for &fc in &chord {
                acc += (TAU * fc * dt + mod_idx * (TAU * fc * 2.0 * dt).sin()).sin();
            }
            (acc / chord.len() as f32) * env * 1.15
        } else {
            0.0
        };
        *s = (drum + brass).tanh();
    }
    lowpass(&mut out, 4600.0);
    out
}

/// Recents shelf: soft dry wooden card-flip double tap (~72 ms).
fn synth_recents() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.075) as usize;
    let mut rng = Noise::new(0x7EC3_0001);
    let mut tap = vec![0.0f32; n];
    for i in 0..n {
        let t = i as f32 / sr;
        let mut v = 0.0f32;
        if t < 0.012 {
            v += rng.next() * (-t / 0.0025).exp() * 0.65;
        }
        let t2 = t - 0.026;
        if t2 >= 0.0 && t2 < 0.014 {
            v += rng.next() * (-t2 / 0.0030).exp() * 0.85;
        }
        tap[i] = v;
    }
    highpass(&mut tap, 800.0);
    lowpass(&mut tap, 2800.0);
    tap
}

/// Favorites shelf: delicate music-box celesta sparkle (E6 -> B6).
fn synth_favorites() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.165) as usize;
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut v = 0.0f32;
        let e1 = (t / 0.0015).min(1.0) * (-t / 0.048).exp();
        v += ((TAU * 1318.51 * t).sin() + 0.18 * (TAU * 3955.53 * t).sin() * (-t / 0.015).exp()) * e1 * 0.65;
        if t >= 0.036 {
            let dt = t - 0.036;
            let e2 = (dt / 0.0015).min(1.0) * (-dt / 0.058).exp();
            v += ((TAU * 1975.53 * dt).sin() + 0.15 * (TAU * 5926.59 * dt).sin() * (-dt / 0.014).exp()) * e2 * 0.90;
        }
        *s = v;
    }
    out
}

// ---------------------------------------------------------------------------
// Shared cartridge-switch sounds (same tick on every rack: GBA A → GBA B …)
// ---------------------------------------------------------------------------

/// A · 轻咔（卡带触点）— single soft ABS/wooden detent tick (~50 ms).
///
/// A warm damped shell body (520/1180/2480/4200 Hz) under a band-limited
/// contact snap, with a whisper of 1568 Hz overtone.  Short enough to repeat
/// on every shelf step without turning into a rattle.
fn synth_cart_tick() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.050) as usize;
    let mut rng = Noise::new(0x51A7_0001);
    let mut click = vec![0.0f32; n];
    for s in &mut click {
        *s = rng.next();
    }
    lowpass(&mut click, 5600.0);
    highpass(&mut click, 1900.0);
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        click[i] *= (-t / 0.0019).exp() * (1.0 - (-t / 0.00024).exp());
        let mut body = 0.0f32;
        for &(freq, tau, amp) in &[
            (520.0f32, 0.0062f32, 0.26f32),
            (1180.0, 0.0044, 0.50),
            (2480.0, 0.0023, 0.34),
            (4200.0, 0.0012, 0.18),
        ] {
            body += amp * (TAU * freq * t).sin() * (-t / tau).exp();
        }
        body += 0.10 * (TAU * 1568.0 * t).sin() * (-t / 0.0075).exp();
        *s = 1.15 * click[i] + 0.85 * body;
    }
    remove_dc(&mut out);
    out
}

/// B · 轻扫（滑入下一槽）— soft rising slide of air, then a small seating
/// tick with a low thump (~102 ms).
fn synth_cart_slide() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.102) as usize;
    let slide_end = 0.046f32;

    // Chamberlin state-variable band-pass with the centre sweeping up.
    let mut rng = Noise::new(0x51A7_0002);
    let mut src = vec![0.0f32; n];
    for s in &mut src {
        *s = rng.next();
    }
    let mut slide = vec![0.0f32; n];
    let (mut low, mut band) = (0.0f32, 0.0f32);
    let damp = 1.0f32 / 1.55f32;
    for i in 0..n {
        let t = i as f32 / sr;
        let u = (t / slide_end).clamp(0.0, 1.0);
        let fc = 850.0 * (3600.0f32 / 850.0).powf(u);
        let f = 2.0 * (std::f32::consts::PI * fc / sr).sin();
        low += f * band;
        let high = src[i] - low - damp * band;
        band += f * high;
        slide[i] = band;
    }

    // Air shimmer riding on top of the slide (kept subtle: repeating the
    // sound at browsing speed must never turn hissy).
    let mut rng_air = Noise::new(0x51A7_0003);
    let mut air = vec![0.0f32; n];
    for s in &mut air {
        *s = rng_air.next();
    }
    highpass(&mut air, 5200.0);

    let mut rng_tick = Noise::new(0x51A7_0004);
    let mut raw_tick = vec![0.0f32; n];
    for s in &mut raw_tick {
        *s = rng_tick.next();
    }
    lowpass(&mut raw_tick, 6900.0);
    highpass(&mut raw_tick, 2500.0);

    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let u = (t / slide_end).clamp(0.0, 1.0);
        let env = if t < slide_end {
            u.powf(1.45) * (1.0 - u).powf(0.22) * 1.15
        } else {
            0.0
        };
        let slide_sig = (slide[i] + air[i] * 0.12) * env * 1.50;
        let mut tick_sig = 0.0f32;
        let mut body = 0.0f32;
        let tk = t - 0.045;
        if tk >= 0.0 {
            tick_sig = raw_tick[i] * (-tk / 0.00135).exp() * (1.0 - (-tk / 0.00022).exp());
            for &(freq, tau, amp) in &[
                (175.0f32, 0.011f32, 0.30f32),
                (1500.0, 0.0032, 0.46),
                (3050.0, 0.0018, 0.30),
            ] {
                body += amp * (TAU * freq * tk).sin() * (-tk / tau).exp();
            }
        }
        *s = slide_sig + tick_sig * 1.15 + body * 0.75;
    }
    lowpass(&mut out, 7200.0);
    remove_dc(&mut out);
    out
}

/// C · 复古轻点 — neutral retro chip C6→G6 two-note cursor blip (~70 ms).
/// Not tied to any console's signature: one shared, quiet triangle/pulse pair.
fn synth_cart_blip() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.070) as usize;
    let (f1, f2) = (1046.50f32, 1567.98f32);
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let e1 = (1.0 - (-t / 0.0008).exp()) * (-t / 0.017).exp();
        let mut v = (0.85 * triangle_wave(f1 * t) + 0.10 * pulse_wave(f1 * t, 0.50)) * e1 * 0.70;
        let t2 = t - 0.022;
        if t2 >= 0.0 {
            let e2 = (1.0 - (-t2 / 0.0009).exp()) * (-t2 / 0.023).exp();
            v += (0.72 * triangle_wave(f2 * t2) + 0.22 * pulse_wave(f2 * t2, 0.25)) * e2 * 0.78;
        }
        *s = v;
    }
    lowpass(&mut out, 5200.0);
    remove_dc(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_uses_platform_profile() {
        let cfg = SwitchSfxConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.active_profile_id, PROFILE_PLATFORM);
        assert_eq!(cfg.profiles.len(), 2);
        assert_eq!(resolve_spec(&cfg, None, "gba"), "builtin:gba");
        assert_eq!(resolve_spec(&cfg, Some(PROFILE_MECHANICAL), "gba"), "builtin:mechanical");
        assert_eq!(resolve_spec(&cfg, None, "md"), "builtin:md");
        assert_eq!(resolve_spec(&cfg, None, "fc"), "builtin:fc");
        assert_eq!(cfg.cart_sfx, "cart_tick");
    }

    #[test]
    fn cart_switch_sounds_are_builtin_and_distinct() {
        let expected = [
            ("cart_tick", 2400usize),
            ("cart_slide", 4896),
            ("cart_blip", 3360),
        ];
        let mut rendered = Vec::new();
        for &(key, len) in &expected {
            let spec = cart_sfx_spec(key).expect("cart spec");
            assert!(is_valid_spec(spec), "{spec}");
            let mono = render_spec_mono_48k(None, spec);
            assert_eq!(mono.len(), len, "{key}");
            assert!(mono.iter().any(|&v| v != 0), "{key} is silent");
            assert_eq!(
                mono,
                render_spec_mono_48k(None, spec),
                "{key} is not deterministic"
            );
            rendered.push(mono);
        }
        assert_ne!(rendered[0], rendered[1]);
        assert_ne!(rendered[1], rendered[2]);
        assert_ne!(rendered[0], rendered[2]);
        assert_eq!(cart_sfx_spec("off"), None);
        assert_eq!(sanitize_cart_sfx("bogus"), "cart_tick");
        assert_eq!(sanitize_cart_sfx(" cart_slide "), "cart_slide");
    }

    #[test]
    fn cycle_cart_sfx_wraps_and_keeps_platform_settings() {
        let dir =
            std::env::temp_dir().join(format!("slot_switch_sfx_cart_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut base = SwitchSfxConfig::default();
        base.enabled = false;
        base.active_profile_id = PROFILE_MECHANICAL.to_string();
        base.volume = 60;
        write_config(&dir, &base).unwrap();
        assert_eq!(cart_switch_display_name(Some(&dir), false), "轻咔");
        assert_eq!(cart_switch_display_name(Some(&dir), true), "Light Tick");
        let expect = |right: bool, key: &str, zh: &str| {
            let cfg = cycle_cart_sfx(&dir, right).unwrap();
            assert_eq!(cfg.cart_sfx, key);
            assert_eq!(cart_switch_display_name(Some(&dir), false), zh);
            assert!(!cfg.enabled, "platform master switch changed");
            assert_eq!(cfg.active_profile_id, PROFILE_MECHANICAL);
            assert_eq!(cfg.volume, 60);
        };
        expect(true, "cart_slide", "轻扫");
        expect(true, "cart_blip", "复古轻点");
        expect(true, "off", "关闭");
        expect(true, "cart_tick", "轻咔");
        expect(false, "off", "关闭");
        expect(false, "cart_blip", "复古轻点");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_sfx_config_without_cart_sfx_gets_the_default_tick() {
        let dir =
            std::env::temp_dir().join(format!("slot_switch_sfx_legacy_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let legacy = r#"{"enabled":true,"active_profile_id":"platform","volume":75,"profiles":[]}"#;
        let path = config_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, legacy).unwrap();
        let cfg = read_config(&dir);
        assert_eq!(cfg.cart_sfx, "cart_tick");
        assert_eq!(cfg.profiles.len(), 2, "builtin platform profiles are restored");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cycle_profile_wraps_off_and_all_profiles() {
        let dir = std::env::temp_dir().join(format!("slot_switch_sfx_cycle_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Default is enabled + platform (index 2 of [Off, mechanical, platform])
        let c1 = cycle_profile(&dir, true).unwrap();
        assert!(!c1.enabled); // wrapped to Off
        let c2 = cycle_profile(&dir, true).unwrap();
        assert!(c2.enabled);
        assert_eq!(c2.active_profile_id, PROFILE_MECHANICAL);
        let c3 = cycle_profile(&dir, true).unwrap();
        assert!(c3.enabled);
        assert_eq!(c3.active_profile_id, PROFILE_PLATFORM);
        let c4 = cycle_profile(&dir, false).unwrap();
        assert!(c4.enabled);
        assert_eq!(c4.active_profile_id, PROFILE_MECHANICAL);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_builtin_sounds_synthesize_and_encode_wav() {
        for &(spec, _) in BUILTIN_SOUNDS {
            let mono = render_spec_mono_48k(None, spec);
            if spec == "none" {
                assert!(mono.is_empty());
            } else {
                assert!(mono.len() >= 2000, "spec {spec} too short: {}", mono.len());
                let wav = encode_wav_mono_48k(&mono);
                assert_eq!(&wav[0..4], b"RIFF");
                assert_eq!(&wav[8..12], b"WAVE");
                assert_eq!(wav.len(), 44 + mono.len() * 2);
            }
        }
    }

    #[test]
    fn custom_profile_and_wav_upload_roundtrip() {
        let dir = std::env::temp_dir().join(format!("slot_switch_sfx_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let wav = encode_wav_mono_48k(&render_spec_mono_48k(None, "builtin:gba"));
        let saved_name = save_custom_file(&dir, "my_click.wav", &wav).unwrap();
        assert_eq!(saved_name, "my_click.wav");

        let mut cfg = SwitchSfxConfig::default();
        let mut sounds = BTreeMap::new();
        sounds.insert("default".to_string(), "builtin:mechanical".to_string());
        sounds.insert("gba".to_string(), format!("file:{saved_name}"));
        cfg.profiles.push(SwitchSfxProfile {
            id: "my_pack".to_string(),
            name: "我的自定方案".to_string(),
            builtin: false,
            kind: SwitchSfxKind::Custom,
            description: "测试".to_string(),
            sounds,
        });
        cfg.active_profile_id = "my_pack".to_string();
        write_config(&dir, &cfg).unwrap();

        let reloaded = read_config(&dir);
        assert_eq!(reloaded.active_profile_id, "my_pack");
        assert_eq!(reloaded.profiles.len(), 3);
        let spec = resolve_spec(&reloaded, None, "gba");
        assert_eq!(spec, "file:my_click.wav");
        let pcm = render_spec_mono_48k(Some(&dir), &spec);
        assert!(pcm.len() >= 2000);

        let _ = fs::remove_dir_all(&dir);
    }
}
