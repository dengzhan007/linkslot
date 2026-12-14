use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slot_store::{BgmPlayMode, BGM_VOLUME_MAX};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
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

    /// Current estimated breathing period (400..=2400 ms) from live BGM rhythm/energy,
    /// or `None` when shelf BGM is stopped or fading out.
    pub fn rhythm_period_ms(&self) -> Option<u32> {
        let v = self.rhythm_period_ms.load(Ordering::Relaxed);
        if v == 0 { None } else { Some(v) }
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

pub fn scan_bgm_dir(root: &Path) -> Vec<PathBuf> {
    let dir = root.join("BGM");
    let mut out = Vec::new();
    collect_audio(&dir, &mut out);
    out.sort_by(|a, b| {
        let ka = a.to_string_lossy().to_ascii_lowercase();
        let kb = b.to_string_lossy().to_ascii_lowercase();
        ka.cmp(&kb)
    });
    out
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

fn effective_volume(bgm_volume: Option<u8>, master_volume: u8, muted: bool) -> u8 {
    if muted {
        return 0;
    }
    match bgm_volume {
        None => master_volume.min(100),
        Some(level) => (level.clamp(1, BGM_VOLUME_MAX) * 10).min(100),
    }
}

/// Lightweight beat/energy tracker operating on already-decoded float PCM chunks.
/// Costs a few dozen multiply-adds per 10ms chunk (~0.02% CPU on H700).
struct RhythmTracker {
    avg_rms: f32,
    fast_rms: f32,
    elapsed_ms: f32,
    last_beat_ms: f32,
    beat_interval_ms: f32,
    has_beat: bool,
}

impl RhythmTracker {
    fn new() -> Self {
        Self {
            avg_rms: 0.08,
            fast_rms: 0.08,
            elapsed_ms: 0.0,
            last_beat_ms: -10_000.0,
            beat_interval_ms: 600.0,
            has_beat: false,
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn feed(&mut self, stereo_samples: &[f32], sample_rate: u32) -> u32 {
        if stereo_samples.is_empty() || sample_rate == 0 {
            return 1400;
        }
        let frames = stereo_samples.len() / 2;
        let dt_ms = (frames as f32 * 1000.0) / sample_rate as f32;
        self.elapsed_ms += dt_ms;

        let mut sum_sq = 0.0_f32;
        for &s in stereo_samples {
            sum_sq += s * s;
        }
        let rms = (sum_sq / stereo_samples.len() as f32).sqrt();

        // Fast (~60ms) and slow (~1500ms) exponential moving averages.
        let alpha_fast = (dt_ms / 60.0).clamp(0.05, 0.5);
        let alpha_slow = (dt_ms / 1500.0).clamp(0.002, 0.05);
        self.fast_rms += (rms - self.fast_rms) * alpha_fast;
        self.avg_rms += (rms - self.avg_rms) * alpha_slow;

        let since_beat = self.elapsed_ms - self.last_beat_ms;
        if self.fast_rms > self.avg_rms * 1.32 && self.fast_rms > 0.035 && since_beat >= 250.0 {
            if self.last_beat_ms > 0.0 && since_beat <= 1500.0 {
                if self.has_beat {
                    self.beat_interval_ms = self.beat_interval_ms * 0.72 + since_beat * 0.28;
                } else {
                    self.beat_interval_ms = since_beat;
                    self.has_beat = true;
                }
            }
            self.last_beat_ms = self.elapsed_ms;
        }

        // If clear beats were detected in the last 2.5 s, breathe at ~2 beats per cycle;
        // otherwise smoothly map sustained energy (ambient/orchestral tracks) to 600..=2200 ms.
        let period = if self.has_beat && (self.elapsed_ms - self.last_beat_ms) <= 2500.0 {
            (self.beat_interval_ms * 2.0).clamp(400.0, 2400.0)
        } else {
            let energy_norm = (self.avg_rms / 0.25).clamp(0.0, 1.0);
            (2200.0 - energy_norm * 1600.0).clamp(600.0, 2200.0)
        };
        period.round() as u32
    }
}

fn dir_mtime(root: &Path) -> Option<SystemTime> {
    std::fs::metadata(root.join("BGM"))
        .ok()
        .and_then(|m| m.modified().ok())
}

fn worker_loop(ring: Arc<Ring>, state: Arc<(Mutex<Shared>, Condvar)>, rhythm: Arc<AtomicU32>) {
    let mut playlist = Playlist::new();
    let mut decoder: Option<TrackDecoder> = None;
    let mut fade_gain: f32 = 0.0;
    let mut fade_in_secs: f32 = FADE_IN_SECS;
    let mut float_buf: Vec<f32> = Vec::with_capacity(CHUNK_FRAMES * 2);
    let mut pcm_buf: Vec<i16> = Vec::with_capacity(CHUNK_FRAMES * 2);
    let mut consecutive_errors: usize = 0;
    let mut tracker = RhythmTracker::new();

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

        // Refresh track list when BGM/ directory mtime changes (or on first scan).
        let mtime = dir_mtime(&root);
        let need_scan = {
            let (lock, _) = &*state;
            let s = lock.lock().unwrap_or_else(|e| e.into_inner());
            s.dir_mtime != mtime || (playlist.tracks.is_empty() && mtime.is_some())
        };
        if need_scan {
            let scanned = scan_bgm_dir(&root);
            playlist.set_tracks(scanned.clone());
            consecutive_errors = 0;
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
                decoder = TrackDecoder::open(&next_path).ok();
                fade_gain = 0.0;
                fade_in_secs = SKIP_FADE_IN_SECS;
                let (lock, _) = &*state;
                let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                s.current_track = track_stem(&next_path);
            }
        } else if skip_delta != 0 {
            if let Some(next_path) = playlist.advance(desired.mode, skip_delta) {
                let next_path = next_path.clone();
                decoder = TrackDecoder::open(&next_path).ok();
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
                match TrackDecoder::open(&path) {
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

        // Update rhythm estimator on raw decoded float audio before volume scaling.
        let eff_vol = effective_volume(desired.bgm_volume, desired.master_volume, desired.muted);
        if desired.active && eff_vol > 0 && fade_gain > 0.05 {
            let period_ms = tracker.feed(&float_buf, rate);
            rhythm.store(period_ms, Ordering::Relaxed);
        } else if !desired.active || eff_vol == 0 {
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
    fn rhythm_tracker_responds_to_tempo() {
        let mut tracker = RhythmTracker::new();
        let rate = 48_000_u32;
        let quiet = vec![0.02_f32; CHUNK_FRAMES * 2];
        let loud = vec![0.6_f32; CHUNK_FRAMES * 2];
        let mut period = 0;
        // Simulate ~120 BPM (500ms per beat = ~47 chunks)
        for i in 0..240 {
            let buf = if i % 47 < 3 { &loud } else { &quiet };
            period = tracker.feed(buf, rate);
        }
        assert!(
            (700..=1300).contains(&period),
            "expected ~1000ms breathing period for 120 BPM, got {period}"
        );
    }
}
