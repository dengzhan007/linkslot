use crate::canvas::Canvas;
use crate::draw::{Draw, TexId};
use crate::ghost::{FrameBlend, Lcd};
use crate::lcd3x::ScreenEffect;
use crate::pipeline::WHOLE_TEXTURE;
use crate::power::{screen_brightness, screen_rect, screen_rect_aspect, screen_rect_fit};

pub(crate) struct SoftTex {
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) rgba: Vec<u8>,
    pub(crate) nearest: bool,
    pub(crate) opaque: bool,
}

/// Game-pass state mirrored on the CPU while [`SoftCompositor`] is active so
/// Fast-Resume can present live game frames on a DRM dumb buffer and replay the
/// exact geometry, shader settings, and latest frame into `GlBackend` during
/// [`crate::Compositor::promote_to_gl`].
pub(crate) struct SoftGameState {
    pub(crate) xrgb8888: Vec<u8>,
    pub(crate) src_w: u32,
    pub(crate) src_h: u32,
    pub(crate) has_frame: bool,
    pub(crate) effect: ScreenEffect,
    pub(crate) blend: FrameBlend,
    pub(crate) lcd: Lcd,
    pub(crate) pic: [f32; 4],
    pub(crate) src: [f32; 4],
    pub(crate) fit: bool,
    pub(crate) fit_from_picture: bool,
    pub(crate) fit_aspect: Option<f32>,
    pub(crate) target: Option<[f32; 4]>,
    pub(crate) window: Option<[f32; 4]>,
    pub(crate) power: f32,
}

impl Default for SoftGameState {
    fn default() -> Self {
        SoftGameState {
            xrgb8888: Vec::new(),
            src_w: 240,
            src_h: 160,
            has_frame: false,
            effect: ScreenEffect::Lcd3x,
            blend: FrameBlend::Off,
            lcd: Lcd::default(),
            pic: WHOLE_TEXTURE,
            src: WHOLE_TEXTURE,
            fit: false,
            fit_from_picture: false,
            fit_aspect: None,
            target: None,
            window: None,
            power: 1.0,
        }
    }
}

impl SoftGameState {
    fn rect(&self, canvas: Canvas) -> (f32, f32, f32, f32) {
        let (fit_w, fit_h) = if self.fit_from_picture {
            (
                (self.src[2] * self.src_w as f32).round().max(1.0) as u32,
                (self.src[3] * self.src_h as f32).round().max(1.0) as u32,
            )
        } else {
            (self.src_w, self.src_h)
        };
        if let Some(rect) = self.target {
            (rect[0], rect[1], rect[2], rect[3])
        } else if let Some(window) = self.window {
            crate::power::window_rect(canvas, window, self.power)
        } else if self.fit {
            match self.fit_aspect {
                Some(aspect) => screen_rect_aspect(canvas, aspect, self.power),
                None => screen_rect_fit(canvas, fit_w, fit_h, self.power),
            }
        } else {
            screen_rect(canvas, self.src_w, self.src_h, self.power)
        }
    }
}

/// Pure-CPU RGBA8888 compositor backing [`crate::Compositor::new_software`].
///
/// Renders `Draw::Rect`, `Draw::Tex`, `Draw::Turned`, `Draw::Game`, and
/// `Draw::Shot` in the exact same logical coordinate space and alpha-blending
/// model as the GLES2 `Sprites` and `GamePass` passes, while preserving every
/// [`TexId`] index and game-pass state so [`crate::Compositor::promote_to_gl`]
/// can upload live textures and the current game frame to OpenGL seamlessly
/// with zero visual jump.
pub(crate) struct SoftCompositor {
    canvas: Canvas,
    w: u32,
    h: u32,
    fb: Vec<u8>,
    textures: Vec<Option<SoftTex>>,
    last_draws: Vec<Draw>,
    last_gain: [f32; 3],
    tex_dirty: bool,
    frame_dirty: bool,
    pub(crate) game: SoftGameState,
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
            canvas,
            w,
            h,
            fb,
            textures: Vec::new(),
            last_draws: Vec::new(),
            last_gain: [1.0, 1.0, 1.0],
            tex_dirty: true,
            frame_dirty: true,
            game: SoftGameState::default(),
            pending_paper: None,
            pending_bezel: None,
            pending_turn: None,
        }
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.tex_dirty = true;
    }

    pub(crate) fn upload_game(&mut self, xrgb8888: &[u8], w: u32, h: u32) {
        let need = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        if w == 0 || h == 0 || xrgb8888.len() < need {
            return;
        }
        self.game.xrgb8888.clear();
        self.game.xrgb8888.extend_from_slice(&xrgb8888[..need]);
        self.game.src_w = w;
        self.game.src_h = h;
        self.game.has_frame = true;
        self.tex_dirty = true;
    }

    pub(crate) fn take_game(&mut self) -> SoftGameState {
        std::mem::take(&mut self.game)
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
        let opaque = !data.is_empty() && data.chunks_exact(4).all(|px| px[3] == 255);
        let id = TexId::from_index(self.textures.len());
        self.textures.push(Some(SoftTex {
            w,
            h,
            rgba: data,
            nearest,
            opaque,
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
        let data = rgba[..need].to_vec();
        let opaque = !data.is_empty() && data.chunks_exact(4).all(|px| px[3] == 255);
        *slot = Some(SoftTex {
            w,
            h,
            rgba: data,
            nearest,
            opaque,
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
        if !first_covers_fb(
            &self.textures,
            self.canvas,
            &self.game,
            self.w as f32,
            self.h as f32,
            items.first(),
        ) {
            for px in self.fb.chunks_exact_mut(4) {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
                px[3] = 255;
            }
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
                Draw::Game => {
                    if self.game.has_frame && self.game.power > 0.0 {
                        let (x, y, w, h) = self.game.rect(self.canvas);
                        let bright = screen_brightness(self.game.power);
                        blit_game_xrgb(
                            &mut self.fb,
                            dw,
                            dh,
                            &self.game.xrgb8888,
                            self.game.src_w as usize,
                            self.game.src_h as usize,
                            self.game.src,
                            x,
                            y,
                            w,
                            h,
                            bright,
                        );
                    }
                }
                Draw::Shot { tex } => {
                    if self.game.power > 0.0 {
                        if let Some(Some(t)) = self.textures.get(tex.index()) {
                            let (x, y, w, h) = self.game.rect(self.canvas);
                            blit_tex(&mut self.fb, dw, dh, t, x, y, w, h, 1.0);
                        }
                    }
                }
                Draw::Glow => {}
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

/// Blit a little-endian `XRGB8888` (`[B, G, R, _]`) emulator frame into the
/// RGBA8888 software framebuffer, using a tight integer-scale row-copy path
/// for uncropped full-integer upscales (e.g. GBA 240×160 -> 720×480 at 3×)
/// and fixed-point nearest-neighbor scaling otherwise.
#[allow(clippy::too_many_arguments)]
fn blit_game_xrgb(
    dst: &mut [u8],
    dw: usize,
    dh: usize,
    xrgb: &[u8],
    sw: usize,
    sh: usize,
    src_uv: [f32; 4],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    bright: f32,
) {
    if sw == 0 || sh == 0 || w <= 0.0 || h <= 0.0 || xrgb.len() < sw * sh * 4 {
        return;
    }
    let b_u32 = (bright.clamp(0.0, 1.0) * 256.0).round() as u32;
    if b_u32 == 0 {
        return;
    }

    let ox = x.round() as i32;
    let oy = y.round() as i32;
    let rw = w.round() as usize;
    let rh = h.round() as usize;
    let full_uv = (src_uv[0]).abs() < 1e-4
        && (src_uv[1]).abs() < 1e-4
        && (src_uv[2] - 1.0).abs() < 1e-4
        && (src_uv[3] - 1.0).abs() < 1e-4;

    if full_uv
        && b_u32 >= 256
        && ox >= 0
        && oy >= 0
        && (ox as usize) + rw <= dw
        && (oy as usize) + rh <= dh
        && rw % sw == 0
        && rh % sh == 0
        && rw / sw == rh / sh
        && rw >= sw
    {
        let scale = rw / sw;
        let ox = ox as usize;
        let oy = oy as usize;
        let row_bytes = rw * 4;
        for sy in 0..sh {
            let srow = &xrgb[sy * sw * 4..(sy + 1) * sw * 4];
            let dy0 = oy + sy * scale;
            let first_start = (dy0 * dw + ox) * 4;
            let first_end = first_start + row_bytes;
            {
                let drow = &mut dst[first_start..first_end];
                let mut di = 0usize;
                for s in srow.chunks_exact(4) {
                    let px = [s[2], s[1], s[0], 255];
                    for _ in 0..scale {
                        drow[di..di + 4].copy_from_slice(&px);
                        di += 4;
                    }
                }
            }
            for rep in 1..scale {
                let dst_start = ((dy0 + rep) * dw + ox) * 4;
                dst.copy_within(first_start..first_end, dst_start);
            }
        }
        return;
    }

    let x0 = (x.floor() as i32).max(0) as usize;
    let y0 = (y.floor() as i32).max(0) as usize;
    let x1 = ((x + w).ceil() as i32).clamp(0, dw as i32) as usize;
    let y1 = ((y + h).ceil() as i32).clamp(0, dh as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let u0 = src_uv[0] as f64 * sw as f64;
    let v0 = src_uv[1] as f64 * sh as f64;
    let uw = src_uv[2] as f64 * sw as f64;
    let vh = src_uv[3] as f64 * sh as f64;
    let du_fp = ((uw / w as f64) * 65536.0).round() as i64;
    let u_start_fp = ((u0 + ((x0 as f64 + 0.5 - x as f64) / w as f64) * uw) * 65536.0) as i64;
    let max_x = sw as isize - 1;
    let max_y = sh as isize - 1;

    for yy in y0..y1 {
        let fy = (v0 + ((yy as f64 + 0.5 - y as f64) / h as f64) * vh).floor() as isize;
        let sy = fy.clamp(0, max_y) as usize;
        let srow = &xrgb[sy * sw * 4..(sy + 1) * sw * 4];
        let drow = &mut dst[yy * dw * 4..(yy + 1) * dw * 4];
        let mut u_fp = u_start_fp;
        if b_u32 >= 256 {
            for xx in x0..x1 {
                let sx = ((u_fp >> 16) as isize).clamp(0, max_x) as usize;
                u_fp += du_fp;
                let so = sx * 4;
                let doff = xx * 4;
                drow[doff] = srow[so + 2];
                drow[doff + 1] = srow[so + 1];
                drow[doff + 2] = srow[so];
                drow[doff + 3] = 255;
            }
        } else {
            for xx in x0..x1 {
                let sx = ((u_fp >> 16) as isize).clamp(0, max_x) as usize;
                u_fp += du_fp;
                let so = sx * 4;
                let doff = xx * 4;
                drow[doff] = ((srow[so + 2] as u32 * b_u32) >> 8) as u8;
                drow[doff + 1] = ((srow[so + 1] as u32 * b_u32) >> 8) as u8;
                drow[doff + 2] = ((srow[so] as u32 * b_u32) >> 8) as u8;
                drow[doff + 3] = 255;
            }
        }
    }
}

fn first_covers_fb(
    textures: &[Option<SoftTex>],
    canvas: Canvas,
    game: &SoftGameState,
    fw: f32,
    fh: f32,
    first: Option<&Draw>,
) -> bool {
    match first {
        Some(Draw::Game) => {
            if !game.has_frame || game.power <= 0.0 {
                return false;
            }
            let (x, y, w, h) = game.rect(canvas);
            x <= 0.0 && y <= 0.0 && x + w >= fw && y + h >= fh
        }
        Some(Draw::Rect {
            x,
            y,
            w,
            h,
            colour,
        }) => colour[3] >= 1.0 && *x <= 0.0 && *y <= 0.0 && *x + *w >= fw && *y + *h >= fh,
        Some(Draw::Tex {
            x,
            y,
            w,
            h,
            tex,
            alpha,
        }) => {
            *alpha >= 1.0
                && *x <= 0.0
                && *y <= 0.0
                && *x + *w >= fw
                && *y + *h >= fh
                && textures
                    .get(tex.index())
                    .and_then(|s| s.as_ref())
                    .is_some_and(|t| t.opaque)
        }
        _ => false,
    }
}

/// Bit-exact `(v + 127) / 255` for all `v` in `0..=65025` without division.
#[inline(always)]
fn div255(v: u32) -> u32 {
    let t = v + 128;
    (t + (t >> 8)) >> 8
}

#[inline(always)]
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
        dst[0] = div255(sr * sa + dst[0] as u32 * inv) as u8;
        dst[1] = div255(sg * sa + dst[1] as u32 * inv) as u8;
        dst[2] = div255(sb * sa + dst[2] as u32 * inv) as u8;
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
        if alpha_u8 == 255 && tex.opaque {
            for yy in y0..y1 {
                let sy = (yy as i32 - oy) as usize;
                let srow = &tex.rgba[(sy * sw + sx0) * 4..(sy * sw + sx0 + span) * 4];
                let drow = &mut dst[(yy * dw + x0) * 4..(yy * dw + x1) * 4];
                drow.copy_from_slice(srow);
            }
            return;
        }
        let blend_rows = |dst_slice: &mut [u8], y_start: usize, y_end: usize| {
            for yy in y_start..y_end {
                let sy = (yy as i32 - oy) as usize;
                let srow = &tex.rgba[(sy * sw + sx0) * 4..(sy * sw + sx0 + span) * 4];
                let d_off = (yy - y_start) * dw * 4 + x0 * 4;
                let drow = &mut dst_slice[d_off..d_off + span * 4];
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
                        let a = div255(s[3] as u32 * alpha_u8);
                        blend_pixel(d, s[0] as u32, s[1] as u32, s[2] as u32, a);
                    }
                }
            }
        };
        let rows = y1 - y0;
        let dst_band = &mut dst[y0 * dw * 4..y1 * dw * 4];
        if span * rows >= 65_536 && rows >= 16 {
            let chunk_rows = rows.div_ceil(4);
            let chunk_bytes = chunk_rows * dw * 4;
            std::thread::scope(|s| {
                for (i, band) in dst_band.chunks_mut(chunk_bytes).enumerate() {
                    let ys = y0 + i * chunk_rows;
                    let ye = (ys + chunk_rows).min(y1);
                    s.spawn(move || blend_rows(band, ys, ye));
                }
            });
        } else {
            blend_rows(dst_band, y0, y1);
        }
        return;
    }

    // Scaled path: fixed-point stepping with row-hoisted Y coordinates.
    let x0 = (x.floor() as i32).max(0) as usize;
    let y0 = (y.floor() as i32).max(0) as usize;
    let x1 = ((x + w).ceil() as i32).clamp(0, dw as i32) as usize;
    let y1 = ((y + h).ceil() as i32).clamp(0, dh as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let du = (sw as f64 / w as f64) * 65536.0;
    let dv = (sh as f64 / h as f64) * 65536.0;
    let du_fp = du.round() as i64;
    let max_x = sw as isize - 1;
    let max_y = sh as isize - 1;

    if tex.nearest {
        let u_start_fp = (((x0 as f64 + 0.5 - x as f64) / w as f64) * sw as f64 * 65536.0) as i64;
        for yy in y0..y1 {
            let fy = (((yy as f64 + 0.5 - y as f64) / h as f64) * sh as f64).floor() as isize;
            let sy = fy.clamp(0, max_y) as usize;
            let srow = &tex.rgba[sy * sw * 4..(sy + 1) * sw * 4];
            let drow = &mut dst[yy * dw * 4..(yy + 1) * dw * 4];
            let mut u_fp = u_start_fp;
            for xx in x0..x1 {
                let sx = ((u_fp >> 16) as isize).clamp(0, max_x) as usize;
                u_fp += du_fp;
                let o = sx * 4;
                let sa = srow[o + 3] as u32;
                if sa == 0 {
                    continue;
                }
                let a = if alpha_u8 == 255 {
                    sa
                } else {
                    div255(sa * alpha_u8)
                };
                blend_pixel(
                    &mut drow[xx * 4..xx * 4 + 4],
                    srow[o] as u32,
                    srow[o + 1] as u32,
                    srow[o + 2] as u32,
                    a,
                );
            }
        }
        return;
    }

    let u_start_fp =
        ((((x0 as f64 + 0.5 - x as f64) / w as f64) * sw as f64 - 0.5) * 65536.0).round() as i64;
    let v_start_fp =
        ((((y0 as f64 + 0.5 - y as f64) / h as f64) * sh as f64 - 0.5) * 65536.0).round() as i64;
    let dv_fp = dv.round() as i64;
    let bilinear_rows = |dst_slice: &mut [u8], y_start: usize, y_end: usize| {
        let mut v_fp = v_start_fp + ((y_start - y0) as i64) * dv_fp;
        for yy in y_start..y_end {
            let y_i = (v_fp >> 16) as isize;
            let wy1 = ((v_fp >> 8) & 0xff) as u32;
            let wy0 = 256 - wy1;
            let iy0 = y_i.clamp(0, max_y) as usize;
            let iy1 = (y_i + 1).clamp(0, max_y) as usize;
            v_fp += dv_fp;

            let row0 = &tex.rgba[iy0 * sw * 4..(iy0 + 1) * sw * 4];
            let row1 = &tex.rgba[iy1 * sw * 4..(iy1 + 1) * sw * 4];
            let d_off = (yy - y_start) * dw * 4;
            let drow = &mut dst_slice[d_off..d_off + dw * 4];
            let mut u_fp = u_start_fp;
            for xx in x0..x1 {
                let x_i = (u_fp >> 16) as isize;
                let wx1 = ((u_fp >> 8) & 0xff) as u32;
                let wx0 = 256 - wx1;
                let ix0 = x_i.clamp(0, max_x) as usize * 4;
                let ix1 = (x_i + 1).clamp(0, max_x) as usize * 4;
                u_fp += du_fp;

                let a00 = row0[ix0 + 3] as u32;
                let a10 = row0[ix1 + 3] as u32;
                let a01 = row1[ix0 + 3] as u32;
                let a11 = row1[ix1 + 3] as u32;
                if (a00 | a10 | a01 | a11) == 0 {
                    continue;
                }
                let w00 = wx0 * wy0;
                let w10 = wx1 * wy0;
                let w01 = wx0 * wy1;
                let w11 = wx1 * wy1;
                let sa = (a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11 + 32_768) >> 16;
                if sa == 0 {
                    continue;
                }
                let r = (row0[ix0] as u32 * w00
                    + row0[ix1] as u32 * w10
                    + row1[ix0] as u32 * w01
                    + row1[ix1] as u32 * w11
                    + 32_768)
                    >> 16;
                let g = (row0[ix0 + 1] as u32 * w00
                    + row0[ix1 + 1] as u32 * w10
                    + row1[ix0 + 1] as u32 * w01
                    + row1[ix1 + 1] as u32 * w11
                    + 32_768)
                    >> 16;
                let b = (row0[ix0 + 2] as u32 * w00
                    + row0[ix1 + 2] as u32 * w10
                    + row1[ix0 + 2] as u32 * w01
                    + row1[ix1 + 2] as u32 * w11
                    + 32_768)
                    >> 16;
                let a = if alpha_u8 == 255 {
                    sa
                } else {
                    div255(sa * alpha_u8)
                };
                blend_pixel(&mut drow[xx * 4..xx * 4 + 4], r, g, b, a);
            }
        }
    };
    let rows = y1 - y0;
    let span = x1 - x0;
    let dst_band = &mut dst[y0 * dw * 4..y1 * dw * 4];
    if span * rows >= 16_384 && rows >= 16 {
        let chunk_rows = rows.div_ceil(4);
        let chunk_bytes = chunk_rows * dw * 4;
        std::thread::scope(|s| {
            for (i, band) in dst_band.chunks_mut(chunk_bytes).enumerate() {
                let ys = y0 + i * chunk_rows;
                let ye = (ys + chunk_rows).min(y1);
                s.spawn(move || bilinear_rows(band, ys, ye));
            }
        });
    } else {
        bilinear_rows(dst_band, y0, y1);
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
            let a = div255(a * alpha_u8);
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

    #[test]
    fn opaque_fast_copy_and_scaled_bilinear_match() {
        let mut soft = SoftCompositor::new(Canvas::WIDE);
        let (fw, fh) = (Canvas::WIDE.w(), Canvas::WIDE.h());
        let bg = vec![42u8; (fw * fh * 4) as usize]
            .chunks_exact(4)
            .flat_map(|_| [40u8, 80, 120, 255])
            .collect::<Vec<_>>();
        let bg_tex = soft.create_texture(fw, fh, &bg, false);
        let fg_tex = soft.create_texture(
            2,
            2,
            &[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
            false,
        );
        let ops = [
            Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: fw as f32,
                h: fh as f32,
                tex: bg_tex,
                alpha: 1.0,
            },
            Draw::Tex {
                x: 10.0,
                y: 10.0,
                w: 4.0,
                h: 4.0,
                tex: fg_tex,
                alpha: 1.0,
            },
        ];
        soft.draw_list(&ops, [1.0, 1.0, 1.0]);
        let (w, _, fb) = soft.frame();
        assert_eq!(&fb[0..4], &[40, 80, 120, 255]);
        let o = (10 * w as usize + 10) * 4;
        assert_eq!(&fb[o..o + 4], &[255, 0, 0, 255]);
    }
}
