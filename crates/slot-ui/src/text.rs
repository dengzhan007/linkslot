use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use fontdue::{Font, FontSettings};

/// The face the UI draws with.  This used to be the full 7.4 MB Noto face;
/// parsing it costs ~1.7 s on the H700.  The embedded subset
/// (`tools/subset_font_ui.py`) keeps printable ASCII, the preserved
/// punctuation ranges and every non-ASCII character in the translations and
/// Rust sources — it no longer carries the whole GB2312 repertoire.  Dynamic
/// game names get their glyphs from the card's full face once the boot chain
/// installs it; until then the shelf title shows a skeleton and generated
/// cart labels leave the title out.  A theme-pack face still overrides both
/// at runtime.
const LABEL_TTF: &[u8] = include_bytes!("../assets/SlotSimplifiedChinese-ui.ttf");

pub struct Layout {
    pub lines: Vec<String>,
    pub px: f32,
    pub tracking: f32,
}

/// A font supplied by a theme pack on the card. `None` until
/// [`install_font`] runs; a failed parse leaves the embedded face in place.
static PACK_FONT: OnceLock<Font> = OnceLock::new();

/// A dynamically generated minimal boot subset cached on the card
/// (`linkSlot/Metadata/font-boot.ttf`). Contains only ASCII + punctuation +
/// UI strings + the card's game titles, so it parses ~3-4x faster than the
/// embedded 2.1 MB GB2312 subset and matches the active theme pack font.
static BOOT_FONT: OnceLock<Font> = OnceLock::new();

/// Install a dynamically cached boot subset face. Must run before labels are
/// rasterised; superseded automatically once [`install_full_font`] completes.
pub fn install_boot_font(bytes: Vec<u8>) -> bool {
    if BOOT_FONT.get().is_some() {
        return true;
    }
    let len = bytes.len();
    let settings = FontSettings {
        load_substitutions: false,
        ..FontSettings::default()
    };
    match Font::from_bytes(bytes, settings) {
        Ok(font) => {
            if BOOT_FONT.set(font).is_ok() {
                FONT_GENERATION.fetch_add(1, Ordering::Relaxed);
                if let Some(cache) = GLYPHS.get() {
                    cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
                }
                eprintln!("slot: font: boot subset installed ({len} bytes)");
            }
            true
        }
        Err(error) => {
            eprintln!("slot: font: boot subset rejected: {error}");
            false
        }
    }
}

/// Whether a theme pack's full face was installed synchronously at boot.
pub fn pack_face_loaded() -> bool {
    PACK_FONT.get().is_some()
}

/// Install a card-supplied face. Must run before any label is rasterised;
/// later calls are ignored (the first successful load wins).
pub fn install_font(bytes: Vec<u8>) -> bool {
    let settings = FontSettings {
        load_substitutions: false,
        ..FontSettings::default()
    };
    match Font::from_bytes(bytes, settings) {
        Ok(font) => {
            // A new face retires every cached coverage bitmap; bump the
            // generation before the face is installed so nobody can insert a
            // stale glyph under the new key.
            FONT_GENERATION.fetch_add(1, Ordering::Relaxed);
            if let Some(cache) = GLYPHS.get() {
                cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            let _ = PACK_FONT.set(font);
            eprintln!("slot: font: theme pack face installed");
            true
        }
        Err(error) => {
            eprintln!("slot: font: theme pack face rejected: {error}");
            false
        }
    }
}

pub fn label_font() -> Option<&'static Font> {
    // The card's full face (default or theme pack), once loaded in the
    // background, has every glyph the boot subset left out.
    if let Some(font) = FULL_FONT.get() {
        return Some(font);
    }
    if let Some(font) = PACK_FONT.get() {
        return Some(font);
    }
    if let Some(font) = BOOT_FONT.get() {
        return Some(font);
    }
    static FONT: OnceLock<Option<Font>> = OnceLock::new();
    FONT.get_or_init(|| {
        eprintln!("slot: font: loading Chinese subset ({} bytes)", LABEL_TTF.len());
        let started = std::time::Instant::now();
        let settings = FontSettings { load_substitutions: false, ..FontSettings::default() };
        let result = Font::from_bytes(LABEL_TTF, settings);
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        match &result {
            Ok(_) => eprintln!("slot: font: Chinese subset ready in {elapsed_ms:.1} ms"),
            Err(err) => eprintln!("slot: font: failed: {err}"),
        }
        result.ok()
    })
        .as_ref()
}

/// The full face from the card, once it has loaded in the background.
static FULL_FONT: OnceLock<Font> = OnceLock::new();

/// Install the full face read from the card.
///
/// The boot path only parses the embedded subset; this runs on a worker after
/// the first frame and, once installed, every face built from then on uses the
/// full glyph set.  Faces built earlier are rebuilt by the caller (cart labels
/// are regenerated, cached text textures dropped).  A bad file leaves the
/// subset in place.
pub fn install_full_font(bytes: Vec<u8>) -> bool {
    if FULL_FONT.get().is_some() {
        return false;
    }
    let settings = FontSettings {
        load_substitutions: false,
        ..FontSettings::default()
    };
    let font = match Font::from_bytes(bytes, settings) {
        Ok(font) => font,
        Err(error) => {
            eprintln!("slot: font: full face rejected: {error}");
            return false;
        }
    };
    if FULL_FONT.set(font).is_err() {
        return false;
    }
    // Faces already rasterising with the subset may have inserted glyphs under
    // the old key; retire them now that new faces can see the full face.
    FONT_GENERATION.fetch_add(1, Ordering::Relaxed);
    if let Some(cache) = GLYPHS.get() {
        cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    eprintln!("slot: font: full face installed");
    true
}

/// Whether the card's full face has taken over from the boot subset.
pub fn full_face_loaded() -> bool {
    FULL_FONT.get().is_some()
}

/// A rasterised glyph: metrics plus the coverage bitmap.
pub type Glyph = (fontdue::Metrics, Vec<u8>);

/// Face building draws the same character at the same size over and over
/// (74 menu rows, every legend, every rebuild).  Without a cache each pass
/// re-runs the rasteriser for the whole character set; with it the work is
/// done once per (font, char, size).
static GLYPHS: OnceLock<Mutex<HashMap<(u64, u32, u32), Arc<Glyph>>>> = OnceLock::new();

/// Bumped whenever a card-supplied face replaces the embedded one, so glyphs
/// from the old face cannot be reused.
static FONT_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Cap the cache so a card full of unique titles cannot grow it without
/// bound; clearing is cheaper than tracking LRU and the next pass refills it.
const GLYPH_CACHE_MAX: usize = 8192;

/// Rasterise `ch` at `px`, reusing a cached bitmap when one exists.
fn rasterized(font: &Font, ch: char, px: f32) -> Arc<Glyph> {
    let key = (
        FONT_GENERATION.load(Ordering::Relaxed),
        ch as u32,
        px.to_bits(),
    );
    let cache = GLYPHS.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let map = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = map.get(&key) {
            return hit.clone();
        }
    }
    // Rasterise outside the lock: the menu worker and the boot path can draw
    // at the same time, and this is the expensive half.
    let made = Arc::new(font.rasterize(ch, px));
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    if map.len() >= GLYPH_CACHE_MAX {
        map.clear();
    }
    map.entry(key).or_insert(made).clone()
}

pub fn fit(
    font: &Font,
    text: &str,
    max_w: f32,
    max_lines: usize,
    max_px: f32,
    min_px: f32,
) -> Layout {
    fit_box(font, text, max_w, f32::INFINITY, max_lines, max_px, min_px)
}

#[allow(clippy::too_many_arguments)]
pub fn fit_box(
    font: &Font,
    text: &str,
    max_w: f32,
    max_h: f32,
    max_lines: usize,
    max_px: f32,
    min_px: f32,
) -> Layout {
    let upper = text.to_uppercase();
    let mut px = max_px;
    while px > min_px {
        let tracking = tracking_for(px);
        let lines = wrap(font, &upper, px, tracking, max_w, false);
        if lines.len() <= max_lines
            && lines
                .iter()
                .all(|l| line_width(font, l, px, tracking) <= max_w)
            && block_height(font, px, lines.len()) <= max_h
        {
            return Layout {
                lines,
                px,
                tracking,
            };
        }
        px -= 1.0;
    }
    let tracking = tracking_for(min_px);
    Layout {
        lines: wrap(font, &upper, min_px, tracking, max_w, true)
            .into_iter()
            .take(max_lines)
            .collect(),
        px: min_px,
        tracking,
    }
}

pub fn draw_centred(dst: &mut [u8], dst_w: u32, dst_h: u32, layout: &Layout, colour: [u8; 3]) {
    for (i, a) in coverage(dst_w, dst_h, layout).into_iter().enumerate() {
        if a > 0 {
            blend(&mut dst[i * 4..i * 4 + 4], a as u32, colour);
        }
    }
}

/// Draw a layout with its first line starting at left, still vertically
/// centred. Used by the sticker, whose rail occupies the left edge.
pub fn draw_left(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    layout: &Layout,
    colour: [u8; 3],
    left: f32,
) {
    let Some(font) = label_font() else { return };
    let Some(vm) = font.horizontal_line_metrics(layout.px) else {
        return;
    };
    let line_h = vm.new_line_size;
    let block_h = line_h * layout.lines.len() as f32;
    let mut baseline = (dst_h as f32 - block_h) / 2.0 + vm.ascent;
    let mut out = vec![0u8; (dst_w * dst_h) as usize];
    for line in &layout.lines {
        let mut pen = left;
        for ch in line.chars() {
            let glyph = rasterized(font, ch, layout.px);
            let (m, cov) = (glyph.0, glyph.1.as_slice());
            stamp(
                &mut out,
                dst_w,
                dst_h,
                (pen + m.xmin as f32).round() as i32,
                (baseline - (m.height as f32 + m.ymin as f32)).round() as i32,
                cov,
                m.width as u32,
                m.height as u32,
            );
            pen += m.advance_width + layout.tracking;
        }
        baseline += line_h;
    }
    for (i, a) in out.into_iter().enumerate() {
        if a > 0 {
            blend(&mut dst[i * 4..i * 4 + 4], a as u32, colour);
        }
    }
}

pub fn coverage(dst_w: u32, dst_h: u32, layout: &Layout) -> Vec<u8> {
    let mut out = vec![0u8; (dst_w * dst_h) as usize];
    let Some(font) = label_font() else { return out };
    let Some(vm) = font.horizontal_line_metrics(layout.px) else {
        return out;
    };
    let line_h = vm.new_line_size;
    let block_h = line_h * layout.lines.len() as f32;
    let mut baseline = (dst_h as f32 - block_h) / 2.0 + vm.ascent;

    for line in &layout.lines {
        let mut pen = (dst_w as f32 - line_width(font, line, layout.px, layout.tracking)) / 2.0;
        for ch in line.chars() {
            let glyph = rasterized(font, ch, layout.px);
            let (m, cov) = (glyph.0, glyph.1.as_slice());
            stamp(
                &mut out,
                dst_w,
                dst_h,
                (pen + m.xmin as f32).round() as i32,
                (baseline - (m.height as f32 + m.ymin as f32)).round() as i32,
                cov,
                m.width as u32,
                m.height as u32,
            );
            pen += m.advance_width + layout.tracking;
        }
        baseline += line_h;
    }
    out
}

fn block_height(font: &Font, px: f32, lines: usize) -> f32 {
    match font.horizontal_line_metrics(px) {
        Some(vm) => vm.new_line_size * lines as f32,
        None => 0.0,
    }
}

/// Wrap all text at a fixed size, for a scrollable reading viewport. Unlike
/// [`fit_box`], this never drops lines or shrinks the type.
/// Wrap a text file while preserving its explicit line breaks.  `wrap_lines`
/// treats all whitespace alike, which is correct for labels but merges a TXT
/// guide's paragraphs into one long line.
pub fn wrap_paragraphs(text: &str, px: f32, max_w: f32) -> Vec<String> {
    let Some(font) = label_font() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            out.push(String::new());
            continue;
        }
        out.extend(wrap(font, line, px, tracking_for(px), max_w, true));
    }
    out
}

pub fn wrap_lines(text: &str, px: f32, max_w: f32) -> Vec<String> {
    let Some(font) = label_font() else {
        return Vec::new();
    };
    wrap(font, text, px, tracking_for(px), max_w, true)
}

pub fn tracking(px: f32) -> f32 {
    tracking_for(px)
}

pub fn line_height(px: f32) -> f32 {
    label_font()
        .and_then(|font| font.horizontal_line_metrics(px))
        .map_or(px * 1.3, |metrics| metrics.new_line_size)
}

pub fn line_width(font: &Font, line: &str, px: f32, tracking: f32) -> f32 {
    let mut w = 0.0;
    let mut n = 0;
    for ch in line.chars() {
        w += font.metrics(ch, px).advance_width;
        n += 1;
    }
    w + tracking * (n as f32 - 1.0).max(0.0)
}

fn tracking_for(px: f32) -> f32 {
    (px * 0.10).round()
}

fn wrap(
    font: &Font,
    text: &str,
    px: f32,
    tracking: f32,
    max_w: f32,
    break_words: bool,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let parts = if break_words {
            break_word(font, word, px, tracking, max_w)
        } else {
            vec![word.to_string()]
        };
        for part in parts {
            let joined = if line.is_empty() {
                part.clone()
            } else {
                format!("{line} {part}")
            };
            if line.is_empty() || line_width(font, &joined, px, tracking) <= max_w {
                line = joined;
            } else {
                lines.push(std::mem::take(&mut line));
                line = part;
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn break_word(font: &Font, word: &str, px: f32, tracking: f32, max_w: f32) -> Vec<String> {
    if line_width(font, word, px, tracking) <= max_w {
        return vec![word.to_string()];
    }
    let mut parts = Vec::new();
    let mut part = String::new();
    for ch in word.chars() {
        part.push(ch);
        if line_width(font, &part, px, tracking) > max_w && part.chars().count() > 1 {
            part.pop();
            parts.push(std::mem::take(&mut part));
            part.push(ch);
        }
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}

#[allow(clippy::too_many_arguments)]
fn stamp(dst: &mut [u8], dst_w: u32, dst_h: u32, x: i32, y: i32, cov: &[u8], gw: u32, gh: u32) {
    for gy in 0..gh {
        let dy = y + gy as i32;
        if dy < 0 || dy >= dst_h as i32 {
            continue;
        }
        for gx in 0..gw {
            let dx = x + gx as i32;
            if dx < 0 || dx >= dst_w as i32 {
                continue;
            }
            let i = (dy as u32 * dst_w + dx as u32) as usize;
            dst[i] = dst[i].max(cov[(gy * gw + gx) as usize]);
        }
    }
}

fn blend(px: &mut [u8], a: u32, colour: [u8; 3]) {
    let under = px[3] as u32 * (255 - a) / 255;
    let out = a + under;
    for c in 0..3 {
        px[c] = ((colour[c] as u32 * a + px[c] as u32 * under + out / 2) / out) as u8;
    }
    px[3] = out as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_glyph_is_rasterised_once() {
        let font = label_font().expect("label font");
        let first = rasterized(font, '开', 16.0);
        let again = rasterized(font, '开', 16.0);
        assert!(Arc::ptr_eq(&first, &again), "a repeated glyph must hit the cache");
        assert_eq!(first.1.len(), first.0.width * first.0.height);
        let bigger = rasterized(font, '开', 18.0);
        assert!(!Arc::ptr_eq(&first, &bigger), "a new size is a new bitmap");
    }
}
