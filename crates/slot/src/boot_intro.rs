//! GBA BIOS boot animation configuration, BIOS upload, offline baker, mask
//! compiler, and runtime handoff with BaseOS's `/usr/sbin/baseos-boot-anim`.
//!
//! Zero copyrighted assets are stored in this repository. When the user enables
//! `gba_bios` mode and provides their own `BIOS/gba_bios.bin`, this module runs
//! the bundled mGBA libretro core offline for ~200 frames (~3.33 s) against a
//! minimal 32 KB GBA ROM, capturing 240×160 RLE RGB565 video into
//! `linkSlot/Metadata/gba_boot.anim` and 48 kHz 16-bit stereo PCM audio into
//! `linkSlot/Metadata/gba_boot.wav`. An optional screen-native mask overlay is
//! compiled from `Overlay/GBA/*.png` or `linkSlot/Config/boot_intro_mask.png`
//! into `linkSlot/Metadata/gba_boot.mask` (`SBMK` v1).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use slot_retro::{ButtonMask, LibretroCore, RetroCore, GBA_H, GBA_W};
use slot_store::Core;

pub const CONF_REL: &str = "linkSlot/Config/boot_intro.conf";
pub const ANIM_REL: &str = "linkSlot/Metadata/gba_boot.anim";
pub const WAV_REL: &str = "linkSlot/Metadata/gba_boot.wav";
pub const MASK_REL: &str = "linkSlot/Metadata/gba_boot.mask";
const MASK_STAMP_REL: &str = "linkSlot/Metadata/gba_boot.mask.stamp";
pub const CUSTOM_MASK_REL: &str = "linkSlot/Config/boot_intro_mask.png";
pub const GBA_MASKS_DIR_REL: &str = "Overlay/GBA";
pub const BIOS_REL: &str = "BIOS/gba_bios.bin";
pub const BASEOS_BOOT_ANIM_BIN: &str = "/usr/sbin/baseos-boot-anim";
pub const LOCK_PATH: &str = "/run/boot-anim.running";

pub fn baseos_boot_anim_available() -> bool {
    if slot_device::paperplane::is_paperplane() {
        return true;
    }
    let p = Path::new(BASEOS_BOOT_ANIM_BIN);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        false
    }
}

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
pub const VIDEO_DONE_PATH: &str = "/run/boot-anim.video-done";

/// Official GBA BIOS is always 16 KiB.
pub const GBA_BIOS_LEN: usize = 16 * 1024;
/// Default fixed volume when `volume_mode = fixed`.
pub const DEFAULT_FIXED_VOLUME: u8 = 50;
/// Minimum frame index before checking for the BIOS fade-to-white completion
/// (avoids false triggers on the initial blank frames at boot).
const MIN_VIDEO_FRAMES: u16 = 160;
/// Fallback cap for video capture if the BIOS never fades to a uniform screen
/// (e.g., `nintendo = false`, where the BIOS halts on the logo).
const MAX_VIDEO_FRAMES: u16 = 220;
/// ~4.25 s at 60 fps: full audio capture so the chime decays naturally to
/// silence while the shelf or resumed game is already on screen.
const AUDIO_FRAMES: u16 = 255;
/// SBAN header flags for current format (auto-detected fade-end video + 255f
/// audio).
const SBAN_FLAGS_CURRENT: u32 = 2;
/// Bit flag set when `mgba_color_correction = "Auto"` was baked into the
/// `.anim` frames so the PaperPlane player does not double-apply color
/// correction at runtime.
const SBAN_FLAG_COLOR_BAKED: u32 = 4;
/// First 8 bytes of the 156-byte GBA cartridge header logo (0x04..0xA0), used
/// only to locate the user's own copy inside `BIOS/gba_bios.bin` or a local ROM.
const LOGO_PREFIX: [u8; 8] = [0x24, 0xff, 0xae, 0x51, 0x69, 0x9a, 0xa2, 0x21];
const LOGO_LEN: usize = 156;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BootIntroMode {
    Static,
    GbaBios,
}

impl BootIntroMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::GbaBios => "gba_bios",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "static" => Some(Self::Static),
            "gba_bios" => Some(Self::GbaBios),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BootVolumeMode {
    System,
    Fixed,
}

impl BootVolumeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Fixed => "fixed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "system" => Some(Self::System),
            "fixed" => Some(Self::Fixed),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootIntroConfig {
    pub mode: BootIntroMode,
    pub nintendo: bool,
    pub fast_resume_only: bool,
    pub color_correction: bool,
    /// `"none"`, `"lcd3x"`, `"grid"`, or `"scanlines"`.
    pub shader: String,
    pub volume_mode: BootVolumeMode,
    pub volume: u8,
    /// `"none"`, `"follow_gba"`, `"custom"`, or `"gba:<filename.png>"`.
    pub mask: String,
}

impl Default for BootIntroConfig {
    fn default() -> Self {
        Self {
            mode: BootIntroMode::Static,
            nintendo: true,
            fast_resume_only: false,
            color_correction: false,
            shader: "none".to_string(),
            volume_mode: BootVolumeMode::System,
            volume: DEFAULT_FIXED_VOLUME,
            mask: "none".to_string(),
        }
    }
}

/// Validate and normalize a `shader` selector string.
pub fn normalize_shader_spec(raw: &str) -> Option<String> {
    match raw.trim() {
        "" | "none" => Some("none".to_string()),
        "lcd3x" => Some("lcd3x".to_string()),
        "grid" => Some("grid".to_string()),
        "scanlines" => Some("scanlines".to_string()),
        _ => None,
    }
}

/// Validate and normalize a `mask` selector string.
pub fn normalize_mask_spec(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    match trimmed {
        "" | "none" => Some("none".to_string()),
        "follow_gba" => Some("follow_gba".to_string()),
        "custom" => Some("custom".to_string()),
        _ => {
            let name = trimmed.strip_prefix("gba:")?.trim();
            if name.is_empty()
                || name.len() > 128
                || name.starts_with('.')
                || name.contains(['/', '\\', '\0'])
                || name.chars().any(|c| c.is_control())
                || !name.to_ascii_lowercase().ends_with(".png")
            {
                return None;
            }
            Some(format!("gba:{name}"))
        }
    }
}

pub fn read_config(root: &Path) -> BootIntroConfig {
    let mut cfg = BootIntroConfig::default();
    let Ok(text) = fs::read_to_string(root.join(CONF_REL)) else {
        return cfg;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "mode" => {
                if let Some(m) = BootIntroMode::parse(value) {
                    cfg.mode = m;
                }
            }
            "nintendo" => {
                cfg.nintendo = value != "0" && !value.eq_ignore_ascii_case("false");
            }
            "fast_resume_only" => {
                cfg.fast_resume_only = value == "1" || value.eq_ignore_ascii_case("true");
            }
            "color_correction" => {
                cfg.color_correction = value == "1" || value.eq_ignore_ascii_case("true");
            }
            "shader" => {
                if let Some(spec) = normalize_shader_spec(value) {
                    cfg.shader = spec;
                }
            }
            "volume_mode" => {
                if let Some(vm) = BootVolumeMode::parse(value) {
                    cfg.volume_mode = vm;
                }
            }
            "volume" => {
                if let Ok(v) = value.parse::<u8>() {
                    cfg.volume = v.min(100);
                }
            }
            "mask" => {
                if let Some(spec) = normalize_mask_spec(value) {
                    cfg.mask = spec;
                }
            }
            _ => {}
        }
    }
    cfg
}

pub fn write_config(root: &Path, cfg: &BootIntroConfig) -> Result<(), String> {
    let path = root.join(CONF_REL);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    let mask = normalize_mask_spec(&cfg.mask).unwrap_or_else(|| "none".to_string());
    let shader = normalize_shader_spec(&cfg.shader).unwrap_or_else(|| "none".to_string());
    let body = format!(
        "# linkSlot 开机画面设置（由 Web 设置页写入，BaseOS 开机时读取）\nmode={}\nnintendo={}\nfast_resume_only={}\ncolor_correction={}\nshader={}\nvolume_mode={}\nvolume={}\nmask={}\n",
        cfg.mode.as_str(),
        u8::from(cfg.nintendo),
        u8::from(cfg.fast_resume_only),
        u8::from(cfg.color_correction),
        shader,
        cfg.volume_mode.as_str(),
        cfg.volume.min(100),
        mask,
    );
    slot_store::atomic_write(&path, body.as_bytes())
        .map_err(|e| format!("无法写入开机画面配置：{e}"))
}

pub fn bios_path(root: &Path) -> PathBuf {
    root.join(BIOS_REL)
}

pub fn bios_present(root: &Path) -> bool {
    fs::metadata(bios_path(root))
        .map(|m| m.is_file() && m.len() == GBA_BIOS_LEN as u64)
        .unwrap_or(false)
}

pub fn list_gba_masks(root: &Path) -> Vec<String> {
    let dir = root.join(GBA_MASKS_DIR_REL);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut masks: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().is_file() && !slot_store::is_hidden(&e.path()))
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            if name.to_ascii_lowercase().ends_with(".png") {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    masks.sort_by_key(|name| name.to_ascii_lowercase());
    masks
}

pub fn active_gba_mask(root: &Path) -> Option<String> {
    let masks = list_gba_masks(root);
    let state = slot_store::read_slot_state(root);
    match state.gba_mask.as_deref() {
        Some("") => masks.first().cloned(),
        Some(name) => masks
            .into_iter()
            .find(|file| file.eq_ignore_ascii_case(name)),
        None => None,
    }
}

pub fn custom_mask_present(root: &Path) -> bool {
    root.join(CUSTOM_MASK_REL).is_file()
}

pub fn save_custom_mask(root: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    if bytes.is_empty() {
        return Err("遮罩图片为空".to_string());
    }
    let path = root.join(CUSTOM_MASK_REL);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    slot_store::atomic_write(&path, bytes).map_err(|e| format!("保存自定义开机遮罩失败：{e}"))?;
    Ok(path)
}

/// Encode screen-native RGBA8888 pixels into BaseOS's `SBMK` v1 binary mask:
/// 12-byte LE header (`"SBMK"`, version=1, width, height, flags=0) followed by
/// `width * height * 4` bytes of premultiplied `[r_pm, g_pm, b_pm, inv_a]`.
pub fn encode_sbmk_mask(width: u16, height: u16, rgba: &[u8]) -> Vec<u8> {
    let pixels = (width as usize) * (height as usize);
    let mut out = Vec::with_capacity(12 + pixels * 4);
    out.extend_from_slice(b"SBMK");
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for px in rgba.chunks_exact(4).take(pixels) {
        let a = px[3] as u16;
        let r_pm = ((px[0] as u16 * a + 127) / 255) as u8;
        let g_pm = ((px[1] as u16 * a + 127) / 255) as u8;
        let b_pm = ((px[2] as u16 * a + 127) / 255) as u8;
        let inv_a = 255u8 - px[3];
        out.extend_from_slice(&[r_pm, g_pm, b_pm, inv_a]);
    }
    out
}

fn mask_source_stamp(src_path: &Path, canvas: (u32, u32)) -> Option<String> {
    let meta = fs::metadata(src_path).ok()?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = src_path.file_name()?.to_string_lossy();
    Some(format!(
        "{name}|{}|{mtime_secs}|{}x{}
",
        meta.len(),
        canvas.0,
        canvas.1
    ))
}

fn remove_mask_cache(root: &Path) -> Result<(), String> {
    let _ = fs::remove_file(root.join(MASK_STAMP_REL));
    match fs::remove_file(root.join(MASK_REL)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("无法移除旧遮罩缓存：{e}")),
    }
}

/// Compile `mask_spec` into `linkSlot/Metadata/gba_boot.mask` at `canvas`
/// resolution, or remove the mask cache when disabled. Returns `Ok(true)` if a
/// mask cache file is active after the call.
pub fn sync_mask_cache(root: &Path, mask_spec: &str, canvas: (u32, u32)) -> Result<bool, String> {
    let spec = normalize_mask_spec(mask_spec).ok_or_else(|| "不支持的遮罩设置".to_string())?;
    let source: Option<PathBuf> = if spec == "none" {
        None
    } else if spec == "custom" {
        let p = root.join(CUSTOM_MASK_REL);
        if p.is_file() {
            Some(p)
        } else {
            return Err("尚未上传自定义开机遮罩，请先上传 PNG 遮罩图".to_string());
        }
    } else if spec == "follow_gba" {
        active_gba_mask(root).map(|name| root.join(GBA_MASKS_DIR_REL).join(name))
    } else if let Some(name) = spec.strip_prefix("gba:") {
        let p = root.join(GBA_MASKS_DIR_REL).join(name);
        if p.is_file() {
            Some(p)
        } else {
            return Err(format!("未找到 GBA 遮罩文件：{GBA_MASKS_DIR_REL}/{name}"));
        }
    } else {
        None
    };

    let Some(src_path) = source else {
        remove_mask_cache(root)?;
        return Ok(false);
    };

    if canvas.0 == 0
        || canvas.1 == 0
        || canvas.0 > u16::MAX as u32
        || canvas.1 > u16::MAX as u32
    {
        return Err(format!("无效屏幕画布尺寸：{}×{}", canvas.0, canvas.1));
    }

    let rgba = slot_ui::bezel_face(&src_path, canvas.0, canvas.1)
        .ok_or_else(|| "无法解码遮罩 PNG 图片".to_string())?;
    let sbmk = encode_sbmk_mask(canvas.0 as u16, canvas.1 as u16, &rgba);
    let out_path = root.join(MASK_REL);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 Metadata 目录：{e}"))?;
    }
    slot_store::atomic_write(&out_path, &sbmk)
        .map_err(|e| format!("写入 gba_boot.mask 失败：{e}"))?;
    if let Some(stamp) = mask_source_stamp(&src_path, canvas) {
        let _ = slot_store::atomic_write(&root.join(MASK_STAMP_REL), stamp.as_bytes());
    }
    Ok(true)
}

/// Keep `gba_boot.mask` in sync on boot when `mask=follow_gba` is selected so
/// switching the handheld's GBA mask takes effect on the next reboot too.
/// Skips PNG decoding and SD writes when the existing cache already matches
/// the active GBA mask and canvas size.
pub fn sync_follow_mask_on_boot(root: &Path, canvas: (u32, u32)) {
    let cfg = read_config(root);
    if cfg.mode != BootIntroMode::GbaBios || cfg.mask != "follow_gba" {
        return;
    }
    let dst_path = root.join(MASK_REL);
    let Some(name) = active_gba_mask(root) else {
        if dst_path.exists() {
            let _ = remove_mask_cache(root);
        }
        return;
    };
    let src_path = root.join(GBA_MASKS_DIR_REL).join(name);
    if dst_path.is_file() {
        if let (Some(expected), Ok(actual)) = (
            mask_source_stamp(&src_path, canvas),
            fs::read_to_string(root.join(MASK_STAMP_REL)),
        ) {
            if actual == expected {
                return;
            }
        }
    }
    let _ = sync_mask_cache(root, &cfg.mask, canvas);
}

/// Output WAV sample rate (matches H700 codec native rate, avoiding slow-motion
/// playback when ALSA or mGBA sample rates mismatch).
const WAV_SAMPLE_RATE: u32 = 48_000;

pub fn cache_ready(root: &Path) -> bool {
    let Ok(mut af) = fs::File::open(root.join(ANIM_REL)) else {
        return false;
    };
    let mut ahdr = [0u8; 20];
    if std::io::Read::read_exact(&mut af, &mut ahdr).is_err() {
        return false;
    }
    let frame_count = u16::from_le_bytes([ahdr[12], ahdr[13]]);
    let flags = u32::from_le_bytes([ahdr[16], ahdr[17], ahdr[18], ahdr[19]]);
    let valid_flags =
        flags == SBAN_FLAGS_CURRENT || flags == (SBAN_FLAGS_CURRENT | SBAN_FLAG_COLOR_BAKED);
    if &ahdr[0..4] != b"SBAN"
        || u16::from_le_bytes([ahdr[4], ahdr[5]]) != 1
        || frame_count < MIN_VIDEO_FRAMES
        || frame_count > MAX_VIDEO_FRAMES
        || !valid_flags
    {
        return false;
    }
    let Ok(mut wf) = fs::File::open(root.join(WAV_REL)) else {
        return false;
    };
    let mut hdr = [0u8; 28];
    if std::io::Read::read_exact(&mut wf, &mut hdr).is_err() {
        return false;
    }
    &hdr[0..4] == b"RIFF"
        && &hdr[8..12] == b"WAVE"
        && u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]) == WAV_SAMPLE_RATE
}

pub fn save_bios(root: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() != GBA_BIOS_LEN {
        return Err(format!(
            "GBA BIOS 文件大小必须为 16 KB（{GBA_BIOS_LEN} 字节），当前为 {} 字节",
            bytes.len()
        ));
    }
    let path = bios_path(root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 BIOS 目录：{e}"))?;
    }
    slot_store::atomic_write(&path, bytes).map_err(|e| format!("保存 gba_bios.bin 失败：{e}"))
}

/// Whether `slot.state` currently requests a Fast-Resume boot into an active
/// game (matching BaseOS's `rcS` / `baseos-boot-anim` check).
pub fn fast_resume_target(root: &Path) -> Option<(String, slot_store::Platform)> {
    let state = slot_store::read_slot_state(root);
    let stem = state.cart.clone()?;
    let platform = state.cart_platform?;
    state
        .resume(platform, slot_store::ResumeKind::Load)
        .then_some((stem, platform))
}

pub fn fast_resume_wanted(root: &Path) -> bool {
    fast_resume_target(root).is_some()
}

pub fn is_anim_running() -> bool {
    Path::new(LOCK_PATH).exists()
}

/// Wait for BaseOS's `baseos-boot-anim` to finish its video frames so Mali EGL
/// can immediately take `/dev/fb0` while the chime tail finishes decaying.
pub fn wait_video_done(max_wait: Duration) {
    if !is_anim_running() || Path::new(VIDEO_DONE_PATH).exists() {
        return;
    }
    let started = Instant::now();
    while is_anim_running()
        && !Path::new(VIDEO_DONE_PATH).exists()
        && started.elapsed() < max_wait
    {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wait for BaseOS's `baseos-boot-anim` to finish playing both video and audio
/// so the frontend never fights over ALSA.
pub fn wait_anim_done(max_wait: Duration) {
    if !is_anim_running() {
        return;
    }
    let started = Instant::now();
    while is_anim_running() && started.elapsed() < max_wait {
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[derive(Copy, Clone, Debug)]
pub struct BakeStats {
    pub frames: u16,
    pub anim_bytes: usize,
    pub wav_bytes: usize,
}

fn find_logo_bytes(root: &Path, bios: &[u8]) -> Option<Vec<u8>> {
    if let Some(pos) = bios.windows(LOGO_PREFIX.len()).position(|w| w == LOGO_PREFIX) {
        if pos + LOGO_LEN <= bios.len() {
            return Some(bios[pos..pos + LOGO_LEN].to_vec());
        }
    }
    for dir in [root.join("Games/GBA"), root.join("Games")] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("gba"))
            {
                continue;
            }
            let Ok(mut file) = fs::File::open(&path) else {
                continue;
            };
            let mut header = [0u8; 0xa0];
            if std::io::Read::read_exact(&mut file, &mut header).is_ok()
                && header[4..4 + LOGO_PREFIX.len()] == LOGO_PREFIX
            {
                return Some(header[4..0xa0].to_vec());
            }
        }
    }
    None
}

fn build_intro_rom(logo: Option<&[u8]>) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    // ARM branch to 0x080000c0.
    rom[0..4].copy_from_slice(&0xea00002eu32.to_le_bytes());
    if let Some(logo) = logo {
        rom[4..4 + LOGO_LEN].copy_from_slice(&logo[..LOGO_LEN]);
    }
    rom[0xa0..0xac].copy_from_slice(b"SLOT INTRO\0\0");
    rom[0xac..0xb0].copy_from_slice(b"SLTI");
    rom[0xb0..0xb2].copy_from_slice(b"00");
    rom[0xb2] = 0x96;
    let sum = rom[0xa0..0xbd]
        .iter()
        .fold(0u8, |acc, &b| acc.wrapping_add(b));
    rom[0xbd] = 0u8.wrapping_sub(sum).wrapping_sub(0x19);
    // At 0x080000c0: `b .` (infinite loop). The GBA BIOS has already faded to
    // pure white and silenced sound before branching here.
    rom[0xc0..0xc4].copy_from_slice(&0xeafffffeu32.to_le_bytes());
    rom
}

fn is_uniform_frame(pixels: &[u16]) -> bool {
    let Some(&first) = pixels.first() else {
        return true;
    };
    pixels.iter().all(|&p| p == first)
}

fn xrgb8888_to_rgb565(frame: &[u8], out: &mut Vec<u16>) {
    out.clear();
    out.reserve(frame.len() / 4);
    for px in frame.chunks_exact(4) {
        // slot-retro exposes little-endian XRGB8888: [B, G, R, X].
        let b = px[0] as u16;
        let g = px[1] as u16;
        let r = px[2] as u16;
        out.push(((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3));
    }
}

pub fn rle_encode_rgb565(pixels: &[u16], out: &mut Vec<u8>) {
    let mut i = 0;
    let n = pixels.len();
    while i < n {
        let px = pixels[i];
        let mut run = 1usize;
        while i + run < n && run < 128 && pixels[i + run] == px {
            run += 1;
        }
        if run >= 3 {
            out.push(0x80 | ((run - 1) as u8));
            out.extend_from_slice(&px.to_le_bytes());
            i += run;
        } else {
            let start = i;
            let mut lit = 0usize;
            while i < n && lit < 128 {
                let mut next_run = 1usize;
                while i + next_run < n && next_run < 3 && pixels[i + next_run] == pixels[i] {
                    next_run += 1;
                }
                if next_run >= 3 && lit > 0 {
                    break;
                }
                i += 1;
                lit += 1;
            }
            out.push((lit - 1) as u8);
            for &p in &pixels[start..start + lit] {
                out.extend_from_slice(&p.to_le_bytes());
            }
        }
    }
}

/// Resample interleaved stereo 16-bit PCM to an exact target stereo frame count
/// using linear interpolation so audio always matches the 60 fps video duration
/// at `WAV_SAMPLE_RATE` (48 kHz) regardless of the core's internal sample rate.
pub fn resample_stereo_i16(samples: &[i16], target_frames: usize) -> Vec<i16> {
    let in_frames = samples.len() / 2;
    if in_frames == 0 || target_frames == 0 {
        return Vec::new();
    }
    if in_frames == target_frames {
        return samples[..in_frames * 2].to_vec();
    }
    let mut out = Vec::with_capacity(target_frames * 2);
    let max_idx = (in_frames - 1) as f64;
    let scale = if target_frames > 1 {
        max_idx / (target_frames - 1) as f64
    } else {
        0.0
    };
    for i in 0..target_frames {
        let pos = i as f64 * scale;
        let idx = (pos.floor() as usize).min(in_frames - 1);
        let next = (idx + 1).min(in_frames - 1);
        let frac = pos - idx as f64;
        let l0 = samples[idx * 2] as f64;
        let r0 = samples[idx * 2 + 1] as f64;
        let l1 = samples[next * 2] as f64;
        let r1 = samples[next * 2 + 1] as f64;
        let l = (l0 + (l1 - l0) * frac).round().clamp(-32768.0, 32767.0) as i16;
        let r = (r0 + (r1 - r0) * frac).round().clamp(-32768.0, 32767.0) as i16;
        out.push(l);
        out.push(r);
    }
    out
}

pub fn encode_wav_stereo_i16(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let byte_rate = sample_rate * 4;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

/// Generate `linkSlot/Metadata/gba_boot.anim` and `gba_boot.wav` from the
/// user's `BIOS/gba_bios.bin` using the installed mGBA libretro core.
pub fn bake_gba_bios(root: &Path, nintendo: bool, color_correction: bool) -> Result<BakeStats, String> {
    let bios_file = bios_path(root);
    let bios_bytes = fs::read(&bios_file)
        .map_err(|_| "未找到 BIOS/gba_bios.bin，请先上传或放置正版 GBA BIOS".to_string())?;
    if bios_bytes.len() != GBA_BIOS_LEN {
        return Err(format!(
            "BIOS/gba_bios.bin 大小异常（{} 字节，应为 {GBA_BIOS_LEN} 字节）",
            bios_bytes.len()
        ));
    }

    let logo = if nintendo {
        match find_logo_bytes(root, &bios_bytes) {
            Some(l) => Some(l),
            None => {
                return Err(
                    "未能从 BIOS 或 Games/GBA 中找到 Nintendo 字样数据；请确认使用原版 GBA BIOS，或切换为「不带 Nintendo 字样」"
                        .to_string(),
                );
            }
        }
    } else {
        None
    };

    let dylib = crate::core::candidates(root, Core::Mgba)
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| "未找到 mGBA 核心（mgba_libretro.so），无法生成开机动画".to_string())?;

    let tmp_dir = std::env::temp_dir().join("slot-gba-intro-bake");
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("无法创建临时目录：{e}"))?;
    let rom_path = tmp_dir.join("intro.gba");
    let rom_bytes = build_intro_rom(logo.as_deref());
    fs::write(&rom_path, &rom_bytes).map_err(|e| format!("无法写入临时 ROM：{e}"))?;

    let bios_dir = crate::root::bios_dir(root);
    let mut core = LibretroCore::open_with(&dylib, &bios_dir, &tmp_dir)
        .map_err(|e| format!("加载 mGBA 核心失败：{e}"))?;
    core.set_option("mgba_use_bios", "ON");
    core.set_option("mgba_skip_bios", "OFF");
    core.set_option(
        "mgba_color_correction",
        if color_correction { "Auto" } else { "OFF" },
    );
    core.set_option("mgba_frameskip", "disabled");
    core.load(&rom_path)
        .map_err(|e| format!("mGBA 启动 GBA BIOS 失败：{e}"))?;

    let info = core.av_info();
    let sample_rate = (info.sample_rate.round() as u32).clamp(8_000, 96_000);
    let (w, h) = (GBA_W as u16, GBA_H as u16);
    let sban_flags = if color_correction {
        SBAN_FLAGS_CURRENT | SBAN_FLAG_COLOR_BAKED
    } else {
        SBAN_FLAGS_CURRENT
    };

    let mut anim = Vec::with_capacity(256 * 1024);
    anim.extend_from_slice(b"SBAN");
    anim.extend_from_slice(&1u16.to_le_bytes()); // version
    anim.extend_from_slice(&w.to_le_bytes());
    anim.extend_from_slice(&h.to_le_bytes());
    anim.extend_from_slice(&60u16.to_le_bytes()); // fps_num
    anim.extend_from_slice(&0u16.to_le_bytes()); // frame_count (patched below)
    anim.extend_from_slice(&0u16.to_le_bytes()); // audio_delay_frames
    anim.extend_from_slice(&sban_flags.to_le_bytes());

    let mut rgb565 = Vec::with_capacity((GBA_W * GBA_H) as usize);
    let mut rle = Vec::with_capacity((GBA_W * GBA_H) as usize);
    let mut pcm = Vec::<i16>::with_capacity(sample_rate as usize * 6);
    let mut seen_non_uniform = false;
    let mut video_done = false;
    let mut video_frames: u16 = 0;

    for frame_idx in 0..AUDIO_FRAMES {
        core.run_frame(ButtonMask::default());
        if !video_done {
            let frame = core.video_xrgb8888();
            xrgb8888_to_rgb565(frame, &mut rgb565);
            let uniform = is_uniform_frame(&rgb565);
            if !uniform {
                seen_non_uniform = true;
            }
            // Stop video the instant the BIOS finishes fading the logo back to
            // a uniform (white) screen, while keeping audio rolling to 255f.
            if seen_non_uniform && frame_idx >= MIN_VIDEO_FRAMES && uniform {
                video_done = true;
            } else {
                rle.clear();
                rle_encode_rgb565(&rgb565, &mut rle);
                anim.extend_from_slice(&(rle.len() as u32).to_le_bytes());
                anim.extend_from_slice(&rle);
                video_frames += 1;
                if video_frames >= MAX_VIDEO_FRAMES {
                    video_done = true;
                }
            }
        }
        pcm.extend_from_slice(&core.take_audio());
    }
    anim[12..14].copy_from_slice(&video_frames.to_le_bytes());

    drop(core);
    let _ = fs::remove_dir_all(&tmp_dir);

    let target_frames = ((WAV_SAMPLE_RATE as f64) * (AUDIO_FRAMES as f64) / 60.0).round() as usize;
    let mut resampled = resample_stereo_i16(&pcm, target_frames);
    // Gentle 25 ms tail fade-out to guarantee zero pop at the end of playback.
    let fade_frames = 1_200usize.min(resampled.len() / 2);
    let total_frames = resampled.len() / 2;
    for i in 0..fade_frames {
        let idx = (total_frames - fade_frames + i) * 2;
        let gain = (fade_frames - 1 - i) as f64 / fade_frames as f64;
        resampled[idx] = (resampled[idx] as f64 * gain).round() as i16;
        resampled[idx + 1] = (resampled[idx + 1] as f64 * gain).round() as i16;
    }
    let wav = encode_wav_stereo_i16(WAV_SAMPLE_RATE, &resampled);

    let anim_path = root.join(ANIM_REL);
    let wav_path = root.join(WAV_REL);
    if let Some(parent) = anim_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 Metadata 目录：{e}"))?;
    }
    slot_store::atomic_write(&anim_path, &anim)
        .map_err(|e| format!("写入 gba_boot.anim 失败：{e}"))?;
    slot_store::atomic_write(&wav_path, &wav)
        .map_err(|e| format!("写入 gba_boot.wav 失败：{e}"))?;

    Ok(BakeStats {
        frames: video_frames,
        anim_bytes: anim.len(),
        wav_bytes: wav.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn config_defaults_and_round_trip() {
        let dir = tempdir().unwrap();
        let def = read_config(dir.path());
        assert_eq!(def, BootIntroConfig::default());

        let custom = BootIntroConfig {
            mode: BootIntroMode::GbaBios,
            nintendo: false,
            fast_resume_only: true,
            color_correction: true,
            shader: "lcd3x".to_string(),
            volume_mode: BootVolumeMode::Fixed,
            volume: 75,
            mask: "gba:LCD3x.png".to_string(),
        };
        write_config(dir.path(), &custom).unwrap();
        assert_eq!(read_config(dir.path()), custom);
    }

    #[test]
    fn mask_spec_validation_rejects_traversal() {
        assert_eq!(normalize_mask_spec("none").as_deref(), Some("none"));
        assert_eq!(normalize_mask_spec("follow_gba").as_deref(), Some("follow_gba"));
        assert_eq!(normalize_mask_spec("custom").as_deref(), Some("custom"));
        assert_eq!(normalize_mask_spec("gba:GBA_LCD.png").as_deref(), Some("gba:GBA_LCD.png"));
        assert_eq!(normalize_mask_spec("gba:../evil.png"), None);
        assert_eq!(normalize_mask_spec("gba:not_a_png.jpg"), None);
        assert_eq!(normalize_mask_spec("unknown"), None);
    }

    #[test]
    fn sbmk_mask_encoding_premultiplies_alpha() {
        let rgba = [
            255u8, 0, 0, 255, // opaque red
            0, 255, 0, 0, // fully transparent
            200, 100, 50, 128, // ~50% alpha
            10, 20, 30, 255, // opaque dark
        ];
        let encoded = encode_sbmk_mask(2, 2, &rgba);
        assert_eq!(&encoded[0..4], b"SBMK");
        assert_eq!(u16::from_le_bytes([encoded[4], encoded[5]]), 1);
        assert_eq!(u16::from_le_bytes([encoded[6], encoded[7]]), 2);
        assert_eq!(u16::from_le_bytes([encoded[8], encoded[9]]), 2);
        assert_eq!(encoded.len(), 12 + 16);
        assert_eq!(&encoded[12..16], &[255, 0, 0, 0]);
        assert_eq!(&encoded[16..20], &[0, 0, 0, 255]);
        assert_eq!(&encoded[20..24], &[100, 50, 25, 127]);
        assert_eq!(&encoded[24..28], &[10, 20, 30, 0]);
    }

    #[test]
    fn save_bios_checks_exact_16k_length() {
        let dir = tempdir().unwrap();
        assert!(!bios_present(dir.path()));
        assert!(save_bios(dir.path(), &[0u8; 100]).is_err());
        save_bios(dir.path(), &[0x55u8; GBA_BIOS_LEN]).unwrap();
        assert!(bios_present(dir.path()));
    }

    #[test]
    fn rle_round_trips_runs_and_literals() {
        let src = vec![0xFFFFu16, 0xFFFF, 0xFFFF, 0xFFFF, 0x1234, 0x5678, 0x0000, 0x0000, 0x0000];
        let mut enc = Vec::new();
        rle_encode_rgb565(&src, &mut enc);

        let mut dec = Vec::new();
        let mut i = 0;
        while i < enc.len() {
            let ctrl = enc[i];
            i += 1;
            if ctrl & 0x80 != 0 {
                let run = (ctrl & 0x7f) as usize + 1;
                let px = u16::from_le_bytes([enc[i], enc[i + 1]]);
                i += 2;
                dec.extend(std::iter::repeat(px).take(run));
            } else {
                let lit = ctrl as usize + 1;
                for _ in 0..lit {
                    dec.push(u16::from_le_bytes([enc[i], enc[i + 1]]));
                    i += 2;
                }
            }
        }
        assert_eq!(dec, src);
    }

    #[test]
    fn wav_header_matches_pcm_payload() {
        let wav = encode_wav_stereo_i16(32768, &[100, -100, 200, -200]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 8);
    }

    #[test]
    fn uniform_frame_detection() {
        assert!(is_uniform_frame(&[]));
        assert!(is_uniform_frame(&[0xFFFF; 16]));
        let mut mixed = vec![0xFFFF; 16];
        mixed[7] = 0x1234;
        assert!(!is_uniform_frame(&mixed));
    }
}
