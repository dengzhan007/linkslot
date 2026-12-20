//! Background-music settings and playlist management for the Web settings UI.
//!
//! - `GET  /api/bgm`          -> live settings, formats and all playlist files
//! - `POST /api/bgm/settings` -> queue enabled/mode/volume for the App to apply
//! - `PUT  /api/bgm/upload`   -> validate and store a WAV/OGG/MP3 in `BGM/`
//! - `GET  /api/bgm/file`     -> browser audition of one playlist file
//! - `POST /api/bgm/delete`   -> remove one playlist file
//!
//! Playback itself stays in `audio::bgm`: the handheld already rescans the
//! `BGM/` folder when its mtime changes and mixes short SFX independently.

use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use slot_store::{BgmPlayMode, SlotState, BGM_VOLUME_MAX};

use crate::web::http::{self, Request, Response};
use crate::web::Shared;

pub(crate) const DIR_REL: &str = "BGM";
pub(crate) const MAX_BGM_BYTES: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 8;
const MAX_STEM_BYTES: usize = 96;

/// Partial settings update from `POST /api/bgm/settings`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BgmRequest {
    pub enabled: Option<bool>,
    pub mode: Option<BgmPlayMode>,
    /// Outer option = provided in request; inner option = follow system volume.
    pub volume: Option<Option<u8>>,
}

impl BgmRequest {
    fn is_empty(&self) -> bool {
        self.enabled.is_none() && self.mode.is_none() && self.volume.is_none()
    }

    fn merge(&mut self, newer: BgmRequest) {
        if newer.enabled.is_some() {
            self.enabled = newer.enabled;
        }
        if newer.mode.is_some() {
            self.mode = newer.mode;
        }
        if newer.volume.is_some() {
            self.volume = newer.volume;
        }
    }

    /// Apply to the App's authoritative state; returns whether anything changed.
    pub(crate) fn apply(&self, state: &mut SlotState) -> bool {
        let before = (state.bgm_enabled, state.bgm_mode, state.bgm_volume);
        if let Some(enabled) = self.enabled {
            state.bgm_enabled = enabled;
        }
        if let Some(mode) = self.mode {
            state.bgm_mode = mode;
        }
        if let Some(volume) = self.volume {
            state.bgm_volume = volume.map(|value| value.clamp(1, BGM_VOLUME_MAX));
        }
        before != (state.bgm_enabled, state.bgm_mode, state.bgm_volume)
    }
}

#[derive(Clone, Debug)]
struct Track {
    path: String,
    name: String,
    folder: String,
    ext: String,
    size: u64,
    modified: u64,
}

impl Track {
    fn json(&self) -> Value {
        json!({
            "path": self.path,
            "name": self.name,
            "folder": self.folder,
            "format": self.ext,
            "size": self.size,
            "modified": self.modified,
        })
    }
}

fn state_json(state: &SlotState) -> Value {
    json!({
        "enabled": state.bgm_enabled,
        "mode": state.bgm_mode.as_str(),
        "volume": state.bgm_volume,
    })
}

fn effective_max_bytes(shared: &Shared) -> usize {
    MAX_BGM_BYTES.min(shared.upload_limit())
}

fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn track_from_path(base: &Path, path: &Path, kind: &std::fs::FileType) -> Option<Track> {
    if !kind.is_file() || !crate::audio::is_supported_audio(path) {
        return None;
    }
    let relative = path.strip_prefix(base).ok()?;
    let mut segments = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(segment) => segments.push(segment.to_str()?.to_string()),
            _ => return None,
        }
    }
    let name = segments.last()?.clone();
    let folder = segments[..segments.len().saturating_sub(1)].join("/");
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let meta = std::fs::metadata(path).ok()?;
    Some(Track {
        path: segments.join("/"),
        name,
        folder,
        ext,
        size: meta.len(),
        modified: modified_secs(&meta),
    })
}

fn collect_tracks(base: &Path, dir: &Path, depth: usize, out: &mut Vec<Track>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let child = entry.path();
        if kind.is_dir() {
            collect_tracks(base, &child, depth + 1, out);
        } else if let Some(track) = track_from_path(base, &child, &kind) {
            out.push(track);
        }
    }
}

fn list_tracks(root: &Path) -> Vec<Track> {
    let base = root.join(DIR_REL);
    let mut tracks = Vec::new();
    collect_tracks(&base, &base, 0, &mut tracks);
    tracks.sort_by(|a, b| {
        a.path
            .to_ascii_lowercase()
            .cmp(&b.path.to_ascii_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    tracks
}

/// Save a response without leaking file-system paths or allowing traversal.
fn resolve_track(root: &Path, raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty()
        || raw.len() > 512
        || raw.contains('\\')
        || raw.contains(':')
        || raw.contains('\0')
        || raw.starts_with('/')
    {
        return Err("背景音乐路径无效".to_string());
    }
    let relative = Path::new(raw);
    if relative.is_absolute() {
        return Err("背景音乐路径无效".to_string());
    }
    let mut segments = 0usize;
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            return Err("背景音乐路径无效".to_string());
        };
        let text = segment
            .to_str()
            .ok_or_else(|| "背景音乐路径无效".to_string())?;
        if text.is_empty() || text.starts_with('.') {
            return Err("背景音乐路径无效".to_string());
        }
        segments += 1;
    }
    if segments == 0 || segments > MAX_DEPTH + 1 || !crate::audio::is_supported_audio(relative) {
        return Err("背景音乐路径无效".to_string());
    }
    let base = root.join(DIR_REL);
    let base = base
        .canonicalize()
        .map_err(|_| "背景音乐不存在".to_string())?;
    let path = base
        .join(relative)
        .canonicalize()
        .map_err(|_| "背景音乐不存在".to_string())?;
    if !path.starts_with(&base) || !path.is_file() {
        return Err("背景音乐不存在或不可访问".to_string());
    }
    Ok(path)
}

fn truncate_utf8(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
}

fn windows_reserved(stem: &str) -> bool {
    let upper = stem.trim_end_matches([' ', '.']).to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            .is_some_and(|rest| rest.len() == 1 && matches!(rest.as_bytes()[0], b'1'..=b'9'))
}

/// Turn an arbitrary browser-supplied name into one safe file name directly
/// below `BGM/`. Directory components are dropped, Windows/FAT32-forbidden
/// characters become `_`, and only wav/ogg/mp3 extensions are accepted.
fn clean_upload_name(raw: &str) -> Result<(String, String), String> {
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('.');
    if base.is_empty() {
        return Err("缺少背景音乐文件名".to_string());
    }
    let path = Path::new(base);
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|value| matches!(value.as_str(), "wav" | "ogg" | "mp3"))
        .ok_or_else(|| "背景音乐仅支持 WAV、OGG、MP3".to_string())?;
    let stem_raw = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("background");
    let mut stem = String::new();
    for ch in stem_raw.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            stem.push('_');
        } else {
            stem.push(ch);
        }
    }
    let mut stem = stem.trim().trim_matches('.').trim().to_string();
    if stem.is_empty() {
        stem = "background".to_string();
    }
    truncate_utf8(&mut stem, MAX_STEM_BYTES);
    let stem = stem.trim().trim_matches('.').trim().to_string();
    let stem = if stem.is_empty() {
        "background".to_string()
    } else if windows_reserved(&stem) {
        format!("_{stem}")
    } else {
        stem
    };
    Ok((format!("{stem}.{ext}"), ext))
}

fn save_upload(root: &Path, raw_name: &str, bytes: &[u8]) -> Result<(Track, bool), (u16, String)> {
    let (file_name, ext) = clean_upload_name(raw_name).map_err(|error| (400, error))?;
    let dir = root.join(DIR_REL);
    std::fs::create_dir_all(&dir)
        .map_err(|error| (500, format!("创建背景音乐目录失败：{error}")))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temp = dir.join(format!(".bgm-upload-{}-{nonce}.{ext}", std::process::id()));
    if let Err(error) = std::fs::write(&temp, bytes) {
        let _ = std::fs::remove_file(&temp);
        return Err((500, format!("写入背景音乐失败：{error}")));
    }
    if let Err(error) = crate::audio::probe_bgm_file(&temp) {
        let _ = std::fs::remove_file(&temp);
        return Err((400, format!("音频文件无法播放：{error}")));
    }
    let target = dir.join(&file_name);
    let replaced = target.is_file();
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err((500, format!("保存背景音乐失败：{error}")));
    }
    let kind = std::fs::metadata(&target)
        .map_err(|error| (500, format!("读取背景音乐信息失败：{error}")))?
        .file_type();
    let track = track_from_path(&dir, &target, &kind)
        .ok_or_else(|| (500, "保存后的背景音乐无法读取".to_string()))?;
    Ok((track, replaced))
}

fn tracks_json(tracks: &[Track]) -> Vec<Value> {
    tracks.iter().map(Track::json).collect()
}

pub(crate) fn info(shared: &Shared, _request: &Request) -> Response {
    let state = slot_store::read_slot_state(&shared.root);
    let tracks = list_tracks(&shared.root);
    let total_bytes: u64 = tracks.iter().map(|track| track.size).sum();
    let max_bytes = effective_max_bytes(shared);
    Response::json(
        200,
        json!({
            "formats": ["wav", "ogg", "mp3"],
            "max_bytes": max_bytes,
            "max_mb": max_bytes / (1024 * 1024),
            "tracks": tracks_json(&tracks),
            "track_count": tracks.len(),
            "total_bytes": total_bytes,
            "state": state_json(&state),
        }),
    )
}

pub(crate) fn save_settings(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let mut update = BgmRequest::default();
        if let Some(field) = value.get("enabled") {
            let enabled = field
                .as_bool()
                .ok_or_else(|| Response::error(400, "enabled 必须是布尔值"))?;
            update.enabled = Some(enabled);
        }
        if let Some(field) = value.get("mode") {
            let raw = field
                .as_str()
                .ok_or_else(|| Response::error(400, "mode 必须是播放模式字符串"))?;
            let mode = BgmPlayMode::parse(raw)
                .ok_or_else(|| Response::error(400, "mode 只能是 folder、single 或 shuffle"))?;
            update.mode = Some(mode);
        }
        if let Some(field) = value.get("volume") {
            if field.is_null() {
                update.volume = Some(None);
            } else {
                let level = field
                    .as_u64()
                    .filter(|value| (1..=u64::from(BGM_VOLUME_MAX)).contains(value))
                    .ok_or_else(|| Response::error(400, "volume 必须是 null 或 1–10"))?;
                update.volume = Some(Some(level as u8));
            }
        }
        if update.is_empty() {
            return Err(Response::error(400, "没有可保存的背景音乐设置"));
        }
        {
            let mut pending = shared
                .bgm_request
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            match pending.as_mut() {
                Some(current) => current.merge(update.clone()),
                None => *pending = Some(update.clone()),
            }
        }
        let mut state = slot_store::read_slot_state(&shared.root);
        update.apply(&mut state);
        Ok(Response::json(
            200,
            json!({ "ok": true, "state": state_json(&state) }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(crate) fn upload(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let name = http::query_param(request, "name")
            .map_err(|error| Response::error(error.status, error.message))?
            .unwrap_or_default();
        if request.body.is_empty() {
            return Err(Response::error(400, "背景音乐文件为空"));
        }
        let max_bytes = effective_max_bytes(shared);
        if request.body.len() > max_bytes {
            return Err(Response::error(
                413,
                format!(
                    "背景音乐超过 {} MB 上限",
                    (max_bytes / (1024 * 1024)).max(1)
                ),
            ));
        }
        let (track, replaced) = save_upload(&shared.root, &name, &request.body)
            .map_err(|(status, message)| Response::error(status, message))?;
        let state = slot_store::read_slot_state(&shared.root);
        let tracks = list_tracks(&shared.root);
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "track": track.json(),
                "replaced": replaced,
                "tracks": tracks_json(&tracks),
                "state": state_json(&state),
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(crate) fn file(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let raw = http::query_param(request, "path")
            .map_err(|error| Response::error(error.status, error.message))?
            .unwrap_or_default();
        let path =
            resolve_track(&shared.root, &raw).map_err(|error| Response::error(404, error))?;
        let meta = std::fs::metadata(&path)
            .map_err(|error| Response::error(404, format!("背景音乐不存在：{error}")))?;
        if meta.len() > MAX_BGM_BYTES as u64 {
            return Err(Response::error(413, "该背景音乐超过网页试听大小上限"));
        }
        let bytes = std::fs::read(&path)
            .map_err(|error| Response::error(500, format!("读取背景音乐失败：{error}")))?;
        let mime = match path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("ogg") => "audio/ogg",
            Some("mp3") => "audio/mpeg",
            _ => "audio/wav",
        };
        Ok(Response::new(200, mime, bytes)
            .with_header("Cache-Control", "no-store")
            .with_header("Content-Disposition", "inline"))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(crate) fn delete(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let raw = http::json_string(&value, "path")
            .ok_or_else(|| Response::error(400, "缺少背景音乐路径"))?;
        let path =
            resolve_track(&shared.root, &raw).map_err(|error| Response::error(404, error))?;
        std::fs::remove_file(&path)
            .map_err(|error| Response::error(500, format!("删除背景音乐失败：{error}")))?;
        let tracks = list_tracks(&shared.root);
        Ok(Response::json(
            200,
            json!({ "ok": true, "path": raw, "tracks": tracks_json(&tracks) }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_names_drop_directories_and_normalize_unsafe_characters() {
        assert_eq!(
            clean_upload_name(r"..\..\Music\主题 曲.MP3").unwrap(),
            ("主题 曲.mp3".to_string(), "mp3".to_string())
        );
        assert_eq!(
            clean_upload_name(r"C:\fakepath\a<b>c:d.wav").unwrap().0,
            "a_b_c_d.wav"
        );
        assert_eq!(clean_upload_name("...").unwrap_err(), "缺少背景音乐文件名");
        assert!(clean_upload_name(".wav").is_err());
        assert!(clean_upload_name("song.flac").is_err());
        assert_eq!(clean_upload_name("CON.wav").unwrap().0, "_CON.wav");
        assert_eq!(
            clean_upload_name("...hidden...wav").unwrap().0,
            "hidden.wav"
        );
        assert_eq!(clean_upload_name("a/b/c.mp3").unwrap().0, "c.mp3");
    }

    #[test]
    fn very_long_unicode_stems_stay_within_a_safe_byte_limit() {
        let long = format!("{}.ogg", "歌".repeat(100));
        let (clean, ext) = clean_upload_name(&long).unwrap();
        assert_eq!(ext, "ogg");
        assert!(clean.len() <= MAX_STEM_BYTES + 4);
        assert!(clean.ends_with(".ogg"));
        assert!(std::str::from_utf8(clean.as_bytes()).is_ok());
    }

    #[test]
    fn playlist_paths_reject_traversal_and_foreign_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for bad in [
            "",
            "../a.wav",
            "GBA/../../a.wav",
            "/etc/a.wav",
            r"GBA\a.wav",
            ".hidden/a.wav",
            "a.txt",
            "C:test.wav",
        ] {
            assert!(resolve_track(root, bad).is_err(), "{bad:?} was accepted");
        }
    }
}
