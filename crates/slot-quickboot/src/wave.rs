//! Optional liquid-wave animation inside the OS badge of the boot splash.
//!
//! `build.rs` bakes every non-trivial number into `wave_tables.rs`:
//!   * `SURFACE_Q3` – waterline y (1/8 source pixel) for 16 phases x 100 columns
//!   * `SHADE_RGB565` – shaded capsule colour by `dy` (1/8 pixel below surface)
//!   * `GLYPH_ALPHA` – white `OS` glyph coverage per source pixel
//!
//! [`render_wave_patch`] re-renders only the badge rectangle (108x49 source
//! px) of the already-presented framebuffer with the same cover-crop +
//! bilinear mapping as [`crate::render_frame`].  No heap allocation, no
//! floating point, no file/GPU/audio access: just table lookups over ~3k
//! interior pixels.  The static first frame never touches these tables.

use crate::{axis_sample, cover_crop, put_rgb, rgb565_parts, FRAME_H, FRAME_W};

include!(concat!(env!("OUT_DIR"), "/wave_tables.rs"));

/// Frame period of the pre-baked 16-phase loop (20 fps).
pub const FRAME_MS: u64 = 50;
/// Smooth `smoothstep` ramp from the static rest waterline to full amplitude.
pub const RAMP_MS: u64 = 120;

/// Source-space rectangle that contains the whole capsule plus a margin.
pub const PATCH_X0: i32 = 266;
pub const PATCH_Y0: i32 = 347;
pub const PATCH_W: usize = 108;
pub const PATCH_H: usize = 49;

/// Flat rest waterline (373.5 px) in Q3 fixed point: the level `t = 0` starts
/// from and the start-up ramp eases away from.
const REST_Q3: i32 = 2988;

/// `smoothstep(0, RAMP_MS, elapsed_ms)` in Q8 (0..=256), integer only.
pub fn wave_ramp_q8(elapsed_ms: u64) -> i32 {
    let t = elapsed_ms.min(RAMP_MS) as i64;
    let u = t * 256 / RAMP_MS as i64; // 0..=256
    (u * u * (3 * 256 - 2 * u) / (256 * 256)) as i32
}

fn rgb565_pack(r: u8, g: u8, b: u8) -> u16 {
    let r5 = ((u32::from(r) * 31 + 127) / 255) as u16;
    let g6 = ((u32::from(g) * 63 + 127) / 255) as u16;
    let b5 = ((u32::from(b) * 31 + 127) / 255) as u16;
    (r5 << 11) | (g6 << 5) | b5
}

/// Waterline for `phase` at source column `col`, blended from the flat rest
/// line by the Q8 start-up ramp.  The table itself is a pure 16-phase loop
/// (`phase 16 == phase 0`), so P15 -> P00 has no seam.
fn waterline_q3(phase: usize, col: usize, ramp_q8: i32) -> i32 {
    let table = i32::from(SURFACE_Q3[(phase % PHASES) * COL_COUNT + col]);
    if ramp_q8 >= 256 {
        return table;
    }
    REST_Q3 + (((table - REST_Q3) * ramp_q8) >> 8)
}

/// Inner-capsule test in doubled integer coordinates: the capsule centre line
/// is `(319.5, 371.5)`, spine half-length 29 px, inner radius 19.92 px.  The
/// 2 px red border ring (`d` in 20..22) is deliberately left untouched.
fn inside_capsule(x: i32, y: i32) -> bool {
    let dx = (2 * x - 639).abs() - 58;
    let dx = if dx > 0 { dx } else { 0 };
    let dy = 2 * y - 743;
    // (2 * 19.92)^2 = 1587.2
    dx * dx + dy * dy < 1587
}

/// Re-paint the OS badge rectangle of `base` for one animation phase.
///
/// `frame` is the static baked RGB565 frame (640x480); `phase` is taken modulo
/// [`PHASES`]; `ramp_q8` is [`wave_ramp_q8`] of the elapsed animation time
/// (256 = full amplitude).  Returns an error before touching `base` if the
/// panel geometry is unsupported, mirroring [`crate::render_frame`].
pub fn render_wave_patch(
    base: &mut [u8],
    width: u32,
    height: u32,
    bpp: u32,
    stride: usize,
    frame: &[u16],
    phase: usize,
    ramp_q8: i32,
) -> Result<(), String> {
    if !matches!(bpp, 16 | 24 | 32) {
        return Err(format!("unsupported framebuffer bpp {bpp}"));
    }
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err(format!("unsupported framebuffer size {width}x{height}"));
    }
    if frame.len() != (FRAME_W * FRAME_H) as usize {
        return Err("baked frame has the wrong pixel count".into());
    }
    let row_bytes = width as usize * (bpp as usize / 8);
    if stride < row_bytes {
        return Err(format!("stride {stride} is smaller than row {row_bytes}"));
    }
    let needed = stride
        .checked_mul(height as usize)
        .ok_or("framebuffer geometry overflow")?;
    if base.len() < needed {
        return Err("framebuffer mapping is shorter than its geometry".into());
    }
    let ramp_q8 = ramp_q8.clamp(0, 256);
    let phase = phase % PHASES;

    // 1. Start from the static baked frame for the whole badge patch.
    let mut patch = [0u16; PATCH_W * PATCH_H];
    for py in 0..PATCH_H {
        let sy = PATCH_Y0 as usize + py;
        let start = sy * FRAME_W as usize + PATCH_X0 as usize;
        patch[py * PATCH_W..(py + 1) * PATCH_W].copy_from_slice(&frame[start..start + PATCH_W]);
    }

    // 2. Repaint the interior of the capsule with the current waterline.
    //    Rows/columns cover the full inner rounded rectangle; the capsule
    //    test below rejects the corners so the red border ring is untouched.
    for y in 351..=391 {
        for x in COL_X0..(COL_X0 + COL_COUNT as i32) {
            if !inside_capsule(x, y) {
                continue;
            }
            let col = (x - COL_X0) as usize;
            let dy_eighth = y * 8 - waterline_q3(phase, col, ramp_q8);
            let idx = (dy_eighth - DY_EIGHTH_MIN).clamp(0, SHADE_LEN as i32 - 1) as usize;
            let pidx = ((y - PATCH_Y0) as usize) * PATCH_W + ((x - PATCH_X0) as usize);
            patch[pidx] = SHADE_RGB565[idx];
        }
    }

    // 3. Re-stamp the white `OS` glyph over the moving liquid.
    for &(pidx, alpha) in GLYPH_ALPHA {
        if alpha == 0 {
            continue;
        }
        let at = pidx as usize;
        let (r, g, b) = rgb565_parts(patch[at]);
        let a = u32::from(alpha);
        let inv = 255 - a;
        let blend = |c: u8| -> u8 { ((u32::from(c) * inv + 255 * a + 127) / 255) as u8 };
        patch[at] = rgb565_pack(blend(r), blend(g), blend(b));
    }

    // 4. Re-map the patch into the panel exactly like render_frame does
    //    (cover crop + bilinear), but only for destination rows/columns that
    //    sample at least one source pixel of the patch.
    let (x0, y0, crop_w, crop_h) = cover_crop(FRAME_W, FRAME_H, width, height);
    let max_x = x0 + crop_w - 1;
    let max_y = y0 + crop_h - 1;
    let px0 = PATCH_X0 as usize;
    let px1 = px0 + PATCH_W - 1;
    let py0 = PATCH_Y0 as usize;
    let py1 = py0 + PATCH_H - 1;
    let in_x = |s: usize| s >= px0 && s <= px1;

    let mut tx0 = u32::MAX;
    let mut tx1 = 0u32;
    for x in 0..width {
        let (sx0, _) = axis_sample(x, width, x0, crop_w);
        let sx1 = (sx0 + 1).min(max_x as usize);
        if in_x(sx0) || in_x(sx1) {
            if tx0 == u32::MAX {
                tx0 = x;
            }
            tx1 = x;
        }
    }
    if tx0 == u32::MAX {
        return Ok(());
    }
    let mut ty0 = u32::MAX;
    let mut ty1 = 0u32;
    for y in 0..height {
        let (sy0, _) = axis_sample(y, height, y0, crop_h);
        let sy1 = (sy0 + 1).min(max_y as usize);
        if (sy0 >= py0 && sy0 <= py1) || (sy1 >= py0 && sy1 <= py1) {
            if ty0 == u32::MAX {
                ty0 = y;
            }
            ty1 = y;
        }
    }
    if ty0 == u32::MAX {
        return Ok(());
    }

    let sample = |sx: usize, sy: usize| -> u16 {
        if in_x(sx) && sy >= py0 && sy <= py1 {
            patch[(sy - py0) * PATCH_W + (sx - px0)]
        } else {
            frame[sy * FRAME_W as usize + sx]
        }
    };

    for y in ty0..=ty1 {
        let (sy0, wy) = axis_sample(y, height, y0, crop_h);
        let sy1 = (sy0 + 1).min(max_y as usize);
        let wy_inv = 256 - wy;
        let row_start = y as usize * stride;
        let row = &mut base[row_start..row_start + row_bytes];
        for x in tx0..=tx1 {
            let (sx0, wx) = axis_sample(x, width, x0, crop_w);
            let sx1 = (sx0 + 1).min(max_x as usize);
            let wx_inv = 256 - wx;
            let p00 = sample(sx0, sy0);
            let p01 = sample(sx1, sy0);
            let p10 = sample(sx0, sy1);
            let p11 = sample(sx1, sy1);
            let (r00, g00, b00) = rgb565_parts(p00);
            let (r01, g01, b01) = rgb565_parts(p01);
            let (r10, g10, b10) = rgb565_parts(p10);
            let (r11, g11, b11) = rgb565_parts(p11);
            let blend = |a0: u8, b0: u8, a1: u8, b1: u8| -> u8 {
                let top = u32::from(a0) * wx_inv + u32::from(b0) * wx;
                let bot = u32::from(a1) * wx_inv + u32::from(b1) * wx;
                ((top * wy_inv + bot * wy + 32768) >> 16) as u8
            };
            put_rgb(
                row,
                x,
                bpp,
                blend(r00, r01, r10, r11),
                blend(g00, g01, g10, g11),
                blend(b00, b01, b10, b11),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{embedded_frame, render_frame};

    fn panel_base(w: u32, h: u32, bpp: u32) -> (Vec<u8>, usize) {
        let stride = w as usize * (bpp as usize / 8);
        (vec![0u8; stride * h as usize], stride)
    }

    #[test]
    fn baked_tables_are_consistent() {
        assert_eq!(SURFACE_Q3.len(), PHASES * COL_COUNT);
        assert_eq!(SHADE_RGB565.len(), SHADE_LEN);
        assert!(!GLYPH_ALPHA.is_empty());
        for &(idx, _) in GLYPH_ALPHA {
            assert!((idx as usize) < PATCH_W * PATCH_H);
        }
    }

    #[test]
    fn loop_is_seamless_at_phase_wrap() {
        // phase 15 -> phase 0 must be no larger a step than any normal
        // adjacent phase pair; otherwise the loop would visibly "dip".
        let mut max_wrap = 0i32;
        let mut max_step = 0i32;
        for col in 0..COL_COUNT {
            let p15 = i32::from(SURFACE_Q3[15 * COL_COUNT + col]);
            let p0 = i32::from(SURFACE_Q3[col]);
            max_wrap = max_wrap.max((p15 - p0).abs());
            for p in 1..PHASES {
                let a = i32::from(SURFACE_Q3[(p - 1) * COL_COUNT + col]);
                let b = i32::from(SURFACE_Q3[p * COL_COUNT + col]);
                max_step = max_step.max((a - b).abs());
            }
        }
        assert!(
            max_wrap <= max_step,
            "wrap step {max_wrap} exceeds normal step {max_step}"
        );
        // Q3 units: keep the wave inside the capsule with margin to spare.
        for &s in SURFACE_Q3.iter() {
            let y = f64::from(s) / 8.0;
            assert!(
                (368.0..=380.0).contains(&y),
                "waterline {y} leaves the safe capsule band"
            );
        }
    }

    #[test]
    fn ramp_is_smoothstep_from_zero_to_full() {
        assert_eq!(wave_ramp_q8(0), 0);
        assert_eq!(wave_ramp_q8(RAMP_MS), 256);
        assert_eq!(wave_ramp_q8(RAMP_MS * 10), 256);
        let mut prev = -1;
        for ms in 0..=RAMP_MS {
            let v = wave_ramp_q8(ms);
            assert!(v >= prev, "ramp must be monotonic");
            assert!((0..=256).contains(&v));
            prev = v;
        }
        assert!(wave_ramp_q8(60) > 100 && wave_ramp_q8(60) < 160);
    }

    #[test]
    fn wave_patch_changes_only_the_badge_interior() {
        let frame = embedded_frame().unwrap();
        for (w, h, bpp) in [(640u32, 480u32, 32u32), (720, 480, 32), (720, 720, 16)] {
            let (mut base, stride) = panel_base(w, h, bpp);
            render_frame(&mut base, w, h, bpp, stride, &frame).unwrap();
            let before = base.clone();
            render_wave_patch(&mut base, w, h, bpp, stride, &frame, 4, 256).unwrap();
            let bpx = bpp as usize / 8;
            let mut changed = 0u32;
            let (x0, y0, cw, ch) = cover_crop(FRAME_W, FRAME_H, w, h);
            for y in 0..h {
                for x in 0..w {
                    let o = y as usize * stride + x as usize * bpx;
                    if base[o..o + bpx] != before[o..o + bpx] {
                        changed += 1;
                        let (sx0, _) = axis_sample(x, w, x0, cw);
                        let (sy0, _) = axis_sample(y, h, y0, ch);
                        // A destination pixel blends two source neighbours, so
                        // it may touch the patch through either of them.
                        let sx_ok = (sx0 as i32) >= PATCH_X0 - 1
                            && (sx0 as i32) < PATCH_X0 + PATCH_W as i32;
                        let sy_ok = (sy0 as i32) >= PATCH_Y0 - 1
                            && (sy0 as i32) < PATCH_Y0 + PATCH_H as i32;
                        assert!(
                            sx_ok,
                            "panel pixel ({x},{y}) maps to source x={sx0}, outside the badge patch"
                        );
                        assert!(
                            sy_ok,
                            "panel pixel ({x},{y}) maps to source y={sy0}, outside the badge patch"
                        );
                    }
                }
            }
            assert!(
                changed > 500,
                "phase 4 should move a visible area on {w}x{h}, got {changed} changed pixels"
            );
            // The rest of the frame (e.g. top-left corner and the logo
            // wordmark rows) must be byte-identical.
            assert_eq!(&base[..stride], &before[..stride]);
        }
    }

    #[test]
    fn phases_differ_and_zero_ramp_restores_flat_line() {
        let frame = embedded_frame().unwrap();
        let (w, h, bpp) = (640u32, 480u32, 32u32);
        let (mut a, stride) = panel_base(w, h, bpp);
        render_frame(&mut a, w, h, bpp, stride, &frame).unwrap();
        render_wave_patch(&mut a, w, h, bpp, stride, &frame, 4, 256).unwrap();
        let p4 = a.clone();
        render_wave_patch(&mut a, w, h, bpp, stride, &frame, 12, 256).unwrap();
        assert_ne!(p4, a, "different phases must produce different pixels");
        // Ramp 0 means "still at the flat rest line": every phase agrees.
        let (mut b, _) = panel_base(w, h, bpp);
        render_frame(&mut b, w, h, bpp, stride, &frame).unwrap();
        render_wave_patch(&mut b, w, h, bpp, stride, &frame, 0, 0).unwrap();
        let rest0 = b.clone();
        render_wave_patch(&mut b, w, h, bpp, stride, &frame, 9, 0).unwrap();
        assert_eq!(rest0, b, "ramp 0 must not depend on phase");
    }

    #[test]
    fn unsupported_geometry_is_rejected_before_writing() {
        let frame = embedded_frame().unwrap();
        let mut base = vec![0x55u8; 64];
        assert!(render_wave_patch(&mut base, 8, 8, 8, 8, &frame, 0, 256).is_err());
        assert!(render_wave_patch(&mut base, 8, 8, 16, 8, &frame, 0, 256).is_err());
        assert!(render_wave_patch(&mut base, 0, 0, 16, 16, &frame, 0, 256).is_err());
        assert!(base.iter().all(|&b| b == 0x55));
    }
}
