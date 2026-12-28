//! Focus-glide shelf switching: animation state, shared layout math and GPU
//! layer assets.  The TV desktop itself is a static CPU render; during a
//! cartridge switch host_dock composites these pre-baked layers at 60 Hz so
//! H700 never has to redraw the full 1280x720 frame every animation tick.

use std::f32::consts::PI;
use std::time::Duration;

use super::canvas::{rounded_rect_sdf, Canvas};
use super::library::{clock_text, ViewMode};
use super::render::{self, RenderContext, HEIGHT, WIDTH};
use super::transition::Layer;
use super::HostSession;

pub const SWITCH_MS: u64 = 260;
pub const WRAP_MS: u64 = 160;

const PAD_X: f32 = 56.0;
const TEXT: [u8; 4] = [244, 247, 251, 255];
const MUTED: [u8; 4] = [166, 177, 192, 255];
const FAINT: [u8; 4] = [109, 121, 138, 255];
const CYAN: [u8; 4] = [53, 208, 224, 255];
const CYAN_SOFT: [u8; 4] = [156, 234, 242, 255];

pub const PAGER_PITCH: f32 = 14.0;
pub const TITLE_ORIGIN_X: f32 = 64.0;
pub const TITLE_ORIGIN_Y: f32 = 530.0;
/// Shadow/glow layers carry 28 px padding around a 304 px cover.
pub const CARD_FX_PAD: f32 = 28.0;
pub const CARD_FX_SIZE: f32 = 360.0;

#[derive(Debug, Clone)]
pub(crate) struct ShelfAnimState {
    pub from_pos: f32,
    pub to_pos: f32,
    pub from_sel: usize,
    pub to_sel: usize,
    pub started: std::time::Instant,
    pub duration: Duration,
    pub u: f32,
    pub dir: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct WrapAnimState {
    pub from_sel: usize,
    pub to_sel: usize,
    pub started: std::time::Instant,
    pub duration: Duration,
    pub u: f32,
    pub dir: f32,
}

#[derive(Debug, Clone)]
pub struct ShelfTileFrame {
    pub idx: usize,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub focus: f32,
    pub ring: f32,
    pub pulse: f32,
}

#[derive(Debug, Clone)]
pub struct ShelfInfoFrame {
    pub old_sel: usize,
    pub new_sel: usize,
    pub old_alpha: f32,
    pub old_dx: f32,
    pub new_alpha: f32,
    pub new_dx: f32,
}

#[derive(Debug, Clone)]
pub struct ShelfPagerFrame {
    pub start: usize,
    pub count: usize,
    pub origin_x: f32,
    pub y: f32,
    pub active_x: f32,
    pub active_w: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone)]
pub struct ShelfAnimFrame {
    pub tiles: Vec<ShelfTileFrame>,
    pub info: Option<ShelfInfoFrame>,
    pub pager: Option<ShelfPagerFrame>,
    pub shift_x: f32,
    pub alpha: f32,
}

pub struct ShelfTitleLayer {
    pub layer: Layer,
    pub origin_x: f32,
    pub origin_y: f32,
}

/// Common GPU layers shared by every cartridge switch.
pub struct ShelfCommonAssets {
    pub fade: Layer,
    pub shadow: Layer,
    pub glow: Layer,
    pub ring: Layer,
    pub dim: Layer,
    pub grad: Layer,
    pub pill: Layer,
}

fn layer_from_canvas(canvas: Canvas) -> Layer {
    Layer {
        width: canvas.width,
        height: canvas.height,
        pixel_width: canvas.pixel_width(),
        pixel_height: canvas.pixel_height(),
        rgba: canvas.into_rgba(),
    }
}

/// `cubic-bezier(0.22, 0.82, 0.26, 1)` — fast start, long soft landing.
pub fn ease_switch(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let x1: f32 = 0.22;
    let y1: f32 = 0.82;
    let x2: f32 = 0.26;
    let y2: f32 = 1.0;
    // Solve x(u) = t on the unit interval with bisection (few iterations,
    // deterministic and plenty accurate for 60 Hz frame progress).
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    let mut u = t;
    for _ in 0..18 {
        let x = 3.0 * (1.0 - u) * (1.0 - u) * u * x1 + 3.0 * (1.0 - u) * u * u * x2 + u * u * u;
        if x < t {
            lo = u;
        } else {
            hi = u;
        }
        u = 0.5 * (lo + hi);
    }
    let v = 1.0 - u;
    3.0 * v * v * u * y1 + 3.0 * v * u * u * y2 + u * u * u
}

fn smooth01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Resting layout of any game `idx` when `sel` is selected.
pub fn rest_rect(sel: usize, idx: usize) -> (f32, f32, f32) {
    if idx == sel {
        (64.0, 199.0, 304.0)
    } else if idx < sel {
        let k = (sel - idx) as f32;
        let x = 64.0 - 26.0 - 204.0 - (k - 1.0) * 230.0;
        (x, 249.0, 204.0)
    } else {
        let k = (idx - sel) as f32;
        let x = 64.0 + 304.0 + 26.0 + (k - 1.0) * 230.0;
        (x, 249.0, 204.0)
    }
}

/// Fixed-slot pager window (6 slots max) and its right-aligned origin.
pub fn pager_layout(total: usize, selected: usize) -> (usize, usize) {
    let visible = 6usize;
    if total == 0 {
        return (0, 0);
    }
    if total <= visible {
        (0, total)
    } else {
        let idx = selected.min(total - 1);
        let start = idx.saturating_sub(2).min(total - visible);
        (start, visible)
    }
}

/// Screen x of the left edge of the first 7 px dot slot.
pub fn pager_origin_x(count: usize) -> f32 {
    if count == 0 {
        return WIDTH as f32 - PAD_X;
    }
    let last_center = WIDTH as f32 - PAD_X - 3.5;
    let first_center = last_center - (count.saturating_sub(1)) as f32 * PAGER_PITCH;
    first_center - 3.5
}

/// Center x of a slot within the fixed pager window.
pub fn pager_slot_center(count: usize, slot: usize) -> f32 {
    pager_origin_x(count) + 3.5 + slot as f32 * PAGER_PITCH
}

pub fn pager_y() -> f32 {
    592.0
}

fn build_pager_frame(
    total: usize,
    from_sel: usize,
    to_sel: usize,
    u: f32,
    alpha: f32,
) -> Option<ShelfPagerFrame> {
    let (start, count) = pager_layout(total, to_sel);
    if count == 0 {
        return None;
    }
    let origin_x = pager_origin_x(count);
    let target_slot = to_sel.saturating_sub(start).min(count - 1);
    let target_center = pager_slot_center(count, target_slot);
    let old_in_window = from_sel >= start && from_sel < start + count;
    let old_center = if old_in_window {
        pager_slot_center(count, from_sel - start)
    } else {
        target_center
    };
    let tp = (u / 0.82).clamp(0.0, 1.0);
    let te = smooth01(tp);
    let active_x = if from_sel == to_sel {
        target_center
    } else {
        lerp(old_center, target_center, te)
    };
    let stretch = if from_sel == to_sel {
        0.0
    } else {
        (tp * PI).sin().max(0.0) * 5.0
    };
    Some(ShelfPagerFrame {
        start,
        count,
        origin_x,
        y: pager_y(),
        active_x,
        active_w: 30.0 + stretch,
        alpha,
    })
}

fn switch_tiles(total: usize, pos: f32, from_sel: usize, to_sel: usize, u: f32) -> Vec<ShelfTileFrame> {
    if total == 0 {
        return Vec::new();
    }
    let max = (total - 1) as f32;
    let pos = pos.clamp(0.0, max);
    let a = pos.floor() as usize;
    let b = (a + 1).min(total - 1);
    let p = if a == b { 0.0 } else { pos - a as f32 };
    let mut tiles = Vec::new();
    let lo = a.saturating_sub(2);
    let hi = (b + 7).min(total - 1);
    for idx in lo..=hi {
        let (ax, ay, asz) = rest_rect(a, idx);
        let (x, y, size) = if a == b {
            (ax, ay, asz)
        } else {
            let (bx, by, bsz) = rest_rect(b, idx);
            (lerp(ax, bx, p), lerp(ay, by, p), lerp(asz, bsz, p))
        };
        if x > WIDTH as f32 + 20.0 || x + size < -20.0 {
            continue;
        }
        let focus = if idx == a {
            1.0 - p
        } else if idx == b {
            p
        } else {
            0.0
        };
        // Old ring fades out in 0–34%, new ring fades in over 46–100%.
        let ring = if idx == from_sel && idx != to_sel {
            1.0 - smooth01((u / 0.34).clamp(0.0, 1.0))
        } else if idx == to_sel {
            smooth01(((u - 0.46) / 0.54).clamp(0.0, 1.0))
        } else {
            0.0
        };
        // Landing glow pulse in 55–100%.
        let pulse = if idx == to_sel {
            let t = ((u - 0.55) / 0.45).clamp(0.0, 1.0);
            (t * PI).sin().max(0.0)
        } else {
            0.0
        };
        tiles.push(ShelfTileFrame {
            idx,
            x,
            y,
            size,
            focus,
            ring,
            pulse,
        });
    }
    // Neighbours first, selected / larger cards last so their shadow/ring sits on top.
    tiles.sort_by(|a, b| a.size.partial_cmp(&b.size).unwrap_or(std::cmp::Ordering::Equal));
    tiles
}

fn settled_tiles(total: usize, selected: usize) -> Vec<ShelfTileFrame> {
    if total == 0 {
        return Vec::new();
    }
    let selected = selected.min(total - 1);
    let lo = selected.saturating_sub(2);
    let hi = (selected + 7).min(total - 1);
    let mut tiles = Vec::new();
    for idx in lo..=hi {
        let (x, y, size) = rest_rect(selected, idx);
        if x > WIDTH as f32 + 20.0 || x + size < -20.0 {
            continue;
        }
        tiles.push(ShelfTileFrame {
            idx,
            x,
            y,
            size,
            focus: if idx == selected { 1.0 } else { 0.0 },
            ring: if idx == selected { 1.0 } else { 0.0 },
            pulse: 0.0,
        });
    }
    tiles.sort_by(|a, b| a.size.partial_cmp(&b.size).unwrap_or(std::cmp::Ordering::Equal));
    tiles
}

/// Compute the visual frame for the current shelf tween, if any.
pub fn frame_for_session(session: &HostSession) -> Option<ShelfAnimFrame> {
    let total = session.library.games().len();
    if total == 0 {
        return None;
    }
    if let Some(wrap) = session.shelf_wrap.as_ref() {
        let u = wrap.u.clamp(0.0, 1.0);
        let selected = wrap.to_sel.min(total - 1);
        let alpha = smooth01(u);
        let shift_x = wrap.dir * 24.0 * (1.0 - smooth01(u));
        let mut pager = build_pager_frame(total, wrap.from_sel, selected, 1.0, alpha)?;
        pager.active_w = 30.0;
        return Some(ShelfAnimFrame {
            tiles: settled_tiles(total, selected),
            info: Some(ShelfInfoFrame {
                old_sel: wrap.from_sel.min(total - 1),
                new_sel: selected,
                old_alpha: 0.0,
                old_dx: 0.0,
                new_alpha: 1.0,
                new_dx: 0.0,
            }),
            pager: Some(pager),
            shift_x,
            alpha,
        });
    }
    let anim = session.shelf_anim.as_ref()?;
    let u = anim.u.clamp(0.0, 1.0);
    let tiles = switch_tiles(total, session.shelf_pos, anim.from_sel, anim.to_sel, u);
    // Title / platform pill: old slides out 0–22%, new slides in 18–56%.
    let old_t = smooth01((u / 0.22).clamp(0.0, 1.0));
    let new_t = smooth01(((u - 0.18) / 0.38).clamp(0.0, 1.0));
    let dir = anim.dir;
    let info = ShelfInfoFrame {
        old_sel: anim.from_sel.min(total - 1),
        new_sel: anim.to_sel.min(total - 1),
        old_alpha: 1.0 - old_t,
        old_dx: dir * 14.0 * old_t,
        new_alpha: new_t,
        new_dx: -dir * 14.0 * (1.0 - new_t),
    };
    let pager = build_pager_frame(total, anim.from_sel, anim.to_sel, u, 1.0);
    Some(ShelfAnimFrame {
        tiles,
        info: Some(info),
        pager,
        shift_x: 0.0,
        alpha: 1.0,
    })
}

// ---------------------------------------------------------------------------
// Layer assets for the GPU compositor
// ---------------------------------------------------------------------------

pub fn build_common_assets(scale: f32) -> ShelfCommonAssets {
    // Right-edge shelf fade (#12161d) matching render::draw_shelf.
    let fade_w = 150u32;
    let fade_h = 362u32;
    let fade_pw = (fade_w as f32 * scale).round().max(1.0) as u32;
    let fade_ph = (fade_h as f32 * scale).round().max(1.0) as u32;
    let mut fade = vec![0u8; (fade_pw * fade_ph * 4) as usize];
    for px in 0..fade_pw {
        let t = px as f32 / (fade_pw - 1).max(1) as f32;
        let a = if t < 0.62 {
            (t / 0.62) * 0.86
        } else {
            0.86 + ((t - 0.62) / 0.38) * 0.14
        };
        let alpha = (a * 255.0).round() as u8;
        for py in 0..fade_ph {
            let i = ((py * fade_pw + px) * 4) as usize;
            fade[i] = 18;
            fade[i + 1] = 22;
            fade[i + 2] = 29;
            fade[i + 3] = alpha;
        }
    }

    // Selected card shadow (28 px pad around a 304 px cover so the bottom
    // falloff at y+330 is not clipped).
    let mut shadow_c = Canvas::new_layer_scaled(360, 360, scale);
    shadow_c.fill_rounded_rect(25.0, 36.0, 310.0, 314.0, 27.0, [0, 0, 0, 70]);
    shadow_c.fill_rounded_rect(28.0, 46.0, 304.0, 312.0, 24.0, [0, 0, 0, 100]);

    // Cyan glow at max pulse alpha (host_dock scales it between 26 and 44).
    let mut glow_c = Canvas::new_layer_scaled(360, 360, scale);
    glow_c.fill_rounded_rect(21.0, 21.0, 318.0, 318.0, 31.0, [53, 208, 224, 44]);

    // White selected focus ring (310x310 = 304 cover + 3 px outside each side).
    let mut ring_c = Canvas::new_layer_scaled(310, 310, scale);
    ring_c.stroke_rounded_rect(0.0, 0.0, 310.0, 310.0, 27.0, 3.0, [246, 249, 252, 240]);

    // Neighbour dim + 1 px border, faded with (1 - focus).
    let mut dim_c = Canvas::new_layer_scaled(304, 304, scale);
    dim_c.fill_rounded_rect(0.0, 0.0, 304.0, 304.0, 24.0, [18, 22, 29, 18]);
    dim_c.stroke_rounded_rect(0.0, 0.0, 304.0, 304.0, 24.0, 1.0, [255, 255, 255, 36]);

    // Bottom gradient overlay baked once (selected 58 vs neighbour 42).
    let mut grad_c = Canvas::new_layer_scaled(304, 304, scale);
    grad_c.overlay_gradient_rounded(
        0.0,
        0.0,
        304.0,
        304.0,
        24.0,
        [7, 10, 16, 0],
        [7, 10, 16, 48],
    );

    let mut pill_c = Canvas::new_layer_scaled(30, 7, scale);
    pill_c.fill_rounded_rect(0.0, 0.0, 30.0, 7.0, 3.5, CYAN);

    ShelfCommonAssets {
        fade: Layer {
            width: fade_w,
            height: fade_h,
            pixel_width: fade_pw,
            pixel_height: fade_ph,
            rgba: fade,
        },
        shadow: layer_from_canvas(shadow_c),
        glow: layer_from_canvas(glow_c),
        ring: layer_from_canvas(ring_c),
        dim: layer_from_canvas(dim_c),
        grad: layer_from_canvas(grad_c),
        pill: layer_from_canvas(pill_c),
    }
}

pub fn build_pager_dots_layer(count: usize, scale: f32) -> Layer {
    let count = count.max(1) as u32;
    let w = (PAGER_PITCH as u32) * count - 7;
    let mut c = Canvas::new_layer_scaled(w.max(7), 7, scale);
    for j in 0..count {
        c.fill_circle(3.5 + j as f32 * PAGER_PITCH, 3.5, 3.5, [255, 255, 255, 56]);
    }
    layer_from_canvas(c)
}

/// Square cover texture with rounded corners baked at source resolution.
pub fn build_cover_layer(session: &mut HostSession, idx: usize) -> Option<Layer> {
    let (path, title, platform) = {
        let game = session.library.games().get(idx)?;
        (game.cover.clone(), game.title.clone(), game.platform)
    };
    let decoded = {
        let img = render::load_cover(&mut session.cover_cache, path.as_deref()).map(|img| {
            (img.width, img.height, img.rgba.clone())
        });
        img
    };
    if let Some((w, h, rgba)) = decoded {
        if w > 0 && h > 0 && rgba.len() >= (w * h * 4) as usize {
            return Some(build_masked_cover(&rgba, w, h));
        }
    }
    // Placeholder cover (same two-character initial card as the desktop).
    let mut c = Canvas::new_layer_scaled(304, 304, session.scale());
    render::draw_placeholder(
        &mut c,
        &mut session.text,
        &title,
        platform,
        0.0,
        0.0,
        304.0,
        24.0,
        false,
    );
    Some(layer_from_canvas(c))
}

fn build_masked_cover(rgba: &[u8], w: u32, h: u32) -> Layer {
    let side = w.min(h);
    let x0 = (w - side) / 2;
    let y0 = (h - side) / 2;
    let side_us = side as usize;
    let mut out = vec![0u8; side_us * side_us * 4];
    for y in 0..side_us {
        let src_start = (((y0 as usize + y) * w as usize) + x0 as usize) * 4;
        let dst_start = y * side_us * 4;
        out[dst_start..dst_start + side_us * 4]
            .copy_from_slice(&rgba[src_start..src_start + side_us * 4]);
    }
    // Radius ratio matches the 24 px radius at 304 px selected size.
    let r = side as f32 * (24.0 / 304.0);
    let cr = r.ceil() as usize + 1;
    let side_f = side as f32;
    for corner_y in 0..cr.min(side_us) {
        for corner_x in 0..cr.min(side_us) {
            for (cx, cy) in [
                (corner_x, corner_y),
                (side_us - 1 - corner_x, corner_y),
                (corner_x, side_us - 1 - corner_y),
                (side_us - 1 - corner_x, side_us - 1 - corner_y),
            ] {
                let px = cx as f32 + 0.5;
                let py = cy as f32 + 0.5;
                let sdf = rounded_rect_sdf(px, py, 0.0, 0.0, side_f, side_f, r);
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                let i = (cy * side_us + cx) * 4;
                if cov <= 0.0 {
                    out[i + 3] = 0;
                } else if cov < 1.0 {
                    out[i + 3] = (f32::from(out[i + 3]) * cov).round() as u8;
                }
            }
        }
    }
    Layer {
        width: side,
        height: side,
        pixel_width: side,
        pixel_height: side,
        rgba: out,
    }
}

/// Title / badge / meta layer positioned at screen (64, 530) on the 1280x720 canvas.
pub fn build_title_layer(session: &mut HostSession, idx: usize, now_secs: u64) -> Option<ShelfTitleLayer> {
    let game = session.library.games().get(idx)?.clone();
    let core_name = session.library.current_core(&game.stem).name;
    let utc_offset_min = session.library.utc_offset_min;
    let scale = session.scale();
    let text = &mut session.text;
    let mut c = Canvas::new_layer_scaled(1024, 84, scale);

    let title = text.fit(&game.title, 35.0, 900.0);
    let title_w = text.measure(&title, 35.0);
    text.draw(&mut c, &title, 0.0, 6.0, 35.0, TEXT, true);

    let badge = game.badge();
    let badge_w = text.measure(badge, 12.0);
    let tag_x = title_w + 12.0;
    let tag_y = 16.0;
    let tag_w = badge_w + 18.0;
    c.fill_rounded_rect(tag_x, tag_y, tag_w, 24.0, 7.0, [53, 208, 224, 28]);
    c.stroke_rounded_rect(tag_x, tag_y, tag_w, 24.0, 7.0, 1.0, [53, 208, 224, 61]);
    text.draw_centered(
        &mut c,
        badge,
        tag_x + tag_w / 2.0,
        tag_y + 12.0,
        12.0,
        CYAN_SOFT,
        true,
    );

    let meta = format!(
        "{}  ·  核心 {}",
        game.meta_line(now_secs, utc_offset_min),
        core_name
    );
    let mut mx = 0.0f32;
    let my = 54.0f32;
    for (i, part) in meta.split("  ·  ").enumerate() {
        if i > 0 {
            let sep_w = text.measure("·", 14.0);
            text.draw(&mut c, "·", mx + 2.0, my - 14.0 * 0.82, 14.0, FAINT, false);
            mx += sep_w + 14.0;
        }
        text.draw(&mut c, part, mx, my - 14.0 * 0.82, 14.0, MUTED, false);
        mx += text.measure(part, 14.0);
    }

    Some(ShelfTitleLayer {
        layer: layer_from_canvas(c),
        origin_x: TITLE_ORIGIN_X,
        origin_y: TITLE_ORIGIN_Y,
    })
}

pub fn render_shelf_base(session: &mut HostSession, ctx: &RenderContext<'_>) -> Vec<u8> {
    let scale = session.scale();
    let mut canvas = Canvas::from_rgba_scaled(WIDTH, HEIGHT, scale, session.background.clone());
    let target_label = render::target_label(ctx.target);
    let clock = clock_text(ctx.now_secs, session.library.utc_offset_min);
    let render_height = session.resolution().fb_size().1;
    render::draw_topbar(
        &mut canvas,
        &mut session.text,
        &target_label,
        &clock,
        render_height,
        ctx,
    );
    render::draw_page_head(
        &mut canvas,
        &mut session.text,
        ViewMode::Shelf,
        &session.library,
    );
    render::draw_bottombar(&mut canvas, &mut session.text, session.library.is_empty());
    canvas.into_rgba()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_endpoints_and_monotonic() {
        assert!((ease_switch(0.0) - 0.0).abs() < 1e-5);
        assert!((ease_switch(1.0) - 1.0).abs() < 1e-5);
        let mut prev = 0.0;
        for i in 1..=20 {
            let v = ease_switch(i as f32 / 20.0);
            assert!(v >= prev - 1e-4, "curve should be monotonic");
            prev = v;
        }
        assert!(ease_switch(0.25) > 0.25, "fast start");
    }

    #[test]
    fn rest_layout_and_pager_fixed_slots() {
        assert_eq!(rest_rect(2, 2), (64.0, 199.0, 304.0));
        assert_eq!(rest_rect(2, 1), (-166.0, 249.0, 204.0));
        assert_eq!(rest_rect(2, 3), (394.0, 249.0, 204.0));
        let (start, count) = pager_layout(6, 2);
        assert_eq!((start, count), (0, 6));
        let x0 = pager_slot_center(6, 0);
        let x1 = pager_slot_center(6, 1);
        assert!((x1 - x0 - PAGER_PITCH).abs() < 1e-4);
        let (start, count) = pager_layout(20, 19);
        assert_eq!((start, count), (14, 6));
    }
}