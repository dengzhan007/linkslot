//! PaperPlane device-side GBA BIOS intro playback and frame rendering.
//!
//! The shared configuration, mask and offline-bake logic lives in
//! `slot_card_ops::boot_intro`; this module re-exports it and adds the
//! frontend-only pieces that depend on `slot-gfx` and the audio ring.

pub use slot_card_ops::boot_intro::*;

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::{Duration, Instant};

/// Decode an `SBAN` v1 RLE-encoded RGB565 frame into `out`.
pub fn rle_decode_rgb565(encoded: &[u8], expected_pixels: usize, out: &mut Vec<u16>) -> bool {
    out.clear();
    out.reserve(expected_pixels);
    let mut i = 0usize;
    while i < encoded.len() && out.len() < expected_pixels {
        let ctrl = encoded[i];
        i += 1;
        if ctrl & 0x80 != 0 {
            let run = (ctrl & 0x7f) as usize + 1;
            if i + 2 > encoded.len() || out.len() + run > expected_pixels {
                return false;
            }
            let px = u16::from_le_bytes([encoded[i], encoded[i + 1]]);
            i += 2;
            out.resize(out.len() + run, px);
        } else {
            let lit = ctrl as usize + 1;
            let bytes = lit * 2;
            if i + bytes > encoded.len() || out.len() + lit > expected_pixels {
                return false;
            }
            for chunk in encoded[i..i + bytes].chunks_exact(2) {
                out.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
            i += bytes;
        }
    }
    out.len() == expected_pixels
}

/// Aspect-preserving centered destination rectangle `(off_x, off_y, fit_w, fit_h)`
/// for fitting `src_w × src_h` (e.g. 240×160 GBA 3:2) into `dst_w × dst_h`
/// (3:2, 4:3, 1:1, 16:9, ...) without stretching.
pub fn fit_aspect_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (u32, u32, u32, u32) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return (0, 0, dst_w, dst_h);
    }
    let (fit_w, fit_h) = if (dst_w as u64) * (src_h as u64) <= (dst_h as u64) * (src_w as u64) {
        let h = ((dst_w as u64 * src_h as u64 + (src_w as u64) / 2) / src_w as u64)
            .clamp(1, dst_h as u64) as u32;
        (dst_w, h)
    } else {
        let w = ((dst_h as u64 * src_w as u64 + (src_h as u64) / 2) / src_h as u64)
            .clamp(1, dst_w as u64) as u32;
        (w, dst_h)
    };
    let off_x = (dst_w - fit_w) / 2;
    let off_y = (dst_h - fit_h) / 2;
    (off_x, off_y, fit_w, fit_h)
}

/// Sample the animation frame's background color from its 4 corners (majority
/// vote, falling back to top-left) so uncovered letterbox/pillarbox borders on
/// non-3:2 panels seamlessly match the animation's live background color.
pub fn frame_bg_rgb565(pixels: &[u16], w: usize, h: usize) -> u16 {
    if w == 0 || h == 0 || pixels.len() < w * h {
        return 0;
    }
    let corners = [
        pixels[0],
        pixels[w - 1],
        pixels[(h - 1) * w],
        pixels[h * w - 1],
    ];
    let mut best = corners[0];
    let mut best_count = 0usize;
    for &c in &corners {
        let count = corners.iter().filter(|&&x| x == c).count();
        if count > best_count {
            best_count = count;
            best = c;
        }
    }
    best
}

#[inline]
fn rgb565_to_rgba(p: u16) -> [u8; 4] {
    let r5 = ((p >> 11) & 0x1f) as u8;
    let g6 = ((p >> 5) & 0x3f) as u8;
    let b5 = (p & 0x1f) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
        255,
    ]
}

/// Fast GBA LCD color-correction fallback for `.anim` caches baked before
/// `mgba_color_correction = "Auto"` was fixed. Uses lookup tables so it runs
/// in <0.3 ms per 240×160 frame on Cortex-A53.
struct GbaColorLut {
    to_lin: [f32; 256],
    to_srgb: [u8; 1024],
}

impl GbaColorLut {
    fn new() -> Self {
        let mut to_lin = [0.0f32; 256];
        for (i, slot) in to_lin.iter_mut().enumerate() {
            *slot = (i as f32 / 255.0).powf(2.7);
        }
        let mut to_srgb = [0u8; 1024];
        for (i, slot) in to_srgb.iter_mut().enumerate() {
            *slot = ((i as f32 / 1023.0).powf(1.0 / 2.2) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
        Self { to_lin, to_srgb }
    }

    #[inline]
    fn correct(&self, rgba: [u8; 4]) -> [u8; 4] {
        let r = self.to_lin[rgba[0] as usize];
        let g = self.to_lin[rgba[1] as usize];
        let b = self.to_lin[rgba[2] as usize];
        let nr = ((0.84 * r + 0.12 * g + 0.04 * b) * 1023.0).clamp(0.0, 1023.0) as usize;
        let ng = ((0.08 * r + 0.72 * g + 0.20 * b) * 1023.0).clamp(0.0, 1023.0) as usize;
        let nb = ((0.04 * r + 0.14 * g + 0.82 * b) * 1023.0).clamp(0.0, 1023.0) as usize;
        [self.to_srgb[nr], self.to_srgb[ng], self.to_srgb[nb], 255]
    }
}

/// Render one decoded RGB565 boot-animation frame into a full-panel RGBA8888
/// buffer: preserves aspect ratio (never stretches), fills uncovered margins
/// with the frame's sampled corner background color, applies optional runtime
/// GBA LCD color correction, applies the selected shader
/// (`none`/`scanlines`/`grid`/`lcd3x`), and composites an optional
/// screen-native `SBMK` v1 mask.
#[allow(clippy::too_many_arguments)]
pub fn render_anim_frame_rgba(
    src: &[u16],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    shader: &str,
    apply_color_correction: bool,
    mask_sbmk_pixels: Option<&[u8]>,
    out_rgba: &mut Vec<u8>,
) {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src.len() < sw * sh {
        return;
    }
    let total_bytes = dw * dh * 4;
    out_rgba.resize(total_bytes, 0);

    let color_lut = apply_color_correction.then(GbaColorLut::new);
    let map_px = |p: u16| -> [u8; 4] {
        let rgba = rgb565_to_rgba(p);
        match color_lut.as_ref() {
            Some(lut) => lut.correct(rgba),
            None => rgba,
        }
    };

    // Fill the entire panel with the frame's live background color so non-3:2
    // panels (4:3, 1:1, 16:9) blend seamlessly with zero harsh black bars.
    let bg = map_px(frame_bg_rgb565(src, sw, sh));
    for px in out_rgba.chunks_exact_mut(4) {
        px.copy_from_slice(&bg);
    }

    let (off_x, off_y, fit_w, fit_h) = fit_aspect_rect(src_w, src_h, dst_w, dst_h);
    let ox = off_x as usize;
    let oy = off_y as usize;
    let fw = fit_w as usize;
    let fh = fit_h as usize;
    let x_lut: Vec<usize> = (0..fw).map(|x| (x * sw) / fw).collect();
    let use_scanlines = shader == "scanlines";
    let use_grid = shader == "grid";
    let use_lcd3x = shader == "lcd3x";

    // Precompute real LCD3x subpixel + scanline modulation tables from
    // `slot_gfx::lcd3x_factors` so the inner pixel loop stays pure integer.
    let (lcd3x_x, lcd3x_y): (Vec<[u16; 3]>, Vec<u16>) = if use_lcd3x {
        let base_y = slot_gfx::lcd3x_factors(0.0, 0.25)[0].max(1e-4);
        let xs = (0..fw)
            .map(|dx| {
                let x = (dx as f32 + 0.5) * (sw as f32) / (fw as f32);
                slot_gfx::lcd3x_factors(x, 0.25)
                    .map(|v| (v * 256.0).round().clamp(0.0, 256.0) as u16)
            })
            .collect();
        let ys = (0..fh)
            .map(|dy| {
                let y = (dy as f32 + 0.5) * (sh as f32) / (fh as f32);
                let yf = slot_gfx::lcd3x_factors(0.0, y)[0] / base_y;
                (yf * 256.0).round().clamp(0.0, 256.0) as u16
            })
            .collect();
        (xs, ys)
    } else {
        (Vec::new(), Vec::new())
    };

    let mut src_row_rgba = vec![[0u8; 4]; sw];
    let mut last_sy = usize::MAX;
    for dy in 0..fh {
        let sy = (dy * sh) / fh;
        if sy != last_sy {
            let srow = &src[sy * sw..(sy + 1) * sw];
            for (dst_px, &src_px) in src_row_rgba.iter_mut().zip(srow.iter()) {
                *dst_px = map_px(src_px);
            }
            last_sy = sy;
        }
        let drow = &mut out_rgba[((oy + dy) * dw + ox) * 4..((oy + dy) * dw + ox + fw) * 4];
        let scan_dim = use_scanlines && (dy & 1) == 1;
        let grid_y = use_grid && dy > 0 && ((dy - 1) * sh) / fh != sy;
        let yf = if use_lcd3x { lcd3x_y[dy] as u32 } else { 256 };
        for dx in 0..fw {
            let sx = x_lut[dx];
            let mut rgba = src_row_rgba[sx];
            if use_lcd3x {
                let xf = lcd3x_x[dx];
                rgba[0] = ((rgba[0] as u32 * xf[0] as u32 * yf) >> 16) as u8;
                rgba[1] = ((rgba[1] as u32 * xf[1] as u32 * yf) >> 16) as u8;
                rgba[2] = ((rgba[2] as u32 * xf[2] as u32 * yf) >> 16) as u8;
            } else if scan_dim {
                rgba[0] = ((rgba[0] as u16 * 170) >> 8) as u8;
                rgba[1] = ((rgba[1] as u16 * 170) >> 8) as u8;
                rgba[2] = ((rgba[2] as u16 * 170) >> 8) as u8;
            } else if grid_y || (use_grid && dx > 0 && x_lut[dx - 1] != sx) {
                rgba[0] = ((rgba[0] as u16 * 178) >> 8) as u8;
                rgba[1] = ((rgba[1] as u16 * 178) >> 8) as u8;
                rgba[2] = ((rgba[2] as u16 * 178) >> 8) as u8;
            }
            let off = dx * 4;
            drow[off..off + 4].copy_from_slice(&rgba);
        }
    }

    if let Some(mask) = mask_sbmk_pixels {
        if mask.len() == total_bytes {
            for (d, m) in out_rgba.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                let inv_a = m[3] as u16;
                if inv_a == 255 {
                    continue;
                }
                if inv_a == 0 {
                    d[0] = m[0];
                    d[1] = m[1];
                    d[2] = m[2];
                    d[3] = 255;
                } else {
                    d[0] = m[0].saturating_add(((d[0] as u16 * inv_a + 127) / 255) as u8);
                    d[1] = m[1].saturating_add(((d[1] as u16 * inv_a + 127) / 255) as u8);
                    d[2] = m[2].saturating_add(((d[2] as u16 * inv_a + 127) / 255) as u8);
                    d[3] = 255;
                }
            }
        }
    }
}

#[cfg(unix)]
fn parse_sban(data: &[u8]) -> Option<(u16, u16, u16, u32, Vec<std::ops::Range<usize>>)> {
    if data.len() < 20 || &data[0..4] != b"SBAN" || u16::from_le_bytes([data[4], data[5]]) != 1 {
        return None;
    }
    let w = u16::from_le_bytes([data[6], data[7]]);
    let h = u16::from_le_bytes([data[8], data[9]]);
    let fps = u16::from_le_bytes([data[10], data[11]]).max(1);
    let count = u16::from_le_bytes([data[12], data[13]]) as usize;
    let flags = u32::from_le_bytes([data[16], data[17], data[18], data[19]]);
    let mut pos = 20usize;
    let mut frames = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 4 > data.len() {
            return None;
        }
        let len = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
            as usize;
        pos += 4;
        if pos + len > data.len() {
            return None;
        }
        frames.push(pos..pos + len);
        pos += len;
    }
    Some((w, h, fps, flags, frames))
}

#[cfg(unix)]
fn parse_wav_pcm(data: &[u8]) -> Option<Vec<i16>> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        pos += 8;
        if id == b"data" {
            let end = (pos + size).min(data.len());
            let payload = &data[pos..end];
            let mut pcm = Vec::with_capacity(payload.len() / 2);
            for chunk in payload.chunks_exact(2) {
                pcm.push(i16::from_le_bytes([chunk[0], chunk[1]]));
            }
            return Some(pcm);
        }
        pos = pos.saturating_add(size + (size & 1));
    }
    None
}

#[cfg(unix)]
fn load_sbmk_mask(path: &Path, panel_w: u32, panel_h: u32) -> Option<Vec<u8>> {
    let data = fs::read(path).ok()?;
    if data.len() < 12 || &data[0..4] != b"SBMK" || u16::from_le_bytes([data[4], data[5]]) != 1 {
        return None;
    }
    let w = u16::from_le_bytes([data[6], data[7]]) as u32;
    let h = u16::from_le_bytes([data[8], data[9]]) as u32;
    let expected = (w as usize) * (h as usize) * 4;
    if w != panel_w || h != panel_h || data.len() < 12 + expected {
        return None;
    }
    Some(data[12..12 + expected].to_vec())
}

/// Frontend-rendered GBA BIOS boot animation player for PaperPlane.
///
/// Owns `KmsDumbDisplay` on a background thread while the main thread runs
/// `scan`, `fonts`, `Session::boot_with`, `EarlyBootPrebake`, and Panfrost/EGL
/// preload in parallel, then returns `KmsDumbDisplay` still scanning out the
/// final BIOS frame for zero-flash atomic handoff to OpenGL.
#[cfg(unix)]
pub struct PaperPlaneIntroPlayer {
    handle: Option<std::thread::JoinHandle<slot_gfx::KmsDumbDisplay>>,
}

#[cfg(unix)]
impl PaperPlaneIntroPlayer {
    pub fn spawn(
        root: PathBuf,
        cfg: BootIntroConfig,
        mut dumb: slot_gfx::KmsDumbDisplay,
        ring: std::sync::Arc<crate::audio::Ring>,
        fast_resume: bool,
    ) -> Result<Self, slot_gfx::KmsDumbDisplay> {
        let anim_bytes = match fs::read(root.join(ANIM_REL)) {
            Ok(b) => b,
            Err(_) => return Err(dumb),
        };
        let Some((src_w, src_h, fps, sban_flags, frame_ranges)) = parse_sban(&anim_bytes) else {
            return Err(dumb);
        };
        if frame_ranges.is_empty() {
            return Err(dumb);
        }
        let wav_pcm = fs::read(root.join(WAV_REL))
            .ok()
            .and_then(|b| parse_wav_pcm(&b));
        let effective_vol = match cfg.volume_mode {
            BootVolumeMode::Fixed => cfg.volume.min(100),
            BootVolumeMode::System => {
                let state = slot_store::read_slot_state(&root);
                if state.muted {
                    0
                } else {
                    state.volume.min(100)
                }
            }
        };
        let apply_color_correction =
            cfg.color_correction && (sban_flags & SBAN_FLAG_COLOR_BAKED) == 0;
        let (panel_w, panel_h) = dumb.size();
        let mask = if cfg.mask != "none" {
            load_sbmk_mask(&root.join(MASK_REL), panel_w, panel_h)
        } else {
            None
        };
        eprintln!(
            "slot: boot intro: {}x{}@{} -> {}x{}, shader={}, cc={} (rt={}), vol={}, mask={}",
            src_w,
            src_h,
            fps,
            panel_w,
            panel_h,
            cfg.shader,
            cfg.color_correction,
            apply_color_correction,
            effective_vol,
            mask.is_some()
        );
        let spawned = std::thread::Builder::new()
            .name("slot-boot-intro".into())
            .spawn(move || {
                let stop_audio = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                if let Some(mut pcm) = wav_pcm {
                    if effective_vol > 0 {
                        crate::audio::volume::apply(&mut pcm, effective_vol);
                        let peak = pcm.iter().fold(0i32, |m, &s| m.max((s as i32).abs()));
                        let total_frames = pcm.len() / 2;
                        let stop = stop_audio.clone();
                        let _ = std::thread::Builder::new()
                            .name("slot-boot-intro-audio".into())
                            .spawn(move || {
                                // Wait for ALSA `deferred_opened_sink` to finish reopening the
                                // ring at 48 kHz so `Ring::reopen` never wipes our chime.
                                let wait_start = Instant::now();
                                while ring.sample_rate() == 0
                                    && !stop.load(std::sync::atomic::Ordering::Relaxed)
                                    && wait_start.elapsed() < Duration::from_millis(3500)
                                {
                                    std::thread::sleep(Duration::from_millis(5));
                                }
                                let wait_ms = wait_start.elapsed().as_millis();
                                let rate = ring.sample_rate();
                                if rate == 0 {
                                    eprintln!(
                                        "slot: boot intro audio skipped (ring rate=0 after {wait_ms} ms, frames={total_frames}, peak={peak})"
                                    );
                                    return;
                                }
                                eprintln!(
                                    "slot: boot intro audio start (rate={rate}, wait={wait_ms} ms, frames={total_frames}, peak={peak})"
                                );
                                ring.clear_priming();
                                // Pace pushes manually instead of calling `Ring::push_blocking`:
                                // `AlsaSink` opens the PCM device lazily on the first non-zero
                                // audio frame (which can exceed `push_blocking`'s 50 ms
                                // `MAX_WAIT` on cold boot and trip `consuming = false`, causing
                                // the rest of the chime to dump as overruns).
                                const CHUNK_FRAMES: usize = 800; // 16.67 ms @ 48 kHz
                                const CHUNK_SAMPLES: usize = CHUNK_FRAMES * 2;
                                let mut pos = 0usize;
                                while pos < pcm.len() {
                                    let cap = ring.capacity_frames();
                                    let headroom = cap.saturating_sub(256);
                                    let chunk_wait = Instant::now();
                                    while headroom > CHUNK_FRAMES
                                        && ring.queued_frames() + CHUNK_FRAMES > headroom
                                        && !stop.load(std::sync::atomic::Ordering::Relaxed)
                                    {
                                        if chunk_wait.elapsed() > Duration::from_secs(4) {
                                            eprintln!(
                                                "slot: boot intro audio timed out waiting for ALSA drain"
                                            );
                                            return;
                                        }
                                        std::thread::sleep(Duration::from_millis(5));
                                    }
                                    if stop.load(std::sync::atomic::Ordering::Relaxed) {
                                        // Gentle 20 ms fade-out before handing ring to Fast-Resume.
                                        let fade_n = (960 * 2).min(pcm.len() - pos);
                                        let mut tail = pcm[pos..pos + fade_n].to_vec();
                                        let frames = fade_n / 2;
                                        for f in 0..frames {
                                            let g =
                                                (frames - 1 - f) as f32 / frames.max(1) as f32;
                                            tail[f * 2] = (tail[f * 2] as f32 * g) as i16;
                                            tail[f * 2 + 1] =
                                                (tail[f * 2 + 1] as f32 * g) as i16;
                                        }
                                        ring.push(&tail);
                                        eprintln!(
                                            "slot: boot intro audio faded out at frame {}/{}",
                                            pos / 2,
                                            total_frames
                                        );
                                        return;
                                    }
                                    let end = (pos + CHUNK_SAMPLES).min(pcm.len());
                                    ring.push(&pcm[pos..end]);
                                    pos = end;
                                }
                                eprintln!("slot: boot intro audio done ({total_frames} frames)");
                            });
                    } else {
                        eprintln!("slot: boot intro audio skipped (effective_vol=0)");
                    }
                } else {
                    eprintln!("slot: boot intro audio skipped (no wav pcm)");
                }

                let expected_pixels = (src_w as usize) * (src_h as usize);
                let mut rgb565 = Vec::with_capacity(expected_pixels);
                let mut rgba = Vec::with_capacity((panel_w as usize) * (panel_h as usize) * 4);
                let frame_period = Duration::from_micros(1_000_000 / fps as u64);
                let started = Instant::now();
                for (idx, range) in frame_ranges.into_iter().enumerate() {
                    if !rle_decode_rgb565(&anim_bytes[range], expected_pixels, &mut rgb565) {
                        continue;
                    }
                    render_anim_frame_rgba(
                        &rgb565,
                        src_w as u32,
                        src_h as u32,
                        panel_w,
                        panel_h,
                        &cfg.shader,
                        apply_color_correction,
                        mask.as_deref(),
                        &mut rgba,
                    );
                    if dumb.present_rgba(panel_w, panel_h, &rgba).is_err() {
                        break;
                    }
                    if idx == 0 {
                        crate::boot_time::mark("boot intro first frame");
                    }
                    let target = started + frame_period * (idx as u32 + 1);
                    if let Some(left) = target.checked_duration_since(Instant::now()) {
                        std::thread::sleep(left);
                    }
                }
                crate::boot_time::mark("boot intro video done");
                if fast_resume {
                    stop_audio.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                dumb
            });
        match spawned {
            Ok(handle) => Ok(Self {
                handle: Some(handle),
            }),
            Err(_) => Ok(Self { handle: None }),
        }
    }

    pub fn finish(mut self) -> Option<slot_gfx::KmsDumbDisplay> {
        self.handle.take().and_then(|h| h.join().ok())
    }
}
