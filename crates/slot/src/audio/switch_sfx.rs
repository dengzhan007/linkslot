//! Platform-switch sound effects: built-in procedural synthesis (mechanical rail
//! click + per-platform retro hardware signatures), custom user profiles with
//! mix-and-match or uploaded WAV/OGG/MP3 clips, and JSON config persistence.

use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const SWITCH_SFX_HZ: u32 = 48_000;
pub const MAX_UPLOAD_BYTES: usize = 1024 * 1024; // 1 MiB
const MAX_CLIP_SECS: f32 = 2.0;
const CONFIG_REL: &str = "linkSlot/Config/switch_sfx.json";
const CUSTOM_DIR_REL: &str = "linkSlot/Config/switch_sfx";

pub const PROFILE_MECHANICAL: &str = "mechanical";
pub const PROFILE_PLATFORM: &str = "platform";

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
    ("builtin:mechanical", "机械滑轨轻咔哒（方案1）"),
    ("builtin:gba", "GBA · DirectSound 晶莹泛音"),
    ("builtin:gb", "GB · DMG 经典方波叮咚"),
    ("builtin:gbc", "GBC · 双脉冲多彩短琶音"),
    ("builtin:fc", "FC · 2A03 25%脉冲双音"),
    ("builtin:sfc", "SFC · SPC700 温暖竖琴钟"),
    ("builtin:md", "MD · YM2612 经典FM拨弦"),
    ("builtin:arcade", "街机 · 微动开关+投币音"),
    ("builtin:neogeo", "Neo Geo · YM2610 重拍FM和弦"),
    ("builtin:recents", "最近游玩 · 轻木琴双点"),
    ("builtin:favorites", "收藏 · 暖金铃声"),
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
}

impl Default for SwitchSfxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            active_profile_id: PROFILE_MECHANICAL.to_string(),
            volume: 75,
            profiles: builtin_profiles(),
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
        cfg.active_profile_id = PROFILE_MECHANICAL.to_string();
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

// ---------------------------------------------------------------------------
// Procedural 48 kHz Synthesis: Scheme 1 (Mechanical) & Scheme 2 (Platforms)
// ---------------------------------------------------------------------------

fn synthesize_builtin(name: &str) -> Vec<i16> {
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
    // 2 ms anti-click fade in/out.
    let edge = (SWITCH_SFX_HZ as usize * 2 / 1000).min(buf.len() / 2);
    for i in 0..edge {
        let t = i as f32 / edge.max(1) as f32;
        buf[i] *= t;
        let tail_idx = buf.len() - 1 - i;
        buf[tail_idx] *= t;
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

/// Scheme 1: Damped woody cartridge-cabinet sliding rail detent (~78 ms).
fn synth_mechanical() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.080) as usize;
    let mut rng = Noise::new(0x5107_CA81);

    // Layer 1: subtle rail brush (0..26ms) leading into detent click at 16ms.
    let mut brush = vec![0.0f32; n];
    for (i, s) in brush.iter_mut().enumerate() {
        let t = i as f32 / sr;
        if t < 0.030 {
            let env = (t / 0.010).min(1.0) * (-((t - 0.014).max(0.0)) / 0.008).exp();
            *s = rng.next() * env * 0.22;
        }
    }
    lowpass(&mut brush, 950.0);
    highpass(&mut brush, 240.0);

    // Layer 2: crisp mechanical latch click at t = 14 ms.
    let mut click = vec![0.0f32; n];
    for (i, s) in click.iter_mut().enumerate() {
        let t = i as f32 / sr - 0.014;
        if t >= 0.0 && t < 0.014 {
            let env = (-t / 0.0024).exp();
            *s = rng.next() * env * 0.85;
        }
    }
    lowpass(&mut click, 3400.0);
    highpass(&mut click, 900.0);

    // Layer 3: warm wooden cabinet body resonance at t = 14 ms.
    let mut out = vec![0.0f32; n];
    for i in 0..n {
        let t = i as f32 / sr - 0.014;
        let wood = if t >= 0.0 {
            let f1 = 215.0 + 45.0 * (-t / 0.004).exp();
            let f2 = 490.0;
            let e1 = (-t / 0.015).exp();
            let e2 = (-t / 0.007).exp();
            0.72 * (TAU * f1 * t).sin() * e1 + 0.34 * (TAU * f2 * t).sin() * e2
        } else {
            0.0
        };
        out[i] = brush[i] + click[i] + wood;
    }
    out
}

/// FC / NES (Ricoh 2A03): crisp 25% pulse-wave rising fifth (E5 -> B5).
fn synth_fc() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.125) as usize;
    let mut out = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let (freq, env) = if t < 0.042 {
            let e = (t / 0.002).min(1.0) * (-t / 0.038).exp();
            (659.25, e * 0.85) // E5
        } else {
            let dt = t - 0.042;
            let e = (dt / 0.002).min(1.0) * (-dt / 0.042).exp();
            (987.77, e) // B5
        };
        phase += freq / sr;
        *s = pulse_wave(phase, 0.25) * env;
    }
    lowpass(&mut out, 3800.0);
    out
}

/// Game Boy DMG (Sharp LR35902): classic warm 50% square-wave octave chime (C6 -> C7).
fn synth_gb() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.145) as usize;
    let mut out = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let (freq, env) = if t < 0.038 {
            let e = (t / 0.002).min(1.0) * (-t / 0.035).exp();
            (1046.50, e * 0.80) // C6
        } else {
            let dt = t - 0.038;
            let e = (dt / 0.002).min(1.0) * (-dt / 0.052).exp();
            (2093.00, e * 0.90) // C7
        };
        phase += freq / sr;
        *s = pulse_wave(phase, 0.50) * env;
    }
    lowpass(&mut out, 3400.0);
    out
}

/// Game Boy Color: bright dual-pulse rising triad (G5 -> B5 -> D6).
fn synth_gbc() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.140) as usize;
    let mut out = vec![0.0f32; n];
    let mut p1 = 0.0f32;
    let mut p2 = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let (freq, dt, decay) = if t < 0.034 {
            (783.99, t, 0.030) // G5
        } else if t < 0.068 {
            (987.77, t - 0.034, 0.030) // B5
        } else {
            (1174.66, t - 0.068, 0.044) // D6
        };
        let env = (dt / 0.002).min(1.0) * (-dt / decay).exp();
        p1 += freq / sr;
        p2 += (freq * 1.5) / sr;
        *s = (0.72 * pulse_wave(p1, 0.50) + 0.28 * pulse_wave(p2, 0.25)) * env;
    }
    lowpass(&mut out, 3600.0);
    out
}

/// Game Boy Advance (DirectSound 16-bit): shimmering major-9th crystal pluck.
fn synth_gba() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.155) as usize;
    let mut out = vec![0.0f32; n];
    let notes = [
        (587.33f32, 0.000f32, 0.060f32, 0.70f32),  // D5
        (880.00, 0.016, 0.060, 0.75),              // A5
        (1318.51, 0.032, 0.065, 0.85),             // E6
        (1479.98, 0.048, 0.068, 0.70),             // F#6
    ];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut acc = 0.0f32;
        for &(freq, start, decay, amp) in &notes {
            if t >= start {
                let dt = t - start;
                let env = (dt / 0.003).min(1.0) * (-dt / decay).exp();
                let body = 0.70 * (TAU * freq * dt).sin()
                    + 0.22 * triangle_wave(freq * dt)
                    + 0.12 * (TAU * freq * 2.0 * dt).sin() * (-dt / 0.025).exp();
                acc += body * env * amp;
            }
        }
        *s = acc;
    }
    lowpass(&mut out, 5200.0);
    out
}

/// Super Famicom / SNES (Sony SPC700): warm Gaussian-filtered harp/bell triad.
fn synth_sfc() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.160) as usize;
    let mut out = vec![0.0f32; n];
    let notes = [
        (523.25f32, 0.000f32, 0.070f32, 0.75f32), // C5
        (783.99, 0.022, 0.068, 0.85),             // G5
        (1174.66, 0.044, 0.070, 0.90),            // D6
    ];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut acc = 0.0f32;
        for &(freq, start, decay, amp) in &notes {
            if t >= start {
                let dt = t - start;
                let env = (dt / 0.005).min(1.0) * (-dt / decay).exp();
                // Warm bell-harp harmonic blend.
                let w = 0.65 * (TAU * freq * dt).sin()
                    + 0.25 * (TAU * freq * 2.0 * dt).sin() * (-dt / 0.032).exp()
                    + 0.10 * (TAU * freq * 3.0 * dt).sin() * (-dt / 0.018).exp();
                acc += w * env * amp;
            }
        }
        *s = acc;
    }
    // Two-pass low-pass emulates the iconic warm SPC700 Gaussian interpolation rolloff.
    lowpass(&mut out, 2500.0);
    lowpass(&mut out, 2500.0);
    out
}

/// Mega Drive / Genesis (Yamaha YM2612): punchy 2-op FM metallic brass/bell pluck.
fn synth_md() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.135) as usize;
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let (fc, dt, decay) = if t < 0.042 {
            (523.25f32, t, 0.032f32) // C5
        } else {
            (783.99, t - 0.042, 0.048) // G5
        };
        let env = (dt / 0.0015).min(1.0) * (-dt / decay).exp();
        // FM modulator at C:M = 1:2 with fast-decaying modulation index.
        let fm = fc * 2.0;
        let mod_idx = 0.25 + 3.0 * (-dt / 0.016).exp();
        let sample = (TAU * fc * dt + mod_idx * (TAU * fm * dt).sin()).sin();
        *s = sample * env;
    }
    lowpass(&mut out, 4600.0);
    out
}

/// Arcade: crisp microswitch snap + classic dual-tone credit chime (B5 -> E6).
fn synth_arcade() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.145) as usize;
    let mut out = vec![0.0f32; n];
    let mut rng = Noise::new(0xA4CA_DE01);
    let mut snap = vec![0.0f32; n];
    for (i, s) in snap.iter_mut().enumerate() {
        let t = i as f32 / sr;
        if t < 0.008 {
            *s = rng.next() * (-t / 0.0018).exp() * 0.70;
        }
    }
    lowpass(&mut snap, 4200.0);
    highpass(&mut snap, 1200.0);

    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / sr;
        let tone = if t < 0.008 {
            0.0
        } else if t < 0.048 {
            let dt = t - 0.008;
            phase += 987.77 / sr; // B5
            let e = (dt / 0.0015).min(1.0) * (-dt / 0.034).exp();
            (0.65 * (TAU * phase).sin() + 0.35 * pulse_wave(phase, 0.50)) * e * 0.85
        } else {
            let dt = t - 0.048;
            phase += 1318.51 / sr; // E6
            let e = (dt / 0.0015).min(1.0) * (-dt / 0.050).exp();
            (0.65 * (TAU * phase).sin() + 0.35 * pulse_wave(phase, 0.50)) * e
        };
        out[i] = snap[i] + tone;
    }
    lowpass(&mut out, 4400.0);
    out
}

/// Neo Geo (Yamaha YM2610): bold punchy FM chord stab (A4 + E5 + A5).
fn synth_neogeo() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.135) as usize;
    let mut out = vec![0.0f32; n];
    let chord = [440.0f32, 659.25, 880.0]; // A4, E5, A5
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let env = (t / 0.002).min(1.0) * (-t / 0.045).exp();
        let mod_idx = 0.20 + 2.6 * (-t / 0.020).exp();
        let mut acc = 0.0f32;
        for &fc in &chord {
            let fm = fc * 3.0; // C:M = 1:3 bold brassy punch
            acc += (TAU * fc * t + mod_idx * (TAU * fm * t).sin()).sin();
        }
        *s = (acc / 3.0) * env;
    }
    lowpass(&mut out, 4200.0);
    out
}

/// Recents shelf: gentle warm wooden marimba double-tap (A4 -> E5).
fn synth_recents() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.105) as usize;
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut v = 0.0f32;
        if t < 0.055 {
            let e = (t / 0.002).min(1.0) * (-t / 0.018).exp();
            v += (TAU * 440.0 * t).sin() * e * 0.80;
        }
        if t >= 0.032 {
            let dt = t - 0.032;
            let e = (dt / 0.002).min(1.0) * (-dt / 0.028).exp();
            v += (TAU * 659.25 * dt).sin() * e * 0.90;
        }
        *s = v;
    }
    out
}

/// Favorites shelf: warm golden bell fifth (G5 -> D6).
fn synth_favorites() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.125) as usize;
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut v = 0.0f32;
        let e1 = (t / 0.003).min(1.0) * (-t / 0.042).exp();
        v += ((TAU * 783.99 * t).sin() + 0.25 * (TAU * 1567.98 * t).sin()) * e1 * 0.65;
        if t >= 0.034 {
            let dt = t - 0.034;
            let e2 = (dt / 0.003).min(1.0) * (-dt / 0.048).exp();
            v += ((TAU * 1174.66 * dt).sin() + 0.20 * (TAU * 2349.32 * dt).sin()) * e2 * 0.85;
        }
        *s = v;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_uses_mechanical_profile() {
        let cfg = SwitchSfxConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.active_profile_id, PROFILE_MECHANICAL);
        assert_eq!(cfg.profiles.len(), 2);
        assert_eq!(resolve_spec(&cfg, None, "gba"), "builtin:mechanical");
        assert_eq!(resolve_spec(&cfg, Some(PROFILE_PLATFORM), "gba"), "builtin:gba");
        assert_eq!(resolve_spec(&cfg, Some(PROFILE_PLATFORM), "md"), "builtin:md");
        assert_eq!(resolve_spec(&cfg, Some(PROFILE_PLATFORM), "fc"), "builtin:fc");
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
