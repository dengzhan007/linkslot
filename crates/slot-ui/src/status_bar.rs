//! The shelf header status bar and the shelf's bottom key legend.
//!
//! The header carries the clock (left), a Wi-Fi state icon and the battery
//! gauge (right). The bottom band carries the shelf's key hints: long-press Y
//! to sync and X for letter search on the left, long-press A to restart the
//! selected game on the right.

use crate::canvas::out_w;
use slot_gfx::{Draw, TexId};
use slot_model::Battery;

use crate::battery::{draw_gauge, gauge_width, GAUGE_H};
use crate::cart::CartFace;
use crate::footer::{draw_printed, Printed};
use crate::plate::{hint_quad, HINT_EDGE, HINT_GAP, HINT_H};

/// Height of the header band at the top of the shelf.
pub const STATUS_H: f32 = 36.0;
/// Left and right case margin shared by the header and the bottom legend.
pub const STATUS_MARGIN: f32 = 24.0;
/// Gap between the Wi-Fi icon and the battery cluster.
const CLUSTER_GAP: f32 = 14.0;
/// The Wi-Fi icon's nominal size (square).
pub const WIFI_PX: f32 = 22.0;
/// The Bluetooth icon's nominal size (square).
pub const BT_PX: f32 = 22.0;
/// A dimmed Wi-Fi icon means "not associated".
const WIFI_OFF_ALPHA: f32 = 0.28;

const BAR: [f32; 4] = [
    0x16 as f32 / 255.0,
    0x16 as f32 / 255.0,
    0x19 as f32 / 255.0,
    1.0,
];
const BAR_EDGE: [f32; 4] = [
    0x3a as f32 / 255.0,
    0x3a as f32 / 255.0,
    0x42 as f32 / 255.0,
    1.0,
];

/// The faces the header needs, owned by the caller (the `slot` app).
#[derive(Clone, Copy, Debug, Default)]
pub struct StatusBar {
    pub clock: Printed,
    pub battery: Option<Battery>,
    pub percent: Printed,
    pub bolt: Option<TexId>,
    pub wifi: Option<(TexId, u32, u32)>,
    pub wifi_on: bool,
    /// Drawn only while `bt_on`; Bluetooth has no dimmed "off" state because
    /// the user reads the icon as "the radio is on".
    pub bt: Option<(TexId, u32, u32)>,
    pub bt_on: bool,
}

impl StatusBar {
    /// Compact status for the system menu: no header band, smaller clock.
    pub fn draw_compact(&self, out: &mut Vec<Draw>) {
        let y = 10.0;
        if let Some(tex) = self.clock.face {
            out.push(Draw::Tex {
                x: STATUS_MARGIN,
                y,
                w: self.clock.w as f32 * 0.8,
                h: self.clock.h as f32 * 0.8,
                tex,
                alpha: 1.0,
            });
        }
        let gauge = gauge_width(self.percent);
        let battery_x = out_w() as f32 - STATUS_MARGIN - gauge;
        let gauge_y = y + 7.0;
        draw_gauge(
            battery_x,
            gauge_y,
            self.battery,
            self.percent,
            self.bolt,
            out,
        );
        self.draw_icons(battery_x, gauge_y + GAUGE_H / 2.0, out);
    }

    pub fn draw(&self, out: &mut Vec<Draw>) {
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: out_w() as f32,
            h: STATUS_H,
            colour: BAR,
        });
        out.push(Draw::Rect {
            x: 0.0,
            y: STATUS_H - 1.0,
            w: out_w() as f32,
            h: 1.0,
            colour: BAR_EDGE,
        });

        let text_y = (STATUS_H - HINT_H as f32) / 2.0;
        draw_printed(STATUS_MARGIN, text_y, self.clock, out);

        let gauge = gauge_width(self.percent);
        let battery_x = out_w() as f32 - STATUS_MARGIN - gauge;
        draw_gauge(
            battery_x,
            (STATUS_H - GAUGE_H) / 2.0,
            self.battery,
            self.percent,
            self.bolt,
            out,
        );

        self.draw_icons(battery_x, STATUS_H / 2.0, out);
    }

    /// Clock and battery for the in-game menu's top-right corner.  The menu
    /// title owns the left side, so only the two pieces the player asked for
    /// are drawn: no Wi-Fi/Bluetooth icons and no full header band.
    pub fn draw_corner(&self, out: &mut Vec<Draw>) {
        let gauge = gauge_width(self.percent);
        let battery_x = out_w() as f32 - STATUS_MARGIN - gauge;
        // The shelf header's baselines: clock top 4, gauge top 13 in the 36 px
        // band.  Reusing them keeps the in-game menu from looking detached.
        let y = (STATUS_H - HINT_H as f32) / 2.0;
        draw_gauge(
            battery_x,
            (STATUS_H - GAUGE_H) / 2.0,
            self.battery,
            self.percent,
            self.bolt,
            out,
        );
        if let Some(tex) = self.clock.face {
            // Same top-left anchor as the shelf header.
            out.push(Draw::Tex {
                x: STATUS_MARGIN,
                y,
                w: self.clock.w as f32,
                h: self.clock.h as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    /// Icons sit right-to-left before the battery: Bluetooth, then Wi-Fi.
    /// Shared by the shelf header and the compact system-menu bar so the two
    /// cannot drift apart.
    fn draw_icons(&self, right: f32, centre_y: f32, out: &mut Vec<Draw>) {
        let mut right = right;
        if let Some((tex, w, h)) = self.wifi {
            let x = right - CLUSTER_GAP - w as f32;
            out.push(Draw::Tex {
                x,
                y: centre_y - h as f32 / 2.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: if self.wifi_on { 1.0 } else { WIFI_OFF_ALPHA },
            });
            right = x;
        }
        if self.bt_on {
            if let Some((tex, w, h)) = self.bt {
                let x = right - CLUSTER_GAP - w as f32;
                out.push(Draw::Tex {
                    x,
                    y: centre_y - h as f32 / 2.0,
                    w: w as f32,
                    h: h as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }
    }
}

/// Draw the shelf's bottom key legend: `left` hugs the left case margin and
/// `right` is right-aligned to the right one.
pub fn draw_shelf_legend(left: &[(TexId, u32)], right: &[(TexId, u32)], out: &mut Vec<Draw>) {
    let y = crate::layout::chrome().hint_top;
    let seen = |w: u32| w.saturating_sub(HINT_EDGE) as f32;

    let mut x = STATUS_MARGIN;
    for (tex, w) in left {
        out.push(hint_quad(x, y, *w as f32, Some(*tex)));
        x += seen(*w) + HINT_GAP;
    }

    let total: f32 = right.iter().map(|(_, w)| seen(*w)).sum::<f32>()
        + HINT_GAP * right.len().saturating_sub(1) as f32;
    let mut x = out_w() as f32 - STATUS_MARGIN - total;
    for (tex, w) in right {
        out.push(hint_quad(x, y, *w as f32, Some(*tex)));
        x += seen(*w) + HINT_GAP;
    }
}

/// Rasterise a Wi-Fi state icon: a dot with three arcs opening upwards, in
/// `colour`. The arcs fade out with anti-aliasing so the icon stays readable at
/// 22 px.
pub fn wifi_face(px: f32, colour: [u8; 3]) -> CartFace {
    let size = px.clamp(8.0, 64.0) as u32;
    let (w, h) = (size, size);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let cx = (w as f32 - 1.0) / 2.0;
    let max_r = w as f32 * 0.46;
    let band = (max_r * 0.20).max(1.0);
    let dot_r = max_r * 0.16;
    let rings = [max_r * 0.38, max_r * 0.66, max_r * 0.96];
    // Centre the *ink*, not the dot: the status bar centres the texture in its
    // 36 px band, so a glyph whose fan leans down inside the face reads a couple
    // of pixels low next to the battery gauge.
    let ink_top = max_r * 0.96 + band;
    let ink_bottom = dot_r + 1.0;
    let cy = (h as f32 + ink_top - ink_bottom) / 2.0;

    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 - cx;
            let dy = cy - y as f32;
            let d = (dx * dx + dy * dy).sqrt();

            // The dot gets a one-pixel fringe; the arcs are only drawn in the
            // upward 90-degree cone so the icon reads as a Wi-Fi fan.
            let mut cover = (1.0 - (d - (dot_r - 1.0)).max(0.0)).clamp(0.0, 1.0);
            if dy > 0.0 && dx.abs() <= dy {
                for ring in rings {
                    let delta = (d - ring).abs();
                    if delta < band {
                        cover = cover.max(1.0 - delta / band);
                    }
                }
            }
            if cover <= 0.0 {
                continue;
            }
            let alpha = (cover * 255.0).round() as u8;
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = colour[0];
            rgba[i + 1] = colour[1];
            rgba[i + 2] = colour[2];
            rgba[i + 3] = alpha;
        }
    }
    CartFace { rgba, w, h }
}

/// Rasterise the Bluetooth rune for the header: a vertical stem with the two
/// crossed diagonals, matching the quick-menu glyph.
pub fn bt_face(px: f32, colour: [u8; 3]) -> CartFace {
    let size = px.clamp(8.0, 64.0) as u32;
    let (w, h) = (size, size);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let scale = size as f32 / 32.0;
    let stroke = (3.0 * scale).max(1.2);
    let half = stroke / 2.0;
    let point = |x: f32, y: f32| (x * scale, y * scale);
    let p = [
        point(16.0, 4.0),
        point(16.0, 28.0),
        point(25.0, 11.0),
        point(7.0, 23.0),
        point(25.0, 23.0),
        point(7.0, 11.0),
    ];
    // (a, b) index pairs into `p`.
    let segments = [(0, 1), (0, 2), (2, 3), (1, 4), (4, 5)];

    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut nearest = f32::MAX;
            for (a, b) in segments {
                nearest = nearest.min(segment_distance(cx, cy, p[a].0, p[a].1, p[b].0, p[b].1));
            }
            let cover = (1.0 - (nearest - half).max(0.0)).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let alpha = (cover * 255.0).round() as u8;
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = colour[0];
            rgba[i + 1] = colour[1];
            rgba[i + 2] = colour[2];
            rgba[i + 3] = alpha;
        }
    }
    CartFace { rgba, w, h }
}

fn segment_distance(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let len = dx * dx + dy * dy;
    if len <= f32::EPSILON {
        return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len).clamp(0.0, 1.0);
    let (qx, qy) = (ax + dx * t, ay + dy * t);
    ((px - qx).powi(2) + (py - qy).powi(2)).sqrt()
}
