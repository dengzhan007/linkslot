//! Vector menu glyphs, rasterised at the device's own resolution.
//!
//! The first generation of menu icons was drawn point-by-point on a 22x22 grid
//! and then enlarged to the 34x34 icon box with nearest-neighbour sampling,
//! which leaves uneven stroke widths and stair-stepped diagonals on the panel.
//! This module draws the same glyph language (monoline, round joins, 2px
//! stroke) directly at the target size with analytic coverage, so an icon can
//! be rasterised at 34px for the menu or at 136px for a design preview without
//! losing a single edge.
//!
//! Every glyph is described on a 34x34 design grid: the optical box is
//! `[4, 30]`, strokes are 2 units wide with round caps and joins, and small
//! details stay at or above 2 units so they survive the panel.

use crate::plate::UndoFace;
use crate::quick_menu::{Badge, MenuIcon};

/// Coordinate space the glyphs below are described in.
const GRID: f32 = 34.0;

/// A coverage canvas: one `f32` of ink per pixel, painted in design units.
struct Ink {
    n: usize,
    s: f32,
    cov: Vec<f32>,
}

impl Ink {
    fn new(n: usize) -> Ink {
        Ink {
            n,
            s: n as f32 / GRID,
            cov: vec![0.0; n * n],
        }
    }

    /// Keep the darkest coverage already painted at this pixel.
    fn plot(&mut self, x: usize, y: usize, coverage: f32) {
        if x < self.n && y < self.n && coverage > 0.0 {
            let at = y * self.n + x;
            if coverage > self.cov[at] {
                self.cov[at] = coverage;
            }
        }
    }

    fn pixel_centre(i: usize) -> f32 {
        i as f32 + 0.5
    }

    /// Coverage for an anti-aliased band of the given width around `distance`.
    fn band(distance: f32, half_width: f32) -> f32 {
        (half_width + 0.5 - distance).clamp(0.0, 1.0)
    }

    /// Distance from a point to one segment, in device pixels.
    fn segment_distance(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
        let (ax, ay) = a;
        let (bx, by) = b;
        let (dx, dy) = (bx - ax, by - ay);
        let len = dx * dx + dy * dy;
        if len <= f32::EPSILON {
            return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
        }
        let t = (((px - ax) * dx + (py - ay) * dy) / len).clamp(0.0, 1.0);
        ((px - (ax + dx * t)).powi(2) + (py - (ay + dy * t)).powi(2)).sqrt()
    }

    /// A polyline with round caps and joins.  Only pixels inside the stroked
    /// band's bounding box are visited: the whole 34px square is touched dozens
    /// of times per glyph, and boot builds a few hundred of them.
    fn stroke(&mut self, points: &[(f32, f32)], width: f32) {
        if points.is_empty() {
            return;
        }
        let s = self.s;
        let half = width * s * 0.5;
        let pts: Vec<(f32, f32)> = points.iter().map(|&(x, y)| (x * s, y * s)).collect();
        let single = pts.len() == 1;
        let (mut x0, mut y0) = (f32::INFINITY, f32::INFINITY);
        let (mut x1, mut y1) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for &(px, py) in &pts {
            x0 = x0.min(px);
            y0 = y0.min(py);
            x1 = x1.max(px);
            y1 = y1.max(py);
        }
        let (x0, y0, x1, y1) = (
            (x0 - half - 1.0).floor().max(0.0) as usize,
            (y0 - half - 1.0).floor().max(0.0) as usize,
            ((x1 + half + 1.0).ceil() as usize).min(self.n),
            ((y1 + half + 1.0).ceil() as usize).min(self.n),
        );
        for py in y0..y1 {
            let y = Self::pixel_centre(py);
            for px in x0..x1 {
                let x = Self::pixel_centre(px);
                let mut best = f32::INFINITY;
                if single {
                    best = ((x - pts[0].0).powi(2) + (y - pts[0].1).powi(2)).sqrt();
                }
                for pair in pts.windows(2) {
                    best = best.min(Self::segment_distance(x, y, pair[0], pair[1]));
                }
                self.plot(px, py, Self::band(best, half));
            }
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32) {
        self.stroke(&[a, b], width);
    }

    /// Points along a circular arc, in design units.  `from`/`to` are degrees,
    /// measured clockwise from three o'clock like the rest of the crate.
    fn arc_points(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
        let sweep = (to - from).abs();
        let steps = ((sweep / 4.0).ceil() as usize).max(6);
        (0..=steps)
            .map(|step| {
                let angle = (from + (to - from) * step as f32 / steps as f32).to_radians();
                (cx + angle.cos() * r, cy + angle.sin() * r)
            })
            .collect()
    }

    fn arc(&mut self, cx: f32, cy: f32, r: f32, from: f32, to: f32, width: f32) {
        let points = Self::arc_points(cx, cy, r, from, to);
        self.stroke(&points, width);
    }

    /// A full circle, drawn as a distance ring so it stays crisp at every size.
    fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32) {
        let s = self.s;
        let half = width * 0.5;
        let (cx, cy, r) = (cx * s, cy * s, r * s);
        let reach = r + half * s + 1.0;
        let (x0, y0) = (
            (cx - reach).floor().max(0.0) as usize,
            (cy - reach).floor().max(0.0) as usize,
        );
        let (x1, y1) = (
            ((cx + reach).ceil() as usize).min(self.n),
            ((cy + reach).ceil() as usize).min(self.n),
        );
        for py in y0..y1 {
            let y = Self::pixel_centre(py);
            for px in x0..x1 {
                let x = Self::pixel_centre(px);
                let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
                self.plot(px, py, Self::band((d - r).abs(), half * s));
            }
        }
    }

    fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, width: f32) {
        let steps = 96;
        let points: Vec<(f32, f32)> = (0..=steps)
            .map(|step| {
                let angle = step as f32 / steps as f32 * std::f32::consts::TAU;
                (cx + angle.cos() * rx, cy + angle.sin() * ry)
            })
            .collect();
        self.stroke(&points, width);
    }

    /// A rounded rectangle outline.
    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32) {
        let r = r.min(w / 2.0).min(h / 2.0);
        let (x1, y1) = (x + w, y + h);
        let mut points: Vec<(f32, f32)> = Vec::new();
        points.push((x + r, y));
        points.push((x1 - r, y));
        points.extend(Self::arc_points(x1 - r, y + r, r, -90.0, 0.0));
        points.push((x1, y1 - r));
        points.extend(Self::arc_points(x1 - r, y1 - r, r, 0.0, 90.0));
        points.push((x + r, y1));
        points.extend(Self::arc_points(x + r, y1 - r, r, 90.0, 180.0));
        points.push((x, y + r));
        points.extend(Self::arc_points(x + r, y + r, r, 180.0, 270.0));
        points.push((x + r, y));
        self.stroke(&points, width);
    }

    /// A filled disc.
    fn disc(&mut self, cx: f32, cy: f32, r: f32) {
        let s = self.s;
        let (cx, cy, r) = (cx * s, cy * s, r * s);
        let reach = r + 1.0;
        let (x0, y0) = (
            (cx - reach).floor().max(0.0) as usize,
            (cy - reach).floor().max(0.0) as usize,
        );
        let (x1, y1) = (
            ((cx + reach).ceil() as usize).min(self.n),
            ((cy + reach).ceil() as usize).min(self.n),
        );
        for py in y0..y1 {
            let y = Self::pixel_centre(py);
            for px in x0..x1 {
                let x = Self::pixel_centre(px);
                let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
                self.plot(px, py, (r + 0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    /// An axis-aligned filled rectangle with exact edge coverage.
    fn rect_fill(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let s = self.s;
        let (x0, y0, x1, y1) = (x * s, y * s, (x + w) * s, (y + h) * s);
        let first = (x0.floor().max(0.0)) as usize;
        let last = (x1.ceil().min(self.n as f32)) as usize;
        for py in (y0.floor().max(0.0)) as usize..(y1.ceil().min(self.n as f32)) as usize {
            let top = (py as f32).max(y0);
            let bottom = ((py + 1) as f32).min(y1);
            let vy = (bottom - top).clamp(0.0, 1.0);
            for px in first..last {
                let left = (px as f32).max(x0);
                let right = ((px + 1) as f32).min(x1);
                let vx = (right - left).clamp(0.0, 1.0);
                self.plot(px, py, vx * vy);
            }
        }
    }

    /// A filled polygon, sampled 4x4 per pixel for a clean edge.
    fn poly_fill(&mut self, points: &[(f32, f32)]) {
        if points.len() < 3 {
            return;
        }
        let s = self.s;
        let pts: Vec<(f32, f32)> = points.iter().map(|&(x, y)| (x * s, y * s)).collect();
        const SAMPLE: usize = 4;
        let inside = |x: f32, y: f32| -> bool {
            let mut hit = false;
            let mut j = pts.len() - 1;
            for i in 0..pts.len() {
                let (xi, yi) = pts[i];
                let (xj, yj) = pts[j];
                if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                    hit = !hit;
                }
                j = i;
            }
            hit
        };
        for py in 0..self.n {
            for px in 0..self.n {
                let mut hits = 0;
                for sy in 0..SAMPLE {
                    for sx in 0..SAMPLE {
                        let x = px as f32 + (sx as f32 + 0.5) / SAMPLE as f32;
                        let y = py as f32 + (sy as f32 + 0.5) / SAMPLE as f32;
                        if inside(x, y) {
                            hits += 1;
                        }
                    }
                }
                let coverage = hits as f32 / (SAMPLE * SAMPLE) as f32;
                self.plot(px, py, coverage);
            }
        }
    }

    /// Grow every painted pixel by `radius` pixels, used to build the breathing
    /// space around a badge.
    fn dilated(&self, radius: usize) -> Ink {
        let mut out = Ink {
            n: self.n,
            s: self.s,
            cov: vec![0.0; self.cov.len()],
        };
        for py in 0..self.n {
            for px in 0..self.n {
                if self.cov[py * self.n + px] <= 0.0 {
                    continue;
                }
                let x0 = px.saturating_sub(radius);
                let y0 = py.saturating_sub(radius);
                let x1 = (px + radius).min(self.n - 1);
                let y1 = (py + radius).min(self.n - 1);
                for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        out.cov[yy * self.n + xx] = 1.0;
                    }
                }
            }
        }
        out
    }

    /// Copy another coverage canvas in at an integer offset.
    fn blit(&mut self, src: &Ink, ox: i32, oy: i32) {
        for sy in 0..src.n {
            for sx in 0..src.n {
                let coverage = src.cov[sy * src.n + sx];
                if coverage <= 0.0 {
                    continue;
                }
                let dx = sx as i32 + ox;
                let dy = sy as i32 + oy;
                if dx < 0 || dy < 0 || dx >= self.n as i32 || dy >= self.n as i32 {
                    continue;
                }
                self.plot(dx as usize, dy as usize, coverage);
            }
        }
    }

    /// Zero the coverage wherever `mask` is painted at least `threshold`.
    fn clear_where(&mut self, mask: &Ink, threshold: f32) {
        for i in 0..self.cov.len() {
            if mask.cov[i] >= threshold {
                self.cov[i] = 0.0;
            }
        }
    }

    /// Keep the darker of the two coverages.
    fn add(&mut self, other: &Ink) {
        for i in 0..self.cov.len() {
            if other.cov[i] > self.cov[i] {
                self.cov[i] = other.cov[i];
            }
        }
    }

    fn face(&self, ink: [u8; 3]) -> UndoFace {
        let mut rgba = vec![0u8; self.n * self.n * 4];
        for (i, alpha) in self.cov.iter().enumerate() {
            let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if a > 0 {
                rgba[i * 4..i * 4 + 3].copy_from_slice(&ink);
                rgba[i * 4 + 3] = a;
            }
        }
        UndoFace {
            rgba,
            w: self.n as u32,
            h: self.n as u32,
        }
    }
}

/// Points along a quadratic bezier, for shapes a circle cannot describe.
fn quad_bezier(a: (f32, f32), ctrl: (f32, f32), b: (f32, f32), steps: usize) -> Vec<(f32, f32)> {
    (1..=steps)
        .map(|step| {
            let t = step as f32 / steps as f32;
            let u = 1.0 - t;
            (
                u * u * a.0 + 2.0 * u * t * ctrl.0 + t * t * b.0,
                u * u * a.1 + 2.0 * u * t * ctrl.1 + t * t * b.1,
            )
        })
        .collect()
}

/// An arc that ends in an arrow head, for the reset / history loops.
fn arc_arrow(ink: &mut Ink, cx: f32, cy: f32, r: f32, from: f32, to: f32, width: f32) {
    ink.arc(cx, cy, r, from, to, width);
    let angle = to.to_radians();
    let tip = (cx + angle.cos() * r, cy + angle.sin() * r);
    // Clockwise tangent at `to`, and the head's two backs either side of it.
    let (dx, dy) = (-angle.sin(), angle.cos());
    let (nx, ny) = (-dy, dx);
    let s = 3.6;
    let back = 3.0;
    ink.stroke(
        &[
            (tip.0 - dx * back - nx * s, tip.1 - dy * back - ny * s),
            tip,
            (tip.0 - dx * back + nx * s, tip.1 - dy * back + ny * s),
        ],
        width,
    );
}

/// The monitor stand used by every screen glyph.
fn stand(ink: &mut Ink, cx: f32, screen_bottom: f32, base_w: f32, width: f32) {
    ink.line((cx, screen_bottom), (cx, screen_bottom + 3.5), width);
    ink.line(
        (cx - base_w / 2.0, screen_bottom + 4.5),
        (cx + base_w / 2.0, screen_bottom + 4.5),
        width,
    );
}

/// A cloud outline centred on (`cx`, `cy`) and scaled by `k`.
fn cloud(ink: &mut Ink, cx: f32, cy: f32, k: f32, width: f32) {
    const SHAPE: [(f32, f32); 17] = [
        (8.0, 22.0),
        (6.0, 20.5),
        (5.5, 18.0),
        (6.5, 15.5),
        (8.5, 14.0),
        (11.0, 13.8),
        (11.8, 11.5),
        (13.5, 9.8),
        (16.0, 9.2),
        (18.5, 10.0),
        (20.0, 11.8),
        (20.8, 13.6),
        (23.0, 14.2),
        (25.0, 15.8),
        (25.8, 18.2),
        (25.2, 20.4),
        (23.5, 22.0),
    ];
    let (ox, oy) = (15.65, 15.6);
    let mut points: Vec<(f32, f32)> = SHAPE
        .iter()
        .map(|&(x, y)| (cx + (x - ox) * k, cy + (y - oy) * k))
        .collect();
    points.push(points[0]);
    ink.stroke(&points, width);
}

fn badge_glyph(ink: &mut Ink, badge: Badge) {
    const W: f32 = 1.5;
    match badge {
        Badge::None => {}
        Badge::Keycap => ink.rrect(19.5, 24.0, 11.0, 7.0, 2.0, W),
        Badge::Up => {
            ink.line((26.0, 30.0), (26.0, 21.0), W);
            ink.stroke(&[(22.5, 24.5), (26.0, 21.0), (29.5, 24.5)], W);
        }
        Badge::Down => {
            ink.line((26.0, 20.0), (26.0, 29.0), W);
            ink.stroke(&[(22.5, 25.5), (26.0, 29.0), (29.5, 25.5)], W);
        }
        Badge::Left => {
            ink.line((30.0, 26.0), (21.0, 26.0), W);
            ink.stroke(&[(24.5, 22.5), (21.0, 26.0), (24.5, 29.5)], W);
        }
        Badge::Right => {
            ink.line((20.0, 26.0), (29.0, 26.0), W);
            ink.stroke(&[(25.5, 22.5), (29.0, 26.0), (25.5, 29.5)], W);
        }
        Badge::CartGba => {
            ink.rrect(18.5, 25.0, 13.0, 7.0, 2.0, W);
            ink.line((22.5, 25.0), (22.5, 28.0), W);
        }
        Badge::CartGb => {
            ink.rrect(25.0, 18.5, 7.0, 13.0, 2.0, W);
            ink.line((25.0, 22.5), (28.0, 22.5), W);
        }
        Badge::CartGbc => {
            ink.rrect(21.0, 21.0, 9.0, 9.0, 2.0, W);
            ink.line((23.5, 25.5), (27.5, 25.5), W);
        }
        Badge::ScreenFc => {
            ink.rrect(18.5, 24.0, 13.0, 6.0, 1.5, W);
            ink.line((22.0, 30.0), (22.0, 32.0), W);
            ink.line((28.0, 30.0), (28.0, 32.0), W);
        }
        Badge::ScreenGb => {
            ink.rrect(25.0, 18.5, 7.0, 11.0, 1.5, W);
            ink.line((26.5, 23.5), (30.5, 23.5), W);
        }
        Badge::ScreenGbc => {
            ink.rrect(21.0, 22.0, 9.0, 7.0, 1.5, W);
            ink.line((23.5, 25.5), (27.5, 25.5), W);
        }
        Badge::ScreenSfc => {
            ink.rrect(18.5, 25.0, 13.0, 4.5, 1.5, W);
            ink.disc(22.0, 27.2, 0.9);
            ink.disc(26.5, 27.2, 0.9);
        }
        // The Advance: a wide landscape screen with its two shoulder tabs.
        Badge::ScreenGba => {
            ink.rrect(17.5, 23.0, 15.0, 8.0, 1.5, W);
            ink.line((20.0, 21.0), (20.0, 23.0), W);
            ink.line((30.0, 21.0), (30.0, 23.0), W);
        }
        // The Mega Drive: a squarer screen on a raised plinth.
        Badge::ScreenMd => {
            ink.rrect(19.5, 22.5, 11.0, 8.0, 1.0, W);
            ink.line((21.0, 32.0), (29.0, 32.0), W);
        }
        // 街机柜：竖柜身、屏幕、底座。
        Badge::ScreenArcade => {
            ink.rrect(20.0, 18.5, 10.0, 13.5, 1.5, W);
            ink.rrect(22.0, 21.0, 6.0, 5.0, 1.0, W);
            ink.line((18.0, 32.0), (32.0, 32.0), W);
        }
        // NeoGeo：立着的卡带盒，中间一条标签线。
        Badge::ScreenNeo => {
            ink.rrect(21.5, 18.5, 7.0, 13.0, 1.0, W);
            ink.line((23.0, 22.0), (27.0, 22.0), W);
            ink.line((23.0, 30.0), (27.0, 30.0), W);
        }
        Badge::DpadUp => ink.rect_fill(23.5, 19.5, 5.0, 7.0),
        Badge::DpadDown => ink.rect_fill(23.5, 25.5, 5.0, 7.0),
        Badge::DpadLeft => ink.rect_fill(19.5, 23.5, 7.0, 5.0),
        Badge::DpadRight => ink.rect_fill(25.5, 23.5, 7.0, 5.0),
        Badge::LetterA => {
            ink.stroke(&[(20.5, 31.0), (25.5, 19.5), (30.5, 31.0)], W);
            ink.line((22.5, 27.0), (28.5, 27.0), W);
        }
        Badge::LetterB => {
            ink.line((21.0, 19.5), (21.0, 31.0), W);
            ink.stroke(&[(21.0, 19.5), (26.0, 19.5), (28.0, 21.5), (26.0, 24.5), (21.0, 24.5)], W);
            ink.stroke(&[(21.0, 24.5), (26.5, 24.5), (28.5, 27.0), (26.5, 31.0), (21.0, 31.0)], W);
        }
        Badge::LetterL => ink.stroke(&[(21.5, 19.5), (21.5, 31.0), (29.5, 31.0)], W),
        Badge::LetterR => {
            ink.line((21.0, 19.5), (21.0, 31.0), W);
            ink.stroke(&[(21.0, 19.5), (26.0, 19.5), (28.0, 21.5), (26.0, 24.5), (21.0, 24.5)], W);
            ink.stroke(&[(24.5, 24.5), (29.5, 31.0)], W);
        }
        Badge::Select => ink.rect_fill(20.5, 24.0, 11.0, 3.5),
        Badge::Start => ink.poly_fill(&[(21.5, 20.5), (21.5, 30.5), (30.0, 25.5)]),
    }
}

/// Draw one glyph into an existing canvas.  `c` may be smaller than the final
/// face, which is how a badged glyph gets its breathing room.
fn draw_glyph(c: &mut Ink, icon: MenuIcon) {
    let w = 2.0;
    match icon {
        MenuIcon::Clock => {
            c.ring(17.0, 17.0, 12.0, w);
            c.line((17.0, 17.0), (17.0, 8.5), w);
            c.line((17.0, 17.0), (22.5, 20.8), w);
        }
        MenuIcon::Globe => {
            c.ring(17.0, 17.0, 12.0, w);
            c.ellipse(17.0, 17.0, 6.5, 12.0, w);
            c.line((5.0, 17.0), (29.0, 17.0), w);
        }
        MenuIcon::Calendar => {
            c.rrect(5.0, 9.0, 24.0, 19.0, 4.0, w);
            c.line((5.0, 15.0), (29.0, 15.0), w);
            c.line((11.0, 6.0), (11.0, 11.0), w);
            c.line((23.0, 6.0), (23.0, 11.0), w);
            for x in [11.5, 17.0, 22.5] {
                c.disc(x, 20.5, 1.4);
            }
        }
        MenuIcon::Grid => {
            for (x, y) in [(5.0, 5.0), (19.0, 5.0), (5.0, 19.0), (19.0, 19.0)] {
                c.rrect(x, y, 10.0, 10.0, 2.5, w);
            }
        }
        MenuIcon::Update => {
            // System upgrade: a firmware chip with its legs.
            c.rrect(9.0, 9.0, 16.0, 16.0, 2.5, w);
            for at in [13.5, 20.5] {
                c.line((4.5, at), (9.0, at), w);
                c.line((25.0, at), (29.5, at), w);
                c.line((at, 4.5), (at, 9.0), w);
                c.line((at, 25.0), (at, 29.5), w);
            }
        }
        MenuIcon::Info => {
            c.ring(17.0, 17.0, 12.0, w);
            c.disc(17.0, 11.0, 1.5);
            c.line((17.0, 15.5), (17.0, 23.5), w);
        }
        MenuIcon::Monitor => {
            c.rrect(5.0, 8.0, 24.0, 15.0, 3.5, w);
            stand(c, 17.0, 23.0, 11.0, w);
        }
        MenuIcon::Shader => {
            c.rrect(5.0, 7.0, 24.0, 15.0, 3.5, w);
            c.stroke(&[(9.0, 11.0), (13.0, 16.0), (17.0, 11.0), (21.0, 16.0), (25.0, 11.0)], w);
            stand(c, 17.0, 22.0, 11.0, w);
        }
        MenuIcon::Palette => {
            c.ring(17.0, 17.0, 12.0, w);
            c.disc(12.0, 12.5, 1.5);
            c.disc(17.5, 10.5, 1.5);
            c.disc(22.0, 14.0, 1.5);
            c.ring(21.0, 22.0, 3.2, 1.8);
        }
        MenuIcon::Mask => {
            c.rrect(5.0, 10.0, 24.0, 14.0, 5.0, w);
            c.line((11.0, 15.5), (14.5, 15.5), w);
            c.line((19.5, 15.5), (23.0, 15.5), w);
            c.line((12.5, 20.5), (21.5, 20.5), w);
        }
        MenuIcon::Theme => {
            c.ring(17.0, 17.0, 12.0, w);
            c.line((17.0, 5.0), (17.0, 29.0), w);
            let mut half = Vec::new();
            for step in 0..=32 {
                let angle = -90.0 + 180.0 * step as f32 / 32.0;
                let a = angle.to_radians();
                half.push((17.0 + a.cos() * 10.4, 17.0 + a.sin() * 10.4));
            }
            c.poly_fill(&half);
        }
        MenuIcon::FastForward => {
            c.poly_fill(&[(6.0, 8.5), (6.0, 25.5), (16.0, 17.0)]);
            c.poly_fill(&[(17.5, 8.5), (17.5, 25.5), (27.5, 17.0)]);
        }
        MenuIcon::Rewind => {
            c.poly_fill(&[(28.0, 8.5), (28.0, 25.5), (18.0, 17.0)]);
            c.poly_fill(&[(16.5, 8.5), (16.5, 25.5), (6.5, 17.0)]);
        }
        MenuIcon::Speaker => {
            c.poly_fill(&[(6.0, 13.0), (10.5, 13.0), (15.5, 7.0), (15.5, 27.0), (10.5, 21.0), (6.0, 21.0)]);
            c.arc(17.5, 17.0, 4.5, -55.0, 55.0, w);
            c.arc(17.5, 17.0, 9.0, -45.0, 45.0, w);
        }
        MenuIcon::Rumble => {
            c.rrect(13.5, 7.0, 7.0, 20.0, 2.5, w);
            c.arc(13.5, 17.0, 4.0, 120.0, 240.0, 1.8);
            c.arc(13.5, 17.0, 7.5, 130.0, 230.0, 1.8);
            c.arc(20.5, 17.0, 4.0, -60.0, 60.0, 1.8);
            c.arc(20.5, 17.0, 7.5, -50.0, 50.0, 1.8);
        }
        MenuIcon::Save => {
            // The same tray for both state rows; only the arrow flips, so a
            // save and a load read as one pair at a glance.
            c.stroke(&[(6.0, 20.0), (6.0, 27.0), (28.0, 27.0), (28.0, 20.0)], w);
            c.line((17.0, 4.0), (17.0, 16.0), w);
            c.stroke(&[(12.0, 11.5), (17.0, 16.5), (22.0, 11.5)], w);
        }
        MenuIcon::Load => {
            c.stroke(&[(6.0, 20.0), (6.0, 27.0), (28.0, 27.0), (28.0, 20.0)], w);
            c.line((17.0, 27.0), (17.0, 15.0), w);
            c.stroke(&[(12.0, 19.5), (17.0, 14.5), (22.0, 19.5)], w);
        }
        MenuIcon::Keyboard => {
            c.rrect(4.0, 9.0, 26.0, 16.0, 3.0, w);
            for y in [15.0, 20.0] {
                for x in [9.0, 14.0, 19.0, 24.0] {
                    c.disc(x, y, 1.2);
                }
            }
            c.line((12.5, 24.5), (21.5, 24.5), 1.8);
        }
        MenuIcon::Map => {
            c.stroke(
                &[
                    (5.0, 11.0),
                    (12.0, 8.0),
                    (22.0, 11.0),
                    (29.0, 8.0),
                    (29.0, 23.0),
                    (22.0, 26.0),
                    (12.0, 23.0),
                    (5.0, 26.0),
                    (5.0, 11.0),
                ],
                w,
            );
            c.line((12.0, 8.0), (12.0, 23.0), w);
            c.line((22.0, 11.0), (22.0, 26.0), w);
        }
        MenuIcon::Layout => {
            c.rrect(4.0, 9.0, 26.0, 16.0, 3.0, w);
            c.line((12.7, 9.0), (12.7, 25.0), w);
            c.line((21.3, 9.0), (21.3, 25.0), w);
        }
        MenuIcon::Home => {
            c.stroke(&[(5.0, 16.0), (17.0, 5.0), (29.0, 16.0)], w);
            c.line((8.5, 14.0), (8.5, 28.0), w);
            c.line((25.5, 14.0), (25.5, 28.0), w);
            c.line((8.5, 28.0), (25.5, 28.0), w);
            c.line((14.0, 28.0), (14.0, 21.0), w);
            c.line((14.0, 21.0), (20.0, 21.0), w);
            c.line((20.0, 21.0), (20.0, 28.0), w);
        }
        MenuIcon::Turbo => {
            c.line((5.0, 10.0), (15.0, 10.0), w);
            c.line((5.0, 17.0), (19.0, 17.0), w);
            c.line((5.0, 24.0), (15.0, 24.0), w);
            c.stroke(&[(20.0, 9.0), (27.0, 17.0), (20.0, 25.0)], w);
        }
        MenuIcon::Wifi => {
            c.arc(17.0, 27.0, 4.5, 215.0, 325.0, w);
            c.arc(17.0, 27.0, 9.0, 215.0, 325.0, w);
            c.arc(17.0, 27.0, 13.5, 215.0, 325.0, w);
            c.disc(17.0, 26.5, 1.7);
        }
        MenuIcon::Bluetooth => {
            // The Bluetooth rune: a vertical stem with the two crossed
            // diagonals.  Drawn as strokes so it stays legible at 30 px.
            c.line((17.0, 5.0), (17.0, 29.0), w);
            c.stroke(&[(17.0, 5.0), (25.0, 11.0), (9.0, 23.0)], w);
            c.stroke(&[(17.0, 29.0), (25.0, 23.0), (9.0, 11.0)], w);
        }
        MenuIcon::Web => {
            c.rrect(4.0, 6.0, 26.0, 22.0, 3.5, w);
            c.line((4.0, 12.5), (30.0, 12.5), w);
            for x in [8.5, 12.0, 15.5] {
                c.disc(x, 9.5, 1.1);
            }
            c.ring(17.0, 21.0, 6.0, w);
            c.ellipse(17.0, 21.0, 2.8, 6.0, 1.8);
            c.line((11.0, 21.0), (23.0, 21.0), 1.8);
        }
        MenuIcon::Cloud => cloud(c, 17.0, 17.0, 1.0, w),
        MenuIcon::Transfer => {
            c.line((6.0, 12.0), (26.5, 12.0), w);
            c.stroke(&[(21.5, 7.5), (26.5, 12.0), (21.5, 16.5)], w);
            c.line((28.0, 22.0), (7.5, 22.0), w);
            c.stroke(&[(12.5, 17.5), (7.5, 22.0), (12.5, 26.5)], w);
        }
        MenuIcon::Hotspot => {
            c.disc(17.0, 20.0, 2.0);
            c.arc(17.0, 20.0, 6.5, 210.0, 330.0, w);
            c.arc(17.0, 20.0, 11.5, 210.0, 330.0, w);
            c.arc(17.0, 20.0, 6.5, 30.0, 150.0, w);
            c.arc(17.0, 20.0, 11.5, 30.0, 150.0, w);
        }
        MenuIcon::Star => {
            let mut points = Vec::new();
            for i in 0..10 {
                let angle = (-90.0 + 36.0 * i as f32).to_radians();
                let r = if i % 2 == 0 { 12.5 } else { 5.4 };
                points.push((17.0 + angle.cos() * r, 17.5 + angle.sin() * r));
            }
            points.push(points[0]);
            c.stroke(&points, w);
        }
        MenuIcon::FavoritesJump => {
            // A star with a chevron: the jump row, next to the plain star the
            // favourite toggle uses.
            let mut points = Vec::new();
            for i in 0..10 {
                let angle = (-90.0 + 36.0 * i as f32).to_radians();
                let r = if i % 2 == 0 { 9.4 } else { 4.1 };
                points.push((12.0 + angle.cos() * r, 17.0 + angle.sin() * r));
            }
            points.push(points[0]);
            c.stroke(&points, w);
            c.stroke(&[(22.0, 11.0), (27.5, 17.0), (22.0, 23.0)], 2.2);
        }
        MenuIcon::Prev => c.stroke(&[(21.5, 6.5), (11.0, 17.0), (21.5, 27.5)], 2.4),
        MenuIcon::Next => c.stroke(&[(12.5, 6.5), (23.0, 17.0), (12.5, 27.5)], 2.4),
        MenuIcon::Reset => arc_arrow(c, 17.0, 17.0, 11.0, 45.0, 340.0, 2.4),
        MenuIcon::Text => {
            c.line((6.0, 7.5), (28.0, 7.5), 2.4);
            c.line((17.0, 7.5), (17.0, 26.0), 2.4);
            c.line((12.0, 26.5), (22.0, 26.5), w);
        }
        MenuIcon::Cover => {
            c.rrect(4.0, 5.0, 26.0, 24.0, 3.5, w);
            c.stroke(&[(8.0, 24.0), (14.0, 16.5), (19.0, 21.5), (22.5, 18.0), (26.0, 24.0)], w);
            c.disc(21.0, 12.0, 2.4);
        }
        MenuIcon::Arrows => {
            c.line((17.0, 5.0), (17.0, 29.0), w);
            c.line((5.0, 17.0), (29.0, 17.0), w);
            c.stroke(&[(13.5, 8.5), (17.0, 5.0), (20.5, 8.5)], w);
            c.stroke(&[(13.5, 25.5), (17.0, 29.0), (20.5, 25.5)], w);
            c.stroke(&[(8.5, 13.5), (5.0, 17.0), (8.5, 20.5)], w);
            c.stroke(&[(25.5, 13.5), (29.0, 17.0), (25.5, 20.5)], w);
        }
        MenuIcon::Cart => {
            c.rrect(7.0, 4.0, 20.0, 26.0, 3.5, w);
            c.line((11.0, 10.0), (23.0, 10.0), w);
            c.line((11.0, 14.0), (23.0, 14.0), w);
            c.line((11.0, 24.0), (15.0, 24.0), w);
            c.line((19.0, 24.0), (23.0, 24.0), w);
        }
        MenuIcon::Gamepad => {
            c.stroke(
                &[
                    (10.0, 10.0),
                    (24.0, 10.0),
                    (29.0, 15.0),
                    (26.5, 26.0),
                    (21.0, 26.0),
                    (17.0, 22.5),
                    (13.0, 26.0),
                    (7.5, 26.0),
                    (5.0, 15.0),
                    (10.0, 10.0),
                ],
                w,
            );
            c.line((10.0, 15.5), (14.5, 15.5), w);
            c.line((12.25, 13.25), (12.25, 17.75), w);
            c.disc(23.0, 14.0, 1.5);
            c.disc(25.4, 17.2, 1.5);
        }
        MenuIcon::DPad => {
            c.stroke(
                &[
                    (13.5, 5.0),
                    (20.5, 5.0),
                    (20.5, 13.5),
                    (29.0, 13.5),
                    (29.0, 20.5),
                    (20.5, 20.5),
                    (20.5, 29.0),
                    (13.5, 29.0),
                    (13.5, 20.5),
                    (5.0, 20.5),
                    (5.0, 13.5),
                    (13.5, 13.5),
                    (13.5, 5.0),
                ],
                w,
            );
        }
        MenuIcon::Shoulder => {
            c.stroke(&[(6.0, 24.0), (6.0, 17.0), (9.5, 10.5), (24.5, 10.5), (28.0, 17.0), (28.0, 24.0)], w);
        }
        MenuIcon::Gear => {
            c.ring(17.0, 17.0, 8.5, w);
            for i in 0..8 {
                let angle = (i as f32 * 45.0).to_radians();
                let (dx, dy) = (angle.cos(), angle.sin());
                c.line((17.0 + dx * 8.5, 17.0 + dy * 8.5), (17.0 + dx * 12.0, 17.0 + dy * 12.0), 3.4);
            }
            c.ring(17.0, 17.0, 3.0, w);
        }
        MenuIcon::Sun => {
            c.disc(17.0, 17.0, 5.5);
            for i in 0..8 {
                let angle = (i as f32 * 45.0).to_radians();
                let (dx, dy) = (angle.cos(), angle.sin());
                c.line((17.0 + dx * 9.5, 17.0 + dy * 9.5), (17.0 + dx * 13.0, 17.0 + dy * 13.0), w);
            }
        }
        MenuIcon::Moon => {
            let r = 11.5;
            let mut points = Ink::arc_points(17.0, 17.0, r, 55.0, 305.0);
            let tip = *points.last().expect("an arc has points");
            let start = points[0];
            points.extend(quad_bezier(tip, (0.5, 17.0), start, 24));
            c.stroke(&points, 2.4);
        }
        MenuIcon::Link => {
            c.arc(12.0, 17.0, 6.0, 70.0, 290.0, w);
            c.arc(22.0, 17.0, 6.0, -110.0, 110.0, w);
            c.line((12.5, 17.0), (21.5, 17.0), w);
        }
        MenuIcon::Colour => {
            c.line((5.0, 17.0), (29.0, 17.0), w);
            c.ring(17.0, 17.0, 5.2, w);
            c.disc(17.0, 17.0, 1.6);
        }
        MenuIcon::History => {
            arc_arrow(c, 17.0, 17.0, 11.5, 170.0, 505.0, w);
            c.line((17.0, 17.0), (17.0, 10.5), w);
            c.line((17.0, 17.0), (21.5, 19.5), w);
        }
        MenuIcon::Content => {
            cloud(c, 17.0, 12.5, 0.78, w);
            c.line((9.0, 25.0), (25.0, 25.0), w);
            c.line((9.0, 28.5), (19.0, 28.5), w);
        }
        MenuIcon::Router => {
            // A wireless router: body, status lights, and the signal floating
            // above it (antennas would meet the waves and read as a padlock).
            c.rrect(5.0, 22.0, 24.0, 7.0, 2.5, w);
            c.disc(10.0, 25.5, 1.2);
            c.disc(14.0, 25.5, 1.2);
            c.arc(17.0, 13.0, 4.0, 205.0, 335.0, w);
            c.arc(17.0, 13.0, 7.5, 205.0, 335.0, w);
        }
        MenuIcon::MonitorSun => {
            c.rrect(4.0, 11.0, 21.0, 13.0, 3.0, w);
            stand(c, 14.5, 24.0, 9.0, w);
            c.disc(25.5, 6.5, 2.2);
            c.line((25.5, 1.8), (25.5, 3.2), 1.6);
            c.line((25.5, 9.8), (25.5, 11.2), 1.6);
            c.line((20.8, 6.5), (22.2, 6.5), 1.6);
            c.line((28.8, 6.5), (30.2, 6.5), 1.6);
        }
        MenuIcon::ShaderGba => {
            c.rrect(4.0, 8.0, 26.0, 15.0, 3.5, w);
            c.stroke(&[(8.5, 11.5), (12.5, 16.0), (16.5, 11.5), (20.5, 16.0), (24.5, 11.5)], w);
            stand(c, 17.0, 23.0, 11.0, w);
        }
        MenuIcon::ShaderGb => {
            c.rrect(9.0, 4.0, 16.0, 20.0, 3.5, w);
            c.stroke(&[(12.0, 9.0), (15.0, 13.5), (18.0, 9.0), (21.0, 13.5)], w);
            c.line((17.0, 24.0), (17.0, 26.0), w);
            c.line((12.0, 28.0), (22.0, 28.0), w);
        }
        MenuIcon::Coin => {
            c.ring(17.0, 17.0, 11.0, w);
            c.line((17.0, 12.5), (17.0, 21.5), 3.0);
        }
        MenuIcon::Eject => {
            c.stroke(&[(17.0, 7.0), (27.0, 19.0), (7.0, 19.0), (17.0, 7.0)], w);
            c.line((7.0, 26.0), (27.0, 26.0), w);
        }
        MenuIcon::Chip => {
            c.rrect(7.0, 9.0, 20.0, 16.0, 3.0, w);
            for y in [13.0, 17.0, 21.0] {
                c.line((3.0, y), (7.0, y), w);
                c.line((27.0, y), (31.0, y), w);
            }
            c.rrect(13.0, 14.0, 8.0, 6.0, 1.5, 1.5);
        }
        MenuIcon::Dip => {
            c.rrect(5.0, 10.0, 24.0, 14.0, 2.0, w);
            for (index, x) in [10.0, 14.7, 19.4, 24.1].into_iter().enumerate() {
                c.line((x, 14.0), (x, 20.0), 1.8);
                let top = if index % 2 == 0 { 14.0 } else { 17.0 };
                c.rect_fill(x - 2.0, top, 4.0, 3.0);
            }
        }
    }
}

/// Rasterise one menu glyph at `size` pixels square.
pub(crate) fn glyph(icon: MenuIcon, badge: Badge, ink: [u8; 3], size: u32) -> UndoFace {
    let n = size.max(1) as usize;
    // A badged glyph is drawn slightly smaller so the corner mark has room of
    // its own instead of sitting on top of the artwork.
    let inner = if matches!(badge, Badge::None) {
        n
    } else {
        ((n as f32 * 0.72).round() as usize).max(1)
    };
    let mut shape = Ink::new(inner);
    draw_glyph(&mut shape, icon);
    let mut canvas = Ink::new(n);
    let centred = ((n - inner) / 2) as i32;
    let at = if matches!(badge, Badge::None) {
        centred
    } else {
        (centred - 1).max(0)
    };
    canvas.blit(&shape, at, at);
    if !matches!(badge, Badge::None) {
        // The badge sits in the bottom-right corner; knock a one-pixel gap out
        // of the glyph so it reads on both the dark ground and the white
        // selection capsule.
        let mut plate = Ink::new(n);
        badge_glyph(&mut plate, badge);
        let guard = plate.dilated((plate.s * 2.0).round().max(1.0) as usize);
        canvas.clear_where(&guard, 0.12);
        canvas.add(&plate);
    }
    canvas.face(ink)
}

/// Which power-menu glyph to draw.
pub(crate) enum PowerKind {
    Restart,
    PowerOff,
    Repair,
}

/// The power menu's glyphs, drawn at the same grid and stroke as the quick
/// menu's so the two menus keep one icon language.
pub(crate) fn power_glyph(kind: PowerKind, ink: [u8; 3], size: u32) -> UndoFace {
    let mut c = Ink::new(size.max(1) as usize);
    let w = 2.2;
    match kind {
        PowerKind::Restart => arc_arrow(&mut c, 17.0, 17.0, 11.0, 30.0, 330.0, w),
        PowerKind::PowerOff => {
            c.arc(17.0, 18.5, 9.5, -52.0, 232.0, w);
            c.line((17.0, 4.0), (17.0, 15.5), w);
        }
        PowerKind::Repair => {
            c.arc(21.5, 12.0, 5.0, -45.0, 215.0, 2.6);
            c.line((19.0, 15.5), (7.0, 27.0), 3.4);
        }
    }
    c.face(ink)
}

/// Which transfer-screen row glyph to draw.
pub(crate) enum TransferKind {
    /// Create a room: a cartridge with an arrow leaving it.
    Host,
    /// Join a room: a cartridge with an arrow arriving at it.
    Join,
    /// Back to the menu.
    Back,
}

/// The transfer screen's row glyphs, on the same 34-unit grid and stroke as the
/// quick menu's icons so the two screens share one icon language.
pub(crate) fn transfer_glyph(kind: TransferKind, ink: [u8; 3], size: u32) -> UndoFace {
    let mut c = Ink::new(size.max(1) as usize);
    let w = 2.2;
    match kind {
        TransferKind::Host => {
            c.rrect(3.0, 6.0, 14.0, 22.0, 2.5, w);
            c.line((6.5, 12.0), (13.5, 12.0), 1.8);
            c.line((6.5, 16.0), (13.5, 16.0), 1.8);
            c.line((19.5, 17.0), (29.5, 17.0), w);
            c.stroke(&[(25.0, 12.5), (29.5, 17.0), (25.0, 21.5)], w);
        }
        TransferKind::Join => {
            c.rrect(3.0, 6.0, 14.0, 22.0, 2.5, w);
            c.line((6.5, 12.0), (13.5, 12.0), 1.8);
            c.line((6.5, 16.0), (13.5, 16.0), 1.8);
            c.line((29.5, 17.0), (19.5, 17.0), w);
            c.stroke(&[(24.0, 12.5), (19.5, 17.0), (24.0, 21.5)], w);
        }
        TransferKind::Back => {
            c.line((8.5, 17.0), (28.5, 17.0), w);
            c.stroke(&[(15.5, 9.5), (8.0, 17.0), (15.5, 24.5)], w);
        }
    }
    c.face(ink)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_is_hollow() {
        let mut ink = Ink::new(34);
        ink.ring(17.0, 17.0, 12.0, 2.0);
        let at = |x: usize, y: usize| ink.cov[y * 34 + x];
        assert_eq!(at(17, 17), 0.0, "the ring filled its centre");
        assert!(at(5, 17) > 0.9, "the ring has no left edge");
        assert!(at(17, 5) > 0.9, "the ring has no top edge");
    }

    #[test]
    fn a_fill_covers_its_rectangle() {
        let mut ink = Ink::new(34);
        ink.rect_fill(10.0, 10.0, 6.0, 6.0);
        let at = |x: usize, y: usize| ink.cov[y * 34 + x];
        assert!((at(12, 12) - 1.0).abs() < f32::EPSILON);
        assert_eq!(at(5, 5), 0.0);
    }
}
