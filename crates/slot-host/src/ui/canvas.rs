//! Small RGBA canvas with anti-aliased rounded rectangles, lines and bilinear
//! cover scaling.  The whole 1280x720 frame is composed in memory and then
//! packed into the framebuffer's native 32 bpp layout by `image::pack_frame`.
//!
//! The canvas keeps its public coordinate system at the logical 1280x720 host
//! layout.  For the optional 1080p output (`scale = 1.5`) the backing RGBA
//! buffer becomes 1920x1080 while every drawing primitive and text run scales
//! into physical pixels, keeping all layout math in one coordinate space.

use crate::image::DecodedImage;

#[derive(Debug, Clone)]
pub struct Canvas {
    /// Logical layout width (still 1280 for the 1280x720 / 1920x1080 modes).
    pub width: u32,
    /// Logical layout height (still 720).
    pub height: u32,
    /// Physical RGBA buffer (`pixel_width * pixel_height * 4`).
    pub rgba: Vec<u8>,
    /// When true, blending preserves straight (non-premultiplied) alpha, so
    /// drawings on a transparent canvas become a composable RGBA layer.
    alpha_layer: bool,
    pixel_width: u32,
    pixel_height: u32,
    /// Physical offset of this backing buffer inside the full logical frame,
    /// and its own dimensions (equal to the full frame for normal canvases).
    origin_x: u32,
    origin_y: u32,
    backing_width: u32,
    backing_height: u32,
    scale: f32,
}

impl Canvas {
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self::from_rgba_scaled(width, height, 1.0, rgba)
    }

    /// Physical backing-buffer size (logical size multiplied by `scale`).
    pub fn pixel_size(&self) -> (u32, u32) {
        (self.pixel_width, self.pixel_height)
    }

    /// Build a canvas whose logical layout is `width x height` but whose
    /// backing buffer is `scale` times larger (1.0 = 720p, 1.5 = 1080p).
    pub fn from_rgba_scaled(width: u32, height: u32, scale: f32, rgba: Vec<u8>) -> Self {
        let (pixel_width, pixel_height) = scaled_size(width, height, scale);
        assert_eq!(
            rgba.len(),
            pixel_width as usize * pixel_height as usize * 4,
            "canvas rgba buffer must match scaled pixel size"
        );
        Canvas {
            width,
            height,
            rgba,
            alpha_layer: false,
            pixel_width,
            pixel_height,
            origin_x: 0,
            origin_y: 0,
            backing_width: pixel_width,
            backing_height: pixel_height,
            scale,
        }
    }

    pub fn new(width: u32, height: u32, color: [u8; 4]) -> Self {
        Self::new_scaled(width, height, 1.0, color)
    }

    pub fn new_scaled(width: u32, height: u32, scale: f32, color: [u8; 4]) -> Self {
        let (pixel_width, pixel_height) = scaled_size(width, height, scale);
        let mut rgba = Vec::with_capacity(pixel_width as usize * pixel_height as usize * 4);
        for _ in 0..(pixel_width as usize * pixel_height as usize) {
            rgba.extend_from_slice(&color);
        }
        Canvas {
            width,
            height,
            rgba,
            alpha_layer: false,
            pixel_width,
            pixel_height,
            origin_x: 0,
            origin_y: 0,
            backing_width: pixel_width,
            backing_height: pixel_height,
            scale,
        }
    }

    /// Transparent layer canvas for host transition sprites (launch/exit).
    pub fn new_layer(width: u32, height: u32) -> Self {
        Self::new_layer_scaled(width, height, 1.0)
    }

    pub fn new_layer_scaled(width: u32, height: u32, scale: f32) -> Self {
        let (pixel_width, pixel_height) = scaled_size(width, height, scale);
        Canvas {
            width,
            height,
            rgba: vec![0u8; pixel_width as usize * pixel_height as usize * 4],
            alpha_layer: true,
            pixel_width,
            pixel_height,
            origin_x: 0,
            origin_y: 0,
            backing_width: pixel_width,
            backing_height: pixel_height,
            scale,
        }
    }

    /// Transparent layer backed only by a physical sub-rectangle of the full
    /// logical frame. Drawing still uses full-frame logical coordinates; pixels
    /// outside the rectangle are discarded, avoiding a full-screen allocation
    /// and clear when only one card needs CPU rasterisation.
    #[allow(clippy::too_many_arguments)]
    pub fn new_layer_region_scaled(
        width: u32,
        height: u32,
        scale: f32,
        x: u32,
        y: u32,
        region_w: u32,
        region_h: u32,
    ) -> Self {
        let (pixel_width, pixel_height) = scaled_size(width, height, scale);
        let origin_x = x.min(pixel_width);
        let origin_y = y.min(pixel_height);
        let backing_width = region_w.min(pixel_width - origin_x).max(1);
        let backing_height = region_h.min(pixel_height - origin_y).max(1);
        Canvas {
            width,
            height,
            rgba: vec![0u8; backing_width as usize * backing_height as usize * 4],
            alpha_layer: true,
            pixel_width,
            pixel_height,
            origin_x,
            origin_y,
            backing_width,
            backing_height,
            scale,
        }
    }

    /// Dimensions of the actual `rgba` backing buffer.
    pub fn backing_size(&self) -> (u32, u32) {
        (self.backing_width, self.backing_height)
    }

    #[inline]
    pub fn scale(&self) -> f32 {
        self.scale
    }

    #[inline]
    pub fn pixel_width(&self) -> u32 {
        self.pixel_width
    }

    #[inline]
    pub fn pixel_height(&self) -> u32 {
        self.pixel_height
    }

    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }

    /// Blend one physical pixel.  Drawing primitives take logical coordinates
    /// and convert internally; only text rasterisation and a few pre-baked
    /// gradient builders call this directly.
    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        let rx = x - self.origin_x as i32;
        let ry = y - self.origin_y as i32;
        if rx < 0
            || ry < 0
            || rx >= self.backing_width as i32
            || ry >= self.backing_height as i32
            || a == 0
        {
            return;
        }
        let idx = ((ry as u32 * self.backing_width + rx as u32) * 4) as usize;
        let dst = &mut self.rgba[idx..idx + 4];
        if a == 255 {
            dst[0] = r;
            dst[1] = g;
            dst[2] = b;
            dst[3] = 255;
            return;
        }
        let sa = u32::from(a);
        if self.alpha_layer {
            let inv = 255 - sa;
            let da = u32::from(dst[3]);
            let dst_scaled = (da * inv) / 255;
            let out_a = sa + dst_scaled;
            if out_a == 0 {
                return;
            }
            dst[0] = ((u32::from(r) * sa + u32::from(dst[0]) * dst_scaled) / out_a) as u8;
            dst[1] = ((u32::from(g) * sa + u32::from(dst[1]) * dst_scaled) / out_a) as u8;
            dst[2] = ((u32::from(b) * sa + u32::from(dst[2]) * dst_scaled) / out_a) as u8;
            dst[3] = out_a as u8;
            return;
        }
        let inv = 255 - sa;
        dst[0] = ((u32::from(r) * sa + u32::from(dst[0]) * inv) / 255) as u8;
        dst[1] = ((u32::from(g) * sa + u32::from(dst[1]) * inv) / 255) as u8;
        dst[2] = ((u32::from(b) * sa + u32::from(dst[2]) * inv) / 255) as u8;
        dst[3] = 255;
    }

    #[inline]
    fn blend_cov(&mut self, x: i32, y: i32, color: [u8; 4], cov: f32) {
        if cov <= 0.0 {
            return;
        }
        let a = (f32::from(color[3]) * cov.clamp(0.0, 1.0)).round() as u8;
        self.blend_pixel(x, y, color[0], color[1], color[2], a);
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.pixel_width as i32);
        let y1 = ((y + h).ceil() as i32).min(self.pixel_height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let dx0 = x - px as f32;
                let dx1 = px as f32 + 1.0 - (x + w);
                let dy0 = y - py as f32;
                let dy1 = py as f32 + 1.0 - (y + h);
                let cov_x = dx0.max(dx1).max(0.0);
                let cov_y = dy0.max(dy1).max(0.0);
                let cov = (1.0 - cov_x).clamp(0.0, 1.0) * (1.0 - cov_y).clamp(0.0, 1.0);
                self.blend_cov(px, py, color, cov);
            }
        }
    }

    pub fn fill_rect_precise(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
        self.fill_rect(x, y, w, h, color);
    }

    /// Fill with a horizontal alpha/colour gradient.  `left`/`right` are
    /// RGBA stops; alpha is interpolated per pixel.
    pub fn fill_gradient_h(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        left: [u8; 4],
        right: [u8; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let x0 = (x.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.pixel_width as i32);
        let y0 = (y.floor() as i32).max(0);
        let y1 = ((y + h).ceil() as i32).min(self.pixel_height as i32);
        for px in x0..x1 {
            let t = ((px as f32 + 0.5 - x) / w).clamp(0.0, 1.0);
            let r = lerp_u8(left[0], right[0], t);
            let g = lerp_u8(left[1], right[1], t);
            let b = lerp_u8(left[2], right[2], t);
            let a = lerp_u8(left[3], right[3], t);
            for py in y0..y1 {
                self.blend_pixel(px, py, r, g, b, a);
            }
        }
    }

    pub fn fill_gradient_v(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        top: [u8; 4],
        bottom: [u8; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let x0 = (x.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.pixel_width as i32);
        let y0 = (y.floor() as i32).max(0);
        let y1 = ((y + h).ceil() as i32).min(self.pixel_height as i32);
        for py in y0..y1 {
            let t = ((py as f32 + 0.5 - y) / h).clamp(0.0, 1.0);
            let r = lerp_u8(top[0], bottom[0], t);
            let g = lerp_u8(top[1], bottom[1], t);
            let b = lerp_u8(top[2], bottom[2], t);
            let a = lerp_u8(top[3], bottom[3], t);
            for px in x0..x1 {
                self.blend_pixel(px, py, r, g, b, a);
            }
        }
    }

    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: [u8; 4],
    ) {
        let s = self.scale;
        let (x, y, w, h, radius) = (x * s, y * s, w * s, h * s, radius * s);
        let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
        let x0 = (x.floor() as i32 - 1).max(0);
        let y0 = (y.floor() as i32 - 1).max(0);
        let x1 = ((x + w).ceil() as i32 + 1).min(self.pixel_width as i32);
        let y1 = ((y + h).ceil() as i32 + 1).min(self.pixel_height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let sdf = rounded_rect_sdf(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, r);
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                self.blend_cov(px, py, color, cov);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        thickness: f32,
        color: [u8; 4],
    ) {
        let s = self.scale;
        let (x, y, w, h, radius, thickness) = (
            x * s,
            y * s,
            w * s,
            h * s,
            radius * s,
            thickness * s,
        );
        let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
        let x0 = (x.floor() as i32 - 1).max(0);
        let y0 = (y.floor() as i32 - 1).max(0);
        let x1 = ((x + w).ceil() as i32 + 1).min(self.pixel_width as i32);
        let y1 = ((y + h).ceil() as i32 + 1).min(self.pixel_height as i32);
        let ix = x + thickness;
        let iy = y + thickness;
        let iw = (w - thickness * 2.0).max(0.0);
        let ih = (h - thickness * 2.0).max(0.0);
        let ir = (r - thickness).max(0.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let cy = py as f32 + 0.5;
                let outer = (0.5 - rounded_rect_sdf(cx, cy, x, y, w, h, r)).clamp(0.0, 1.0);
                if outer <= 0.0 {
                    continue;
                }
                let inner = (0.5 - rounded_rect_sdf(cx, cy, ix, iy, iw, ih, ir)).clamp(0.0, 1.0);
                self.blend_cov(px, py, color, outer * (1.0 - inner));
            }
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: [u8; 4]) {
        let s = self.scale;
        let (cx, cy, radius) = (cx * s, cy * s, radius * s);
        let x0 = ((cx - radius).floor() as i32 - 1).max(0);
        let y0 = ((cy - radius).floor() as i32 - 1).max(0);
        let x1 = ((cx + radius).ceil() as i32 + 1).min(self.pixel_width as i32);
        let y1 = ((cy + radius).ceil() as i32 + 1).min(self.pixel_height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let dy = py as f32 + 0.5 - cy;
                let cov = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                self.blend_cov(px, py, color, cov);
            }
        }
    }

    pub fn stroke_circle(&mut self, cx: f32, cy: f32, radius: f32, thickness: f32, color: [u8; 4]) {
        let s = self.scale;
        let (cx, cy, radius, thickness) = (cx * s, cy * s, radius * s, thickness * s);
        let outer = radius + thickness / 2.0;
        let x0 = ((cx - outer).floor() as i32 - 1).max(0);
        let y0 = ((cy - outer).floor() as i32 - 1).max(0);
        let x1 = ((cx + outer).ceil() as i32 + 1).min(self.pixel_width as i32);
        let y1 = ((cy + outer).ceil() as i32 + 1).min(self.pixel_height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let dy = py as f32 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt();
                let cov = (thickness / 2.0 + 0.5 - (d - radius).abs()).clamp(0.0, 1.0);
                self.blend_cov(px, py, color, cov);
            }
        }
    }

    pub fn draw_line(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        thickness: f32,
        color: [u8; 4],
    ) {
        let s = self.scale;
        let (x1, y1, x2, y2, thickness) =
            (x1 * s, y1 * s, x2 * s, y2 * s, thickness * s);
        let half = thickness / 2.0;
        let min_x = (x1.min(x2) - half - 1.0).floor() as i32;
        let max_x = (x1.max(x2) + half + 1.0).ceil() as i32;
        let min_y = (y1.min(y2) - half - 1.0).floor() as i32;
        let max_y = (y1.max(y2) + half + 1.0).ceil() as i32;
        let vx = x2 - x1;
        let vy = y2 - y1;
        let len2 = vx * vx + vy * vy;
        for py in min_y.max(0)..max_y.min(self.pixel_height as i32) {
            for px in min_x.max(0)..max_x.min(self.pixel_width as i32) {
                let x = px as f32 + 0.5;
                let y = py as f32 + 0.5;
                let t = if len2 <= f32::EPSILON {
                    0.0
                } else {
                    (((x - x1) * vx + (y - y1) * vy) / len2).clamp(0.0, 1.0)
                };
                let nx = x1 + t * vx;
                let ny = y1 + t * vy;
                let d = ((x - nx).powi(2) + (y - ny).powi(2)).sqrt();
                let cov = (half + 0.5 - d).clamp(0.0, 1.0);
                self.blend_cov(px, py, color, cov);
            }
        }
    }

    pub fn fill_polygon(&mut self, points: &[(f32, f32)], color: [u8; 4]) {
        if points.len() < 3 {
            return;
        }
        let s = self.scale;
        let scaled: Vec<(f32, f32)> = points.iter().map(|&(x, y)| (x * s, y * s)).collect();
        let min_x = scaled.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor() as i32;
        let max_x = scaled.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil() as i32;
        let min_y = scaled.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor() as i32;
        let max_y = scaled.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil() as i32;
        for py in min_y.max(0)..max_y.min(self.pixel_height as i32) {
            for px in min_x.max(0)..max_x.min(self.pixel_width as i32) {
                let x = px as f32 + 0.5;
                let y = py as f32 + 0.5;
                let mut inside = false;
                let mut j = scaled.len() - 1;
                for i in 0..scaled.len() {
                    let (xi, yi) = scaled[i];
                    let (xj, yj) = scaled[j];
                    if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi) {
                        inside = !inside;
                    }
                    j = i;
                }
                if inside {
                    self.blend_pixel(px, py, color[0], color[1], color[2], color[3]);
                }
            }
        }
    }

    /// Draw a raw RGBA buffer with rounded corners using `object-fit: cover`
    /// scaling (centre crop, bilinear filtering). Used by cover art, the detail
    /// page's 16:9 demo video frames and poster fallbacks.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rgba_cover_rounded(
        &mut self,
        src: &[u8],
        src_w: u32,
        src_h: u32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
    ) {
        if src_w == 0
            || src_h == 0
            || w <= 0.0
            || h <= 0.0
            || src.len() < (src_w as usize * src_h as usize * 4)
        {
            return;
        }
        let s = self.scale;
        let (x, y, w, h, radius) = (x * s, y * s, w * s, h * s, radius * s);
        let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.pixel_width as i32);
        let y1 = ((y + h).ceil() as i32).min(self.pixel_height as i32);
        // Source crop matching CSS object-fit: cover.
        let src_ratio = src_w as f32 / src_h as f32;
        let dst_ratio = w / h;
        let (crop_x, crop_y, crop_w, crop_h) = if src_ratio > dst_ratio {
            let cw = src_h as f32 * dst_ratio;
            ((src_w as f32 - cw) / 2.0, 0.0, cw, src_h as f32)
        } else {
            let ch = src_w as f32 / dst_ratio;
            (0.0, (src_h as f32 - ch) / 2.0, src_w as f32, ch)
        };
        for py in y0..y1 {
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let cy = py as f32 + 0.5;
                let sdf = rounded_rect_sdf(cx, cy, x, y, w, h, r);
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let u = ((cx - x) / w).clamp(0.0, 0.9999);
                let v = ((cy - y) / h).clamp(0.0, 0.9999);
                let sx = crop_x + u * crop_w - 0.5;
                let sy = crop_y + v * crop_h - 0.5;
                let sx0 = sx.floor() as i32;
                let sy0 = sy.floor() as i32;
                let fx = sx - sx0 as f32;
                let fy = sy - sy0 as f32;
                let ix0 = sx0.clamp(0, src_w as i32 - 1) as usize;
                let iy0 = sy0.clamp(0, src_h as i32 - 1) as usize;
                let ix1 = (sx0 + 1).clamp(0, src_w as i32 - 1) as usize;
                let iy1 = (sy0 + 1).clamp(0, src_h as i32 - 1) as usize;
                let sample = |ix: usize, iy: usize| -> [f32; 4] {
                    let i = (iy * src_w as usize + ix) * 4;
                    [
                        f32::from(src[i]),
                        f32::from(src[i + 1]),
                        f32::from(src[i + 2]),
                        f32::from(src[i + 3]),
                    ]
                };
                let c00 = sample(ix0, iy0);
                let c10 = sample(ix1, iy0);
                let c01 = sample(ix0, iy1);
                let c11 = sample(ix1, iy1);
                let mut out = [0u8; 4];
                for ch in 0..4 {
                    let top = c00[ch] * (1.0 - fx) + c10[ch] * fx;
                    let bottom = c01[ch] * (1.0 - fx) + c11[ch] * fx;
                    out[ch] = (top * (1.0 - fy) + bottom * fy).round() as u8;
                }
                let alpha = f32::from(out[3]) * cov;
                self.blend_pixel(px, py, out[0], out[1], out[2], alpha.round() as u8);
            }
        }
    }

    /// Draw a cover image with rounded corners using square "cover" scaling
    /// (centre crop, no stretching) and bilinear filtering.
    pub fn draw_image_rounded(
        &mut self,
        img: &DecodedImage,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
    ) {
        self.draw_rgba_cover_rounded(&img.rgba, img.width, img.height, x, y, w, h, radius);
    }

    /// Overlay a vertical gradient clipped to a rounded rectangle (used for
    /// card bottom shading and shelf fade masks).
    #[allow(clippy::too_many_arguments)]
    pub fn overlay_gradient_rounded(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        top: [u8; 4],
        bottom: [u8; 4],
    ) {
        let s = self.scale;
        let (x, y, w, h, radius) = (x * s, y * s, w * s, h * s, radius * s);
        let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.pixel_width as i32);
        let y1 = ((y + h).ceil() as i32).min(self.pixel_height as i32);
        for py in y0..y1 {
            let t = ((py as f32 + 0.5 - y) / h).clamp(0.0, 1.0);
            let r_c = lerp_u8(top[0], bottom[0], t);
            let g_c = lerp_u8(top[1], bottom[1], t);
            let b_c = lerp_u8(top[2], bottom[2], t);
            let a_c = lerp_u8(top[3], bottom[3], t);
            for px in x0..x1 {
                let sdf = rounded_rect_sdf(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, r);
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (f32::from(a_c) * cov).round() as u8;
                    self.blend_pixel(px, py, r_c, g_c, b_c, a);
                }
            }
        }
    }
}

fn scaled_size(width: u32, height: u32, scale: f32) -> (u32, u32) {
    (
        ((width as f32 * scale).round() as u32).max(1),
        ((height as f32 * scale).round() as u32).max(1),
    )
}

pub fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (f32::from(a) + (f32::from(b) - f32::from(a)) * t.clamp(0.0, 1.0)).round() as u8
}

pub fn rounded_rect_sdf(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let hx = w / 2.0 - r;
    let hy = h / 2.0 - r;
    let qx = (px - cx).abs() - hx;
    let qy = (py - cy).abs() - hy;
    let outside = qx.max(0.0).powi(2) + qy.max(0.0).powi(2);
    outside.sqrt() + qx.max(qy).min(0.0) - r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rect_blends_inside_and_leaves_corners_clear() {
        let mut c = Canvas::new(20, 20, [0, 0, 0, 255]);
        c.fill_rounded_rect(2.0, 2.0, 16.0, 16.0, 5.0, [255, 0, 0, 255]);
        // Centre is filled.
        assert_eq!(
            &c.rgba[(10 * 20 + 10) * 4..(10 * 20 + 10) * 4 + 3],
            &[255, 0, 0]
        );
        // Extreme corner of the bounding box stays background.
        assert_eq!(&c.rgba[(2 * 20 + 2) * 4..(2 * 20 + 2) * 4 + 3], &[0, 0, 0]);
    }

    #[test]
    fn gradients_interpolate_alpha() {
        let mut c = Canvas::new(10, 2, [0, 0, 0, 255]);
        c.fill_gradient_h(
            0.0,
            0.0,
            10.0,
            2.0,
            [255, 255, 255, 0],
            [255, 255, 255, 255],
        );
        let left = c.rgba[0];
        let right = c.rgba[(9 * 4) as usize];
        assert!(left < 40, "left={left}");
        assert!(right > 220, "right={right}");
    }

    #[test]
    fn image_draw_scales_without_changing_dimensions() {
        let img = DecodedImage {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ],
        };
        let mut c = Canvas::new(16, 16, [0, 0, 0, 255]);
        c.draw_image_rounded(&img, 0.0, 0.0, 16.0, 16.0, 4.0);
        // Top-left quadrant is red, top-right green, bottom-left blue.
        assert!(c.rgba[(4 * 16 + 4) * 4] > 200);
        assert!(c.rgba[(4 * 16 + 11) * 4 + 1] > 200);
        assert!(c.rgba[(11 * 16 + 4) * 4 + 2] > 200);
    }

    #[test]
    fn layer_canvas_preserves_straight_alpha_over_transparent() {
        let mut c = Canvas::new_layer(8, 8);
        // Drawing translucent white over empty pixels keeps straight alpha.
        c.fill_rect(0.0, 0.0, 4.0, 4.0, [255, 255, 255, 128]);
        let p = &c.rgba[..4];
        assert_eq!(p[3], 128);
        assert_eq!(&p[..3], &[255, 255, 255]);
        // Compositing a second translucent red layer keeps RGB straight.
        c.blend_pixel(0, 0, 255, 0, 0, 128);
        let p = &c.rgba[..4];
        assert_eq!(p[3], 191);
        assert!(p[0] > 240 && p[1] > 70 && p[1] < 100, "{p:?}");
    }

    #[test]
    fn opaque_canvas_still_ignores_layer_alpha() {
        let mut c = Canvas::new(2, 2, [10, 20, 30, 255]);
        c.blend_pixel(0, 0, 200, 100, 50, 128);
        assert_eq!(c.rgba[3], 255);
        assert!(c.rgba[0] > 90 && c.rgba[0] < 120);
    }

    #[test]
    fn region_layer_only_stores_and_draws_its_sub_rectangle() {
        let mut c = Canvas::new_layer_region_scaled(16, 16, 2.0, 8, 10, 6, 4);
        assert_eq!(c.pixel_size(), (32, 32));
        assert_eq!(c.backing_size(), (6, 4));
        assert_eq!(c.rgba.len(), 6 * 4 * 4);
        // Logical (4..6, 5..7) maps to physical (8..12, 10..14): top-left 4x4
        // of the backing rectangle is filled; the rest stays transparent.
        c.fill_rect(4.0, 5.0, 2.0, 2.0, [255, 100, 0, 255]);
        // Outside the region is clipped, not wrapped or panicking.
        c.fill_rect(0.0, 0.0, 2.0, 2.0, [0, 255, 0, 255]);
        assert_eq!(&c.rgba[0..4], &[255, 100, 0, 255]);
        assert_eq!(&c.rgba[(3 * 6 + 3) * 4..(3 * 6 + 3) * 4 + 4], &[255, 100, 0, 255]);
        assert_eq!(&c.rgba[(0 * 6 + 4) * 4..(0 * 6 + 4) * 4 + 4], &[0, 0, 0, 0]);
        assert_eq!(&c.rgba[(3 * 6 + 4) * 4..(3 * 6 + 4) * 4 + 4], &[0, 0, 0, 0]);
    }

    #[test]
    fn scaled_canvas_keeps_logical_size_and_doubles_backing_pixels() {
        let mut c = Canvas::new_scaled(16, 9, 1.5, [0, 0, 0, 255]);
        assert_eq!((c.width, c.height), (16, 9));
        assert_eq!((c.pixel_width(), c.pixel_height()), (24, 14));
        assert_eq!(c.rgba.len(), 24 * 14 * 4);
        c.fill_rect(0.0, 0.0, 8.0, 4.5, [255, 255, 255, 255]);
        // Logical (7,4) maps inside the physical top-left half (10,5).
        assert!(c.rgba[(5 * 24 + 10) * 4] > 250);
        // Logical (8,0) maps outside the filled rect.
        assert_eq!(c.rgba[(24 + 12) * 4], 0);
    }
}
