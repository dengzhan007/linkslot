//! The on-screen keyboard used by the Wi-Fi password / network-name prompts.
//!
//! Three pages of keys are laid out on a 720×480 face: lower case, upper case
//! and symbols.  The two letter pages are full 5×10 grids (letters, digits and
//! common punctuation); the symbol page adds the remaining ASCII punctuation.
//! Navigation is pure: a [`Cursor`] knows its layout, row and column and turns
//! button presses into a new cursor, so the app can keep it in its own state and
//! only ask for a [`panel`] texture when the layout changes.
//!
//! The face itself leaves the input line area (at [`input_pos`]) empty: the app
//! draws [`input_line`] on top of it so the typed text can change every frame
//! without re-rasterising the keycaps.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;

use crate::plate::{draw_hint_bar, HintCap, UndoFace};
use crate::switch_style as sw;
use crate::text;

/// Number of key pages: lower case, upper case and symbols.
pub const LAYOUT_COUNT: usize = 3;

/// A key on the on-screen keyboard.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Key {
    /// A printable character; the app appends it to the field.
    Char(char),
    /// The space key.
    Space,
    /// The backspace key.
    Backspace,
    /// Cycle to the next key page.
    Layout,
    /// Accept the field.
    Confirm,
    /// Abandon the field.
    Cancel,
}

/// Which key the selection is on.  Row and column are clamped when read, so a
/// stale cursor never panics after the page's key count changes.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct Cursor {
    pub layout: usize,
    pub row: usize,
    pub col: usize,
}

impl Cursor {
    /// Move up one key row, wrapping at the top.
    pub fn up(self) -> Cursor {
        let c = self.fixed();
        let page = rows(c.layout);
        let row = (c.row + page.len() - 1) % page.len();
        let col = c.col.min(page[row].len() - 1);
        Cursor {
            layout: c.layout,
            row,
            col,
        }
    }

    /// Move down one key row, wrapping at the bottom.
    pub fn down(self) -> Cursor {
        let c = self.fixed();
        let page = rows(c.layout);
        let row = (c.row + 1) % page.len();
        let col = c.col.min(page[row].len() - 1);
        Cursor {
            layout: c.layout,
            row,
            col,
        }
    }

    /// Move one key left, wrapping at the start of the row.
    pub fn left(self) -> Cursor {
        let c = self.fixed();
        let len = rows(c.layout)[c.row].len();
        Cursor {
            layout: c.layout,
            row: c.row,
            col: (c.col + len - 1) % len,
        }
    }

    /// Move one key right, wrapping at the end of the row.
    pub fn right(self) -> Cursor {
        let c = self.fixed();
        let len = rows(c.layout)[c.row].len();
        Cursor {
            layout: c.layout,
            row: c.row,
            col: (c.col + 1) % len,
        }
    }

    /// Switch to the next key page, keeping the nearest key selected.
    pub fn cycle_layout(self) -> Cursor {
        let c = self.fixed();
        let layout = (c.layout + 1) % LAYOUT_COUNT;
        let page = rows(layout);
        let row = c.row.min(page.len() - 1);
        let col = c.col.min(page[row].len() - 1);
        Cursor { layout, row, col }
    }

    /// The key under the cursor.
    pub fn key(self) -> Key {
        let c = self.fixed();
        key_of(rows(c.layout)[c.row][c.col])
    }

    fn fixed(self) -> Cursor {
        let layout = self.layout % LAYOUT_COUNT;
        let page = rows(layout);
        let row = self.row.min(page.len() - 1);
        let col = self.col.min(page[row].len() - 1);
        Cursor { layout, row, col }
    }
}

const SPACE: &str = "空格";
const BACKSPACE: &str = "删除";
const SWITCH: &str = "切换";
const CONFIRM: &str = "确定";
const CANCEL: &str = "取消";

const LOWER: &[&[&str]] = &[
    &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
    &["a", "s", "d", "f", "g", "h", "j", "k", "l", ";"],
    &["z", "x", "c", "v", "b", "n", "m", ",", ".", "/"],
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    &[
        SPACE, BACKSPACE, SWITCH, CONFIRM, CANCEL, "!", "?", ":", "*", "#",
    ],
];

const UPPER: &[&[&str]] = &[
    &["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"],
    &["A", "S", "D", "F", "G", "H", "J", "K", "L", ";"],
    &["Z", "X", "C", "V", "B", "N", "M", ",", ".", "/"],
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    &[
        SPACE, BACKSPACE, SWITCH, CONFIRM, CANCEL, "!", "?", ":", "*", "#",
    ],
];

const SYMBOLS: &[&[&str]] = &[
    &["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"],
    &["!", "@", "#", "$", "%", "^", "&", "*", "(", ")"],
    &["-", "_", "=", "+", "[", "]", "{", "}", ";", ":"],
    &["'", "\"", ",", ".", "<", ">", "/", "?", "\\", "|"],
    &["~", "`", SPACE, BACKSPACE, SWITCH, CONFIRM, CANCEL],
];

/// The keys of one page, row by row; the last row always carries the function
/// keys.  `layout` wraps, so an out-of-range index still yields a page.
pub fn rows(layout: usize) -> &'static [&'static [&'static str]] {
    match layout % LAYOUT_COUNT {
        0 => LOWER,
        1 => UPPER,
        _ => SYMBOLS,
    }
}

fn key_of(label: &str) -> Key {
    match label {
        SPACE => Key::Space,
        BACKSPACE => Key::Backspace,
        SWITCH => Key::Layout,
        CONFIRM => Key::Confirm,
        CANCEL => Key::Cancel,
        other => other.chars().next().map(Key::Char).unwrap_or(Key::Space),
    }
}

fn display_label(label: &'static str, lang: Language) -> &'static str {
    match label {
        SPACE => slot_i18n::t(lang, "device.app.keyboard.space"),
        BACKSPACE => slot_i18n::t(lang, "device.app.keyboard.backspace"),
        SWITCH => slot_i18n::t(lang, "device.app.keyboard.layout"),
        CONFIRM => slot_i18n::t(lang, "device.app.keyboard.confirm"),
        CANCEL => slot_i18n::t(lang, "device.app.keyboard.cancel"),
        _ => label,
    }
}

/// 输入行贴图在画布上的左上角。面板在 [`input_pos`] 这一带留白。
pub fn input_pos() -> (f32, f32) {
    ((out_w() as f32 - input_w() as f32) / 2.0, 88.0)
}
/// 输入行贴图的宽度：画布两侧各留 40px，Wide 上正好 640。
pub fn input_w() -> u32 {
    out_w().saturating_sub(80).min(640)
}
pub const INPUT_H: u32 = 94;

/// 键帽宽度：10 列要塞进画布，Wide 上保持原来的 64。
fn key_w() -> f32 {
    const COLS: f32 = 10.0;
    let fitted = (out_w() as f32 - 2.0 * SIDE - (COLS - 1.0) * KEY_GAP) / COLS;
    if out_w() >= 700 {
        64.0
    } else {
        fitted
    }
}

const KEY_H: f32 = 40.0;
const KEY_GAP: f32 = 6.0;
const KEY_RADIUS: f32 = 9.0;
const KEYS_TOP: f32 = 194.0;
const KEYS_BAND_H: f32 = 224.0;

/// 页脚键位条顶边：Wide 上 428，方屏贴到底边。
fn hint_top() -> f32 {
    out_h() as f32 - 52.0
}
const TITLE_X: f32 = 32.0;
const TITLE_TOP: f32 = 44.0;
const TITLE_H: f32 = 38.0;

const SIDE: f32 = 24.0;

/// Pixel rectangle `(x, y, w, h)` of the selected key cap, for the outline the
/// app draws over the panel.
pub fn row_rect(cursor: Cursor) -> (f32, f32, f32, f32) {
    let c = cursor.fixed();
    let (x, y) = key_origin(c.layout, c.row, c.col);
    (x, y, key_w(), KEY_H)
}

fn page_height(rows: usize) -> f32 {
    rows as f32 * KEY_H + rows.saturating_sub(1) as f32 * KEY_GAP
}

fn page_top(rows: usize) -> f32 {
    // Wide 保持 194..418 的历史格位；方屏把键盘在标题与页脚之间居中。
    let tall = out_h() > 520;
    let top = if tall { TITLE_TOP + TITLE_H + 20.0 } else { KEYS_TOP };
    let bottom = if tall {
        hint_top() - 24.0
    } else {
        KEYS_TOP + KEYS_BAND_H
    };
    top + (bottom - top - page_height(rows)) / 2.0
}

fn key_origin(layout: usize, row: usize, col: usize) -> (f32, f32) {
    let page = rows(layout);
    let row = row.min(page.len() - 1);
    let keys = page[row];
    let col = col.min(keys.len() - 1);
    let row_w = keys.len() as f32 * key_w() + keys.len().saturating_sub(1) as f32 * KEY_GAP;
    let x = ((out_w() as f32 - row_w) / 2.0).round() + col as f32 * (key_w() + KEY_GAP);
    let y = page_top(page.len()) + row as f32 * (KEY_H + KEY_GAP);
    (x, y)
}

/// The keyboard face: Switch-style dark panel, rounded key caps, a heading and
/// the bottom hint.  The selected key is not drawn; the app outlines it.
/// The input band at [`input_pos`] is deliberately empty.
pub fn panel(
    layout: usize,
    title: &str,
    hints: &[(HintCap<'_>, &str)],
    lang: Language,
) -> UndoFace {
    keyboard_face(layout, title, hints, None, lang)
}

/// Like [`panel`], but the key under `cursor` is drawn as a white Switch-style
/// key with a red outline and dark type.
pub fn panel_selected(
    layout: usize,
    title: &str,
    hints: &[(HintCap<'_>, &str)],
    cursor: Cursor,
    lang: Language,
) -> UndoFace {
    keyboard_face(layout, title, hints, Some(cursor.fixed()), lang)
}

/// The highlighted key cap alone, drawn over a cached base panel.  Moving the
/// cursor only has to upload one keycap texture instead of the whole keyboard
/// face.
pub fn selection_face(cursor: Cursor, lang: Language) -> UndoFace {
    let (w, h) = (key_w(), KEY_H);
    let (cols, rows_h) = (w.round() as u32, h as u32);
    let c = cursor.fixed();
    let page = rows(c.layout);
    let label = display_label(page[c.row][c.col], lang);
    let mut face = UndoFace {
        rgba: vec![0u8; (cols * rows_h * 4) as usize],
        w: cols,
        h: rows_h,
    };
    draw_key(
        &mut face,
        0.0,
        0.0,
        w,
        h,
        label,
        c.row + 1 == page.len(),
        true,
        page[c.row][c.col] == CONFIRM,
    );
    face
}

fn keyboard_face(
    layout: usize,
    title: &str,
    hints: &[(HintCap<'_>, &str)],
    selected: Option<Cursor>,
    lang: Language,
) -> UndoFace {
    let mut face = blank(out_w(), out_h(), sw::bg());
    fill(
        &mut face,
        28.0,
        40.0,
        out_w() as f32 - 56.0,
        1.0,
        sw::surface_border(),
    );
    let text_w = out_w() as f32 - TITLE_X - 32.0;
    draw_box(
        &mut face,
        title,
        30.0,
        18.0,
        TITLE_X,
        TITLE_TOP,
        text_w,
        TITLE_H,
        sw::ink(),
    );
    let page = rows(layout);
    for (r, keys) in page.iter().enumerate() {
        let function_row = r + 1 == page.len();
        for c in 0..keys.len() {
            let cursor = Cursor {
                layout,
                row: r,
                col: c,
            };
            let (x, y, w, h) = row_rect(cursor);
            let lit = selected == Some(cursor.fixed());
            draw_key(
                &mut face,
                x,
                y,
                w,
                h,
                display_label(keys[c], lang),
                function_row,
                lit,
                keys[c] == CONFIRM,
            );
        }
    }
    // The same cream keycap bar as every other footer in the menu.
    draw_hint_bar(
        &mut face,
        SIDE,
        hint_top(),
        out_w() as f32 - 2.0 * SIDE,
        hints,
    );
    face
}

#[allow(clippy::too_many_arguments)]
fn draw_key(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    function_row: bool,
    selected: bool,
    primary: bool,
) {
    if selected {
        sw::fill_round(face, x, y, w, h, KEY_RADIUS, sw::selected());
    } else if primary {
        // 确定 is the one accent cap on the page: the rest of the function row is
        // the same neutral key, so the accept key used to be impossible to spot.
        sw::fill_round(
            face,
            x,
            y,
            w,
            h,
            KEY_RADIUS,
            [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff],
        );
    } else {
        sw::fill_round(face, x, y, w, h, KEY_RADIUS, sw::surface_border());
        sw::fill_round(
            face,
            x + 1.0,
            y + 1.0,
            w - 2.0,
            h - 2.0,
            (KEY_RADIUS - 1.0).max(0.0),
            sw::surface(),
        );
    }
    let ink = if selected {
        sw::ink_selected()
    } else if primary {
        sw::ink()
    } else if function_row {
        sw::ink_dim()
    } else {
        sw::ink()
    };
    let px = if label.chars().count() == 1 {
        20.0
    } else {
        16.0
    };
    draw_box(
        face,
        label,
        px,
        13.0,
        x + 2.0,
        y + 2.0,
        w - 4.0,
        h - 4.0,
        ink,
    );
}

/// The typed text line as a rounded Switch-style field, transparent outside the
/// card so it can sit on top of the panel: the field itself followed by the
/// error line (red) once the field is rejected.  `masked` replaces every
/// character with a bullet for password entry.
pub fn input_line(text: &str, masked: bool, error: Option<&str>) -> UndoFace {
    let width = input_w();
    let text_w = width.saturating_sub(48) as f32;
    let mut face = sw::rounded_face(
        width,
        INPUT_H,
        12.0,
        sw::surface(),
        Some(sw::surface_border()),
    );
    let shown = if masked {
        "•".repeat(text.chars().count())
    } else {
        text.to_string()
    };
    if !shown.is_empty() {
        draw_left(
            &mut face,
            &shown,
            32.0,
            18.0,
            text_w,
            24.0,
            4.0,
            54.0,
            sw::ink(),
        );
    }
    if let Some(message) = error {
        draw_left(
            &mut face,
            message,
            20.0,
            14.0,
            text_w,
            24.0,
            60.0,
            30.0,
            sw::stamp(),
        );
    }
    face
}

// ---------------------------------------------------------------------------
// Raster helpers shared with the network / navigation / clock menues.
// ---------------------------------------------------------------------------

/// A face filled with one RGBA colour.
pub(crate) fn blank(w: u32, h: u32, colour: [u8; 4]) -> UndoFace {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..w * h {
        rgba.extend_from_slice(&colour);
    }
    UndoFace { rgba, w, h }
}

/// Fill a rectangle, clipped to the face.
pub(crate) fn fill(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, colour: [u8; 4]) {
    let x0 = (x.round() as i32).max(0);
    let y0 = (y.round() as i32).max(0);
    let x1 = ((x + w).round() as i32).min(face.w as i32);
    let y1 = ((y + h).round() as i32).min(face.h as i32);
    for yy in y0..y1 {
        for xx in x0..x1 {
            let at = ((yy as u32 * face.w + xx as u32) * 4) as usize;
            face.rgba[at..at + 4].copy_from_slice(&colour);
        }
    }
}

fn tracking(px: f32) -> f32 {
    (px * 0.10).round()
}

/// Width of one line set in the label font.
pub(crate) fn ink_width(text: &str, px: f32) -> f32 {
    match text::label_font() {
        Some(font) => text::line_width(font, text, px, tracking(px)),
        None => 0.0,
    }
}

pub(crate) fn line_height(px: f32) -> f32 {
    text::label_font()
        .and_then(|font| font.horizontal_line_metrics(px))
        .map(|metrics| metrics.new_line_size)
        .unwrap_or(px * 1.2)
}

/// Shrink `text` to fit `max_w`, then trim it with an ellipsis if it still does
/// not fit at the minimum size.
pub(crate) fn fit_line(text: &str, max_w: f32, max_px: f32, min_px: f32) -> (String, f32) {
    let mut px = max_px;
    while px > min_px && ink_width(text, px) > max_w {
        px -= 1.0;
    }
    if ink_width(text, px) <= max_w {
        return (text.to_string(), px);
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let mut short: String = chars.iter().collect();
        short.push('…');
        if ink_width(&short, px) <= max_w {
            return (short, px);
        }
    }
    ("…".to_string(), px)
}

/// Draw one line left-aligned from `x`, clipped to the face; returns its width.
/// Case is preserved (unlike the menu label helper), which matters for SSIDs.
pub(crate) fn draw_text(
    face: &mut UndoFace,
    text: &str,
    px: f32,
    x: f32,
    top: f32,
    colour: [u8; 3],
) -> f32 {
    draw_text_colour(face, text, px, x, top, |_| colour)
}

/// Draw one line with per-pixel ink, used by the shelf title's landing glint.
/// `colour_at` receives the absolute horizontal pixel centre in the face.
pub(crate) fn draw_text_colour(
    face: &mut UndoFace,
    text: &str,
    px: f32,
    x: f32,
    top: f32,
    colour_at: impl Fn(f32) -> [u8; 3],
) -> f32 {
    let Some(font) = text::label_font() else {
        return 0.0;
    };
    let tr = tracking(px);
    let ascent = font
        .horizontal_line_metrics(px)
        .map(|metrics| metrics.ascent)
        .unwrap_or(px * 0.8);
    let baseline = top + ascent;
    let mut pen = x;
    for ch in text.chars() {
        let (metrics, coverage) = font.rasterize(ch, px);
        let ox = pen.round() as i32 + metrics.xmin;
        let oy = (baseline - (metrics.height as f32 + metrics.ymin as f32)).round() as i32;
        for gy in 0..metrics.height {
            let dy = oy + gy as i32;
            if dy < 0 || dy >= face.h as i32 {
                continue;
            }
            for gx in 0..metrics.width {
                let dx = ox + gx as i32;
                if dx < 0 || dx >= face.w as i32 {
                    continue;
                }
                let alpha = coverage[gy * metrics.width + gx] as u32;
                if alpha == 0 {
                    continue;
                }
                let at = ((dy as u32 * face.w + dx as u32) * 4) as usize;
                let under = face.rgba[at + 3] as u32 * (255 - alpha) / 255;
                let out = alpha + under;
                if out == 0 {
                    continue;
                }
                let colour = colour_at(dx as f32 + 0.5);
                for (offset, ink) in colour.iter().enumerate() {
                    let channel = at + offset;
                    face.rgba[channel] =
                        ((*ink as u32 * alpha + face.rgba[channel] as u32 * under + out / 2) / out)
                            as u8;
                }
                face.rgba[at + 3] = out as u8;
            }
        }
        pen += metrics.advance_width + tr;
    }
    if text.is_empty() {
        0.0
    } else {
        pen - x - tr
    }
}

/// Draw one fitted line centred in a rectangle.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_box(
    face: &mut UndoFace,
    text: &str,
    max_px: f32,
    min_px: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    colour: [u8; 3],
) {
    if text.is_empty() {
        return;
    }
    let (line, px) = fit_line(text, w, max_px, min_px);
    let ink = ink_width(&line, px);
    let top = y + ((h - line_height(px)) / 2.0).max(0.0);
    draw_text(face, &line, px, x + ((w - ink) / 2.0).max(0.0), top, colour);
}

/// Draw one fitted line left-aligned in a rectangle (vertically centred).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_right(
    face: &mut UndoFace,
    text: &str,
    max_px: f32,
    min_px: f32,
    max_w: f32,
    right_x: f32,
    y: f32,
    h: f32,
    colour: [u8; 3],
) {
    if text.is_empty() {
        return;
    }
    let mut px = max_px;
    while px > min_px && ink_width(text, px) > max_w {
        px -= 1.0;
    }
    let w = ink_width(text, px).min(max_w);
    let x = (right_x - w).max(0.0);
    draw_left(face, text, px, min_px, max_w, x, y, h, colour);
}

pub(crate) fn draw_left(
    face: &mut UndoFace,
    text: &str,
    max_px: f32,
    min_px: f32,
    max_w: f32,
    x: f32,
    y: f32,
    h: f32,
    colour: [u8; 3],
) {
    if text.is_empty() {
        return;
    }
    let mut line = text.to_string();
    let mut px = max_px;
    while px > min_px && ink_width(&line, px) > max_w {
        px -= 1.0;
    }
    if ink_width(&line, px) > max_w {
        // Keep the end of the field visible: drop characters from the front.
        let chars: Vec<char> = line.chars().collect();
        let mut start = 0;
        while start < chars.len() {
            start += 1;
            let mut short: String = chars[start..].iter().collect();
            short.insert(0, '…');
            if ink_width(&short, px) <= max_w {
                line = short;
                break;
            }
        }
        if ink_width(&line, px) > max_w {
            line = "…".to_string();
        }
    }
    let top = y + ((h - line_height(px)) / 2.0).max(0.0);
    draw_text(face, &line, px, x, top, colour);
}

/// Wrap one paragraph on character boundaries and vertically centre the block
/// inside a rectangle.  Every line is drawn centred; the last line is trimmed
/// with an ellipsis when `max_lines` would be exceeded.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_wrapped(
    face: &mut UndoFace,
    text: &str,
    max_px: f32,
    min_px: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    max_lines: usize,
    colour: [u8; 3],
) {
    let mut px = max_px;
    let mut lines = wrap(text, px, w);
    while px > min_px && (lines.len() > max_lines || lines.iter().any(|l| ink_width(l, px) > w)) {
        px -= 1.0;
        lines = wrap(text, px, w);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let mut marked = last.clone();
            marked.push('…');
            *last = fit_line(&marked, w, px, px).0;
        }
    }
    let lines: Vec<String> = lines.iter().map(|l| fit_line(l, w, px, px).0).collect();
    let line_h = line_height(px);
    let block = line_h * lines.len() as f32;
    let mut top = y + ((h - block) / 2.0).max(0.0);
    for line in &lines {
        let ink = ink_width(line, px);
        draw_text(face, line, px, x + ((w - ink) / 2.0).max(0.0), top, colour);
        top += line_h;
    }
}

fn wrap(text: &str, px: f32, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for ch in text.chars() {
        if ch == '\n' {
            lines.push(std::mem::take(&mut line));
            continue;
        }
        let mut candidate = line.clone();
        candidate.push(ch);
        if !line.is_empty() && ink_width(&candidate, px) > max_w {
            lines.push(std::mem::take(&mut line));
        }
        line.push(ch);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selected_key_overlay_is_only_key_sized() {
        let face = selection_face(Cursor::default(), Language::ZhCn);
        assert_eq!((face.w, face.h), (key_w().round() as u32, KEY_H as u32));
        assert!(
            face.rgba.chunks(4).any(|p| p[3] > 0),
            "the selected key overlay is blank"
        );
    }
}
