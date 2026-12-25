use crate::canvas::Canvas;
use crate::draw::{Draw, TexId};

pub(crate) struct SoftTex {
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) rgba: Vec<u8>,
    pub(crate) nearest: bool,
}

/// Pure-CPU RGBA8888 compositor backing [`crate::Compositor::new_software`].
///
/// Renders `Draw::Rect`, `Draw::Tex`, and `Draw::Turned` in the exact same
/// logical coordinate space and alpha-blending model as the GLES2 `Sprites`
/// pass, while preserving every [`TexId`] index so [`crate::Compositor::promote_to_gl`]
/// can upload live textures to OpenGL seamlessly with zero visual jump.
pub(crate) struct SoftCompositor {
    w: u32,
    h: u32,
    fb: Vec<u8>,
    textures: Vec<Option<SoftTex>>,
    last_draws: Vec<Draw>,
    last_gain: [f32; 3],
    tex_dirty: bool,
    frame_dirty: bool,
    pub(crate) pending_paper: Option<(u32, Vec<u8>)>,
    pub(crate) pending_bezel: Option<(u32, u32, Vec<u8>)>,
    pub(crate) pending_turn: Option<((u32, u32), bool)>,
}

impl SoftCompositor {
    pub(crate) fn new(canvas: Canvas) -> Self {
        let (w, h) = (canvas.w(), canvas.h());
        let mut fb = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in fb.chunks_exact_mut(4) {
            px[3] = 255;
        }
        SoftCompositor {
            w,
            h,
            fb,
            textures: Vec::new(),
            last_draws: Vec::new(),
            last_gain: [1.0, 1.0, 1.0],
            tex_dirty: true,
            frame_dirty: true,
            pending_paper: None,
            pending_bezel: None,
            pending_turn: None,
        }
    }

    pub(crate) fn create_texture(&mut self, w: u32, h: u32, rgba: &[u8], nearest: bool) -> TexId {
        let need = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        let data = if rgba.len() >= need {
            rgba[..need].to_vec()
        } else {
            let mut v = vec![0u8; need];
            v[..rgba.len()].copy_from_slice(rgba);
            v
        };
        let id = TexId::from_index(self.textures.len());
        self.textures.push(Some(SoftTex {
            w,
            h,
            rgba: data,
            nearest,
        }));
        self.tex_dirty = true;
        id
    }

    pub(crate) fn update_texture(&mut self, id: TexId, w: u32, h: u32, rgba: &[u8]) {
        let Some(slot) = self.textures.get_mut(id.index()) else {
            return;
        };
        let need = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        if rgba.len() < need {
            return;
        }
        let nearest = slot.as_ref().is_some_and(|t| t.nearest);
        *slot = Some(SoftTex {
            w,
            h,
            rgba: rgba[..need].to_vec(),
            nearest,
        });
        self.tex_dirty = true;
    }

    pub(crate) fn delete_texture(&mut self, id: TexId) {
        if let Some(slot) = self.textures.get_mut(id.index()) {
            if slot.take().is_some() {
                self.tex_dirty = true;
            }
        }
    }

    pub(crate) fn draw_list(&mut self, items: &[Draw], gain: [f32; 3]) {
        if !self.tex_dirty && self.last_gain == gain && self.last_draws == items {
            return;
        }
        for px in self.fb.chunks_exact_mut(4) {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            px[3] = 255;
        }
        let (dw, dh) = (self.w as usize, self.h as usize);
        for item in items {
            match *item {
                Draw::Rect {
                    x,
                    y,
                    w,
                    h,
                    colour,
                } => {
                    fill_rect(&mut self.fb, dw, dh, x, y, w, h, colour);
                }
                Draw::Tex {
                    x,
                    y,
                    w,
                    h,
                    tex,
                    alpha,
                } => {
                    if alpha <= 0.0 {
                        continue;
                    }
                    if let Some(Some(t)) = self.textures.get(tex.index()) {
                        blit_tex(&mut self.fb, dw, dh, t, x, y, w, h, alpha);
                    }
                }
                Draw::Turned {
                    x,
                    y,
                    w,
                    h,
                    tex,
                    alpha,
                    turn,
                } => {
                    if alpha <= 0.0 {
                        continue;
                    }
                    if let Some(Some(t)) = self.textures.get(tex.index()) {
                        if turn.abs() < 1e-4 {
                            blit_tex(&mut self.fb, dw, dh, t, x, y, w, h, alpha);
                        } else {
                            blit_turned(&mut self.fb, dw, dh, t, x, y, w, h, alpha, turn);
                        }
                    }
                }
                Draw::Game | Draw::Glow | Draw::Shot { .. } => {}
            }
        }
        if (gain[0] - 1.0).abs() > 1e-4
            || (gain[1] - 1.0).abs() > 1e-4
            || (gain[2] - 1.0).abs() > 1e-4
        {
            let gr = (gain[0].clamp(0.0, 1.0) * 256.0).round() as u32;
            let gg = (gain[1].clamp(0.0, 1.0) * 256.0).round() as u32;
            let gb = (gain[2].clamp(0.0, 1.0) * 256.0).round() as u32;
            for px in self.fb.chunks_exact_mut(4) {
                px[0] = ((px[0] as u32 * gr) >> 8) as u8;
                px[1] = ((px[1] as u32 * gg) >> 8) as u8;
                px[2] = ((px[2] as u32 * gb) >> 8) as u8;
            }
        }
        self.last_draws.clear();
        self.last_draws.extend_from_slice(items);
        self.last_gain = gain;
        self.tex_dirty = false;
        self.frame_dirty = true;
    }

    pub(crate) fn frame(&self) -> (u32, u32, &[u8]) {
        (self.w, self.h, &self.fb)
    }

    pub(crate) fn take_dirty(&mut self) -> bool {
        std::mem::replace(&mut self.frame_dirty, false)
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        Vec<Option<SoftTex>>,
        Option<(u32, Vec<u8>)>,
        Option<(u32, u32, Vec<u8>)>,
        Option<((u32, u32), bool)>,
    ) {
        (
            self.textures,
            self.pending_paper,
            self.pending_bezel,
            self.pending_turn,
        )
    }
}

#[inline]
fn blend_pixel(dst: &mut [u8], sr: u32, sg: u32, sb: u32, sa: u32) {
    if sa == 0 {
        return;
    }
    if sa >= 255 {
        dst[0] = sr as u8;
        dst[1] = sg as u8;
        dst[2] = sb as u8;
        dst[3] = 255;
    } else {
        let inv = 255 - sa;
        dst[0] = ((sr * sa + dst[0] as u32 * inv + 127) / 255) as u8;
        dst[1] = ((sg * sa + dst[1] as u32 * inv + 127) / 255) as u8;
        dst[2] = ((sb * sa + dst[2] as u32 * inv + 127) / 255) as u8;
        dst[3] = 255;
    }
}

fn fill_rect(
    dst: &mut [u8],
    dw: usize,
    dh: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    colour: [f32; 4],
) {
    let sa = (colour[3].clamp(0.0, 1.0) * 255.0).round() as u32;
    if sa == 0 || w <= 0.0 || h <= 0.0 {
        return;
    }
    let sr = (colour[0].clamp(0.0, 1.0) * 255.0).round() as u32;
    let sg = (colour[1].clamp(0.0, 1.0) * 255.0).round() as u32;
    let sb = (colour[2].clamp(0.0, 1.0) * 255.0).round() as u32;

    let x0 = (x.floor() as i32).max(0) as usize;
    let y0 = (y.floor() as i32).max(0) as usize;
    let x1 = ((x + w).ceil() as i32).clamp(0, dw as i32) as usize;
    let y1 = ((y + h).ceil() as i32).clamp(0, dh as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    if sa == 255 {
        let px = [sr as u8, sg as u8, sb as u8, 255];
        for yy in y0..y1 {
            let row = &mut dst[(yy * dw + x0) * 4..(yy * dw + x1) * 4];
            for d in row.chunks_exact_mut(4) {
                d.copy_from_slice(&px);
            }
        }
    } else {
        for yy in y0..y1 {
            let row = &mut dst[(yy * dw + x0) * 4..(yy * dw + x1) * 4];
            for d in row.chunks_exact_mut(4) {
                blend_pixel(d, sr, sg, sb, sa);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_tex(
    dst: &mut [u8],
    dw: usize,
    dh: usize,
    tex: &SoftTex,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    alpha: f32,
) {
    let sw = tex.w as usize;
    let sh = tex.h as usize;
    if sw == 0 || sh == 0 || w <= 0.0 || h <= 0.0 || tex.rgba.len() < sw * sh * 4 {
        return;
    }
    let alpha_u8 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if alpha_u8 == 0 {
        return;
    }

    let ox = x.round() as i32;
    let oy = y.round() as i32;
    let rw = w.round() as usize;
    let rh = h.round() as usize;

    // Fast 1:1 unscaled path (covers wallpaper, vignette, backdrop, title, HUD, legends).
    if rw == sw && rh == sh && (x - ox as f32).abs() < 0.05 && (y - oy as f32).abs() < 0.05 {
        let x0 = ox.max(0) as usize;
        let y0 = oy.max(0) as usize;
        let x1 = (ox + sw as i32).clamp(0, dw as i32) as usize;
        let y1 = (oy + sh as i32).clamp(0, dh as i32) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let sx0 = (x0 as i32 - ox) as usize;
        let span = x1 - x0;
        for yy in y0..y1 {
            let sy = (yy as i32 - oy) as usize;
            let srow = &tex.rgba[(sy * sw + sx0) * 4..(sy * sw + sx0 + span) * 4];
            let drow = &mut dst[(yy * dw + x0) * 4..(yy * dw + x1) * 4];
            if alpha_u8 == 255 {
                for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                    let a = s[3] as u32;
                    if a == 0 {
                        continue;
                    }
                    if a == 255 {
                        d[0] = s[0];
                        d[1] = s[1];
                        d[2] = s[2];
                        d[3] = 255;
                    } else {
                        blend_pixel(d, s[0] as u32, s[1] as u32, s[2] as u32, a);
                    }
                }
            } else {
                for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                    let a = (s[3] as u32 * alpha_u8 + 127) / 255;
                    blend_pixel(d, s[0] as u32, s[1] as u32, s[2] as u32, a);
                }
            }
        }
        return;
    }

    // Scaled path: bilinear for linear textures (e.g. 85% cartridges), nearest otherwise.
    let x0 = (x.floor() as i32).max(0) as usize;
    let y0 = (y.floor() as i32).max(0) as usize;
    let x1 = ((x + w).ceil() as i32).clamp(0, dw as i32) as usize;
    let y1 = ((y + h).ceil() as i32).clamp(0, dh as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let sw_f = sw as f32;
    let sh_f = sh as f32;
    for yy in y0..y1 {
        let v = ((yy as f32 + 0.5 - y) * inv_h).clamp(0.0, 1.0);
        let drow = &mut dst[yy * dw * 4..(yy + 1) * dw * 4];
        for xx in x0..x1 {
            let u = ((xx as f32 + 0.5 - x) * inv_w).clamp(0.0, 1.0);
            let [r, g, b, a] = if tex.nearest {
                sample_nearest(&tex.rgba, sw, sh, u * sw_f, v * sh_f)
            } else {
                sample_bilinear(&tex.rgba, sw, sh, u * sw_f - 0.5, v * sh_f - 0.5)
            };
            let a = (a * alpha_u8 + 127) / 255;
            blend_pixel(&mut drow[xx * 4..xx * 4 + 4], r, g, b, a);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_turned(
    dst: &mut [u8],
    dw: usize,
    dh: usize,
    tex: &SoftTex,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    alpha: f32,
    turn: f32,
) {
    let sw = tex.w as usize;
    let sh = tex.h as usize;
    if sw == 0 || sh == 0 || w <= 0.0 || h <= 0.0 || tex.rgba.len() < sw * sh * 4 {
        return;
    }
    let alpha_u8 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if alpha_u8 == 0 {
        return;
    }
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hw = w * 0.5;
    let hh = h * 0.5;
    let (sin, cos) = turn.sin_cos();
    let rx = hw * cos.abs() + hh * sin.abs();
    let ry = hw * sin.abs() + hh * cos.abs();
    let x0 = ((cx - rx).floor() as i32).max(0) as usize;
    let y0 = ((cy - ry).floor() as i32).max(0) as usize;
    let x1 = ((cx + rx).ceil() as i32).clamp(0, dw as i32) as usize;
    let y1 = ((cy + ry).ceil() as i32).clamp(0, dh as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let sw_f = sw as f32;
    let sh_f = sh as f32;
    for yy in y0..y1 {
        let dy = yy as f32 + 0.5 - cy;
        let drow = &mut dst[yy * dw * 4..(yy + 1) * dw * 4];
        for xx in x0..x1 {
            let dx = xx as f32 + 0.5 - cx;
            // Inverse of SPRITE_VERT rotation: (cos*lx - sin*ly, sin*lx + cos*ly).
            let lx = cos * dx + sin * dy;
            let ly = -sin * dx + cos * dy;
            let u = (lx + hw) * inv_w;
            let v = (ly + hh) * inv_h;
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            let [r, g, b, a] = if tex.nearest {
                sample_nearest(&tex.rgba, sw, sh, u * sw_f, v * sh_f)
            } else {
                sample_bilinear(&tex.rgba, sw, sh, u * sw_f - 0.5, v * sh_f - 0.5)
            };
            let a = (a * alpha_u8 + 127) / 255;
            blend_pixel(&mut drow[xx * 4..xx * 4 + 4], r, g, b, a);
        }
    }
}

#[inline]
fn sample_nearest(rgba: &[u8], sw: usize, sh: usize, fx: f32, fy: f32) -> [u32; 4] {
    let x = (fx.floor() as isize).clamp(0, sw as isize - 1) as usize;
    let y = (fy.floor() as isize).clamp(0, sh as isize - 1) as usize;
    let o = (y * sw + x) * 4;
    [
        rgba[o] as u32,
        rgba[o + 1] as u32,
        rgba[o + 2] as u32,
        rgba[o + 3] as u32,
    ]
}

#[inline]
fn sample_bilinear(rgba: &[u8], sw: usize, sh: usize, fx: f32, fy: f32) -> [u32; 4] {
    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    let tx = ((fx - x0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
    let ty = ((fy - y0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
    let ix0 = x0.clamp(0, sw as isize - 1) as usize;
    let iy0 = y0.clamp(0, sh as isize - 1) as usize;
    let ix1 = (x0 + 1).clamp(0, sw as isize - 1) as usize;
    let iy1 = (y0 + 1).clamp(0, sh as isize - 1) as usize;

    let o00 = (iy0 * sw + ix0) * 4;
    let o10 = (iy0 * sw + ix1) * 4;
    let o01 = (iy1 * sw + ix0) * 4;
    let o11 = (iy1 * sw + ix1) * 4;

    let wx1 = tx;
    let wx0 = 256 - tx;
    let wy1 = ty;
    let wy0 = 256 - ty;
    let w00 = wx0 * wy0;
    let w10 = wx1 * wy0;
    let w01 = wx0 * wy1;
    let w11 = wx1 * wy1;

    let mut out = [0u32; 4];
    for c in 0..4 {
        let sum = rgba[o00 + c] as u32 * w00
            + rgba[o10 + c] as u32 * w10
            + rgba[o01 + c] as u32 * w01
            + rgba[o11 + c] as u32 * w11;
        out[c] = (sum + 32_768) >> 16;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_rect_and_skips_identical_frames() {
        let mut soft = SoftCompositor::new(Canvas::WIDE);
        let ops = [Draw::Rect {
            x: 10.0,
            y: 20.0,
            w: 4.0,
            h: 4.0,
            colour: [1.0, 0.5, 0.0, 1.0],
        }];
        soft.draw_list(&ops, [1.0, 1.0, 1.0]);
        assert!(soft.take_dirty());
        let (w, _, fb) = soft.frame();
        let o = (20 * w as usize + 10) * 4;
        assert_eq!(&fb[o..o + 4], &[255, 128, 0, 255]);

        // Second identical frame is a no-op.
        soft.draw_list(&ops, [1.0, 1.0, 1.0]);
        assert!(!soft.take_dirty());
    }

    #[test]
    fn preserves_tex_ids_across_deletes_and_blends_tex() {
        let mut soft = SoftCompositor::new(Canvas::WIDE);
        let t0 = soft.create_texture(1, 1, &[200, 100, 50, 255], false);
        let t1 = soft.create_texture(1, 1, &[0, 255, 0, 128], false);
        soft.delete_texture(t0);
        assert_eq!(t0.index(), 0);
        assert_eq!(t1.index(), 1);
        let ops = [
            Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: 4.0,
                h: 4.0,
                colour: [1.0, 0.0, 0.0, 1.0],
            },
            Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: 4.0,
                h: 4.0,
                tex: t1,
                alpha: 1.0,
            },
        ];
        soft.draw_list(&ops, [1.0, 1.0, 1.0]);
        let (_, _, fb) = soft.frame();
        assert!(fb[0] > 120 && fb[0] < 135);
        assert!(fb[1] > 120 && fb[1] < 135);
        assert_eq!(fb[2], 0);
        let (textures, _, _, _) = soft.into_parts();
        assert!(textures[0].is_none());
        assert!(textures[1].is_some());
    }
}
