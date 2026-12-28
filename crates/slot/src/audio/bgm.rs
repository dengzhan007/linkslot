use std::collections::VecDeque;
#[cfg(feature = "media-inprocess")]
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slot_store::{BgmPlayMode, BGM_VOLUME_MAX};
#[cfg(feature = "media-inprocess")]
use symphonia::core::audio::SampleBuffer;
#[cfg(feature = "media-inprocess")]
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
#[cfg(feature = "media-inprocess")]
use symphonia::core::errors::Error as SymphoniaError;
#[cfg(feature = "media-inprocess")]
use symphonia::core::formats::{FormatOptions, FormatReader};
#[cfg(feature = "media-inprocess")]
use symphonia::core::io::MediaSourceStream;
#[cfg(feature = "media-inprocess")]
use symphonia::core::meta::MetadataOptions;
#[cfg(feature = "media-inprocess")]
use symphonia::core::probe::Hint;

use crate::audio::Ring;

const CHUNK_FRAMES: usize = 512;
const TARGET_QUEUED_FRAMES: usize = 2048;
const FADE_IN_SECS: f32 = 0.50;
const FADE_OUT_SECS: f32 = 0.15;
const SKIP_FADE_IN_SECS: f32 = 0.08;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BgmDesired {
    pub active: bool,
    pub hard_stop: bool,
    pub mode: BgmPlayMode,
    /// `None` = follow system `master_volume`; `Some(1..=10)` = independent 10%..=100%.
    pub bgm_volume: Option<u8>,
    pub master_volume: u8,
    pub muted: bool,
    /// Optional active shelf platform dir name (e.g. `"GBA"`, `"FC"`, `"SFC"`, `"ARCADE"`).
    /// When `<root>/BGM/<platform>/` has audio files, it takes precedence over common `<root>/BGM/`.
    pub platform: Option<String>,
}

impl Default for BgmDesired {
    fn default() -> Self {
        Self {
            active: false,
            hard_stop: false,
            mode: BgmPlayMode::FolderLoop,
            bgm_volume: None,
            master_volume: 60,
            muted: false,
            platform: None,
        }
    }
}

struct Shared {
    desired: BgmDesired,
    root: Option<PathBuf>,
    skip_delta: i32,
    select_index: Option<usize>,
    shutdown: bool,
    current_track: Option<String>,
    tracks_cache: Vec<PathBuf>,
    dir_mtime: Option<SystemTime>,
}

/// Background shelf BGM player supporting WAV, OGG (Vorbis), and MP3 from `<root>/BGM/`.
///
/// The worker thread is spawned lazily on the first active shelf frame so
/// Fast-Resume cold boots never spawn a thread or touch `<root>/BGM/`.
pub struct BgmPlayer {
    ring: Arc<Ring>,
    state: Arc<(Mutex<Shared>, Condvar)>,
    rhythm_period_ms: Arc<AtomicU32>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl BgmPlayer {
    pub fn new(ring: Arc<Ring>) -> Self {
        Self {
            ring,
            state: Arc::new((
                Mutex::new(Shared {
                    desired: BgmDesired::default(),
                    root: None,
                    skip_delta: 0,
                    select_index: None,
                    shutdown: false,
                    current_track: None,
                    tracks_cache: Vec::new(),
                    dir_mtime: None,
                }),
                Condvar::new(),
            )),
            rhythm_period_ms: Arc::new(AtomicU32::new(0)),
            worker: None,
        }
    }

    /// Update desired playback state from `Session::tick`.
    pub fn update(&mut self, root: Option<&Path>, desired: BgmDesired) {
        let should_spawn = self.worker.is_none() && desired.active && root.is_some();
        {
            let (lock, cv) = &*self.state;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            let root_changed = s.root.as_deref() != root;
            if root_changed {
                s.root = root.map(Path::to_path_buf);
                s.dir_mtime = None;
            }
            if s.desired != desired || root_changed {
                s.desired = desired;
                cv.notify_all();
            }
        }
        if should_spawn {
            self.spawn_worker();
        }
    }

    /// Request skipping to the next (`forward == true`) or previous track.
    /// Returns the track name if a playlist is known (or `None` if empty).
    pub fn skip(&mut self, root: Option<&Path>, forward: bool) -> Option<String> {
        if self.worker.is_none() && root.is_some() {
            {
                let (lock, _) = &*self.state;
                let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                if s.root.as_deref() != root {
                    s.root = root.map(Path::to_path_buf);
                    s.dir_mtime = None;
                }
            }
            self.spawn_worker();
        }
        let (lock, cv) = &*self.state;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.skip_delta += if forward { 1 } else { -1 };
        cv.notify_all();
        // Best-effort immediate preview name from cached tracks if available.
        let root_ref = s.root.as_deref().or(root)?;
        if s.tracks_cache.is_empty() {
            s.tracks_cache = scan_bgm_dir(root_ref);
        }
        if s.tracks_cache.is_empty() {
            return None;
        }
        s.current_track.clone().or_else(|| track_stem(&s.tracks_cache[0]))
    }

    /// Jump directly to track `index` in the sorted `<root>/BGM/` playlist.
    pub fn select_track(&mut self, root: Option<&Path>, index: usize) {
        if self.worker.is_none() && root.is_some() {
            {
                let (lock, _) = &*self.state;
                let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                if s.root.as_deref() != root {
                    s.root = root.map(Path::to_path_buf);
                    s.dir_mtime = None;
                }
            }
            self.spawn_worker();
        }
        let (lock, cv) = &*self.state;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.select_index = Some(index);
        s.skip_delta = 0;
        cv.notify_all();
    }

    pub fn current_track(&self) -> Option<String> {
        let (lock, _) = &*self.state;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .current_track
            .clone()
    }

    /// Shared lock-free handle carrying live packed `(active, env_0_1000, alt_mix_0_1000)`
    /// updated at ~93 Hz from the decoded audio stream (speaker-latency aligned).
    pub fn rhythm_handle(&self) -> Arc<AtomicU32> {
        self.rhythm_period_ms.clone()
    }

    /// Whether shelf BGM is currently emitting live rhythm envelope samples.
    pub fn is_rhythm_active(&self) -> bool {
        (self.rhythm_period_ms.load(Ordering::Relaxed) & (1u32 << 31)) != 0
    }

    fn spawn_worker(&mut self) {
        let ring = self.ring.clone();
        let state = self.state.clone();
        let rhythm = self.rhythm_period_ms.clone();
        if let Ok(handle) = std::thread::Builder::new()
            .name("slot-bgm".into())
            .spawn(move || worker_loop(ring, state, rhythm))
        {
            self.worker = Some(handle);
        }
    }
}

impl Drop for BgmPlayer {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.state;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            s.shutdown = true;
            s.desired.hard_stop = true;
            s.desired.active = false;
            cv.notify_all();
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

pub fn is_supported_audio(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.starts_with('.') {
        return false;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "wav" | "ogg" | "mp3"
    )
}

const KNOWN_PLATFORM_DIRS: [&str; 8] = [
    "gba", "gb", "gbc", "fc", "sfc", "md", "arcade", "neogeo",
];

fn sort_paths(out: &mut [PathBuf]) {
    out.sort_by(|a, b| {
        let ka = a.to_string_lossy().to_ascii_lowercase();
        let kb = b.to_string_lossy().to_ascii_lowercase();
        ka.cmp(&kb)
    });
}

fn find_platform_bgm_dir(root: &Path, platform: &str) -> Option<PathBuf> {
    let base = root.join("BGM");
    let direct = base.join(platform);
    if direct.is_dir() {
        return Some(direct);
    }
    let want = platform.to_ascii_lowercase();
    let entries = std::fs::read_dir(&base).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && entry
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                == want
        {
            return Some(path);
        }
    }
    None
}

fn collect_common_bgm(base: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            // Skip dedicated per-platform subfolders so common BGM stays separate.
            if KNOWN_PLATFORM_DIRS.contains(&name_str.to_ascii_lowercase().as_str()) {
                continue;
            }
            collect_audio(&path, out);
        } else if is_supported_audio(&path) {
            out.push(path);
        }
    }
}

/// Scan the effective BGM playlist for `platform`:
/// 1. If `<root>/BGM/<platform>/` exists and contains audio files, return `("platform:<platform>", tracks)`.
/// 2. Otherwise fall back to common `<root>/BGM/` files (excluding known platform subfolders), returning `("common", tracks)`.
pub fn scan_bgm_tracks_for_platform(
    root: &Path,
    platform: Option<&str>,
) -> (String, Vec<PathBuf>) {
    if let Some(plat) = platform {
        if let Some(pdir) = find_platform_bgm_dir(root, plat) {
            let mut out = Vec::new();
            collect_audio(&pdir, &mut out);
            if !out.is_empty() {
                sort_paths(&mut out);
                return (format!("platform:{}", plat.to_ascii_uppercase()), out);
            }
        }
    }
    let mut out = Vec::new();
    collect_common_bgm(&root.join("BGM"), &mut out);
    sort_paths(&mut out);
    ("common".to_string(), out)
}

pub fn scan_bgm_dir(root: &Path) -> Vec<PathBuf> {
    scan_bgm_tracks_for_platform(root, None).1
}

/// Validate a background-music file with the exact decoder the handheld uses.
///
/// Returns `(source sample rate, source channels)` after at least one block of
/// real PCM has been decoded. Used before a Web upload replaces a live file, so
/// a renamed text file or unsupported codec never ends up in the playlist.
#[cfg(feature = "media-inprocess")]
pub fn probe_bgm_file(path: &Path) -> Result<(u32, usize), String> {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(ext.as_str(), "wav" | "ogg" | "mp3") {
        return Err("仅支持 WAV、OGG、MP3 背景音乐".to_string());
    }
    let mut decoder = TrackDecoder::open(path)?;
    let mut samples = Vec::new();
    let frames = decoder.read_stereo(48_000, 512, &mut samples);
    if frames == 0 || samples.is_empty() {
        return Err("音频文件无法解码出有效声音".to_string());
    }
    Ok((decoder.src_rate, decoder.channels))
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
fn bgm_helper_error(err: String) -> String {
    if err.contains("media helper missing") || err.contains("failed to start") {
        eprintln!("slot: bgm: {err}");
        format!("BGM 解码组件缺失（linkslot-media）：{err}")
    } else {
        err
    }
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
pub fn probe_bgm_file(path: &Path) -> Result<(u32, usize), String> {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(ext.as_str(), "wav" | "ogg" | "mp3") {
        return Err("仅支持 WAV、OGG、MP3 背景音乐".to_string());
    }
    let abs = std::path::absolute(path).map_err(|e| format!("open: {e}"))?;
    let args: Vec<std::ffi::OsString> = vec![
        "probe-bgm".into(),
        "--path".into(),
        abs.into_os_string(),
    ];
    let mut info: Option<String> = None;
    crate::media_helper::run_helper(&args, crate::media_helper::idle_timeout(), |message| {
        if let crate::media_helper::HelperMessage::ProbeInfo(payload) = message {
            info = Some(payload);
        }
        Ok(true)
    })
    .map_err(bgm_helper_error)?;
    let Some(info) = info else {
        return Err("音频文件无法解码出有效声音".to_string());
    };
    let value: serde_json::Value =
        serde_json::from_str(&info).map_err(|e| format!("probe: {e}"))?;
    let rate = value
        .get("source_rate")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "probe: missing source_rate".to_string())? as u32;
    let channels = value
        .get("channels")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "probe: missing channels".to_string())? as usize;
    Ok((rate, channels))
}

#[cfg(not(any(feature = "media-inprocess", feature = "media-helper")))]
pub fn probe_bgm_file(_path: &Path) -> Result<(u32, usize), String> {
    Err("当前构建未启用背景音乐解码组件".to_string())
}

fn collect_audio(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_audio(&path, out);
        } else if is_supported_audio(&path) {
            out.push(path);
        }
    }
}

fn track_stem(path: &Path) -> Option<String> {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
}

struct Playlist {
    tracks: Vec<PathBuf>,
    index: usize,
    order: Vec<usize>,
    order_pos: usize,
    rng: u64,
}

impl Playlist {
    fn new() -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15)
            ^ 0xa076_1d64_78bd_642f;
        Self {
            tracks: Vec::new(),
            index: 0,
            order: Vec::new(),
            order_pos: 0,
            rng: seed.max(1),
        }
    }

    fn next_u64(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn set_tracks(&mut self, tracks: Vec<PathBuf>) {
        if self.tracks == tracks {
            return;
        }
        let prev = self.tracks.get(self.index).cloned();
        self.tracks = tracks;
        self.index = prev
            .as_ref()
            .and_then(|p| self.tracks.iter().position(|x| x == p))
            .unwrap_or(0);
        self.order.clear();
        self.order_pos = 0;
    }

    fn rebuild_shuffle(&mut self, avoid_first: Option<usize>) {
        let n = self.tracks.len();
        self.order = (0..n).collect();
        for i in (1..n).rev() {
            let j = (self.next_u64() as usize) % (i + 1);
            self.order.swap(i, j);
        }
        if n > 1 {
            if let Some(last) = avoid_first {
                if self.order[0] == last {
                    self.order.swap(0, n - 1);
                }
            }
        }
        self.order_pos = 0;
    }

    fn current(&self) -> Option<&PathBuf> {
        self.tracks.get(self.index)
    }

    fn advance(&mut self, mode: BgmPlayMode, manual_delta: i32) -> Option<&PathBuf> {
        let n = self.tracks.len();
        if n == 0 {
            return None;
        }
        if manual_delta != 0 {
            match mode {
                BgmPlayMode::Shuffle => {
                    if self.order.len() != n {
                        self.rebuild_shuffle(Some(self.index));
                    }
                    if manual_delta > 0 {
                        self.order_pos += 1;
                        if self.order_pos >= n {
                            self.rebuild_shuffle(Some(self.index));
                        }
                    } else if self.order_pos > 0 {
                        self.order_pos -= 1;
                    } else {
                        self.order_pos = n - 1;
                    }
                    self.index = self.order[self.order_pos];
                }
                BgmPlayMode::FolderLoop | BgmPlayMode::SingleLoop => {
                    let step = manual_delta.rem_euclid(n as i32) as usize;
                    self.index = (self.index + step) % n;
                }
            }
            return self.current();
        }
        match mode {
            BgmPlayMode::SingleLoop => self.current(),
            BgmPlayMode::FolderLoop => {
                self.index = (self.index + 1) % n;
                self.current()
            }
            BgmPlayMode::Shuffle => {
                if self.order.len() != n {
                    self.rebuild_shuffle(Some(self.index));
                } else {
                    self.order_pos += 1;
                    if self.order_pos >= n {
                        self.rebuild_shuffle(Some(self.index));
                    }
                }
                self.index = self.order[self.order_pos];
                self.current()
            }
        }
    }
}

#[cfg(feature = "media-inprocess")]
struct TrackDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    src_rate: u32,
    channels: usize,
    /// Interleaved stereo `f32` samples at `src_rate` ready for resampling.
    src_buf: Vec<f32>,
    /// Fractional frame cursor inside `src_buf` (in stereo frames).
    src_pos: f64,
}

#[cfg(feature = "media-inprocess")]
impl TrackDecoder {
    fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("open: {e}"))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| format!("probe: {e}"))?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| "no audio track".to_string())?;
        let track_id = track.id;
        let src_rate = track.codec_params.sample_rate.unwrap_or(44_100);
        let channels = track
            .codec_params
            .channels
            .map(|c| c.count())
            .unwrap_or(2)
            .max(1);
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("decoder: {e}"))?;
        Ok(Self {
            format,
            decoder,
            track_id,
            src_rate,
            channels,
            src_buf: Vec::new(),
            src_pos: 0.0,
        })
    }

    /// Decode and resample up to `frames` stereo frames at `out_rate` into `out` (interleaved L/R).
    /// Returns the number of stereo frames written (0 means EOF).
    fn read_stereo(&mut self, out_rate: u32, frames: usize, out: &mut Vec<f32>) -> usize {
        out.clear();
        let step = self.src_rate as f64 / out_rate.max(1) as f64;
        while out.len() / 2 < frames {
            let avail_frames = self.src_buf.len() / 2;
            let idx = self.src_pos as usize;
            if idx + 1 < avail_frames {
                let frac = (self.src_pos - idx as f64) as f32;
                let a = idx * 2;
                let b = (idx + 1) * 2;
                let l = self.src_buf[a] + (self.src_buf[b] - self.src_buf[a]) * frac;
                let r = self.src_buf[a + 1] + (self.src_buf[b + 1] - self.src_buf[a + 1]) * frac;
                out.push(l);
                out.push(r);
                self.src_pos += step;
                continue;
            }
            // Discard already-consumed frames before decoding the next packet.
            if idx > 0 && idx < avail_frames {
                self.src_buf.drain(..idx * 2);
                self.src_pos -= idx as f64;
            } else if idx >= avail_frames {
                self.src_buf.clear();
                self.src_pos = 0.0;
            }
            if !self.decode_next_packet() {
                // Flush the very last sample if one remains.
                if self.src_buf.len() >= 2 && (self.src_pos as usize) == 0 {
                    out.push(self.src_buf[0]);
                    out.push(self.src_buf[1]);
                    self.src_buf.clear();
                }
                break;
            }
        }
        out.len() / 2
    }

    fn decode_next_packet(&mut self) -> bool {
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(_)) => return false,
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(_) => return false,
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = *decoded.spec();
                    let ch = spec.channels.count().max(1);
                    self.src_rate = spec.rate;
                    self.channels = ch;
                    let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                    sbuf.copy_interleaved_ref(decoded);
                    let samples = sbuf.samples();
                    if ch == 1 {
                        self.src_buf.reserve(samples.len() * 2);
                        for &v in samples {
                            self.src_buf.push(v);
                            self.src_buf.push(v);
                        }
                    } else if ch == 2 {
                        self.src_buf.extend_from_slice(samples);
                    } else {
                        self.src_buf.reserve((samples.len() / ch) * 2);
                        for frame in samples.chunks_exact(ch) {
                            self.src_buf.push(frame[0]);
                            self.src_buf.push(frame[1]);
                        }
                    }
                    if !self.src_buf.is_empty() {
                        return true;
                    }
                }
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(_) => return false,
            }
        }
    }
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
struct MediaTrack {
    rx: Option<std::sync::mpsc::Receiver<Result<Vec<f32>, String>>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    first: Option<Vec<f32>>,
    eof: bool,
    src_rate: u32,
    channels: usize,
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
impl MediaTrack {
    fn open(path: &Path) -> Result<Self, String> {
        let abs = std::path::absolute(path).map_err(|e| format!("open: {e}"))?;
        let args: Vec<std::ffi::OsString> = vec![
            "bgm".into(),
            "--path".into(),
            abs.into_os_string(),
            "--out-rate".into(),
            "48000".into(),
            "--channels".into(),
            "2".into(),
            "--packet-frames".into(),
            CHUNK_FRAMES.to_string().into(),
        ];
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Vec<f32>, String>>(2);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_thread = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("slot-bgm-media".into())
            .spawn(move || {
                let result = crate::media_helper::run_helper_cancellable(
                    &args,
                    crate::media_helper::idle_timeout(),
                    &cancel_thread,
                    |message| match message {
                        crate::media_helper::HelperMessage::Frame(header, payload)
                            if header.kind == linkslot_media::proto::KIND_PCM =>
                        {
                            if payload.len() % 4 != 0 {
                                return Err("media helper bad PCM payload length".into());
                            }
                            let samples: Vec<f32> = payload
                                .chunks_exact(4)
                                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                                .collect();
                            match tx.send(Ok(samples)) {
                                Ok(()) => Ok(true),
                                Err(_) => Ok(false),
                            }
                        }
                        _ => Ok(true),
                    },
                );
                if let Err(err) = result {
                    let _ = tx.send(Err(err));
                }
            })
            .map_err(|e| format!("spawn bgm helper: {e}"))?;
        let mut track = Self {
            rx: Some(rx),
            cancel,
            thread: Some(thread),
            first: None,
            eof: false,
            src_rate: 48_000,
            channels: 2,
        };
        match track.recv_chunk() {
            Ok(Some(chunk)) => track.first = Some(chunk),
            Ok(None) => track.eof = true,
            Err(err) => {
                track.shutdown();
                return Err(err);
            }
        }
        Ok(track)
    }

    fn recv_chunk(&mut self) -> Result<Option<Vec<f32>>, String> {
        let Some(rx) = self.rx.as_ref() else {
            return Ok(None);
        };
        match rx.recv() {
            Ok(Ok(chunk)) => Ok(Some(chunk)),
            Ok(Err(err)) => Err(err),
            Err(_) => Ok(None),
        }
    }

    fn read_stereo(&mut self, _out_rate: u32, _frames: usize, out: &mut Vec<f32>) -> usize {
        out.clear();
        let chunk = if let Some(first) = self.first.take() {
            Some(first)
        } else if self.eof {
            None
        } else {
            match self.recv_chunk() {
                Ok(chunk) => chunk,
                Err(err) => {
                    eprintln!("slot: bgm: media helper: {err}");
                    self.eof = true;
                    None
                }
            }
        };
        if let Some(samples) = chunk {
            out.extend_from_slice(&samples);
            out.len() / 2
        } else {
            0
        }
    }

    fn shutdown(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.rx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
impl Drop for MediaTrack {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(feature = "media-inprocess")]
type DecodeSource = TrackDecoder;
#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
type DecodeSource = MediaTrack;
#[cfg(not(any(feature = "media-inprocess", feature = "media-helper")))]
struct DecodeSource;

#[cfg(not(any(feature = "media-inprocess", feature = "media-helper")))]
impl DecodeSource {
    fn open(_path: &Path) -> Result<Self, String> {
        Err("当前构建未启用背景音乐解码组件".to_string())
    }
    fn read_stereo(&mut self, _out_rate: u32, _frames: usize, out: &mut Vec<f32>) -> usize {
        out.clear();
        0
    }
}

fn effective_volume(bgm_volume: Option<u8>, master_volume: u8, muted: bool) -> u8 {
    if muted {
        return 0;
    }
    match bgm_volume {
        None => master_volume.min(100),
        Some(level) => (level.clamp(1, BGM_VOLUME_MAX) * 10).min(100),
    }
}

/// Pack live BGM rhythm state into a single `u32` for lock-free sharing with the LED PWM thread.
pub fn pack_rhythm_sample(active: bool, env_0_1000: u16, alt_mix_0_1000: u16) -> u32 {
    if !active {
        return 0;
    }
    (1u32 << 31)
        | ((u32::from(env_0_1000.min(1000))) << 16)
        | u32::from(alt_mix_0_1000.min(1000))
}

/// Unpack `(env, alt_mix)` in `0.0..=1.0`, or `None` when inactive.
pub fn unpack_rhythm_sample(raw: u32) -> Option<(f32, f32)> {
    if (raw & (1u32 << 31)) == 0 {
        return None;
    }
    let env = ((raw >> 16) & 0x7FF).min(1000) as f32 / 1000.0;
    let alt_mix = (raw & 0x7FF).min(1000) as f32 / 1000.0;
    Some((env, alt_mix))
}

/// Lightweight bass-weighted real-time beat & envelope tracker on decoded float PCM.
/// Zero FFT, ~4 multiply-adds per sample (< 0.03% CPU on H700).
struct RhythmTracker {
    lp_state: f32,
    prev_bass_rms: f32,
    slow_peak: f32,
    slow_floor: f32,
    env: f32,
    elapsed_ms: f32,
    last_beat_ms: f32,
    last_alt_flip_ms: f32,
    beat_count: u32,
    alt_target: f32,
    alt_mix: f32,
    delay_queue: VecDeque<(u16, u16)>,
}

impl RhythmTracker {
    fn new() -> Self {
        Self {
            lp_state: 0.0,
            prev_bass_rms: 0.0,
            slow_peak: 0.12,
            slow_floor: 0.01,
            env: 0.0,
            elapsed_ms: 0.0,
            last_beat_ms: -10_000.0,
            last_alt_flip_ms: 0.0,
            beat_count: 0,
            alt_target: 0.0,
            alt_mix: 0.0,
            delay_queue: VecDeque::with_capacity(8),
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn feed(&mut self, stereo_samples: &[f32], sample_rate: u32, fade_gain: f32) -> (u16, u16) {
        if stereo_samples.is_empty() || sample_rate == 0 {
            return (0, 0);
        }
        let frames = stereo_samples.len() / 2;
        let dt_ms = (frames as f32 * 1000.0) / sample_rate as f32;
        self.elapsed_ms += dt_ms;

        // 1-pole low-pass at ~180 Hz isolates kick/bass rhythm from mid/high melody.
        let alpha_lp = (2.0 * std::f32::consts::PI * 180.0 / sample_rate as f32).clamp(0.005, 0.25);
        let mut bass_sq = 0.0_f32;
        let mut high_sq = 0.0_f32;
        for frame in stereo_samples.chunks_exact(2) {
            let mono = (frame[0] + frame[1]) * 0.5;
            self.lp_state += alpha_lp * (mono - self.lp_state);
            let bass = self.lp_state;
            let high = mono - bass;
            bass_sq += bass * bass;
            high_sq += high * high;
        }
        let n = frames.max(1) as f32;
        let bass_rms = (bass_sq / n).sqrt();
        let high_rms = (high_sq / n).sqrt();
        let energy = bass_rms * 0.78 + high_rms * 0.22;

        // Adaptive AGC so quiet ambient tracks and loud compressed tracks both get full dynamic range.
        if energy > self.slow_peak {
            self.slow_peak += (energy - self.slow_peak) * 0.22;
        } else {
            let decay = (dt_ms / 2400.0).clamp(0.001, 0.05);
            self.slow_peak = (self.slow_peak + (energy - self.slow_peak) * decay).max(0.025);
        }
        if energy < self.slow_floor {
            self.slow_floor += (energy - self.slow_floor) * 0.15;
        } else {
            let rise = (dt_ms / 3200.0).clamp(0.001, 0.04);
            self.slow_floor += (energy - self.slow_floor) * rise;
        }

        let span = (self.slow_peak - self.slow_floor).max(0.025);
        let norm = ((energy - self.slow_floor) / span).clamp(0.0, 1.0);
        let flux = (bass_rms - self.prev_bass_rms).max(0.0) / self.slow_peak.max(0.025);
        self.prev_bass_rms = bass_rms;

        // Punchy attack (~25 ms) on beats, smooth musical breathing release (~220 ms).
        let target = if energy < 0.004 {
            0.0
        } else {
            (0.05 + norm * 0.58 + flux * 1.85).clamp(0.0, 1.0)
        };
        let alpha_env = if target > self.env {
            (dt_ms / 25.0).clamp(0.15, 0.75)
        } else {
            (dt_ms / 220.0).clamp(0.02, 0.25)
        };
        self.env += (target - self.env) * alpha_env;

        // Beat-triggered smooth red/green crossfade for Alternate mode.
        let since_beat = self.elapsed_ms - self.last_beat_ms;
        if flux > 0.24 && since_beat >= 320.0 {
            self.last_beat_ms = self.elapsed_ms;
            self.beat_count = self.beat_count.wrapping_add(1);
            if self.beat_count.is_multiple_of(2) {
                self.alt_target = if self.alt_target < 0.5 { 1.0 } else { 0.0 };
                self.last_alt_flip_ms = self.elapsed_ms;
            }
        } else if (self.elapsed_ms - self.last_alt_flip_ms) >= 2200.0 {
            self.alt_target = if self.alt_target < 0.5 { 1.0 } else { 0.0 };
            self.last_alt_flip_ms = self.elapsed_ms;
        }
        let crossfade_step = (dt_ms / 280.0).clamp(0.01, 0.25);
        if self.alt_mix < self.alt_target {
            self.alt_mix = (self.alt_mix + crossfade_step).min(self.alt_target);
        } else if self.alt_mix > self.alt_target {
            self.alt_mix = (self.alt_mix - crossfade_step).max(self.alt_target);
        }

        let env_u16 = ((self.env * fade_gain.clamp(0.0, 1.0)) * 1000.0).round().clamp(0.0, 1000.0) as u16;
        let alt_u16 = (self.alt_mix * 1000.0).round().clamp(0.0, 1000.0) as u16;
        (env_u16, alt_u16)
    }

    fn push_aligned(&mut self, sample: (u16, u16), queued_frames: usize) -> (u16, u16) {
        let target_delay = (queued_frames / CHUNK_FRAMES).clamp(1, 6);
        self.delay_queue.push_back(sample);
        while self.delay_queue.len() > target_delay {
            if let Some(s) = self.delay_queue.pop_front() {
                if self.delay_queue.len() == target_delay {
                    return s;
                }
            }
        }
        self.delay_queue.front().copied().unwrap_or(sample)
    }
}

fn dir_mtime(root: &Path, platform: Option<&str>) -> Option<SystemTime> {
    let root_m = std::fs::metadata(root.join("BGM"))
        .ok()
        .and_then(|m| m.modified().ok());
    let plat_m = platform
        .and_then(|p| find_platform_bgm_dir(root, p))
        .and_then(|d| std::fs::metadata(d).ok())
        .and_then(|m| m.modified().ok());
    match (root_m, plat_m) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn worker_loop(ring: Arc<Ring>, state: Arc<(Mutex<Shared>, Condvar)>, rhythm: Arc<AtomicU32>) {
    let mut playlist = Playlist::new();
    let mut decoder: Option<DecodeSource> = None;
    let mut fade_gain: f32 = 0.0;
    let mut fade_in_secs: f32 = FADE_IN_SECS;
    let mut float_buf: Vec<f32> = Vec::with_capacity(CHUNK_FRAMES * 2);
    let mut pcm_buf: Vec<i16> = Vec::with_capacity(CHUNK_FRAMES * 2);
    let mut consecutive_errors: usize = 0;
    let mut tracker = RhythmTracker::new();
    let mut active_scope = String::new();
    let mut last_platform: Option<String> = None;

    loop {
        let (desired, root, skip_delta, select_index) = {
            let (lock, cv) = &*state;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if s.shutdown {
                    return;
                }
                let need_work =
                    s.desired.active || (!s.desired.hard_stop && fade_gain > 0.0005);
                if need_work {
                    break;
                }
                // Parked: 0% CPU until shelf BGM becomes active again.
                fade_gain = 0.0;
                tracker.reset();
                rhythm.store(0, Ordering::Relaxed);
                s.skip_delta = 0;
                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
            let skip = std::mem::take(&mut s.skip_delta);
            let sel = s.select_index.take();
            (s.desired.clone(), s.root.clone(), skip, sel)
        };

        if desired.hard_stop {
            fade_gain = 0.0;
            tracker.reset();
            rhythm.store(0, Ordering::Relaxed);
            continue;
        }

        let Some(root) = root else {
            fade_gain = 0.0;
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };

        // Refresh track list when BGM/ (or active platform dir) mtime or platform changes.
        let plat_ref = desired.platform.as_deref();
        let mtime = dir_mtime(&root, plat_ref);
        let plat_changed = last_platform != desired.platform;
        let need_scan = plat_changed || {
            let (lock, _) = &*state;
            let s = lock.lock().unwrap_or_else(|e| e.into_inner());
            s.dir_mtime != mtime || (playlist.tracks.is_empty() && mtime.is_some())
        };
        if need_scan {
            last_platform = desired.platform.clone();
            let (scope, scanned) = scan_bgm_tracks_for_platform(&root, plat_ref);
            let scope_changed = !active_scope.is_empty() && scope != active_scope;
            active_scope = scope;
            if scope_changed || playlist.tracks != scanned {
                playlist.set_tracks(scanned.clone());
                consecutive_errors = 0;
                if scope_changed {
                    decoder = None;
                    fade_gain = 0.0;
                    fade_in_secs = SKIP_FADE_IN_SECS;
                }
            }
            let (lock, _) = &*state;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            s.tracks_cache = scanned;
            s.dir_mtime = mtime;
            if playlist.tracks.is_empty() {
                s.current_track = None;
                decoder = None;
            }
        }

        if playlist.tracks.is_empty() {
            fade_gain = 0.0;
            rhythm.store(0, Ordering::Relaxed);
            // Wait until directory or state changes (recheck every 1 s while on shelf).
            let (lock, cv) = &*state;
            let s = lock.lock().unwrap_or_else(|e| e.into_inner());
            let _ = cv.wait_timeout(s, Duration::from_secs(1));
            continue;
        }

        if let Some(idx) = select_index {
            if idx < playlist.tracks.len() {
                playlist.index = idx;
                let next_path = playlist.tracks[idx].clone();
                decoder = DecodeSource::open(&next_path).ok();
                fade_gain = 0.0;
                fade_in_secs = SKIP_FADE_IN_SECS;
                let (lock, _) = &*state;
                let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                s.current_track = track_stem(&next_path);
            }
        } else if skip_delta != 0 {
            if let Some(next_path) = playlist.advance(desired.mode, skip_delta) {
                let next_path = next_path.clone();
                decoder = DecodeSource::open(&next_path).ok();
                fade_gain = 0.0;
                fade_in_secs = SKIP_FADE_IN_SECS;
                let (lock, _) = &*state;
                let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                s.current_track = track_stem(&next_path);
            }
        }

        // Ensure a decoder is open.
        if decoder.is_none() {
            if consecutive_errors >= playlist.tracks.len() {
                // Every file in BGM/ failed to decode; park briefly instead of spinning.
                fade_gain = 0.0;
                let (lock, cv) = &*state;
                let s = lock.lock().unwrap_or_else(|e| e.into_inner());
                let _ = cv.wait_timeout(s, Duration::from_secs(2));
                consecutive_errors = 0;
                continue;
            }
            if let Some(path) = playlist.current().cloned() {
                match DecodeSource::open(&path) {
                    Ok(dec) => {
                        eprintln!(
                            "slot: bgm: playing {} ({} Hz, {} ch)",
                            path.display(),
                            dec.src_rate,
                            dec.channels
                        );
                        decoder = Some(dec);
                        consecutive_errors = 0;
                        let (lock, _) = &*state;
                        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                        s.current_track = track_stem(&path);
                    }
                    Err(e) => {
                        eprintln!("slot: bgm: skip {}: {e}", path.display());
                        consecutive_errors += 1;
                        playlist.advance(desired.mode, 1);
                        continue;
                    }
                }
            }
        }

        let rate = ring.sample_rate();
        if rate == 0 {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }

        // Pace smoothly below ring capacity so SFX (`ring.mix`) always fits cleanly.
        if ring.queued_frames() >= TARGET_QUEUED_FRAMES {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }

        let frames = match decoder.as_mut() {
            Some(dec) => dec.read_stereo(rate, CHUNK_FRAMES, &mut float_buf),
            None => 0,
        };

        if frames == 0 {
            // End of track: advance according to play mode.
            decoder = None;
            playlist.advance(desired.mode, 0);
            fade_in_secs = FADE_IN_SECS;
            continue;
        }

        // Update real-time bass/envelope tracker on raw decoded float audio before volume scaling.
        let eff_vol = effective_volume(desired.bgm_volume, desired.master_volume, desired.muted);
        if (desired.active || fade_gain > 0.01) && eff_vol > 0 {
            let raw_sample = tracker.feed(&float_buf, rate, fade_gain);
            let aligned = tracker.push_aligned(raw_sample, ring.queued_frames());
            rhythm.store(
                pack_rhythm_sample(true, aligned.0, aligned.1),
                Ordering::Relaxed,
            );
        } else {
            rhythm.store(0, Ordering::Relaxed);
        }

        // Apply per-sample fade envelope, then perceptual volume curve.
        let target_fade = if desired.active { 1.0_f32 } else { 0.0_f32 };
        let step = if desired.active {
            1.0 / (fade_in_secs * rate as f32).max(1.0)
        } else {
            1.0 / (FADE_OUT_SECS * rate as f32).max(1.0)
        };

        pcm_buf.clear();
        for frame in float_buf.chunks_exact(2) {
            if fade_gain < target_fade {
                fade_gain = (fade_gain + step).min(target_fade);
            } else if fade_gain > target_fade {
                fade_gain = (fade_gain - step).max(target_fade);
            }
            let l = (frame[0] * fade_gain * 32767.0).clamp(-32768.0, 32767.0) as i16;
            let r = (frame[1] * fade_gain * 32767.0).clamp(-32768.0, 32767.0) as i16;
            pcm_buf.push(l);
            pcm_buf.push(r);
        }

        if desired.active {
            fade_in_secs = FADE_IN_SECS;
        }

        crate::audio::volume::apply(&mut pcm_buf, eff_vol);
        ring.clear_priming();
        ring.push(&pcm_buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_extensions_and_hidden_filter() {
        assert!(is_supported_audio(Path::new("01_theme.wav")));
        assert!(is_supported_audio(Path::new("02_loop.OGG")));
        assert!(is_supported_audio(Path::new("03_chiptune.Mp3")));
        assert!(!is_supported_audio(Path::new("._01_theme.wav")));
        assert!(!is_supported_audio(Path::new(".hidden.mp3")));
        assert!(!is_supported_audio(Path::new("readme.txt")));
    }

    #[test]
    fn background_music_probe_accepts_playable_wav_and_rejects_junk() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("theme.wav");
        let pcm = vec![0i16; 800];
        std::fs::write(&good, crate::audio::switch_sfx::encode_wav_mono_48k(&pcm)).unwrap();
        assert!(probe_bgm_file(&good).is_ok());

        let junk = dir.path().join("junk.mp3");
        std::fs::write(&junk, b"this is not an audio stream").unwrap();
        assert!(probe_bgm_file(&junk).is_err());

        let unsupported = dir.path().join("theme.flac");
        std::fs::write(&unsupported, b"anything").unwrap();
        assert!(probe_bgm_file(&unsupported).is_err());
    }

    #[test]
    fn playlist_modes_folder_single_and_shuffle() {
        let mut pl = Playlist::new();
        pl.set_tracks(vec![
            PathBuf::from("a.ogg"),
            PathBuf::from("b.ogg"),
            PathBuf::from("c.ogg"),
        ]);
        assert_eq!(pl.current().unwrap(), Path::new("a.ogg"));
        // SingleLoop stays on a.ogg on auto-advance.
        assert_eq!(
            pl.advance(BgmPlayMode::SingleLoop, 0).unwrap(),
            Path::new("a.ogg")
        );
        // FolderLoop advances sequentially and wraps.
        assert_eq!(
            pl.advance(BgmPlayMode::FolderLoop, 0).unwrap(),
            Path::new("b.ogg")
        );
        assert_eq!(
            pl.advance(BgmPlayMode::FolderLoop, 0).unwrap(),
            Path::new("c.ogg")
        );
        assert_eq!(
            pl.advance(BgmPlayMode::FolderLoop, 0).unwrap(),
            Path::new("a.ogg")
        );
        // Shuffle visits all 3 tracks in a cycle without repeats.
        let mut seen = std::collections::HashSet::new();
        for _ in 0..3 {
            let p = pl.advance(BgmPlayMode::Shuffle, 0).unwrap().clone();
            seen.insert(p);
        }
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn effective_volume_follow_and_independent() {
        // Default (None) follows system volume
        assert_eq!(effective_volume(None, 42, false), 42);
        assert_eq!(effective_volume(None, 42, true), 0);
        // 1..=10 is independent of system volume (10 = 100%)
        assert_eq!(effective_volume(Some(10), 20, false), 100);
        assert_eq!(effective_volume(Some(5), 100, false), 50);
        assert_eq!(effective_volume(Some(1), 80, false), 10);
        // Physical mute still silences independent BGM
        assert_eq!(effective_volume(Some(10), 20, true), 0);
    }

    #[test]
    fn rhythm_tracker_envelope_tracks_beats_and_packs_cleanly() {
        let mut tracker = RhythmTracker::new();
        let rate = 48_000_u32;
        let quiet = vec![0.01_f32; CHUNK_FRAMES * 2];
        // Low-frequency ~90 Hz sine burst simulating a kick drum hit.
        let mut kick = Vec::with_capacity(CHUNK_FRAMES * 2);
        for i in 0..CHUNK_FRAMES {
            let v = (2.0 * std::f32::consts::PI * 90.0 * i as f32 / rate as f32).sin() * 0.7;
            kick.push(v);
            kick.push(v);
        }
        let mut quiet_env = 0;
        for _ in 0..30 {
            quiet_env = tracker.feed(&quiet, rate, 1.0).0;
        }
        let mut beat_env = 0;
        for _ in 0..4 {
            beat_env = tracker.feed(&kick, rate, 1.0).0;
        }
        assert!(
            beat_env > quiet_env + 250,
            "expected kick hit to raise envelope sharply: quiet={quiet_env}, beat={beat_env}"
        );
        let packed = pack_rhythm_sample(true, beat_env, 500);
        let (env, alt) = unpack_rhythm_sample(packed).unwrap();
        assert!((env - beat_env as f32 / 1000.0).abs() < 0.002);
        assert!((alt - 0.5).abs() < 0.002);
        assert!(unpack_rhythm_sample(0).is_none());
    }

    #[test]
    fn per_platform_bgm_folder_and_common_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("BGM/GBA")).unwrap();
        std::fs::create_dir_all(root.join("BGM/FC")).unwrap();
        std::fs::write(root.join("BGM/common.ogg"), b"").unwrap();
        std::fs::write(root.join("BGM/GBA/gba_theme.mp3"), b"").unwrap();

        // GBA uses its own folder exclusively
        let (scope_gba, tracks_gba) = scan_bgm_tracks_for_platform(root, Some("GBA"));
        assert_eq!(scope_gba, "platform:GBA");
        assert_eq!(tracks_gba.len(), 1);
        assert!(tracks_gba[0].ends_with("gba_theme.mp3"));

        // FC folder is empty -> falls back to common BGM (excluding GBA subfolder)
        let (scope_fc, tracks_fc) = scan_bgm_tracks_for_platform(root, Some("FC"));
        assert_eq!(scope_fc, "common");
        assert_eq!(tracks_fc.len(), 1);
        assert!(tracks_fc[0].ends_with("common.ogg"));

        // Recents/Favorites (None) -> common BGM
        let (scope_none, tracks_none) = scan_bgm_tracks_for_platform(root, None);
        assert_eq!(scope_none, "common");
        assert_eq!(tracks_none.len(), 1);
    }

    #[test]
    fn bgm_worker_streams_decoded_chunks_in_both_backends() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("BGM")).unwrap();
        let wav = crate::audio::switch_sfx::encode_wav_mono_48k(&vec![4096i16; 2400]);
        std::fs::write(dir.path().join("BGM/theme.wav"), wav).unwrap();
        let ring = Arc::new(Ring::new(crate::audio::ring_capacity(48_000)));
        ring.reopen(48_000);
        let mut player = BgmPlayer::new(ring.clone());
        let mut desired = BgmDesired::default();
        desired.active = true;
        desired.bgm_volume = Some(10);
        desired.master_volume = 100;
        player.update(Some(dir.path()), desired.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut sink = vec![0i16; 2048];
        while std::time::Instant::now() < deadline && !player.is_rhythm_active() {
            ring.fill(&mut sink);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(player.is_rhythm_active(), "worker did not feed decoded audio");
        desired.active = false;
        player.update(Some(dir.path()), desired);
    }
}
