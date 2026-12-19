//! Native 1280x720 renderer for the host-mode in-game quick menu (M).
//!
//! The handheld quick menu lives in the 720x480 `slot-ui` canvas and gets
//! stretched to 1280x720 on the TV, which makes its text look soft.  When the
//! quick menu is open in host mode, linkSlot snapshots its state into
//! [`QuickMenuSnapshot`] and this renderer draws the same rows/pages/values
//! natively at 1280x720 with the TV console look (dark grid, cyan selection,
//! full-width glass cards, solid white keycaps).

use super::canvas::Canvas;
use super::render::HEIGHT;
use super::render::WIDTH;
use super::text::TextRenderer;

const PAD_X: f32 = 56.0;
const TEXT: [u8; 4] = [244, 247, 251, 255];
const MUTED: [u8; 4] = [166, 177, 192, 255];
const CYAN: [u8; 4] = [53, 208, 224, 255];
const CYAN_SOFT: [u8; 4] = [156, 234, 242, 255];

const ROW_TOP: f32 = 150.0;
const ROW_H: f32 = 70.0;
const ROW_PITCH: f32 = 80.0;
/// The host in-game menu has eight rows instead of the six-row settings page;
/// it switches to a compact rhythm that still ends above the footer bar.
const IN_GAME_ROW_TOP: f32 = 146.0;
const IN_GAME_ROW_H: f32 = 54.0;
const IN_GAME_ROW_PITCH: f32 = 60.0;
const MAX_ROWS: usize = 8;

#[derive(Clone, Copy)]
struct RowMetrics {
    top: f32,
    height: f32,
    pitch: f32,
    radius: f32,
    tile: f32,
    tile_x: f32,
    accent_x: f32,
    accent_y: f32,
    accent_w: f32,
    accent_h: f32,
    chevron_cx: f32,
    chevron_r: f32,
    chevron_half_h: f32,
    chevron_thickness: f32,
    label_px: f32,
    label_gap: f32,
    value_px: f32,
    glow: [(f32, u8); 4],
}

impl RowMetrics {
    fn for_rows(count: usize) -> Self {
        if count > 6 {
            RowMetrics {
                top: IN_GAME_ROW_TOP,
                height: IN_GAME_ROW_H,
                pitch: IN_GAME_ROW_PITCH,
                radius: 15.0,
                tile: 36.0,
                tile_x: 18.0,
                accent_x: 10.0,
                accent_y: 11.0,
                accent_w: 3.5,
                accent_h: 32.0,
                chevron_cx: 38.0,
                chevron_r: 12.5,
                chevron_half_h: 4.4,
                chevron_thickness: 2.0,
                label_px: 19.0,
                label_gap: 14.0,
                value_px: 15.0,
                glow: [(6.0, 4), (5.0, 5), (4.0, 7), (3.0, 9)],
            }
        } else {
            RowMetrics {
                top: ROW_TOP,
                height: ROW_H,
                pitch: ROW_PITCH,
                radius: 18.0,
                tile: 44.0,
                tile_x: 22.0,
                accent_x: 14.0,
                accent_y: 13.0,
                accent_w: 4.0,
                accent_h: ROW_H - 26.0,
                chevron_cx: 42.0,
                chevron_r: 15.5,
                chevron_half_h: 5.2,
                chevron_thickness: 2.3,
                label_px: 21.0,
                label_gap: 18.0,
                value_px: 17.0,
                glow: [(10.0, 4), (8.0, 5), (6.0, 7), (4.0, 9)],
            }
        }
    }
}

/// Coarse icon families used by the TV quick menu.  `slot-ui`'s detailed
/// 18px glyphs are mapped onto these by the snapshot builder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QuickIcon {
    Display,
    Shelf,
    Cart,
    Gamepad,
    DPad,
    Network,
    Bluetooth,
    Wifi,
    Web,
    Cloud,
    Speaker,
    Clock,
    Calendar,
    Save,
    Load,
    Keyboard,
    Map,
    Gear,
    Info,
    Update,
    Star,
    Mask,
    Palette,
    Forward,
    Rewind,
    Power,
    Link,
    Generic,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct QuickMenuRow {
    pub label: String,
    /// Display value on the right; `None` hides the value.  Unavailable rows
    /// keep the string for cache stability but set `dimmed` so it is not
    /// drawn (matching the handheld menu).
    pub value: Option<String>,
    pub icon: QuickIcon,
    pub selected: bool,
    pub dimmed: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct QuickLegendItem {
    pub key: String,
    pub label: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct QuickMenuSnapshot {
    pub title: String,
    /// Visible window of rows (at most six), in draw order.
    pub rows: Vec<QuickMenuRow>,
    pub legend_left: Vec<QuickLegendItem>,
    pub legend_close: QuickLegendItem,
    /// Total rows in this page (before windowing) for the scroll bar.
    pub page_len: usize,
    /// Index of the first visible row inside the page.
    pub window_offset: usize,
    pub window_take: usize,
    /// Mapping page platform chip (`默认` / `GBA` / …).
    pub chip: Option<String>,
}

/// Full-screen backdrop (TV grid + dim + header + scrollbar + footer) for the
/// GPU-composed host quick menu. Cached while only the selected row changes.
pub struct QuickMenuChrome {
    pub rgba: Vec<u8>,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

/// One visible quick-menu row rendered as a transparent cropped layer (with
/// room for its selection glow) so cursor moves only redraw the two rows that
/// actually changed instead of the entire 1280x720 frame.
pub struct QuickMenuRowLayer {
    pub rgba: Vec<u8>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

fn backdrop_canvas(background: &[u8], scale: f32) -> Canvas {
    let pw = (WIDTH as f32 * scale).round() as u32;
    let ph = (HEIGHT as f32 * scale).round() as u32;
    let expected = (pw * ph * 4) as usize;
    let mut canvas = if background.len() == expected {
        Canvas::from_rgba_scaled(WIDTH, HEIGHT, scale, background.to_vec())
    } else {
        let fallback = super::render::build_background_scaled(scale);
        Canvas::from_rgba_scaled(WIDTH, HEIGHT, scale, fallback)
    };
    // A light dim keeps the TV grid visible but separates the menu from the
    // shelf glow behind it.
    canvas.fill_rect(
        0.0,
        0.0,
        WIDTH as f32,
        HEIGHT as f32,
        [9, 12, 17, 76],
    );
    canvas
}

pub(crate) fn render_quick_menu_chrome(
    snapshot: &QuickMenuSnapshot,
    background: &[u8],
    scale: f32,
    text: &mut TextRenderer,
) -> QuickMenuChrome {
    let mut canvas = backdrop_canvas(background, scale);
    draw_header(&mut canvas, text, snapshot);
    draw_scrollbar(&mut canvas, snapshot);
    draw_footer(&mut canvas, text, snapshot);
    let (pixel_w, pixel_h) = canvas.pixel_size();
    QuickMenuChrome {
        rgba: canvas.into_rgba(),
        pixel_w,
        pixel_h,
    }
}

pub(crate) fn render_quick_menu_row(
    snapshot: &QuickMenuSnapshot,
    index: usize,
    scale: f32,
    text: &mut TextRenderer,
) -> Option<QuickMenuRowLayer> {
    let row = snapshot.rows.get(index)?;
    let metrics = RowMetrics::for_rows(snapshot.rows.len());
    let grow = metrics.glow.first().map(|(g, _)| *g).unwrap_or(0.0);
    let margin = grow.ceil() + 2.0;
    let row_x = PAD_X;
    let row_w = WIDTH as f32 - PAD_X * 2.0;
    let layer_w = row_w + margin * 2.0;
    let layer_h = metrics.height + margin * 2.0;
    let mut layer = Canvas::new_layer_scaled(layer_w as u32, layer_h as u32, scale);
    draw_row(&mut layer, text, margin, margin, row_w, row, &metrics);
    let (pixel_w, pixel_h) = layer.pixel_size();
    let y = metrics.top + index as f32 * metrics.pitch;
    Some(QuickMenuRowLayer {
        rgba: layer.into_rgba(),
        x: row_x - margin,
        y: y - margin,
        w: layer_w,
        h: layer_h,
        pixel_w,
        pixel_h,
    })
}

/// Render the host quick menu over `background` (1280x720 RGBA).
/// `text` is reused so its glyph cache stays warm across menu redraws.
pub fn render_quick_menu(
    snapshot: &QuickMenuSnapshot,
    background: &[u8],
    text: &mut TextRenderer,
) -> Vec<u8> {
    render_quick_menu_scaled(snapshot, background, 1.0, text)
}

/// Scaled variant: `scale = 1.5` renders native 1920x1080 while keeping all
/// menu layout coordinates in the logical 1280x720 space.
pub fn render_quick_menu_scaled(
    snapshot: &QuickMenuSnapshot,
    background: &[u8],
    scale: f32,
    text: &mut TextRenderer,
) -> Vec<u8> {
    let mut canvas = backdrop_canvas(background, scale);
    draw_header(&mut canvas, text, snapshot);
    draw_rows(&mut canvas, text, snapshot);
    draw_scrollbar(&mut canvas, snapshot);
    draw_footer(&mut canvas, text, snapshot);
    canvas.into_rgba()
}

fn draw_header(c: &mut Canvas, text: &mut TextRenderer, snapshot: &QuickMenuSnapshot) {
    // Cyan tick + title.
    c.fill_rounded_rect(PAD_X - 18.0, 88.0, 5.0, 30.0, 2.5, CYAN);
    let title = text.fit(&snapshot.title, 38.0, 760.0);
    text.draw(c, &title, PAD_X, 76.0, 38.0, TEXT, true);
    let title_w = text.measure(&title, 38.0);

    if let Some(chip) = snapshot.chip.as_deref() {
        let chip_label = text.fit(chip, 14.0, 140.0);
        let chip_w = text.measure(&chip_label, 14.0) + 28.0;
        let chip_x = PAD_X + title_w + 22.0;
        let chip_y = 85.0;
        c.fill_rounded_rect(chip_x, chip_y, chip_w, 32.0, 16.0, [53, 208, 224, 28]);
        c.stroke_rounded_rect(chip_x, chip_y, chip_w, 32.0, 16.0, 1.2, [53, 208, 224, 110]);
        c.fill_circle(chip_x + 13.0, chip_y + 16.0, 3.0, CYAN);
        text.draw_left_centered(
            c,
            &chip_label,
            chip_x + 21.0,
            chip_y + 16.0,
            14.0,
            CYAN_SOFT,
            true,
        );
    }

    // Thin divider under the heading.
    c.fill_rect(
        PAD_X,
        138.0,
        WIDTH as f32 - PAD_X * 2.0,
        1.0,
        [255, 255, 255, 28],
    );
}

fn draw_rows(c: &mut Canvas, text: &mut TextRenderer, snapshot: &QuickMenuSnapshot) {
    let row_x = PAD_X;
    let row_w = WIDTH as f32 - PAD_X * 2.0;
    let metrics = RowMetrics::for_rows(snapshot.rows.len());
    for (index, row) in snapshot.rows.iter().take(MAX_ROWS).enumerate() {
        let y = metrics.top + index as f32 * metrics.pitch;
        draw_row(c, text, row_x, y, row_w, row, &metrics);
    }
}

fn draw_row(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    y: f32,
    w: f32,
    row: &QuickMenuRow,
    m: &RowMetrics,
) {
    let h = m.height;
    let radius = m.radius;
    let cy = y + h / 2.0;

    if row.selected {
        // Soft outer glow (stacked translucent rounded rects).
        for (grow, alpha) in m.glow {
            c.fill_rounded_rect(
                x - grow,
                y - grow,
                w + grow * 2.0,
                h + grow * 2.0,
                radius + grow,
                [53, 208, 224, alpha],
            );
        }
        c.fill_rounded_rect(x, y, w, h, radius, [19, 51, 63, 240]);
        c.overlay_gradient_rounded(
            x,
            y,
            w,
            h,
            radius,
            [53, 208, 224, 24],
            [10, 28, 36, 64],
        );
        c.stroke_rounded_rect(x, y, w, h, radius, 2.0, [53, 208, 224, 205]);
        c.fill_rounded_rect(
            x + m.accent_x,
            y + m.accent_y,
            m.accent_w,
            m.accent_h,
            m.accent_w / 2.0,
            CYAN,
        );
    } else {
        c.fill_rounded_rect(x, y, w, h, radius, [255, 255, 255, 9]);
        c.stroke_rounded_rect(x, y, w, h, radius, 1.2, [255, 255, 255, 27]);
    }

    let dim = row.dimmed;
    let icon_alpha = |a: u8| if dim { (a as f32 * 0.38).round() as u8 } else { a };

    // Rounded icon tile.
    let tile = m.tile;
    let tx = x + m.tile_x;
    let ty = y + (h - tile) / 2.0;
    let tile_radius = if tile >= 44.0 { 12.0 } else { 10.0 };
    if row.selected {
        c.fill_rounded_rect(tx, ty, tile, tile, tile_radius, [53, 208, 224, icon_alpha(46)]);
        c.stroke_rounded_rect(tx, ty, tile, tile, tile_radius, 1.2, [53, 208, 224, icon_alpha(130)]);
    } else {
        c.fill_rounded_rect(tx, ty, tile, tile, tile_radius, [255, 255, 255, icon_alpha(12)]);
        c.stroke_rounded_rect(tx, ty, tile, tile, tile_radius, 1.0, [255, 255, 255, icon_alpha(28)]);
    }
    let icon_color = if dim {
        [126, 136, 150, 110]
    } else if row.selected {
        CYAN_SOFT
    } else {
        [190, 202, 215, 255]
    };
    draw_icon(c, row.icon, tx + tile / 2.0, ty + tile / 2.0, icon_color);

    // Label and value.
    let label_x = tx + tile + m.label_gap;
    let chevron_cx = x + w - m.chevron_cx;
    let value_right = chevron_cx - m.chevron_r - 14.0;
    let label_px = m.label_px;
    let value_px = m.value_px;

    let (value_text, value_w) = if dim {
        (None, 0.0)
    } else {
        match row.value.as_deref() {
            Some(raw) => {
                let fitted = text.fit(raw, value_px, 400.0);
                let width = text.measure(&fitted, value_px);
                (Some(fitted), width)
            }
            None => (None, 0.0),
        }
    };
    let label_max = if value_text.is_some() {
        (value_right - value_w - 24.0 - label_x).max(120.0)
    } else if dim {
        (x + w - 28.0 - label_x).max(120.0)
    } else {
        (chevron_cx - m.chevron_r - 18.0 - label_x).max(120.0)
    };
    let label = text.fit(&row.label, label_px, label_max);
    let label_color = if dim {
        [244, 247, 251, 102]
    } else if row.selected {
        TEXT
    } else {
        [228, 234, 242, 255]
    };
    text.draw_left_centered(c, &label, label_x, cy, label_px, label_color, true);

    if let Some(value) = value_text {
        let value_color = if row.selected {
            CYAN_SOFT
        } else {
            MUTED
        };
        text.draw_left_centered(c, &value, value_right - value_w, cy, value_px, value_color, false);
    }

    if !dim {
        if row.selected {
            c.fill_circle(chevron_cx, cy, m.chevron_r, CYAN);
            c.stroke_circle(chevron_cx, cy, m.chevron_r, 1.2, [188, 243, 250, 255]);
            draw_right_chevron(
                c,
                chevron_cx + 0.6,
                cy,
                m.chevron_half_h,
                m.chevron_thickness,
                [12, 32, 38, 255],
            );
        } else {
            c.fill_circle(chevron_cx, cy, m.chevron_r, [255, 255, 255, 12]);
            c.stroke_circle(chevron_cx, cy, m.chevron_r, 1.2, [255, 255, 255, 34]);
            draw_right_chevron(
                c,
                chevron_cx + 0.6,
                cy,
                m.chevron_half_h - 0.2,
                m.chevron_thickness - 0.3,
                [142, 155, 171, 255],
            );
        }
    }
}

fn draw_right_chevron(c: &mut Canvas, cx: f32, cy: f32, half_h: f32, thickness: f32, color: [u8; 4]) {
    c.draw_line(cx - 3.2, cy - half_h, cx + 3.2, cy, thickness, color);
    c.draw_line(cx + 3.2, cy, cx - 3.2, cy + half_h, thickness, color);
}

fn draw_scrollbar(c: &mut Canvas, snapshot: &QuickMenuSnapshot) {
    let take = snapshot.window_take.min(MAX_ROWS);
    if snapshot.page_len <= take || take == 0 {
        return;
    }
    let m = RowMetrics::for_rows(snapshot.page_len.max(take));
    let track_x = WIDTH as f32 - 30.0;
    let track_top = m.top;
    let track_h = m.pitch * (take.saturating_sub(1)) as f32 + m.height;
    c.fill_rounded_rect(track_x, track_top, 4.0, track_h, 2.0, [255, 255, 255, 34]);
    let thumb_h = (track_h * take as f32 / snapshot.page_len as f32).max(30.0);
    let travel = (track_h - thumb_h).max(0.0);
    let steps = snapshot.page_len.saturating_sub(take).max(1) as f32;
    let thumb_y = track_top + travel * (snapshot.window_offset as f32 / steps).clamp(0.0, 1.0);
    c.fill_rounded_rect(track_x, thumb_y, 4.0, thumb_h, 2.0, [53, 208, 224, 225]);
}

fn draw_footer(c: &mut Canvas, text: &mut TextRenderer, snapshot: &QuickMenuSnapshot) {
    // Bottom bar backing so the keycaps stay readable over the grid.
    c.fill_gradient_v(
        0.0,
        648.0,
        WIDTH as f32,
        72.0,
        [12, 15, 21, 40],
        [11, 14, 19, 176],
    );
    c.fill_rect(0.0, 648.0, WIDTH as f32, 1.0, [255, 255, 255, 18]);

    let cy = 684.0;
    let mut x = 48.0;
    for item in &snapshot.legend_left {
        let width = draw_legend_hint(c, text, x, cy, &item.key, &item.label);
        x += width + 26.0;
    }
    let close_w = legend_hint_width(text, &snapshot.legend_close.key, &snapshot.legend_close.label);
    let close_x = (WIDTH as f32 - 48.0 - close_w).max(x);
    draw_legend_hint(
        c,
        text,
        close_x,
        cy,
        &snapshot.legend_close.key,
        &snapshot.legend_close.label,
    );
}

fn legend_hint_width(text: &TextRenderer, key: &str, label: &str) -> f32 {
    let _ = key;
    34.0 + text.measure(label, 15.0)
}

fn draw_legend_hint(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    cy: f32,
    key: &str,
    label: &str,
) -> f32 {
    let cx = x + 13.0;
    c.fill_circle(cx, cy, 13.0, [244, 247, 251, 255]);
    if key == "←→" {
        draw_key_arrows(c, cx, cy, [21, 26, 34, 255]);
    } else {
        let size = if key.chars().count() > 1 { 10.0 } else { 12.5 };
        text.draw_centered(c, key, cx, cy, size, [21, 26, 34, 255], true);
    }
    text.draw_left_centered(
        c,
        label,
        x + 35.0,
        cy,
        15.0,
        [224, 231, 240, 255],
        false,
    );
    35.0 + text.measure(label, 15.0)
}

fn draw_key_arrows(c: &mut Canvas, cx: f32, cy: f32, color: [u8; 4]) {
    // Left arrow.
    c.draw_line(cx - 2.3, cy, cx - 7.0, cy, 1.9, color);
    c.draw_line(cx - 7.0, cy, cx - 4.6, cy - 3.0, 1.9, color);
    c.draw_line(cx - 7.0, cy, cx - 4.6, cy + 3.0, 1.9, color);
    // Right arrow.
    c.draw_line(cx + 2.3, cy, cx + 7.0, cy, 1.9, color);
    c.draw_line(cx + 7.0, cy, cx + 4.6, cy - 3.0, 1.9, color);
    c.draw_line(cx + 7.0, cy, cx + 4.6, cy + 3.0, 1.9, color);
}

#[allow(clippy::too_many_lines)]
fn draw_icon(c: &mut Canvas, icon: QuickIcon, cx: f32, cy: f32, color: [u8; 4]) {
    let line = 2.0f32;
    let dot = 1.8f32;
    match icon {
        QuickIcon::Display => {
            c.stroke_rounded_rect(cx - 11.0, cy - 9.0, 22.0, 15.0, 3.0, line, color);
            c.draw_line(cx - 4.0, cy + 10.0, cx + 4.0, cy + 10.0, line, color);
            c.draw_line(cx, cy + 6.0, cx, cy + 10.0, line, color);
        }
        QuickIcon::Shelf => {
            for col in 0..3 {
                let x = cx - 10.5 + col as f32 * 7.5;
                let top = if col == 1 { cy - 10.0 } else { cy - 7.0 };
                c.fill_rounded_rect(x, top, 5.0, 18.0, 1.8, color);
            }
        }
        QuickIcon::Cart => {
            c.stroke_rounded_rect(cx - 8.0, cy - 10.0, 16.0, 20.0, 3.0, line, color);
            c.fill_rect(cx - 4.5, cy - 5.5, 9.0, 2.2, color);
            c.fill_rounded_rect(cx - 5.5, cy + 0.5, 11.0, 6.5, 1.5, color);
        }
        QuickIcon::Gamepad => {
            c.stroke_rounded_rect(cx - 12.0, cy - 7.0, 24.0, 14.0, 6.5, line, color);
            c.draw_line(cx - 7.5, cy, cx - 3.5, cy, 1.8, color);
            c.draw_line(cx - 5.5, cy - 2.0, cx - 5.5, cy + 2.0, 1.8, color);
            c.fill_circle(cx + 4.0, cy - 1.8, dot, color);
            c.fill_circle(cx + 7.0, cy + 1.2, dot, color);
        }
        QuickIcon::DPad => {
            c.fill_rounded_rect(cx - 3.0, cy - 10.0, 6.0, 20.0, 1.8, color);
            c.fill_rounded_rect(cx - 10.0, cy - 3.0, 20.0, 6.0, 1.8, color);
        }
        QuickIcon::Network => {
            c.stroke_rounded_rect(cx - 10.0, cy + 1.0, 20.0, 8.0, 2.5, line, color);
            c.fill_circle(cx - 5.5, cy + 5.0, dot, color);
            c.fill_circle(cx + 0.0, cy + 5.0, dot, color);
            c.draw_line(cx - 6.0, cy + 1.0, cx - 8.0, cy - 9.0, line, color);
            c.draw_line(cx + 6.0, cy + 1.0, cx + 8.0, cy - 9.0, line, color);
        }
        QuickIcon::Bluetooth => {
            c.draw_line(cx, cy - 10.0, cx, cy + 10.0, line, color);
            c.draw_line(cx, cy - 10.0, cx + 6.0, cy - 5.5, line, color);
            c.draw_line(cx + 6.0, cy - 5.5, cx - 5.0, cy + 3.5, line, color);
            c.draw_line(cx, cy + 10.0, cx + 6.0, cy + 5.5, line, color);
            c.draw_line(cx + 6.0, cy + 5.5, cx - 5.0, cy - 3.5, line, color);
        }
        QuickIcon::Wifi => {
            c.fill_circle(cx, cy + 7.5, 2.2, color);
            c.stroke_rounded_rect(cx - 6.5, cy + 3.0, 13.0, 8.0, 4.0, line, color);
            c.stroke_rounded_rect(cx - 11.0, cy - 2.5, 22.0, 13.0, 6.0, line, color);
        }
        QuickIcon::Web => {
            c.stroke_circle(cx, cy, 9.5, line, color);
            c.draw_line(cx - 9.0, cy, cx + 9.0, cy, 1.6, color);
            c.draw_line(cx, cy - 9.0, cx, cy + 9.0, 1.6, color);
        }
        QuickIcon::Cloud => {
            c.fill_circle(cx - 5.5, cy + 1.0, 5.0, color);
            c.fill_circle(cx + 1.0, cy - 3.0, 6.5, color);
            c.fill_circle(cx + 7.0, cy + 1.5, 4.5, color);
            c.fill_rounded_rect(cx - 10.0, cy + 1.0, 21.0, 6.5, 3.0, color);
        }
        QuickIcon::Speaker => {
            c.fill_polygon(
                &[
                    (cx - 10.0, cy - 3.5),
                    (cx - 5.0, cy - 3.5),
                    (cx, cy - 8.0),
                    (cx, cy + 8.0),
                    (cx - 5.0, cy + 3.5),
                    (cx - 10.0, cy + 3.5),
                ],
                color,
            );
            c.draw_line(cx + 4.0, cy - 4.0, cx + 8.0, cy - 1.5, line, color);
            c.draw_line(cx + 4.0, cy + 4.0, cx + 8.0, cy + 1.5, line, color);
        }
        QuickIcon::Clock => {
            c.stroke_circle(cx, cy, 9.5, line, color);
            c.draw_line(cx, cy - 5.5, cx, cy, line, color);
            c.draw_line(cx, cy, cx + 5.0, cy + 2.5, line, color);
        }
        QuickIcon::Calendar => {
            c.stroke_rounded_rect(cx - 9.5, cy - 8.0, 19.0, 17.0, 3.0, line, color);
            c.draw_line(cx - 5.0, cy - 10.5, cx - 5.0, cy - 5.0, line, color);
            c.draw_line(cx + 5.0, cy - 10.5, cx + 5.0, cy - 5.0, line, color);
            c.fill_circle(cx - 4.0, cy + 1.0, dot, color);
            c.fill_circle(cx + 1.0, cy + 1.0, dot, color);
        }
        QuickIcon::Save => {
            c.draw_line(cx, cy - 9.0, cx, cy + 4.0, line, color);
            c.draw_line(cx, cy + 4.0, cx - 4.5, cy - 0.5, line, color);
            c.draw_line(cx, cy + 4.0, cx + 4.5, cy - 0.5, line, color);
            c.draw_line(cx - 9.0, cy + 8.5, cx + 9.0, cy + 8.5, line, color);
        }
        QuickIcon::Load => {
            c.draw_line(cx, cy - 4.0, cx, cy + 9.0, line, color);
            c.draw_line(cx, cy - 4.0, cx - 4.5, cy + 0.5, line, color);
            c.draw_line(cx, cy - 4.0, cx + 4.5, cy + 0.5, line, color);
            c.draw_line(cx - 9.0, cy - 9.0, cx + 9.0, cy - 9.0, line, color);
        }
        QuickIcon::Keyboard => {
            c.stroke_rounded_rect(cx - 11.0, cy - 7.5, 22.0, 15.0, 3.0, line, color);
            for ix in 0..3 {
                for iy in 0..2 {
                    c.fill_circle(
                        cx - 5.5 + ix as f32 * 5.5,
                        cy - 2.5 + iy as f32 * 4.5,
                        1.15,
                        color,
                    );
                }
            }
        }
        QuickIcon::Map => {
            c.draw_line(cx - 10.0, cy - 7.0, cx - 3.5, cy - 9.0, line, color);
            c.draw_line(cx - 3.5, cy - 9.0, cx + 3.5, cy - 6.5, line, color);
            c.draw_line(cx + 3.5, cy - 6.5, cx + 10.0, cy - 8.5, line, color);
            c.draw_line(cx - 10.0, cy - 7.0, cx - 10.0, cy + 8.0, line, color);
            c.draw_line(cx - 3.5, cy - 9.0, cx - 3.5, cy + 6.5, line, color);
            c.draw_line(cx + 3.5, cy - 6.5, cx + 3.5, cy + 9.0, line, color);
            c.draw_line(cx + 10.0, cy - 8.5, cx + 10.0, cy + 6.5, line, color);
            c.draw_line(cx - 10.0, cy + 8.0, cx - 3.5, cy + 6.5, line, color);
            c.draw_line(cx - 3.5, cy + 6.5, cx + 3.5, cy + 9.0, line, color);
            c.draw_line(cx + 3.5, cy + 9.0, cx + 10.0, cy + 6.5, line, color);
        }
        QuickIcon::Gear => {
            c.stroke_circle(cx, cy, 8.0, line, color);
            c.fill_circle(cx, cy, 2.6, color);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::TAU / 8.0;
                let (sin, cos) = angle.sin_cos();
                c.draw_line(
                    cx + cos * 8.0,
                    cy + sin * 8.0,
                    cx + cos * 11.0,
                    cy + sin * 11.0,
                    2.2,
                    color,
                );
            }
        }
        QuickIcon::Info => {
            c.stroke_circle(cx, cy, 9.5, line, color);
            c.fill_circle(cx, cy - 4.5, 1.7, color);
            c.fill_rounded_rect(cx - 1.5, cy - 1.0, 3.0, 7.0, 1.2, color);
        }
        QuickIcon::Update => {
            c.stroke_circle(cx, cy, 8.5, line, color);
            c.fill_polygon(
                &[
                    (cx + 2.0, cy - 7.5),
                    (cx + 9.0, cy - 5.0),
                    (cx + 4.0, cy - 0.5),
                ],
                color,
            );
            c.draw_line(cx, cy - 4.0, cx, cy + 4.5, line, color);
            c.draw_line(cx, cy + 4.5, cx - 3.5, cy + 1.0, line, color);
            c.draw_line(cx, cy + 4.5, cx + 3.5, cy + 1.0, line, color);
        }
        QuickIcon::Star => {
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let angle = -std::f32::consts::FRAC_PI_2
                    + i as f32 * std::f32::consts::TAU / 10.0;
                let radius = if i % 2 == 0 { 10.5 } else { 4.8 };
                let (sin, cos) = angle.sin_cos();
                pts.push((cx + cos * radius, cy + sin * radius));
            }
            c.fill_polygon(&pts, color);
        }
        QuickIcon::Mask => {
            c.stroke_rounded_rect(cx - 9.5, cy - 7.5, 19.0, 15.0, 7.0, line, color);
            c.fill_circle(cx - 4.2, cy - 0.5, 2.0, color);
            c.fill_circle(cx + 4.2, cy - 0.5, 2.0, color);
        }
        QuickIcon::Palette => {
            c.stroke_circle(cx, cy, 9.5, line, color);
            c.fill_circle(cx - 4.0, cy - 2.5, dot, color);
            c.fill_circle(cx + 3.5, cy - 3.5, dot, color);
            c.fill_circle(cx + 4.0, cy + 3.0, dot, color);
            c.fill_circle(cx - 3.0, cy + 4.0, dot, color);
        }
        QuickIcon::Forward => {
            c.fill_polygon(
                &[(cx - 9.0, cy - 7.0), (cx - 1.0, cy), (cx - 9.0, cy + 7.0)],
                color,
            );
            c.fill_polygon(
                &[(cx + 0.0, cy - 7.0), (cx + 8.0, cy), (cx + 0.0, cy + 7.0)],
                color,
            );
        }
        QuickIcon::Rewind => {
            c.fill_polygon(
                &[(cx + 9.0, cy - 7.0), (cx + 1.0, cy), (cx + 9.0, cy + 7.0)],
                color,
            );
            c.fill_polygon(
                &[(cx + 0.0, cy - 7.0), (cx - 8.0, cy), (cx + 0.0, cy + 7.0)],
                color,
            );
        }
        QuickIcon::Power => {
            c.draw_line(cx, cy - 10.0, cx, cy - 1.0, line, color);
            c.stroke_circle(cx, cy + 1.0, 7.5, line, color);
        }
        QuickIcon::Link => {
            c.stroke_rounded_rect(cx - 11.0, cy - 3.5, 12.0, 7.0, 3.5, line, color);
            c.stroke_rounded_rect(cx - 1.0, cy - 3.5, 12.0, 7.0, 3.5, line, color);
        }
        QuickIcon::Generic => {
            c.stroke_rounded_rect(cx - 8.5, cy - 8.5, 17.0, 17.0, 4.0, line, color);
            c.fill_circle(cx, cy, 2.4, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot() -> QuickMenuSnapshot {
        QuickMenuSnapshot {
            title: "设置".into(),
            rows: vec![
                QuickMenuRow {
                    label: "画面".into(),
                    value: Some("标准".into()),
                    icon: QuickIcon::Display,
                    selected: true,
                    dimmed: false,
                },
                QuickMenuRow {
                    label: "主界面".into(),
                    value: Some("默认".into()),
                    icon: QuickIcon::Shelf,
                    selected: false,
                    dimmed: false,
                },
                QuickMenuRow {
                    label: "游戏".into(),
                    value: None,
                    icon: QuickIcon::Cart,
                    selected: false,
                    dimmed: false,
                },
                QuickMenuRow {
                    label: "按键与手柄".into(),
                    value: Some("默认".into()),
                    icon: QuickIcon::Gamepad,
                    selected: false,
                    dimmed: false,
                },
                QuickMenuRow {
                    label: "网络".into(),
                    value: Some("未连接".into()),
                    icon: QuickIcon::Network,
                    selected: false,
                    dimmed: false,
                },
                QuickMenuRow {
                    label: "系统".into(),
                    value: None,
                    icon: QuickIcon::Gear,
                    selected: false,
                    dimmed: false,
                },
            ],
            legend_left: vec![
                QuickLegendItem {
                    key: "B".into(),
                    label: "返回".into(),
                },
                QuickLegendItem {
                    key: "A".into(),
                    label: "打开".into(),
                },
            ],
            legend_close: QuickLegendItem {
                key: "M".into(),
                label: "关闭".into(),
            },
            page_len: 6,
            window_offset: 0,
            window_take: 6,
            chip: None,
        }
    }

    #[test]
    fn renders_native_720p_frame_with_cyan_selection() {
        let mut text = TextRenderer::new().unwrap();
        let bg = super::super::render::build_background();
        let snapshot = sample_snapshot();
        let rgba = render_quick_menu(&snapshot, &bg, &mut text);
        assert_eq!(rgba.len(), (WIDTH * HEIGHT * 4) as usize);
        // Selected row accent bar near x=70, y=185 should be cyan.
        let idx = ((185 * WIDTH + 70) * 4) as usize;
        assert!(rgba[idx] < 120 && rgba[idx + 1] > 150 && rgba[idx + 2] > 170);
        // The row card background differs from the raw background pixels.
        let card_idx = ((180 * WIDTH + 300) * 4) as usize;
        assert_ne!(&rgba[card_idx..card_idx + 3], &bg[card_idx..card_idx + 3]);
    }

    #[test]
    fn renders_eight_row_in_game_menu_compactly_in_720p_and_1080p() {
        let mut snapshot = sample_snapshot();
        snapshot.title = "游戏菜单".into();
        snapshot.rows = vec![
            ("即时存档相册", QuickIcon::Save, None),
            ("金手指", QuickIcon::Star, None),
            ("查看攻略", QuickIcon::Map, None),
            ("联机", QuickIcon::Link, None),
            ("快捷键一览", QuickIcon::Keyboard, None),
            ("性能模式", QuickIcon::Forward, Some("默认")),
            ("重新开始游戏", QuickIcon::Rewind, None),
            ("退出游戏", QuickIcon::Power, None),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (label, icon, value))| QuickMenuRow {
            label: label.into(),
            value: value.map(str::to_string),
            icon,
            selected: index == 7,
            dimmed: false,
        })
        .collect();
        snapshot.page_len = 8;
        snapshot.window_take = 8;

        for (scale, w, h) in [(1.0f32, 1280u32, 720u32), (1.5f32, 1920u32, 1080u32)] {
            let mut text = TextRenderer::new().unwrap();
            let bg = super::super::render::build_background_scaled(scale);
            let rgba = render_quick_menu_scaled(&snapshot, &bg, scale, &mut text);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            // The eighth row sits at y=566..620 in logical space; its selected
            // accent bar is cyan and its card differs from the background.
            let accent_x = ((66.0 * scale) as u32).min(w - 1);
            let accent_y = ((593.0 * scale) as u32).min(h - 1);
            let i = ((accent_y * w + accent_x) * 4) as usize;
            assert!(
                rgba[i] < 120 && rgba[i + 1] > 150 && rgba[i + 2] > 170,
                "last row accent missing at scale {scale}: {:?}",
                &rgba[i..i + 4]
            );
            let card_x = ((300.0 * scale) as u32).min(w - 1);
            let card_y = ((593.0 * scale) as u32).min(h - 1);
            let j = ((card_y * w + card_x) * 4) as usize;
            assert_ne!(
                &rgba[j..j + 3],
                &bg[j..j + 3],
                "last row is not visible above the footer at scale {scale}"
            );
        }
    }

    #[test]
    fn chrome_and_row_layers_match_full_quick_menu_render() {
        let mut snapshot = sample_snapshot();
        snapshot.title = "游戏菜单".into();
        snapshot.rows = vec![
            ("即时存档相册", QuickIcon::Save, None),
            ("金手指", QuickIcon::Star, None),
            ("查看攻略", QuickIcon::Map, None),
            ("联机", QuickIcon::Link, None),
            ("快捷键一览", QuickIcon::Keyboard, None),
            ("性能模式", QuickIcon::Forward, Some("默认")),
            ("重新开始游戏", QuickIcon::Rewind, None),
            ("退出游戏", QuickIcon::Power, None),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (label, icon, value))| QuickMenuRow {
            label: label.into(),
            value: value.map(str::to_string),
            icon,
            selected: index == 3,
            dimmed: false,
        })
        .collect();
        snapshot.page_len = 8;
        snapshot.window_take = 8;

        for scale in [1.0f32, 1.5f32] {
            let bg = super::super::render::build_background_scaled(scale);
            let mut text_full = TextRenderer::new().unwrap();
            let full = render_quick_menu_scaled(&snapshot, &bg, scale, &mut text_full);

            let mut text_layers = TextRenderer::new().unwrap();
            let chrome = render_quick_menu_chrome(&snapshot, &bg, scale, &mut text_layers);
            assert_eq!(full.len(), chrome.rgba.len());
            let chrome_only = chrome.rgba.clone();
            let mut composed = chrome.rgba;
            for index in 0..snapshot.rows.len() {
                let layer =
                    render_quick_menu_row(&snapshot, index, scale, &mut text_layers).unwrap();
                let ox = (layer.x * scale).round() as u32;
                let oy = (layer.y * scale).round() as u32;
                let layer_w = layer.pixel_w as usize;
                for row in 0..layer.pixel_h {
                    for col in 0..layer.pixel_w {
                        let si = ((row as usize) * layer_w + col as usize) * 4;
                        let a = u32::from(layer.rgba[si + 3]);
                        if a == 0 {
                            continue;
                        }
                        let di = (((oy + row) * chrome.pixel_w + ox + col) * 4) as usize;
                        for c in 0..3 {
                            let src = u32::from(layer.rgba[si + c]);
                            let dst = u32::from(composed[di + c]);
                            composed[di + c] = ((src * a + dst * (255 - a)) / 255) as u8;
                        }
                    }
                }
            }
            assert_ne!(composed, chrome_only);
            let max_diff = full
                .iter()
                .zip(composed.iter())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(
                max_diff <= 4,
                "layered quick menu should match full render at scale {scale} (max diff {max_diff})"
            );
        }
    }

    #[test]
    fn arrow_key_glyph_is_drawn_in_house() {
        // The legend uses a hairline double-arrow drawn with lines rather
        // than relying on an arrow glyph in the embedded font subset.
        let mut text = TextRenderer::new().unwrap();
        let mut c = Canvas::new(40, 40, [0, 0, 0, 255]);
        draw_key_arrows(&mut c, 20.0, 20.0, [255, 255, 255, 255]);
        let rgba = c.into_rgba();
        let changed = rgba
            .chunks_exact(4)
            .any(|px| px[0] > 0 || px[1] > 0 || px[2] > 0);
        assert!(changed);
        let _ = &mut text;
    }

    #[test]
    fn scrollbar_and_chip_do_not_panic() {
        let mut text = TextRenderer::new().unwrap();
        let bg = super::super::render::build_background();
        let mut snapshot = sample_snapshot();
        snapshot.page_len = 12;
        snapshot.window_offset = 6;
        snapshot.window_take = 6;
        snapshot.chip = Some("GBA".into());
        snapshot.title = "按键映射".into();
        let rgba = render_quick_menu(&snapshot, &bg, &mut text);
        assert_eq!(rgba.len(), (WIDTH * HEIGHT * 4) as usize);
    }
}