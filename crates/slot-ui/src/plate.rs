use crate::canvas::out_w;
use crate::draw::{Draw, TexId};
use crate::switch_style;
use crate::text;

pub const HINT_H: u32 = 24;
pub const CAP: u32 = 20;
const CAP_PAD: u32 = 4;
const CAP_MAX_W: f32 = 64.0;
pub const HINT_GAP: f32 = 14.0;

pub const CAP_GAP: u32 = 5;
const EDGE: u32 = 2;
pub const HINT_EDGE: u32 = EDGE;
const LABEL_MAX_W: f32 = 140.0;

pub const TITLE_W: u32 = 360;
pub const TITLE_H: u32 = 24;

/// 键帽条的两支墨水：胶囊底色与胶囊上的字母。
///
/// 走主题 token 而不是写死奶油色——键帽条画在 `surface()` 上，浅色主题里
/// `surface()` 近白，写死奶油色的字母会整条消失。
fn hint_ink() -> [u8; 3] {
    crate::switch_style::ink()
}
fn hint_cap_ink() -> [u8; 3] {
    crate::switch_style::ink_selected()
}
const KEY_PX: f32 = 14.0;
const LABEL_PX: f32 = 16.0;
const LABEL_MIN_PX: f32 = 10.0;
const TITLE_PX: f32 = 20.0;
const TITLE_MIN_PX: f32 = 12.0;

pub struct UndoFace {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hint {
    pub key: &'static str,
    pub label: String,
}

pub fn hint_row(legend: &[(&'static str, &'static str)]) -> Vec<Hint> {
    legend
        .iter()
        .map(|(key, label)| Hint {
            key,
            label: label.to_string(),
        })
        .collect()
}

pub fn cap_width(key: &str) -> u32 {
    let Some(font) = text::label_font() else {
        return CAP;
    };
    let layout = text::fit(font, key, CAP_MAX_W, 1, KEY_PX, KEY_PX);
    let ink = layout
        .lines
        .iter()
        .map(|l| text::line_width(font, l, layout.px, layout.tracking))
        .fold(0.0, f32::max);
    CAP.max(ink.ceil() as u32 + 2 * CAP_PAD)
}

/// Width of one key/label row.  A hint with an empty key is a bare label (the
/// arcade footer's `FREE PLAY`), so it gets no keycap and no gap.
pub fn hint_width(key: &str, label: &str) -> u32 {
    if key.is_empty() {
        return band_width(label) + EDGE;
    }
    cap_width(key) + CAP_GAP + band_width(label) + EDGE
}

pub fn hint_face(key: &str, label: &str) -> UndoFace {
    hint_face_ink(key, label, hint_ink(), hint_cap_ink(), hint_ink())
}

/// Same row on a light surface: `cap_fill`/`cap_ink` paint the key, and
/// `label_ink` colours the words (the intro card uses dark-on-paper).
pub fn hint_face_ink(
    key: &str,
    label: &str,
    cap_fill: [u8; 3],
    cap_ink: [u8; 3],
    label_ink: [u8; 3],
) -> UndoFace {
    let w = hint_width(key, label);
    let mut rgba = vec![0u8; (w * HINT_H * 4) as usize];

    // No key: no keycap.  Everything below is written for the cap + label row,
    // so the capless case returns after painting the words.
    if key.is_empty() {
        if let Some(font) = text::label_font() {
            let text_w = band_width(label);
            let mut band = vec![0u8; (text_w * HINT_H * 4) as usize];
            let layout = text::fit(font, label, text_w as f32, 1, LABEL_PX, LABEL_MIN_PX);
            text::draw_centred(&mut band, text_w, HINT_H, &layout, label_ink);
            blit(&mut rgba, w, &band, text_w, HINT_H, 0, 0);
        }
        return UndoFace { rgba, w, h: HINT_H };
    }

    let cap_w = cap_width(key);
    let mut cap_face = UndoFace {
        rgba: vec![0u8; (cap_w * CAP * 4) as usize],
        w: cap_w,
        h: CAP,
    };
    switch_style::fill_round(
        &mut cap_face,
        0.0,
        0.0,
        cap_w as f32,
        CAP as f32,
        5.0,
        [cap_fill[0], cap_fill[1], cap_fill[2], 255],
    );
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, key, cap_w as f32, 1, KEY_PX, KEY_PX);
        text::draw_centred(&mut cap_face.rgba, cap_w, CAP, &layout, cap_ink);
    }
    blit(
        &mut rgba,
        w,
        &cap_face.rgba,
        cap_w,
        CAP,
        0,
        (HINT_H - CAP) / 2,
    );

    let text_w = band_width(label);
    let mut band = vec![0u8; (text_w * HINT_H * 4) as usize];
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, label, text_w as f32, 1, LABEL_PX, LABEL_MIN_PX);
        text::draw_centred(&mut band, text_w, HINT_H, &layout, label_ink);
    }
    blit(&mut rgba, w, &band, text_w, HINT_H, cap_w + CAP_GAP, 0);

    UndoFace { rgba, w, h: HINT_H }
}

/// The same key/label row rasterised at an explicit type size, for the menu
/// footers that used to downscale a fixed 16px row in the compositor.  The
/// keycap and the row height grow with `px` so the proportions of
/// [`hint_face`] are kept.
pub fn hint_face_sized(key: &str, label: &str, px: f32) -> UndoFace {
    hint_face_sized_ink(key, label, px, hint_ink(), hint_cap_ink(), hint_ink())
}

/// [`hint_face_sized`] with the colours spelled out, so a light menu ground can
/// keep dark type on the cap.
pub fn hint_face_sized_ink(
    key: &str,
    label: &str,
    px: f32,
    cap_fill: [u8; 3],
    cap_ink: [u8; 3],
    label_ink: [u8; 3],
) -> UndoFace {
    let Some(font) = text::label_font() else {
        return UndoFace {
            rgba: Vec::new(),
            w: 0,
            h: 0,
        };
    };
    let key_px = (px * 0.88).round();
    let cap_h = (px * 1.25).round().max(1.0);
    let h = (px * 1.5).round().max(cap_h) as u32;
    let cap_pad = (px * 0.22).round().max(1.0);
    let cap_w = (text::line_width(font, key, key_px, text::tracking(key_px)).ceil()
        + 2.0 * cap_pad)
        .max(cap_h);
    let band_w = text::line_width(font, label, px, text::tracking(px)).ceil() + 4.0;
    let gap = (px * 0.45).round().max(3.0);
    let w = (cap_w + gap + band_w).ceil() as u32;

    let mut face = UndoFace {
        rgba: vec![0u8; (w * h * 4) as usize],
        w,
        h,
    };
    let cap_box = (cap_w.ceil() as u32, cap_h as u32);
    let mut cap = UndoFace {
        rgba: vec![0u8; (cap_box.0 * cap_box.1 * 4) as usize],
        w: cap_box.0,
        h: cap_box.1,
    };
    switch_style::fill_round(
        &mut cap,
        0.0,
        0.0,
        cap_box.0 as f32,
        cap_box.1 as f32,
        (cap_h / 2.6).max(2.0),
        [cap_fill[0], cap_fill[1], cap_fill[2], 255],
    );
    let cap_layout = text::fit(font, key, cap.w as f32, 1, key_px, key_px);
    text::draw_centred(&mut cap.rgba, cap.w, cap.h, &cap_layout, cap_ink);
    blit(
        &mut face.rgba,
        w,
        &cap.rgba,
        cap.w,
        cap.h,
        0,
        ((h as f32 - cap_h) / 2.0).round() as u32,
    );

    let band = band_w.ceil() as u32;
    let mut strip = vec![0u8; (band as usize) * h as usize * 4];
    let layout = text::fit(font, label, band as f32, 1, px, px);
    text::draw_centred(&mut strip, band, h, &layout, label_ink);
    blit(
        &mut face.rgba,
        w,
        &strip,
        band,
        h,
        (cap_w + gap).round() as u32,
        0,
    );
    face
}

pub fn word_width(text: &str) -> u32 {
    band_width(text)
}

pub fn word_face(text: &str) -> UndoFace {
    word_face_ink(text, hint_ink())
}

/// Like [`word_face`], but rasterised with an explicit ink colour.  The shelf
/// uses this for the coloured platform / collection name.
/// The rack's machine name in the slot trough. Larger than a legend row: the
/// trough is 37px high, so this face uses its own height and type size.
pub const SLOT_NAME_H: u32 = 34;
const SLOT_NAME_PX: f32 = 26.0;

pub fn slot_name_face(text: &str, ink: [u8; 3]) -> UndoFace {
    let w = word_width(text) * 2;
    let mut rgba = vec![0u8; (w * SLOT_NAME_H * 4) as usize];
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, text, w as f32, 1, SLOT_NAME_PX, LABEL_MIN_PX);
        text::draw_centred(&mut rgba, w, SLOT_NAME_H, &layout, ink);
    }
    UndoFace {
        rgba,
        w,
        h: SLOT_NAME_H,
    }
}

/// Small status-bar text (clock and battery percent) with its own type size.
pub fn status_face(text: &str, px: f32, ink: [u8; 3]) -> UndoFace {
    let w = (px * 0.62 * text.chars().count() as f32).ceil() as u32 + 4;
    let mut rgba = vec![0u8; (w * HINT_H * 4) as usize];
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, text, w as f32, 1, px, px.min(8.0));
        text::draw_centred(&mut rgba, w, HINT_H, &layout, ink);
    }
    UndoFace { rgba, w, h: HINT_H }
}

pub fn word_face_ink(text: &str, ink: [u8; 3]) -> UndoFace {
    let w = word_width(text);
    let mut rgba = vec![0u8; (w * HINT_H * 4) as usize];
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, text, w as f32, 1, LABEL_PX, LABEL_MIN_PX);
        text::draw_centred(&mut rgba, w, HINT_H, &layout, ink);
    }
    UndoFace { rgba, w, h: HINT_H }
}

pub fn hint_quad(x: f32, y: f32, w: f32, face: Option<TexId>) -> Draw {
    let h = HINT_H as f32;
    match face {
        Some(tex) => Draw::Tex {
            x,
            y,
            w,
            h,
            tex,
            alpha: 1.0,
        },
        None => Draw::Rect {
            x,
            y,
            w,
            h,
            colour: [1.0, 1.0, 1.0, 0.12],
        },
    }
}

pub const LEGEND_GAP: f32 = 36.0;

pub fn centred_hints(hints: &[(TexId, u32)], gap: f32) -> Vec<(TexId, u32, f32)> {
    let seen = |w: u32| w.saturating_sub(HINT_EDGE) as f32;
    let total = hints.iter().map(|&(_, w)| seen(w)).sum::<f32>()
        + gap * hints.len().saturating_sub(1) as f32;
    let mut x = ((out_w() as f32 - total) / 2.0).round();
    hints
        .iter()
        .map(|&(tex, w)| {
            let at = x.round();
            x += seen(w) + gap;
            (tex, w, at)
        })
        .collect()
}

fn band_width(label: &str) -> u32 {
    let Some(font) = text::label_font() else {
        return LABEL_MAX_W as u32;
    };
    let layout = text::fit(font, label, LABEL_MAX_W, 1, LABEL_PX, LABEL_MIN_PX);
    let ink = layout
        .lines
        .iter()
        .map(|l| text::line_width(font, l, layout.px, layout.tracking))
        .fold(0.0, f32::max);
    (ink.ceil() as u32).clamp(1, LABEL_MAX_W as u32)
}

/// A short word rasterised at an explicit display size.  Use this for large
/// counters: generating a 16px face and scaling it in the compositor makes the
/// digits visibly soft on the 720x480 panel.
pub fn large_word_face(text: &str, px: f32, ink: [u8; 3]) -> UndoFace {
    let Some(font) = text::label_font() else {
        return UndoFace {
            rgba: Vec::new(),
            w: 0,
            h: 0,
        };
    };
    let layout = text::fit(font, text, 400.0, 1, px, px);
    let ink_w = layout
        .lines
        .iter()
        .map(|line| text::line_width(font, line, layout.px, layout.tracking))
        .fold(0.0, f32::max);
    let line_h = font
        .horizontal_line_metrics(layout.px)
        .map(|vm| vm.new_line_size)
        .unwrap_or(px);
    let w = (ink_w.ceil() as u32 + 10).max(1);
    let h = (line_h.ceil() as u32 + 8).max(1);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    text::draw_centred(&mut rgba, w, h, &layout, ink);
    UndoFace { rgba, w, h }
}

pub fn title_face(text: &str) -> UndoFace {
    let mut rgba = vec![0u8; (TITLE_W * TITLE_H * 4) as usize];
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, text, TITLE_W as f32, 1, TITLE_PX, TITLE_MIN_PX);
        text::draw_centred(&mut rgba, TITLE_W, TITLE_H, &layout, hint_ink());
    }
    UndoFace {
        rgba,
        w: TITLE_W,
        h: TITLE_H,
    }
}

/// Which keycap a footer hint shows.
///
/// The D-pad hints reuse the project's caret caps so the footer reads like the
/// rest of the console-flat UI instead of a sentence with arrow characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintCap<'a> {
    Key(&'a str),
    Arrows,
    VerticalArrows,
}

/// Alpha-composite `src` into `dst` at `(x, y)`, clipping at the edges.
pub fn stamp(dst: &mut UndoFace, src: &UndoFace, x: i32, y: i32) {
    for row in 0..src.h as i32 {
        let dy = y + row;
        if dy < 0 || dy >= dst.h as i32 {
            continue;
        }
        for col in 0..src.w as i32 {
            let dx = x + col;
            if dx < 0 || dx >= dst.w as i32 {
                continue;
            }
            let s = ((row as u32 * src.w + col as u32) * 4) as usize;
            let a = src.rgba[s + 3] as u32;
            if a == 0 {
                continue;
            }
            let d = (((dy as u32) * dst.w + dx as u32) * 4) as usize;
            for c in 0..3 {
                let sc = src.rgba[s + c] as u32;
                let dc = dst.rgba[d + c] as u32;
                dst.rgba[d + c] = ((sc * a + dc * (255 - a) + 127) / 255) as u8;
            }
            let da = dst.rgba[d + 3] as u32;
            dst.rgba[d + 3] = (a + da * (255 - a) / 255).min(255) as u8;
        }
    }
}

/// The footer every menu screen uses: a centred row of keycap hints in the same
/// cream-capsule style as the shelf and quick-menu legends.
///
/// The row gives way in three steps: shrink the type (down to [`LABEL_MIN_PX`]),
/// tighten the gap, then drop the rightmost hints.  At least two hints stay, so
/// the footer still reads as a keycap bar instead of a lone cap — on a 640-px
/// canvas that is what keeps four hints inside the margins.
pub fn draw_hint_bar(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    width: f32,
    hints: &[(HintCap<'_>, &str)],
) {
    if hints.is_empty() {
        return;
    }
    let build = |px: f32| -> Vec<UndoFace> {
        hints
            .iter()
            .map(|(cap, label)| match cap {
                HintCap::Key(key) => hint_face_sized(key, label, px),
                HintCap::Arrows => arrows_hint_face(label),
                HintCap::VerticalArrows => vertical_arrows_hint_face(label),
            })
            .collect()
    };
    let total = |faces: &[UndoFace], gap: f32| -> f32 {
        faces.iter().map(|f| f.w as f32).sum::<f32>() + gap * faces.len().saturating_sub(1) as f32
    };
    let mut px = 17.0_f32;
    let mut faces = build(px);
    let mut gap = 12.0_f32;
    while total(&faces, gap) > width && px > 13.0 {
        px -= 1.0;
        faces = build(px);
    }
    if total(&faces, gap) > width {
        gap = 6.0;
    }
    while total(&faces, gap) > width && faces.len() > 2 {
        faces.pop();
    }
    let total_width = total(&faces, gap);
    let row_h = faces.iter().map(|f| f.h).max().unwrap_or(HINT_H);
    let mut at = x + ((width - total_width) / 2.0).max(0.0);
    for hint in &faces {
        let top = y + row_h.saturating_sub(hint.h) as f32 / 2.0;
        stamp(face, hint, at.round() as i32, top.round() as i32);
        at += hint.w as f32 + gap;
    }
}

pub(crate) fn blit(dst: &mut [u8], dst_w: u32, src: &[u8], src_w: u32, src_h: u32, x: u32, y: u32) {
    for row in 0..src_h {
        let from = ((row * src_w) * 4) as usize;
        let to = (((y + row) * dst_w + x) * 4) as usize;
        dst[to..to + (src_w * 4) as usize].copy_from_slice(&src[from..from + (src_w * 4) as usize]);
    }
}

pub const ARROW_GAP: u32 = 3;

const LEFT_CARET: char = '\u{f0d9}';
const RIGHT_CARET: char = '\u{f0da}';

pub fn arrows_hint_width(label: &str) -> u32 {
    2 * CAP + ARROW_GAP + CAP_GAP + band_width(label) + EDGE
}

pub fn vertical_arrows_hint_width(label: &str) -> u32 {
    CAP + CAP_GAP + band_width(label) + EDGE
}

/// A single up/down key cap, used when a list is moved vertically.
pub fn vertical_arrows_hint_face(label: &str) -> UndoFace {
    let w = vertical_arrows_hint_width(label);
    let mut rgba = vec![0u8; (w * HINT_H * 4) as usize];
    blit(
        &mut rgba,
        w,
        &vertical_arrows_cap(),
        CAP,
        CAP,
        0,
        (HINT_H - CAP) / 2,
    );
    let text_w = band_width(label);
    let mut band = vec![0u8; (text_w * HINT_H * 4) as usize];
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, label, text_w as f32, 1, LABEL_PX, LABEL_MIN_PX);
        text::draw_centred(&mut band, text_w, HINT_H, &layout, hint_ink());
    }
    blit(&mut rgba, w, &band, text_w, HINT_H, CAP + CAP_GAP, 0);
    UndoFace { rgba, w, h: HINT_H }
}

fn vertical_arrows_cap() -> Vec<u8> {
    // Two solid triangles rather than the font's stack of tiny carets: at the
    // 20 px cap the glyphs merged into one dark bar and the hint read as an
    // empty box.
    let mut cap = vec![0u8; (CAP * CAP * 4) as usize];
    for px in cap.chunks_exact_mut(4) {
        px.copy_from_slice(&{
            let c = hint_ink();
            [c[0], c[1], c[2], 255]
        });
    }
    let cx = CAP as i32 / 2;
    // Two slim triangles with a clear gap: 5 rows tall, 9 px at the base, and
    // five empty rows between them so it reads as ↕ rather than a diamond.
    for step in 0..5 {
        let half = (step + 1).min(4);
        for dx in -half..=half {
            cap_ink(&mut cap, cx + dx, 3 + step);
            cap_ink(&mut cap, cx + dx, CAP as i32 - 3 - step);
        }
    }
    cap
}

/// Paint one dark triangle pixel into a keycap face.
fn cap_ink(cap: &mut [u8], x: i32, y: i32) {
    if x < 0 || y < 0 || x >= CAP as i32 || y >= CAP as i32 {
        return;
    }
    let at = ((y as u32 * CAP + x as u32) * 4) as usize;
    let c = hint_cap_ink();
    cap[at] = c[0];
    cap[at + 1] = c[1];
    cap[at + 2] = c[2];
    cap[at + 3] = 255;
}

pub fn arrows_hint_face(label: &str) -> UndoFace {
    let w = arrows_hint_width(label);
    let mut rgba = vec![0u8; (w * HINT_H * 4) as usize];
    for (i, glyph) in [LEFT_CARET, RIGHT_CARET].into_iter().enumerate() {
        blit(
            &mut rgba,
            w,
            &glyph_cap(glyph),
            CAP,
            CAP,
            i as u32 * (CAP + ARROW_GAP),
            (HINT_H - CAP) / 2,
        );
    }
    let text_w = band_width(label);
    let mut band = vec![0u8; (text_w * HINT_H * 4) as usize];
    if let Some(font) = text::label_font() {
        let layout = text::fit(font, label, text_w as f32, 1, LABEL_PX, LABEL_MIN_PX);
        text::draw_centred(&mut band, text_w, HINT_H, &layout, hint_ink());
    }
    blit(
        &mut rgba,
        w,
        &band,
        text_w,
        HINT_H,
        2 * CAP + ARROW_GAP + CAP_GAP,
        0,
    );
    UndoFace { rgba, w, h: HINT_H }
}

fn glyph_cap(glyph: char) -> Vec<u8> {
    let mut cap = Vec::with_capacity((CAP * CAP * 4) as usize);
    for _ in 0..CAP * CAP {
        cap.extend_from_slice(&{
            let c = hint_ink();
            [c[0], c[1], c[2], 255]
        });
    }
    let Some(font) = crate::icon::symbols_font() else {
        return cap;
    };
    let (m, cov) = font.rasterize(glyph, KEY_PX);
    let x0 = (CAP as i32 - m.width as i32) / 2;
    let y0 = (CAP as i32 - m.height as i32) / 2;
    for gy in 0..m.height {
        for gx in 0..m.width {
            let (dx, dy) = (x0 + gx as i32, y0 + gy as i32);
            if dx < 0 || dy < 0 || dx >= CAP as i32 || dy >= CAP as i32 {
                continue;
            }
            let a = cov[gy * m.width + gx] as u32;
            let at = ((dy as u32 * CAP + dx as u32) * 4) as usize;
            for k in 0..3 {
                cap[at + k] = (({
                    let c = hint_cap_ink();
                    c[k]
                } as u32
                    * a
                    + cap[at + k] as u32 * (255 - a))
                    / 255) as u8;
            }
        }
    }
    cap
}
