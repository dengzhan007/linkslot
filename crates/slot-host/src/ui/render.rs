//! Native 1280x720 renderer for the Switch-style host home screen
//! (platform tabs for GBA / FC / 街机 / NEO).
//! The layout, colours and type sizes follow `mydoc/linkdock-home.html` and
//! `mydoc/linkdock-home-design.md`.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use crate::image::{decode_any, DecodedImage};

use super::canvas::Canvas;
use super::library::{
    clock_text, core_info, HostCoreInfo, HostLibrary, HostPlatform, ViewMode, HOST_CORES,
};
use super::text::TextRenderer;
use super::{
    HostResolution, HostSession, OptionsPage, SearchFocus, SearchState, GRID_COLUMNS,
    GRID_PAGE_SIZE, SEARCH_KEYS, SEARCH_KEY_COLS, SEARCH_KEY_ROWS,
};

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;

const PAD_X: f32 = 56.0;
const TEXT: [u8; 4] = [244, 247, 251, 255];
const MUTED: [u8; 4] = [166, 177, 192, 255];
const FAINT: [u8; 4] = [109, 121, 138, 255];
const CYAN: [u8; 4] = [53, 208, 224, 255];
const CYAN_SOFT: [u8; 4] = [156, 234, 242, 255];
const CORAL: [u8; 4] = [255, 95, 109, 255];
const WARM: [u8; 4] = [255, 207, 134, 255];

#[derive(Debug, Clone, Copy)]
pub struct RenderContext<'a> {
    pub now_secs: u64,
    pub target: &'a str,
    pub external_power: bool,
    pub output_height: u32,
    pub input_connected: bool,
}

/// Render a frame into an RGBA buffer; part of the public host-UI API.
pub fn render_rgba(session: &mut HostSession, ctx: &RenderContext<'_>) -> Vec<u8> {
    render_frame(session, ctx)
}

pub(crate) fn render_frame(session: &mut HostSession, ctx: &RenderContext<'_>) -> Vec<u8> {
    let mut canvas = render_base_canvas(session, ctx);
    let HostSession {
        library,
        selected,
        dialog,
        launch_dialog,
        launch_clean,
        menu_open,
        menu_cursor,
        text,
        resolution,
        native_1080p_supported,
        ..
    } = session;
    if *launch_dialog {
        let title = library
            .games()
            .get(*selected)
            .map(|game| game.title.as_str())
            .unwrap_or("游戏");
        draw_launch_dialog(&mut canvas, text, title, *launch_clean);
    }
    if *menu_open {
        draw_host_menu(&mut canvas, text, *menu_cursor, *resolution, *native_1080p_supported);
    }
    if *dialog {
        draw_exit_dialog(&mut canvas, text);
    }
    canvas.into_rgba()
}

/// Render the desktop without transient overlays (M menu / dialogs). Used by
/// the host compositor to cache the static desktop under the GPU menu layer so
/// navigating the M menu does not redraw the whole shelf/text scene each step.
pub(crate) fn render_base_rgba(session: &mut HostSession, ctx: &RenderContext<'_>) -> Vec<u8> {
    render_base_canvas(session, ctx).into_rgba()
}

fn render_base_canvas(session: &mut HostSession, ctx: &RenderContext<'_>) -> Canvas {
    let scale = session.scale();
    let HostSession {
        library,
        selected,
        background,
        text,
        cover_cache,
        options_page,
        search,
        view,
        resolution,
        ..
    } = session;
    let mut canvas = Canvas::from_rgba_scaled(WIDTH, HEIGHT, scale, background.clone());
    let target_label = target_label(ctx.target);
    let clock = clock_text(ctx.now_secs, library.utc_offset_min);

    draw_topbar(&mut canvas, text, &target_label, &clock, resolution.fb_size().1, ctx);
    if let Some(page) = search.as_ref() {
        draw_search_page(&mut canvas, text, library, page, cover_cache);
        draw_search_bottombar(
            &mut canvas,
            text,
            page.results.len(),
            page.focus == SearchFocus::Keyboard,
        );
    } else if let Some(page) = options_page.as_ref() {
        draw_options_page(&mut canvas, text, page);
        draw_options_bottombar(&mut canvas, text);
    } else {
        draw_page_head(&mut canvas, text, *view, library);

        if library.is_empty() {
            draw_empty_state(&mut canvas, text, library);
        } else if *view == ViewMode::Grid {
            draw_grid(&mut canvas, text, library, *selected, cover_cache);
            draw_grid_footer(&mut canvas, text, library, *selected);
        } else {
            draw_shelf(&mut canvas, text, library, *selected, cover_cache);
            draw_selected_info(&mut canvas, text, library, *selected, ctx.now_secs);
        }

        draw_bottombar(&mut canvas, text, library.is_empty());
    }
    canvas
}

/// A cropped transparent RGBA layer holding only the M menu panel (shadows,
/// panel, rows, footer), in logical 1280x720 coordinates. The host compositor
/// draws a full-screen dim quad underneath it in GL, then overlays this texture
/// on top of a cached desktop base.
pub struct MenuLayer {
    pub rgba: Vec<u8>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

const MENU_CROP_X: f32 = 328.0;
const MENU_CROP_Y: f32 = 98.0;
const MENU_CROP_W: f32 = 624.0;
const MENU_CROP_H: f32 = 566.0;

pub(crate) fn render_menu_layer(session: &mut HostSession) -> Option<MenuLayer> {
    if !session.menu_open {
        return None;
    }
    let scale = session.scale();
    let HostSession {
        menu_cursor,
        resolution,
        native_1080p_supported,
        text,
        ..
    } = session;
    let mut layer = Canvas::new_layer_scaled(WIDTH, HEIGHT, scale);
    draw_host_menu_inner(
        &mut layer,
        text,
        *menu_cursor,
        *resolution,
        *native_1080p_supported,
        false,
    );
    let (full_pixel_w, full_pixel_h) = layer.pixel_size();
    let sx = (MENU_CROP_X * scale).round() as u32;
    let sy = (MENU_CROP_Y * scale).round() as u32;
    let pixel_w = (MENU_CROP_W * scale).round() as u32;
    let pixel_h = (MENU_CROP_H * scale).round() as u32;
    let mut rgba = Vec::with_capacity((pixel_w * pixel_h * 4) as usize);
    let row_bytes = (pixel_w * 4) as usize;
    for row in 0..pixel_h {
        let y = sy + row;
        if y >= full_pixel_h {
            rgba.resize(rgba.len() + row_bytes, 0);
            continue;
        }
        let start = ((y * full_pixel_w + sx) * 4) as usize;
        let end = start + row_bytes;
        if end <= layer.rgba.len() {
            rgba.extend_from_slice(&layer.rgba[start..end]);
        } else {
            rgba.resize(rgba.len() + row_bytes, 0);
        }
    }
    Some(MenuLayer {
        rgba,
        x: MENU_CROP_X,
        y: MENU_CROP_Y,
        w: MENU_CROP_W,
        h: MENU_CROP_H,
        pixel_w,
        pixel_h,
    })
}

pub fn build_background() -> Vec<u8> {
    let mut rgba = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
    for y in 0..HEIGHT {
        let fy = y as f32;
        for x in 0..WIDTH {
            let fx = x as f32;
            // Base 160deg-ish gradient: #1b212b -> #161b23 -> #12161d.
            let t = ((fx * 0.32 + fy * 0.68) / (WIDTH as f32 * 0.32 + HEIGHT as f32 * 0.68))
                .clamp(0.0, 1.0);
            let (mut r, mut g, mut b) = if t < 0.42 {
                let u = t / 0.42;
                (
                    lerp_f(27.0, 22.0, u),
                    lerp_f(33.0, 27.0, u),
                    lerp_f(43.0, 35.0, u),
                )
            } else {
                let u = (t - 0.42) / 0.58;
                (
                    lerp_f(22.0, 18.0, u),
                    lerp_f(27.0, 22.0, u),
                    lerp_f(35.0, 29.0, u),
                )
            };

            // Soft radial glow behind the shelf.
            let dx = (fx - 590.0) / 430.0;
            let dy = (fy - 245.0) / 220.0;
            let d = (dx * dx + dy * dy).sqrt();
            if d < 1.0 {
                let a = 0.46 * (1.0 - d).powi(2);
                r = lerp_f(r, 54.0, a);
                g = lerp_f(g, 66.0, a);
                b = lerp_f(b, 88.0, a);
            }

            // Ambient cyan (left / bottom) and coral (right / top).
            let acx = (fx + 40.0) / 290.0;
            let acy = (fy - 450.0) / 290.0;
            let ad = (acx * acx + acy * acy).sqrt();
            if ad < 1.0 {
                let a = 0.13 * (1.0 - ad).powi(2);
                r = lerp_f(r, 53.0, a);
                g = lerp_f(g, 208.0, a);
                b = lerp_f(b, 224.0, a);
            }
            let bcx = (fx - 1310.0) / 310.0;
            let bcy = (fy - 250.0) / 300.0;
            let bd = (bcx * bcx + bcy * bcy).sqrt();
            if bd < 1.0 {
                let a = 0.11 * (1.0 - bd).powi(2);
                r = lerp_f(r, 255.0, a);
                g = lerp_f(g, 95.0, a);
                b = lerp_f(b, 109.0, a);
            }

            // Faint 32 px grid fading toward the bottom.
            let on_grid = x % 32 == 0 || y % 32 == 0;
            if on_grid {
                let fade = 1.0 - (fy / HEIGHT as f32) * 0.55;
                let a = 0.028 * fade;
                r = lerp_f(r, 255.0, a);
                g = lerp_f(g, 255.0, a);
                b = lerp_f(b, 255.0, a);
            }

            let idx = ((y * WIDTH + x) * 4) as usize;
            rgba[idx] = r.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = 255;
        }
    }

    // 3 px top accent: cyan at the left, transparent in the middle, coral right.
    let mut accent = Canvas::from_rgba(WIDTH, HEIGHT, rgba);
    for x in 0..WIDTH {
        let t = x as f32 / (WIDTH - 1) as f32;
        if t < 0.42 {
            let a = (1.0 - t / 0.42).powf(1.3);
            for y in 0..3 {
                accent.blend_pixel(x as i32, y, 53, 208, 224, (235.0 * a) as u8);
            }
        } else if t > 0.58 {
            let a = ((t - 0.58) / 0.42).powf(1.3);
            for y in 0..3 {
                accent.blend_pixel(x as i32, y, 255, 95, 109, (235.0 * a) as u8);
            }
        }
    }
    accent.into_rgba()
}

/// Native-scaled variant of [`build_background`] used by the optional 1080p
/// output (`scale = 1.5`).  Uses the same logical 1280x720 coordinates so the
/// gradient, glow and 32 px grid line up exactly with the 720p version.
pub fn build_background_scaled(scale: f32) -> Vec<u8> {
    let pw = (WIDTH as f32 * scale).round() as u32;
    let ph = (HEIGHT as f32 * scale).round() as u32;
    let mut rgba = vec![0u8; (pw * ph * 4) as usize];
    let grid_step = (32.0 * scale).round().max(1.0) as u32;
    let grid_w = scale.round().max(1.0) as u32;
    for py in 0..ph {
        let fy = (py as f32 + 0.5) / scale - 0.5;
        for px in 0..pw {
            let fx = (px as f32 + 0.5) / scale - 0.5;
            let t = ((fx * 0.32 + fy * 0.68)
                / (WIDTH as f32 * 0.32 + HEIGHT as f32 * 0.68))
                .clamp(0.0, 1.0);
            let (mut r, mut g, mut b) = if t < 0.42 {
                let u = t / 0.42;
                (
                    lerp_f(27.0, 22.0, u),
                    lerp_f(33.0, 27.0, u),
                    lerp_f(43.0, 35.0, u),
                )
            } else {
                let u = (t - 0.42) / 0.58;
                (
                    lerp_f(22.0, 18.0, u),
                    lerp_f(27.0, 22.0, u),
                    lerp_f(35.0, 29.0, u),
                )
            };

            let dx = (fx - 590.0) / 430.0;
            let dy = (fy - 245.0) / 220.0;
            let d = (dx * dx + dy * dy).sqrt();
            if d < 1.0 {
                let a = 0.46 * (1.0 - d).powi(2);
                r = lerp_f(r, 54.0, a);
                g = lerp_f(g, 66.0, a);
                b = lerp_f(b, 88.0, a);
            }

            let acx = (fx + 40.0) / 290.0;
            let acy = (fy - 450.0) / 290.0;
            let ad = (acx * acx + acy * acy).sqrt();
            if ad < 1.0 {
                let a = 0.13 * (1.0 - ad).powi(2);
                r = lerp_f(r, 53.0, a);
                g = lerp_f(g, 208.0, a);
                b = lerp_f(b, 224.0, a);
            }
            let bcx = (fx - 1310.0) / 310.0;
            let bcy = (fy - 250.0) / 300.0;
            let bd = (bcx * bcx + bcy * bcy).sqrt();
            if bd < 1.0 {
                let a = 0.11 * (1.0 - bd).powi(2);
                r = lerp_f(r, 255.0, a);
                g = lerp_f(g, 95.0, a);
                b = lerp_f(b, 109.0, a);
            }

            let on_grid = px % grid_step < grid_w || py % grid_step < grid_w;
            if on_grid {
                let fade = 1.0 - (fy / HEIGHT as f32).clamp(0.0, 1.0) * 0.55;
                let a = 0.028 * fade;
                r = lerp_f(r, 255.0, a);
                g = lerp_f(g, 255.0, a);
                b = lerp_f(b, 255.0, a);
            }

            // 3 px logical top accent: cyan at the left, coral at the right.
            let accent_rows = (3.0 * scale).ceil() as u32;
            if py < accent_rows {
                let lx = (px as f32 + 0.5) / scale;
                let t = (lx / (WIDTH - 1) as f32).clamp(0.0, 1.0);
                let accent = if t < 0.42 {
                    Some(((1.0 - t / 0.42).powf(1.3), 53.0, 208.0, 224.0))
                } else if t > 0.58 {
                    Some((((t - 0.58) / 0.42).powf(1.3), 255.0, 95.0, 109.0))
                } else {
                    None
                };
                if let Some((a, ar, ag, ab)) = accent {
                    let a = (235.0 * a).clamp(0.0, 255.0);
                    r = lerp_f(r, ar, a / 255.0);
                    g = lerp_f(g, ag, a / 255.0);
                    b = lerp_f(b, ab, a / 255.0);
                }
            }

            let idx = ((py * pw + px) * 4) as usize;
            rgba[idx] = r.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = 255;
        }
    }
    rgba
}

fn lerp_f(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(super) fn target_label(target: &str) -> String {
    let upper = target.to_uppercase();
    if let Some(rest) = upper.strip_prefix("RG") {
        if rest.is_empty() {
            "RG".to_string()
        } else {
            format!("RG {rest}")
        }
    } else if upper.is_empty() {
        "H700".to_string()
    } else {
        upper
    }
}

pub(super) fn draw_topbar(
    c: &mut Canvas,
    text: &mut TextRenderer,
    target: &str,
    clock: &str,
    render_height: u32,
    ctx: &RenderContext<'_>,
) {
    // Hairline under the topbar.
    c.fill_gradient_h(
        48.0,
        71.0,
        (WIDTH as f32 / 2.0) - 48.0,
        1.0,
        [255, 255, 255, 0],
        [255, 255, 255, 26],
    );
    c.fill_gradient_h(
        WIDTH as f32 / 2.0,
        71.0,
        (WIDTH as f32 / 2.0) - 48.0,
        1.0,
        [255, 255, 255, 26],
        [255, 255, 255, 0],
    );

    // Logo tile.
    draw_logo(c, 48.0, 18.0);

    // Wordmark.
    let word_w = text.measure("linkSlot", 21.0);
    text.draw(c, "linkSlot", 94.0, 36.0 - 21.0 * 0.82, 21.0, TEXT, true);
    let mut x = 94.0 + word_w + 18.0;

    // Vertical divider.
    c.fill_rect(x, 25.0, 1.0, 22.0, [255, 255, 255, 36]);
    x += 20.0;

    // Mode pill: dot + 主机模式.
    let mode_w = text.measure("主机模式", 13.0);
    let pill_w = 12.0 + 7.0 + 8.0 + mode_w + 12.0;
    c.fill_rounded_rect(x, 21.0, pill_w, 30.0, 15.0, [53, 208, 224, 26]);
    c.stroke_rounded_rect(x, 21.0, pill_w, 30.0, 15.0, 1.0, [53, 208, 224, 77]);
    c.fill_circle(x + 15.5, 36.0, 3.5, CYAN);
    text.draw_left_centered(c, "主机模式", x + 27.0, 36.0, 13.0, CYAN_SOFT, true);
    x += pill_w + 10.0;

    // Target chip.
    let target_w = text.measure(target, 12.0);
    let chip_w = target_w + 20.0;
    c.fill_rounded_rect(x, 22.0, chip_w, 28.0, 8.0, [255, 255, 255, 14]);
    c.stroke_rounded_rect(x, 22.0, chip_w, 28.0, 8.0, 1.0, [255, 255, 255, 23]);
    text.draw_centered(
        c,
        target,
        x + chip_w / 2.0,
        36.0,
        12.0,
        [199, 209, 222, 255],
        true,
    );

    // Right side, laid out from the right edge.
    let mut right = WIDTH as f32 - 48.0;
    let clock_w = text.measure(clock, 23.0);
    let clock_x = right - clock_w;
    text.draw(c, clock, clock_x, 36.0 - 23.0 * 0.82, 23.0, TEXT, false);
    right = clock_x - 17.0;
    c.fill_rect(right, 25.0, 1.0, 22.0, [255, 255, 255, 36]);
    right -= 19.0;

    // External power status.
    let power_text = if ctx.external_power {
        "外接电源"
    } else {
        "电池供电"
    };
    let power_w = text.measure(power_text, 13.0);
    let power_x = right - (16.0 + 6.0 + power_w);
    icon_bolt(c, power_x, 28.0, CYAN_SOFT);
    text.draw_left_centered(
        c,
        power_text,
        power_x + 22.0,
        36.0,
        13.0,
        [197, 206, 219, 255],
        false,
    );
    right = power_x - 22.0;

    // HDMI status: show the host's actual render resolution (fb0 / UI
    // rasterization), not the TV timing height. On H700 the display timing
    // stays 1080p while the host renders 720P and the DE upscales it.
    let hdmi_text = format!("HDMI · {render_height}p");
    let hdmi_w = text.measure(&hdmi_text, 13.0);
    let hdmi_x = right - (16.0 + 6.0 + hdmi_w);
    icon_hdmi(c, hdmi_x, 28.0, WARM);
    text.draw_left_centered(
        c,
        &hdmi_text,
        hdmi_x + 22.0,
        36.0,
        13.0,
        [197, 206, 219, 255],
        false,
    );
    right = hdmi_x - 16.0;

    // Controller chip.
    let pad_x = right - 32.0;
    c.fill_rounded_rect(pad_x, 22.0, 32.0, 28.0, 8.0, [255, 255, 255, 13]);
    c.stroke_rounded_rect(pad_x, 22.0, 32.0, 28.0, 8.0, 1.0, [255, 255, 255, 20]);
    icon_pad(c, pad_x + 7.0, 28.0, [184, 195, 210, 255]);
    if ctx.input_connected {
        c.fill_circle(pad_x + 27.0, 26.0, 2.2, CYAN);
    }
}

pub(super) fn draw_page_head(
    c: &mut Canvas,
    text: &mut TextRenderer,
    view: ViewMode,
    library: &HostLibrary,
) {
    text.draw(c, "游戏库", PAD_X, 96.0, 30.0, TEXT, true);
    text.draw(
        c,
        "选择游戏，在电视上继续",
        PAD_X,
        141.0,
        13.0,
        MUTED,
        false,
    );

    let mut tabs_right = WIDTH as f32 - PAD_X;
    if !library.is_empty() {
        // View pill on the right (Y switches between shelf and compact grid).
        let label = view.label();
        let label_w = text.measure(label, 13.0);
        let inner_w = 14.0 + 8.0 + label_w + 8.0 + 10.0;
        let w = inner_w + 26.0;
        let x = WIDTH as f32 - PAD_X - w;
        let y = 98.0;
        let h = 34.0;
        let cy = y + h / 2.0;
        c.fill_rounded_rect(x, y, w, h, 17.0, [255, 255, 255, 14]);
        c.stroke_rounded_rect(x, y, w, h, 17.0, 1.0, [255, 255, 255, 23]);
        let icon_x = x + 13.0;
        let icon_y = cy - 6.0;
        icon_view(c, icon_x, icon_y, view, [142, 155, 171, 255]);
        text.draw_left_centered(
            c,
            label,
            icon_x + 22.0,
            cy,
            13.0,
            [202, 211, 223, 255],
            false,
        );
        let chev_x = icon_x + 14.0 + 8.0 + label_w + 8.0 + 5.0;
        c.draw_line(
            chev_x - 3.5,
            cy - 2.0,
            chev_x,
            cy + 1.5,
            1.6,
            [142, 155, 171, 255],
        );
        c.draw_line(
            chev_x,
            cy + 1.5,
            chev_x + 3.5,
            cy - 2.0,
            1.6,
            [142, 155, 171, 255],
        );
        tabs_right = x - 16.0;
    }
    draw_platform_tabs(c, text, library.platform(), tabs_right);
}

/// Platform switcher in the page head: GBA / FC / 街机 / NEO.
fn draw_platform_tabs(
    c: &mut Canvas,
    text: &mut TextRenderer,
    active: HostPlatform,
    right: f32,
) {
    let y = 98.0;
    let h = 34.0;
    let gap = 8.0;
    let pad_x = 15.0;
    let widths: Vec<f32> = HostPlatform::ALL
        .iter()
        .map(|platform| text.measure(platform.label(), 13.0) + pad_x * 2.0)
        .collect();
    let total_w: f32 =
        widths.iter().sum::<f32>() + gap * (HostPlatform::ALL.len().saturating_sub(1)) as f32;
    let mut x = right - total_w;
    let cy = y + h / 2.0;
    for (index, platform) in HostPlatform::ALL.iter().enumerate() {
        let w = widths[index];
        let selected = *platform == active;
        if selected {
            c.fill_rounded_rect(x, y, w, h, 17.0, [53, 208, 224, 30]);
            c.stroke_rounded_rect(x, y, w, h, 17.0, 1.5, [53, 208, 224, 150]);
            c.fill_circle(x + 11.0, cy, 2.5, CYAN);
            text.draw_centered(c, platform.label(), x + w / 2.0 + 4.0, cy, 13.0, CYAN_SOFT, true);
        } else {
            c.fill_rounded_rect(x, y, w, h, 17.0, [255, 255, 255, 12]);
            c.stroke_rounded_rect(x, y, w, h, 17.0, 1.0, [255, 255, 255, 23]);
            text.draw_centered(
                c,
                platform.label(),
                x + w / 2.0,
                cy,
                13.0,
                [190, 201, 216, 255],
                false,
            );
        }
        x += w + gap;
    }
}

fn draw_logo(c: &mut Canvas, x: f32, y: f32) {
    c.fill_rounded_rect(x, y, 36.0, 36.0, 10.0, [43, 51, 65, 255]);
    c.stroke_rounded_rect(x, y, 36.0, 36.0, 10.0, 1.0, [255, 255, 255, 41]);
    c.fill_rounded_rect(x + 6.0, y + 8.0, 5.0, 18.0, 2.5, CYAN);
    c.fill_rounded_rect(x + 25.0, y + 8.0, 5.0, 18.0, 2.5, CORAL);
    c.fill_rounded_rect(x + 13.5, y + 11.0, 7.0, 12.0, 2.0, TEXT);
}

fn icon_bolt(c: &mut Canvas, x: f32, y: f32, color: [u8; 4]) {
    let pts = [
        (9.0, 1.8),
        (3.9, 9.0),
        (7.4, 9.0),
        (7.0, 14.2),
        (12.1, 7.0),
        (8.6, 7.0),
    ];
    let pts: Vec<(f32, f32)> = pts.iter().map(|(px, py)| (x + px, y + py)).collect();
    c.fill_polygon(&pts, color);
}

fn icon_hdmi(c: &mut Canvas, x: f32, y: f32, color: [u8; 4]) {
    c.stroke_rounded_rect(x + 1.7, y + 2.6, 12.6, 8.6, 1.6, 1.5, color);
    c.draw_line(x + 8.0, y + 11.2, x + 8.0, y + 13.6, 1.5, color);
    c.draw_line(x + 5.6, y + 13.6, x + 10.4, y + 13.6, 1.5, color);
}

fn icon_pad(c: &mut Canvas, x: f32, y: f32, color: [u8; 4]) {
    c.stroke_rounded_rect(x, y + 1.0, 18.0, 14.0, 6.0, 1.5, color);
    c.fill_rounded_rect(x + 4.4, y + 7.7, 6.0, 1.6, 0.8, color);
    c.fill_rect(x + 6.6, y + 5.5, 1.6, 6.0, color);
    c.fill_circle(x + 12.0, y + 8.8, 1.0, color);
    c.fill_circle(x + 13.8, y + 10.6, 1.0, color);
}

fn icon_view(c: &mut Canvas, x: f32, y: f32, view: ViewMode, color: [u8; 4]) {
    match view {
        ViewMode::Shelf => {
            c.stroke_rounded_rect(x + 0.5, y + 1.0, 5.0, 11.0, 1.2, 1.2, color);
            c.fill_rounded_rect(x + 8.0, y + 0.5, 6.0, 12.0, 1.5, color);
            c.stroke_rounded_rect(x + 16.5, y + 1.0, 5.0, 11.0, 1.2, 1.2, color);
        }
        ViewMode::Grid => {
            for row in 0..2 {
                for col in 0..3 {
                    c.fill_rounded_rect(
                        x + col as f32 * 6.0,
                        y + row as f32 * 7.0,
                        4.0,
                        5.0,
                        1.2,
                        color,
                    );
                }
            }
        }
    }
}

fn draw_shelf(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    selected: usize,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
) {
    let total = library.games().len();
    let selected = selected.min(total.saturating_sub(1));
    let mut tiles: Vec<(usize, f32, f32, f32, bool)> = Vec::new();
    // Left slivers.
    let mut k = 1usize;
    loop {
        if k > selected {
            break;
        }
        let tx = 64.0 - 26.0 - 204.0 - (k as f32 - 1.0) * 230.0;
        if tx + 204.0 <= 0.0 {
            break;
        }
        tiles.push((selected - k, tx, 249.0, 204.0, false));
        k += 1;
    }
    // Right neighbours.
    let mut idx = selected + 1;
    let mut tx = 64.0 + 304.0 + 26.0;
    while idx < total && tx < WIDTH as f32 {
        tiles.push((idx, tx, 249.0, 204.0, false));
        idx += 1;
        tx += 230.0;
    }
    // Selected last so its shadow sits above neighbours.
    tiles.push((selected, 64.0, 199.0, 304.0, true));

    for (idx, x, y, size, is_selected) in tiles {
        let (path, title, platform) = {
            let game = &library.games()[idx];
            (game.cover.clone(), game.title.clone(), game.platform)
        };
        let radius = if is_selected { 24.0 } else { 18.0 };
        // Shadow / glow behind the card.
        if is_selected {
            c.fill_rounded_rect(
                x - 7.0,
                y - 7.0,
                size + 14.0,
                size + 14.0,
                radius + 7.0,
                [53, 208, 224, 26],
            );
            c.fill_rounded_rect(
                x - 3.0,
                y + 8.0,
                size + 6.0,
                size + 10.0,
                radius + 3.0,
                [0, 0, 0, 70],
            );
            c.fill_rounded_rect(x, y + 18.0, size, size + 8.0, radius, [0, 0, 0, 100]);
        } else {
            c.fill_rounded_rect(
                x - 2.0,
                y + 8.0,
                size + 4.0,
                size + 10.0,
                radius + 2.0,
                [0, 0, 0, 55],
            );
        }

        let image = load_cover(cover_cache, path.as_deref());
        if let Some(img) = image {
            c.draw_image_rounded(img, x, y, size, size, radius);
            c.overlay_gradient_rounded(
                x,
                y,
                size,
                size,
                radius,
                [7, 10, 16, 0],
                [7, 10, 16, if is_selected { 58 } else { 42 }],
            );
        } else {
            draw_placeholder(c, text, &title, platform, x, y, size, radius, is_selected);
        }

        if is_selected {
            c.stroke_rounded_rect(
                x - 3.0,
                y - 3.0,
                size + 6.0,
                size + 6.0,
                radius + 3.0,
                3.0,
                [246, 249, 252, 240],
            );
        } else {
            c.stroke_rounded_rect(x, y, size, size, radius, 1.0, [255, 255, 255, 36]);
            // A friendlier overall opacity for non-selected cards.
            c.fill_rounded_rect(
                x + 1.0,
                y + 1.0,
                size - 2.0,
                size - 2.0,
                radius - 1.0,
                [18, 22, 29, 18],
            );
        }
    }

    // Right-edge shelf fade (#12161d) so cards dissolve into the background.
    let s = c.scale();
    let fade_x = WIDTH as f32 - 150.0;
    let fade_cols = (150.0 * s).round() as i32;
    let fade_top = (170.0 * s).round() as i32;
    let fade_bottom = (532.0 * s).round() as i32;
    let fade_left = (fade_x * s).round() as i32;
    for x in 0..fade_cols {
        let t = x as f32 / (fade_cols - 1).max(1) as f32;
        let a = if t < 0.62 {
            (t / 0.62) * 0.86
        } else {
            0.86 + ((t - 0.62) / 0.38) * 0.14
        };
        let alpha = (a * 255.0).round() as u8;
        for y in fade_top..fade_bottom {
            c.blend_pixel(fade_left + x, y, 18, 22, 29, alpha);
        }
    }
}

pub(super) const GRID_TILE: f32 = 120.0;
pub(super) const GRID_GAP_X: f32 = 44.0;
pub(super) const GRID_ROW_PITCH: f32 = 142.0;
pub(super) const GRID_TOP: f32 = 180.0;
/// Padding around one grid tile so its selection glow, shadow and title label
/// fit inside a small transparent GPU layer.
const GRID_TILE_PAD_X: f32 = 12.0;
const GRID_TILE_PAD_Y: f32 = 12.0;
const GRID_TILE_LAYER_W: f32 = GRID_TILE + GRID_TILE_PAD_X * 2.0;
const GRID_TILE_LAYER_H: f32 = 164.0;
const GRID_FOOTER_Y: f32 = 612.0;
const GRID_FOOTER_LAYER_H: f32 = 42.0;

/// One grid tile (cover, selected glow/stroke, label) as a small transparent
/// layer positioned in logical 1280x720 coordinates.
pub struct GridTileLayer {
    pub rgba: Vec<u8>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

/// Selected-game footer text (title + core/page meta) as a transparent strip,
/// cached so moving the grid cursor only re-renders this strip and two tiles.
pub struct GridFooterLayer {
    pub rgba: Vec<u8>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

/// Host-style page-transition panel shown over the dimmed grid while the next
/// page's tile layers are prepared incrementally. The progress track is baked
/// into the layer; `bar_*` gives the logical rect the GPU fills on top.
pub struct GridTransitionLayer {
    pub rgba: Vec<u8>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pixel_w: u32,
    pub pixel_h: u32,
    pub bar_x: f32,
    pub bar_y: f32,
    pub bar_w: f32,
    pub bar_h: f32,
}

const GRID_XFER_X: f32 = 396.0;
const GRID_XFER_Y: f32 = 292.0;
const GRID_XFER_W: f32 = 488.0;
const GRID_XFER_H: f32 = 136.0;
const GRID_XFER_PANEL_X: f32 = 14.0;
const GRID_XFER_PANEL_Y: f32 = 8.0;
const GRID_XFER_PANEL_W: f32 = 460.0;
const GRID_XFER_PANEL_H: f32 = 108.0;
const GRID_XFER_BAR_INSET: f32 = 24.0;
const GRID_XFER_BAR_Y: f32 = 82.0;
const GRID_XFER_BAR_H: f32 = 6.0;

pub(super) fn grid_geometry() -> (f32, f32) {
    let width = GRID_COLUMNS as f32 * GRID_TILE + (GRID_COLUMNS as f32 - 1.0) * GRID_GAP_X;
    let start_x = ((WIDTH as f32 - width) / 2.0).max(PAD_X);
    (start_x, width)
}

pub(super) fn grid_tile_origin(idx: usize, selected: usize) -> (f32, f32) {
    let page_start = (selected / GRID_PAGE_SIZE) * GRID_PAGE_SIZE;
    let pos = idx.saturating_sub(page_start);
    let row = pos / GRID_COLUMNS;
    let col = pos % GRID_COLUMNS;
    let (start_x, _) = grid_geometry();
    (
        start_x + col as f32 * (GRID_TILE + GRID_GAP_X),
        GRID_TOP + row as f32 * GRID_ROW_PITCH,
    )
}

/// Second main-screen layout: a compact 6x3 cover grid (18 games per page).
/// The currently selected game keeps its identity when Y switches layouts; the
/// page follows the selection and the footer repeats its title, core and page.
fn draw_grid(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    selected: usize,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
) {
    let total = library.games().len();
    if total == 0 {
        return;
    }
    let selected = selected.min(total - 1);
    let page_start = (selected / GRID_PAGE_SIZE) * GRID_PAGE_SIZE;
    let page_end = (page_start + GRID_PAGE_SIZE).min(total);
    for idx in page_start..page_end {
        let (x, y) = grid_tile_origin(idx, selected);
        draw_grid_tile(
            c,
            text,
            library,
            idx,
            x,
            y,
            idx == selected,
            cover_cache,
            0.0,
            0.0,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_grid_tile(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    idx: usize,
    x: f32,
    y: f32,
    is_selected: bool,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
    ox: f32,
    oy: f32,
) {
    let x = x - ox;
    let y = y - oy;
    let game = &library.games()[idx];
    let radius = 18.0;

    if is_selected {
        c.fill_rounded_rect(
            x - 5.0,
            y - 5.0,
            GRID_TILE + 10.0,
            GRID_TILE + 10.0,
            radius + 5.0,
            [53, 208, 224, 30],
        );
        c.fill_rounded_rect(
            x - 2.0,
            y + 7.0,
            GRID_TILE + 4.0,
            GRID_TILE + 6.0,
            radius + 2.0,
            [0, 0, 0, 70],
        );
    } else {
        c.fill_rounded_rect(
            x - 1.0,
            y + 5.0,
            GRID_TILE + 2.0,
            GRID_TILE + 6.0,
            radius + 1.0,
            [0, 0, 0, 45],
        );
    }

    let title = game.title.clone();
    let image = load_cover(cover_cache, game.cover.as_deref());
    if let Some(img) = image {
        c.draw_image_rounded(img, x, y, GRID_TILE, GRID_TILE, radius);
        c.overlay_gradient_rounded(
            x,
            y,
            GRID_TILE,
            GRID_TILE,
            radius,
            [7, 10, 16, 0],
            [7, 10, 16, if is_selected { 46 } else { 72 }],
        );
    } else {
        c.fill_rounded_rect(x, y, GRID_TILE, GRID_TILE, radius, [36, 44, 58, 255]);
        c.overlay_gradient_rounded(
            x,
            y,
            GRID_TILE,
            GRID_TILE,
            radius,
            [52, 63, 82, 255],
            [28, 34, 46, 255],
        );
        let initial: String = title.chars().take(2).collect();
        text.draw_centered(
            c,
            &initial,
            x + GRID_TILE / 2.0,
            y + GRID_TILE / 2.0 - 4.0,
            if is_selected { 42.0 } else { 34.0 },
            [244, 247, 251, 90],
            true,
        );
        text.draw(
            c,
            game.platform.label(),
            x + 12.0,
            y + GRID_TILE - 26.0,
            11.0,
            [166, 177, 192, 170],
            true,
        );
    }

    if is_selected {
        c.stroke_rounded_rect(
            x - 2.5,
            y - 2.5,
            GRID_TILE + 5.0,
            GRID_TILE + 5.0,
            radius + 2.5,
            3.0,
            [246, 249, 252, 240],
        );
    } else {
        c.stroke_rounded_rect(x, y, GRID_TILE, GRID_TILE, radius, 1.0, [255, 255, 255, 32]);
        c.fill_rounded_rect(
            x + 1.0,
            y + 1.0,
            GRID_TILE - 2.0,
            GRID_TILE - 2.0,
            radius - 1.0,
            [18, 22, 29, 38],
        );
    }

    let label = text.fit(&title, 14.0, GRID_TILE + 8.0);
    text.draw_centered(
        c,
        &label,
        x + GRID_TILE / 2.0,
        y + GRID_TILE + 15.0,
        14.0,
        if is_selected { TEXT } else { MUTED },
        is_selected,
    );
}

fn draw_grid_footer(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    selected: usize,
) {
    let total = library.games().len();
    if total == 0 {
        return;
    }
    let (start_x, width) = grid_geometry();
    c.fill_rect(start_x, GRID_FOOTER_Y, width, 1.0, [255, 255, 255, 20]);
    draw_grid_footer_text(c, text, library, selected, 0.0, 0.0);
}

fn draw_grid_footer_text(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    selected: usize,
    ox: f32,
    oy: f32,
) {
    let total = library.games().len();
    if total == 0 {
        return;
    }
    let idx = selected.min(total - 1);
    let game = &library.games()[idx];
    let (start_x, width) = grid_geometry();
    let start_x = start_x - ox;
    let cy = 630.0 - oy;
    let title = text.fit(&game.title, 16.0, 500.0);
    text.draw_left_centered(c, &title, start_x, cy, 16.0, TEXT, true);
    let page = idx / GRID_PAGE_SIZE + 1;
    let pages = total.div_ceil(GRID_PAGE_SIZE);
    let meta = format!(
        "核心 {}  ·  第 {}/{} 页",
        library.current_core(&game.stem).name,
        page,
        pages
    );
    let meta_w = text.measure(&meta, 13.0);
    text.draw_left_centered(c, &meta, start_x + width - meta_w, cy, 13.0, MUTED, false);
}

pub(crate) fn render_grid_base_rgba(session: &mut HostSession, ctx: &RenderContext<'_>) -> Vec<u8> {
    let scale = session.scale();
    let HostSession {
        library,
        background,
        text,
        resolution,
        ..
    } = session;
    let mut canvas = Canvas::from_rgba_scaled(WIDTH, HEIGHT, scale, background.clone());
    let target_label = target_label(ctx.target);
    let clock = clock_text(ctx.now_secs, library.utc_offset_min);
    draw_topbar(&mut canvas, text, &target_label, &clock, resolution.fb_size().1, ctx);
    draw_page_head(&mut canvas, text, ViewMode::Grid, library);
    let (start_x, width) = grid_geometry();
    canvas.fill_rect(start_x, GRID_FOOTER_Y, width, 1.0, [255, 255, 255, 20]);
    draw_bottombar(&mut canvas, text, library.is_empty());
    canvas.into_rgba()
}

pub(crate) fn render_grid_tile_layer(
    session: &mut HostSession,
    idx: usize,
) -> Option<GridTileLayer> {
    if session.view != ViewMode::Grid
        || session.options_page.is_some()
        || session.search.is_some()
    {
        return None;
    }
    let total = session.library.games().len();
    if total == 0 || idx >= total {
        return None;
    }
    let selected = session.selected.min(total - 1);
    let page_start = (selected / GRID_PAGE_SIZE) * GRID_PAGE_SIZE;
    let page_end = (page_start + GRID_PAGE_SIZE).min(total);
    if idx < page_start || idx >= page_end {
        return None;
    }
    let (x, y) = grid_tile_origin(idx, selected);
    let ox = x - GRID_TILE_PAD_X;
    let oy = y - GRID_TILE_PAD_Y;
    let scale = session.scale();
    let HostSession {
        library,
        text,
        cover_cache,
        ..
    } = session;
    let mut layer = Canvas::new_layer_scaled(
        GRID_TILE_LAYER_W as u32,
        GRID_TILE_LAYER_H as u32,
        scale,
    );
    draw_grid_tile(
        &mut layer,
        text,
        library,
        idx,
        x,
        y,
        idx == selected,
        cover_cache,
        ox,
        oy,
    );
    let (pixel_w, pixel_h) = layer.pixel_size();
    let rgba = layer.into_rgba();
    Some(GridTileLayer {
        rgba,
        x: ox,
        y: oy,
        w: GRID_TILE_LAYER_W,
        h: GRID_TILE_LAYER_H,
        pixel_w,
        pixel_h,
    })
}

pub(crate) fn render_grid_footer_layer(session: &mut HostSession) -> Option<GridFooterLayer> {
    if session.view != ViewMode::Grid
        || session.options_page.is_some()
        || session.search.is_some()
    {
        return None;
    }
    if session.library.is_empty() {
        return None;
    }
    let (start_x, width) = grid_geometry();
    let scale = session.scale();
    let HostSession {
        library,
        selected,
        text,
        ..
    } = session;
    let mut layer = Canvas::new_layer_scaled(width as u32, GRID_FOOTER_LAYER_H as u32, scale);
    draw_grid_footer_text(
        &mut layer,
        text,
        library,
        *selected,
        start_x,
        GRID_FOOTER_Y,
    );
    let (pixel_w, pixel_h) = layer.pixel_size();
    let rgba = layer.into_rgba();
    Some(GridFooterLayer {
        rgba,
        x: start_x,
        y: GRID_FOOTER_Y,
        w: width,
        h: GRID_FOOTER_LAYER_H,
        pixel_w,
        pixel_h,
    })
}

/// Render the host-style "switching list" transition card for the compact
/// grid page change. `page` is 1-based; `pages` is the total page count.
pub(crate) fn render_grid_transition_layer(
    session: &mut HostSession,
    page: usize,
    pages: usize,
) -> Option<GridTransitionLayer> {
    if session.library.is_empty() {
        return None;
    }
    let scale = session.scale();
    let HostSession { text, .. } = session;
    let x = GRID_XFER_PANEL_X;
    let y = GRID_XFER_PANEL_Y;
    let w = GRID_XFER_PANEL_W;
    let h = GRID_XFER_PANEL_H;
    let mut layer = Canvas::new_layer_scaled(GRID_XFER_W as u32, GRID_XFER_H as u32, scale);
    // Soft drop shadow + cyan halo + dark glass panel.
    layer.fill_rounded_rect(x + 1.0, y + 10.0, w - 2.0, h, 26.0, [0, 0, 0, 120]);
    layer.fill_rounded_rect(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 29.0, [53, 208, 224, 20]);
    layer.fill_rounded_rect(x, y, w, h, 26.0, [20, 26, 36, 246]);
    layer.stroke_rounded_rect(x, y, w, h, 26.0, 1.6, [53, 208, 224, 126]);
    // Header accent + copy.
    layer.fill_rounded_rect(x + 24.0, y + 20.0, 4.0, 24.0, 2.0, CYAN);
    text.draw_left_centered(
        &mut layer,
        "正在切换列表",
        x + 38.0,
        y + 32.0,
        20.0,
        TEXT,
        true,
    );
    text.draw_left_centered(
        &mut layer,
        "正在准备封面",
        x + 38.0,
        y + 57.0,
        12.0,
        MUTED,
        false,
    );
    let page_label = format!("第 {} / {} 页", page.max(1), pages.max(1));
    let page_w = text.measure(&page_label, 15.0);
    let pill_w = page_w + 28.0;
    let pill_x = x + w - 24.0 - pill_w;
    layer.fill_rounded_rect(pill_x, y + 18.0, pill_w, 30.0, 15.0, [53, 208, 224, 22]);
    layer.stroke_rounded_rect(pill_x, y + 18.0, pill_w, 30.0, 15.0, 1.0, [53, 208, 224, 96]);
    text.draw_left_centered(
        &mut layer,
        &page_label,
        pill_x + 14.0,
        y + 33.0,
        15.0,
        CYAN_SOFT,
        true,
    );
    // Progress track (the GPU fills the inner part as tiles become ready).
    layer.fill_rounded_rect(
        x + GRID_XFER_BAR_INSET,
        y + GRID_XFER_BAR_Y,
        w - GRID_XFER_BAR_INSET * 2.0,
        GRID_XFER_BAR_H,
        GRID_XFER_BAR_H / 2.0,
        [255, 255, 255, 28],
    );
    let (pixel_w, pixel_h) = layer.pixel_size();
    let rgba = layer.into_rgba();
    let bar_x = GRID_XFER_X + GRID_XFER_PANEL_X + GRID_XFER_BAR_INSET;
    let bar_y = GRID_XFER_Y + GRID_XFER_PANEL_Y + GRID_XFER_BAR_Y;
    let bar_w = GRID_XFER_PANEL_W - GRID_XFER_BAR_INSET * 2.0;
    Some(GridTransitionLayer {
        rgba,
        x: GRID_XFER_X,
        y: GRID_XFER_Y,
        w: GRID_XFER_W,
        h: GRID_XFER_H,
        pixel_w,
        pixel_h,
        bar_x,
        bar_y,
        bar_w,
        bar_h: GRID_XFER_BAR_H,
    })
}

pub(super) fn load_cover<'a>(
    cache: &'a mut HashMap<PathBuf, Option<DecodedImage>>,
    path: Option<&std::path::Path>,
) -> Option<&'a DecodedImage> {
    let path = path?;
    if !cache.contains_key(path) {
        let decoded = fs::read(path)
            .ok()
            .and_then(|bytes| decode_any(&bytes).ok());
        cache.insert(path.to_path_buf(), decoded);
    }
    cache.get(path).and_then(|entry| entry.as_ref())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_placeholder(
    c: &mut Canvas,
    text: &mut TextRenderer,
    title: &str,
    platform: HostPlatform,
    x: f32,
    y: f32,
    size: f32,
    radius: f32,
    selected: bool,
) {
    c.fill_rounded_rect(x, y, size, size, radius, [36, 44, 58, 255]);
    c.overlay_gradient_rounded(
        x,
        y,
        size,
        size,
        radius,
        [52, 63, 82, 255],
        [28, 34, 46, 255],
    );
    let initial: String = title.chars().take(2).collect();
    let px = if selected { 68.0 } else { 46.0 };
    text.draw_centered(
        c,
        &initial,
        x + size / 2.0,
        y + size / 2.0 - 4.0,
        px,
        [244, 247, 251, 90],
        true,
    );
    text.draw(
        c,
        platform.label(),
        x + 16.0,
        y + size - 34.0,
        if selected { 14.0 } else { 11.0 },
        [166, 177, 192, 170],
        true,
    );
}

fn draw_selected_info(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    selected: usize,
    now_secs: u64,
) {
    let total = library.games().len();
    if total == 0 {
        return;
    }
    let idx = selected.min(total - 1);
    let game = library.games()[idx].clone();

    let title = text.fit(&game.title, 35.0, 900.0);
    let title_w = text.measure(&title, 35.0);
    text.draw(c, &title, 64.0, 536.0, 35.0, TEXT, true);

    // Tag pill after the title.
    let badge = game.badge();
    let badge_w = text.measure(badge, 12.0);
    let tag_x = 64.0 + title_w + 12.0;
    let tag_y = 546.0;
    let tag_w = badge_w + 18.0;
    c.fill_rounded_rect(tag_x, tag_y, tag_w, 24.0, 7.0, [53, 208, 224, 28]);
    c.stroke_rounded_rect(tag_x, tag_y, tag_w, 24.0, 7.0, 1.0, [53, 208, 224, 61]);
    text.draw_centered(
        c,
        badge,
        tag_x + tag_w / 2.0,
        tag_y + 12.0,
        12.0,
        CYAN_SOFT,
        true,
    );

    // Meta line, with wider gaps around the separators.
    let meta = format!(
        "{}  ·  核心 {}",
        game.meta_line(now_secs, library.utc_offset_min),
        library.current_core(&game.stem).name
    );
    let mut mx = 64.0;
    let my = 584.0;
    let sep = "  ·  ";
    for (i, part) in meta.split(sep).enumerate() {
        if i > 0 {
            let sep_w = text.measure("·", 14.0);
            text.draw(c, "·", mx + 2.0, my - 14.0 * 0.82, 14.0, FAINT, false);
            mx += sep_w + 14.0;
        }
        text.draw(c, part, mx, my - 14.0 * 0.82, 14.0, MUTED, false);
        mx += text.measure(part, 14.0);
    }

    // Fixed-slot pager: a sliding cyan pill replaces the active dot instead of
    // reflowing the row on every selection (matches the GPU switch animation).
    let (start, count) = super::shelf_anim::pager_layout(total, idx);
    if count > 0 {
        let origin_x = super::shelf_anim::pager_origin_x(count);
        let y = super::shelf_anim::pager_y();
        for j in 0..count {
            c.fill_circle(origin_x + 3.5 + j as f32 * super::shelf_anim::PAGER_PITCH, y, 3.5, [255, 255, 255, 56]);
        }
        let slot = idx.saturating_sub(start).min(count - 1);
        let cx = super::shelf_anim::pager_slot_center(count, slot);
        c.fill_rounded_rect(cx - 15.0, y - 3.5, 30.0, 7.0, 3.5, CYAN);
    }
}

fn draw_host_menu(
    c: &mut Canvas,
    text: &mut TextRenderer,
    cursor: usize,
    resolution: HostResolution,
    native_1080p_supported: bool,
) {
    draw_host_menu_inner(c, text, cursor, resolution, native_1080p_supported, true);
}

fn draw_host_menu_inner(
    c: &mut Canvas,
    text: &mut TextRenderer,
    cursor: usize,
    resolution: HostResolution,
    native_1080p_supported: bool,
    draw_dim: bool,
) {
    const PANEL: [u8; 4] = [33, 40, 51, 255];
    let px = 350.0f32;
    let py = 100.0f32;
    let pw = 580.0f32;
    let ph = 520.0f32;
    let cx = px + 28.0;
    let cw = pw - 56.0;

    // Dim the whole TV desktop and cast two soft panel shadows. The GPU overlay
    // path draws the dim in GL and renders only the shadow/panel into a layer.
    if draw_dim {
        c.fill_rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32, [8, 10, 14, 176]);
    }
    c.fill_rounded_rect(px - 20.0, py + 14.0, pw + 40.0, ph + 28.0, 40.0, [0, 0, 0, 76]);
    c.fill_rounded_rect(px - 8.0, py + 18.0, pw + 16.0, ph + 14.0, 32.0, [0, 0, 0, 130]);
    c.fill_rounded_rect(px, py, pw, ph, 26.0, PANEL);
    c.stroke_rounded_rect(px, py, pw, ph, 26.0, 1.2, [255, 255, 255, 36]);

    // Header: menu glyph + title + subtitle.
    let hy = py + 28.0;
    c.fill_rounded_rect(cx, hy, 44.0, 44.0, 14.0, [53, 208, 224, 28]);
    c.stroke_rounded_rect(cx, hy, 44.0, 44.0, 14.0, 1.2, [53, 208, 224, 86]);
    for (i, ln) in [18.0f32, 14.0, 18.0].iter().enumerate() {
        let y = hy + 14.0 + i as f32 * 8.0;
        c.fill_rounded_rect(cx + 13.0, y, *ln, 2.6, 1.3, CYAN_SOFT);
    }
    c.fill_circle(cx + 20.0, hy + 15.3, 2.4, CYAN);
    text.draw_left_centered(c, "主机菜单", cx + 58.0, hy + 15.0, 23.0, TEXT, true);
    text.draw_left_centered(c, "电视端设置与主机控制", cx + 59.0, hy + 36.0, 12.0, MUTED, false);

    // Right M key hint.
    let tag_w = 78.0f32;
    let tag_x = px + pw - 28.0 - tag_w;
    c.fill_rounded_rect(tag_x, hy + 9.0, tag_w, 28.0, 14.0, [255, 255, 255, 14]);
    c.stroke_rounded_rect(tag_x, hy + 9.0, tag_w, 28.0, 14.0, 1.0, [255, 255, 255, 34]);
    c.fill_circle(tag_x + 15.0, hy + 23.0, 9.5, [255, 255, 255, 22]);
    c.stroke_circle(tag_x + 15.0, hy + 23.0, 9.5, 1.1, [255, 255, 255, 96]);
    text.draw_centered(c, "M", tag_x + 15.0, hy + 23.0, 10.0, TEXT, true);
    text.draw_left_centered(c, "收起", tag_x + 31.0, hy + 23.0, 12.0, [224, 230, 238, 255], false);

    // Sections and rows.
    let sec1_y = py + 100.0;
    text.draw_left_centered(c, "设置", cx + 4.0, sec1_y, 12.0, FAINT, true);
    let row_h = 66.0f32;
    let r1y = py + 116.0;
    let r2y = r1y + row_h + 10.0;
    let r3y = r2y + row_h + 10.0;
    draw_menu_row(
        c, text, cx, cw, r1y, row_h, MenuIcon::Bluetooth, "蓝牙",
        "配对与管理蓝牙手柄、音频设备", false, cursor == 0, false, None,
    );
    draw_menu_row(
        c, text, cx, cw, r2y, row_h, MenuIcon::Controller, "手柄",
        "查看控制器分配与按键映射", false, cursor == 1, false, None,
    );
    let (resolution_sub, resolution_value) = if native_1080p_supported {
        ("原生 720P / 1080P 渲染，切换时短暂黑屏", resolution.label())
    } else {
        ("当前设备仅支持 720P 渲染，HDMI 放大输出", "720P")
    };
    draw_menu_row(
        c, text, cx, cw, r3y, row_h, MenuIcon::Display, "输出分辨率",
        resolution_sub, false, cursor == 2, native_1080p_supported,
        Some(resolution_value),
    );
    let sec2_y = r3y + row_h + 23.0;
    text.draw_left_centered(c, "主机模式", cx + 4.0, sec2_y, 12.0, FAINT, true);
    let r4y = sec2_y + 15.0;
    draw_menu_row(
        c, text, cx, cw, r4y, 62.0, MenuIcon::Exit, "退出主机模式",
        "关闭电视画面，切回掌机模式", true, cursor == 3, false, None,
    );

    // Footer key hints.
    let fy = py + ph - 29.0;
    let mut hx = cx + 4.0;
    let confirm_hint = if cursor == 2 && native_1080p_supported { "切换" } else { "确认" };
    hx = draw_menu_key_hint(c, text, hx, fy, "A", confirm_hint) + 26.0;
    hx = draw_menu_key_hint(c, text, hx, fy, "B", "关闭") + 26.0;
    let _ = draw_menu_key_hint(c, text, hx, fy, "↑↓", "选择");
}

#[derive(Clone, Copy)]
enum MenuIcon {
    Bluetooth,
    Controller,
    Display,
    Exit,
}

#[allow(clippy::too_many_arguments)]
fn draw_menu_row(
    c: &mut Canvas,
    text: &mut TextRenderer,
    cx: f32,
    cw: f32,
    y: f32,
    h: f32,
    icon: MenuIcon,
    title: &str,
    sub: &str,
    danger: bool,
    selected: bool,
    adjustable: bool,
    value: Option<&str>,
) {
    if selected {
        c.fill_rounded_rect(cx, y, cw, h, 16.0, [53, 208, 224, 24]);
        c.stroke_rounded_rect(cx, y, cw, h, 16.0, 1.4, [53, 208, 224, 185]);
        c.fill_rounded_rect(cx + 1.0, y + 14.0, 3.0, h - 28.0, 1.5, CYAN);
    } else {
        c.fill_rounded_rect(cx, y, cw, h, 16.0, [255, 255, 255, 10]);
        c.stroke_rounded_rect(cx, y, cw, h, 16.0, 1.0, [255, 255, 255, 30]);
    }
    let bs = 38.0f32;
    let bx = cx + 16.0;
    let by = y + (h - bs) / 2.0;
    let (tile_bg, tile_bd, fg) = if danger {
        ([255, 95, 109, 30], [255, 95, 109, 85], [255, 142, 152, 255])
    } else {
        ([53, 208, 224, 22], [53, 208, 224, 70], [156, 234, 242, 255])
    };
    c.fill_rounded_rect(bx, by, bs, bs, 12.0, tile_bg);
    c.stroke_rounded_rect(bx, by, bs, bs, 12.0, 1.0, tile_bd);
    let mid_x = bx + bs / 2.0;
    let mid_y = by + bs / 2.0;
    match icon {
        MenuIcon::Bluetooth => {
            c.draw_line(mid_x, mid_y - 10.0, mid_x, mid_y + 10.0, 2.0, fg);
            c.draw_line(mid_x, mid_y - 10.0, mid_x + 6.0, mid_y - 5.5, 2.0, fg);
            c.draw_line(mid_x + 6.0, mid_y - 5.5, mid_x - 5.0, mid_y + 3.5, 2.0, fg);
            c.draw_line(mid_x, mid_y + 10.0, mid_x + 6.0, mid_y + 5.5, 2.0, fg);
            c.draw_line(mid_x + 6.0, mid_y + 5.5, mid_x - 5.0, mid_y - 3.5, 2.0, fg);
        }
        MenuIcon::Controller => {
            c.stroke_rounded_rect(mid_x - 12.0, mid_y - 7.5, 24.0, 15.0, 7.0, 2.0, fg);
            c.draw_line(mid_x - 6.5, mid_y, mid_x - 2.5, mid_y, 1.8, fg);
            c.draw_line(mid_x - 4.5, mid_y - 2.0, mid_x - 4.5, mid_y + 2.0, 1.8, fg);
            c.fill_circle(mid_x + 4.2, mid_y - 1.8, 1.35, fg);
            c.fill_circle(mid_x + 7.0, mid_y + 1.2, 1.35, fg);
        }
        MenuIcon::Display => {
            c.stroke_rounded_rect(mid_x - 11.0, mid_y - 9.0, 22.0, 15.0, 3.0, 1.9, fg);
            c.draw_line(mid_x - 5.0, mid_y + 9.0, mid_x + 5.0, mid_y + 9.0, 2.0, fg);
            c.draw_line(mid_x, mid_y + 6.0, mid_x, mid_y + 9.0, 2.0, fg);
            c.draw_line(mid_x - 6.0, mid_y - 4.5, mid_x - 2.0, mid_y - 4.5, 1.4, fg);
            c.draw_line(mid_x - 6.0, mid_y - 1.5, mid_x + 2.0, mid_y - 1.5, 1.4, fg);
        }
        MenuIcon::Exit => {
            c.draw_line(mid_x, mid_y + 4.5, mid_x, mid_y - 8.5, 2.2, fg);
            c.draw_line(mid_x - 4.5, mid_y - 4.0, mid_x, mid_y - 8.5, 2.2, fg);
            c.draw_line(mid_x + 4.5, mid_y - 4.0, mid_x, mid_y - 8.5, 2.2, fg);
            c.draw_line(mid_x - 9.5, mid_y + 9.5, mid_x + 9.5, mid_y + 9.5, 2.2, fg);
            c.draw_line(mid_x, mid_y + 4.5, mid_x, mid_y + 9.5, 2.2, fg);
        }
    }
    let tx = bx + bs + 16.0;
    let (title_color, sub_color) = if danger {
        ([255, 199, 203, 255], [213, 168, 174, 255])
    } else {
        (TEXT, MUTED)
    };
    text.draw_left_centered(c, title, tx, y + h / 2.0 - 10.0, 16.0, title_color, true);
    text.draw_left_centered(c, sub, tx, y + h / 2.0 + 12.0, 12.0, sub_color, false);
    let chx = cx + cw - 24.0;
    let chy = y + h / 2.0;
    if let Some(value) = value {
        let vw = text.measure(value, 13.0).max(42.0) + 22.0;
        let vx = cx + cw - 34.0 - vw;
        let vh = 27.0;
        let vy = chy - vh / 2.0;
        c.fill_rounded_rect(vx, vy, vw, vh, 13.5, [53, 208, 224, 26]);
        c.stroke_rounded_rect(vx, vy, vw, vh, 13.5, 1.0, [53, 208, 224, 120]);
        text.draw_centered(c, value, vx + vw / 2.0, chy, 13.0, CYAN_SOFT, true);
        // Small left/right chevrons hint that the value is adjustable.
        if adjustable {
            let ac = if selected { CYAN_SOFT } else { [145, 156, 171, 255] };
            c.draw_line(vx - 13.0, chy - 4.0, vx - 17.0, chy, 1.6, ac);
            c.draw_line(vx - 17.0, chy, vx - 13.0, chy + 4.0, 1.6, ac);
            c.draw_line(vx + vw + 13.0, chy - 4.0, vx + vw + 17.0, chy, 1.6, ac);
            c.draw_line(vx + vw + 17.0, chy, vx + vw + 13.0, chy + 4.0, 1.6, ac);
        }
    }
    if value.is_none() {
        let cc = if selected { CYAN_SOFT } else { [145, 156, 171, 255] };
        c.draw_line(chx - 4.0, chy - 6.0, chx + 2.0, chy, 1.9, cc);
        c.draw_line(chx + 2.0, chy, chx - 4.0, chy + 6.0, 1.9, cc);
    }
}

fn draw_menu_key_hint(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    y: f32,
    key: &str,
    label: &str,
) -> f32 {
    c.fill_circle(x + 10.0, y, 10.0, [255, 255, 255, 18]);
    c.stroke_circle(x + 10.0, y, 10.0, 1.1, [255, 255, 255, 90]);
    text.draw_centered(c, key, x + 10.0, y, if key.len() > 1 { 9.0 } else { 10.0 }, TEXT, true);
    text.draw_left_centered(c, label, x + 26.0, y, 12.0, MUTED, false);
    x + 26.0 + text.measure(label, 12.0)
}

pub(super) fn draw_bottombar(c: &mut Canvas, text: &mut TextRenderer, empty: bool) {
    c.fill_gradient_v(
        0.0,
        648.0,
        WIDTH as f32,
        72.0,
        [12, 15, 21, 51],
        [11, 14, 19, 184],
    );
    c.fill_rect(0.0, 648.0, WIDTH as f32, 1.0, [255, 255, 255, 19]);

    let cy = 684.0;
    let mut x = 48.0;
    let hints: [(&str, &str, bool, bool); 6] = [
        ("A", "启动", true, true),
        ("B", "返回", false, true),
        ("X", "搜索", false, true),
        ("Y", "切换视图", false, true),
        ("开始", "切换核心", false, true),
        ("L/R", "切换机种", false, false),
    ];
    for (key, label, primary, dim_when_empty) in hints {
        let dim = if empty && dim_when_empty { 0.35 } else { 1.0 };
        draw_key_hint(c, text, x, cy, key, label, primary, dim);
        let label_w = text.measure(label, 14.0);
        x += 25.0 + 9.0 + label_w + 26.0;
    }

    draw_exit_pill(c, text);
}

fn draw_exit_pill(c: &mut Canvas, text: &mut TextRenderer) {
    // Coral exit pill at the right.
    let exit_text = "退出主机模式";
    let exit_w = text.measure(exit_text, 14.0);
    let pill_w = 10.0 + 24.0 + 10.0 + exit_w + 13.0;
    let x = WIDTH as f32 - 48.0 - pill_w;
    let y = 664.0;
    c.fill_rounded_rect(x, y, pill_w, 40.0, 20.0, [255, 95, 109, 23]);
    c.stroke_rounded_rect(x, y, pill_w, 40.0, 20.0, 1.0, [255, 95, 109, 61]);
    c.fill_rounded_rect(x + 10.0, y + 8.0, 24.0, 24.0, 7.0, [255, 95, 109, 36]);
    c.stroke_rounded_rect(x + 10.0, y + 8.0, 24.0, 24.0, 7.0, 1.0, [255, 95, 109, 107]);
    draw_plus(c, x + 22.0, y + 20.0, [255, 154, 163, 255]);
    text.draw_left_centered(
        c,
        exit_text,
        x + 44.0,
        y + 20.0,
        14.0,
        [255, 181, 187, 255],
        true,
    );
}

fn draw_options_bottombar(c: &mut Canvas, text: &mut TextRenderer) {
    c.fill_gradient_v(
        0.0,
        648.0,
        WIDTH as f32,
        72.0,
        [12, 15, 21, 51],
        [11, 14, 19, 184],
    );
    c.fill_rect(0.0, 648.0, WIDTH as f32, 1.0, [255, 255, 255, 19]);

    let cy = 684.0;
    let mut x = 48.0;
    let hints: [(&str, &str, bool); 2] = [
        ("A", "保存并返回", true),
        ("B", "取消", false),
    ];
    for (key, label, primary) in hints {
        draw_key_hint(c, text, x, cy, key, label, primary, 1.0);
        let label_w = text.measure(label, 14.0);
        x += 25.0 + 9.0 + label_w + 26.0;
    }
    draw_exit_pill(c, text);
}

fn draw_search_panel(c: &mut Canvas, focused: bool, x: f32, y: f32, w: f32, h: f32) {
    if focused {
        c.fill_rounded_rect(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 25.0, [53, 208, 224, 16]);
    }
    c.fill_rounded_rect(x, y, w, h, 22.0, [22, 28, 37, 228]);
    if focused {
        c.stroke_rounded_rect(x, y, w, h, 22.0, 2.0, [53, 208, 224, 185]);
    } else {
        c.stroke_rounded_rect(x, y, w, h, 22.0, 1.0, [255, 255, 255, 26]);
    }
}

/// Host-style search page: live search field, controller A-Z keyboard on the
/// left and an all-platform result list on the right (5 rows per page).
fn draw_search_page(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    search: &SearchState,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
) {
    text.draw(c, "搜索游戏", PAD_X, 96.0, 30.0, TEXT, true);
    let subtitle = text.fit(
        "输入游戏名、文件名或拼音首字母，选择结果即可定位到游戏",
        13.0,
        820.0,
    );
    text.draw(c, &subtitle, PAD_X, 141.0, 13.0, MUTED, false);

    // Right pill mirrors the shelf sort / options status pills.
    let total_games: usize = HostPlatform::ALL
        .iter()
        .map(|platform| library.games_for(*platform).len())
        .sum();
    let pill_label = format!("全部机种  {} 款", total_games);
    let label_w = text.measure(&pill_label, 13.0);
    let pill_w = 15.0 + 22.0 + label_w + 16.0;
    let pill_x = WIDTH as f32 - PAD_X - pill_w;
    let pill_y = 98.0;
    c.fill_rounded_rect(pill_x, pill_y, pill_w, 34.0, 17.0, [255, 255, 255, 14]);
    c.stroke_rounded_rect(pill_x, pill_y, pill_w, 34.0, 17.0, 1.0, [255, 255, 255, 23]);
    c.fill_circle(pill_x + 17.0, pill_y + 17.0, 3.5, CYAN);
    text.draw_left_centered(
        c,
        &pill_label,
        pill_x + 28.0,
        pill_y + 17.0,
        13.0,
        [202, 211, 223, 255],
        true,
    );

    // Search field.
    let fx = PAD_X;
    let fy = 166.0;
    let fw = WIDTH as f32 - PAD_X * 2.0;
    let fh = 54.0;
    c.fill_rounded_rect(fx, fy, fw, fh, 18.0, [25, 31, 41, 238]);
    if search.query.is_empty() {
        c.stroke_rounded_rect(fx, fy, fw, fh, 18.0, 1.0, [255, 255, 255, 34]);
    } else {
        c.stroke_rounded_rect(fx, fy, fw, fh, 18.0, 1.6, [53, 208, 224, 140]);
    }
    let ix = fx + 29.0;
    let iy = fy + fh / 2.0;
    c.stroke_circle(ix, iy - 2.0, 8.0, 2.4, CYAN_SOFT);
    c.draw_line(ix + 6.0, iy + 4.0, ix + 12.0, iy + 10.0, 2.8, CYAN_SOFT);
    let tx = fx + 56.0;
    let cy = fy + fh / 2.0;
    if search.query.is_empty() {
        if search.focus == SearchFocus::Keyboard {
            c.fill_rect(tx - 4.0, cy - 10.0, 2.0, 20.0, CYAN);
        }
        text.draw_left_centered(
            c,
            "输入名称 / 文件名 / 拼音…",
            tx + 8.0,
            cy,
            18.0,
            [126, 139, 156, 255],
            false,
        );
    } else {
        let shown = text.fit(&search.query, 20.0, fw - 56.0 - 120.0);
        let shown_w = text.measure(&shown, 20.0);
        text.draw_left_centered(c, &shown, tx, cy, 20.0, TEXT, true);
        if search.focus == SearchFocus::Keyboard {
            c.fill_rect(tx + shown_w + 4.0, cy - 10.0, 2.0, 20.0, CYAN);
        }
    }
    if !search.query.is_empty() {
        let hint = "X 清空";
        let hw = text.measure(hint, 12.0);
        text.draw_left_centered(
            c,
            hint,
            fx + fw - hw - 22.0,
            cy,
            12.0,
            MUTED,
            true,
        );
    }

    // Left: on-screen controller keyboard.
    let kb_x = PAD_X;
    let kb_y = 236.0;
    let kb_w = 720.0;
    let kb_h = 376.0;
    let kb_focus = search.focus == SearchFocus::Keyboard;
    draw_search_panel(c, kb_focus, kb_x, kb_y, kb_w, kb_h);
    text.draw(
        c,
        "屏幕键盘",
        kb_x + 24.0,
        kb_y + 17.0,
        14.0,
        if kb_focus { CYAN_SOFT } else { MUTED },
        true,
    );
    let kb_tip = if kb_focus {
        "方向键移动  ·  A 输入"
    } else {
        "按 Y 或 L1 切回键盘"
    };
    let tip_w = text.measure(kb_tip, 12.0);
    text.draw_left_centered(
        c,
        kb_tip,
        kb_x + kb_w - 24.0 - tip_w,
        kb_y + 27.0,
        12.0,
        FAINT,
        false,
    );
    let key_w = 60.0;
    let key_gap = 8.0;
    let key_h = 58.0;
    let row_gap = 12.0;
    let grid_w = SEARCH_KEY_COLS as f32 * key_w + (SEARCH_KEY_COLS as f32 - 1.0) * key_gap;
    let keys_x = kb_x + (kb_w - grid_w) / 2.0;
    let keys_y = kb_y + 54.0;
    let cursor = search.key_cursor.min(SEARCH_KEY_ROWS * SEARCH_KEY_COLS - 1);
    for row in 0..SEARCH_KEY_ROWS {
        for col in 0..SEARCH_KEY_COLS {
            let index = row * SEARCH_KEY_COLS + col;
            let key = SEARCH_KEYS[row][col];
            let kx = keys_x + col as f32 * (key_w + key_gap);
            let ky = keys_y + row as f32 * (key_h + row_gap);
            let selected = index == cursor;
            let word = key.chars().count() > 1;
            if selected {
                if kb_focus {
                    c.fill_rounded_rect(kx - 3.0, ky - 3.0, key_w + 6.0, key_h + 6.0, 15.0, [53, 208, 224, 34]);
                    c.fill_rounded_rect(kx, ky, key_w, key_h, 12.0, CYAN);
                    text.draw_centered(
                        c,
                        key,
                        kx + key_w / 2.0,
                        ky + key_h / 2.0,
                        if word { 14.0 } else { 19.0 },
                        [13, 22, 30, 255],
                        true,
                    );
                } else {
                    c.fill_rounded_rect(kx, ky, key_w, key_h, 12.0, [37, 66, 75, 235]);
                    c.stroke_rounded_rect(kx, ky, key_w, key_h, 12.0, 1.2, [53, 208, 224, 130]);
                    text.draw_centered(
                        c,
                        key,
                        kx + key_w / 2.0,
                        ky + key_h / 2.0,
                        if word { 14.0 } else { 19.0 },
                        CYAN_SOFT,
                        true,
                    );
                }
            } else if key == "确定" {
                c.fill_rounded_rect(kx, ky, key_w, key_h, 12.0, [28, 54, 62, 235]);
                c.stroke_rounded_rect(kx, ky, key_w, key_h, 12.0, 1.0, [53, 208, 224, 95]);
                text.draw_centered(
                    c,
                    key,
                    kx + key_w / 2.0,
                    ky + key_h / 2.0,
                    14.0,
                    CYAN_SOFT,
                    true,
                );
            } else {
                let special = word;
                c.fill_rounded_rect(
                    kx,
                    ky,
                    key_w,
                    key_h,
                    12.0,
                    if special { [41, 47, 59, 235] } else { [37, 44, 56, 235] },
                );
                c.stroke_rounded_rect(kx, ky, key_w, key_h, 12.0, 1.0, [255, 255, 255, 24]);
                text.draw_centered(
                    c,
                    key,
                    kx + key_w / 2.0,
                    ky + key_h / 2.0,
                    if word { 14.0 } else { 19.0 },
                    if special { [212, 221, 232, 255] } else { [230, 236, 244, 255] },
                    false,
                );
            }
        }
    }

    // Right: all-platform search results (5 visible rows).
    let res_x = 800.0;
    let res_y = 236.0;
    let res_w = 424.0;
    let res_h = 376.0;
    let res_focus = search.focus == SearchFocus::Results;
    draw_search_panel(c, res_focus, res_x, res_y, res_w, res_h);
    text.draw(
        c,
        "搜索结果",
        res_x + 20.0,
        res_y + 17.0,
        14.0,
        if res_focus { CYAN_SOFT } else { MUTED },
        true,
    );
    let total = search.results.len();
    let page_info = if total == 0 {
        "0 个".to_string()
    } else {
        format!("{} / {} 个", search.result_cursor + 1, total)
    };
    let page_w = text.measure(&page_info, 12.0);
    text.draw_left_centered(
        c,
        &page_info,
        res_x + res_w - 20.0 - page_w,
        res_y + 27.0,
        12.0,
        if res_focus { CYAN_SOFT } else { MUTED },
        true,
    );

    if total == 0 {
        text.draw_centered(
            c,
            "没有匹配的游戏",
            res_x + res_w / 2.0,
            res_y + 158.0,
            17.0,
            MUTED,
            true,
        );
        let empty_tip = if search.query.is_empty() {
            "当前游戏库为空"
        } else {
            "修改关键字，或按 X 清空搜索"
        };
        text.draw_centered(
            c,
            empty_tip,
            res_x + res_w / 2.0,
            res_y + 190.0,
            13.0,
            FAINT,
            false,
        );
    } else {
        let visible = 5usize;
        let half = visible / 2;
        let start = if total <= visible {
            0
        } else {
            search.result_cursor.saturating_sub(half).min(total - visible)
        };
        let row_h = 56.0;
        let gap = 8.0;
        let rx = res_x + 14.0;
        let rw = res_w - 28.0;
        let row_top = res_y + 46.0;
        for offset in 0..visible.min(total.saturating_sub(start)) {
            let result_index = start + offset;
            let (platform, idx) = search.results[result_index];
            let Some(game) = library.games_for(platform).get(idx) else {
                continue;
            };
            let ry = row_top + offset as f32 * (row_h + gap);
            let selected = result_index == search.result_cursor;
            if selected {
                if res_focus {
                    c.fill_rounded_rect(rx - 2.0, ry - 2.0, rw + 4.0, row_h + 4.0, 16.0, [53, 208, 224, 26]);
                }
                c.fill_rounded_rect(rx, ry, rw, row_h, 14.0, [39, 49, 63, 245]);
                c.stroke_rounded_rect(
                    rx,
                    ry,
                    rw,
                    row_h,
                    14.0,
                    if res_focus { 1.8 } else { 1.2 },
                    if res_focus {
                        [53, 208, 224, 215]
                    } else {
                        [53, 208, 224, 120]
                    },
                );
                c.fill_rounded_rect(rx, ry + 10.0, 3.0, row_h - 20.0, 1.5, CYAN);
            } else {
                c.fill_rounded_rect(rx, ry, rw, row_h, 14.0, [31, 38, 50, 215]);
                c.stroke_rounded_rect(rx, ry, rw, row_h, 14.0, 1.0, [255, 255, 255, 18]);
            }
            let thumb = 42.0;
            let thumb_x = rx + 8.0;
            let thumb_y = ry + (row_h - thumb) / 2.0;
            let image = load_cover(cover_cache, game.cover.as_deref());
            if let Some(img) = image {
                c.draw_image_rounded(img, thumb_x, thumb_y, thumb, thumb, 10.0);
            } else {
                c.fill_rounded_rect(thumb_x, thumb_y, thumb, thumb, 10.0, [43, 52, 68, 255]);
                let initial: String = game.title.chars().take(2).collect();
                let initial_chars = initial.chars().count();
                text.draw_centered(
                    c,
                    &initial,
                    thumb_x + thumb / 2.0,
                    thumb_y + thumb / 2.0,
                    if initial_chars > 1 { 14.0 } else { 18.0 },
                    [224, 232, 242, 200],
                    true,
                );
            }
            if selected {
                c.stroke_rounded_rect(thumb_x, thumb_y, thumb, thumb, 10.0, 1.5, [53, 208, 224, 170]);
            }
            let text_x = thumb_x + thumb + 10.0;
            let text_max = rx + rw - 12.0 - text_x;
            let title = text.fit(&game.title, 16.0, text_max);
            text.draw_left_centered(
                c,
                &title,
                text_x,
                ry + 21.0,
                16.0,
                if selected { TEXT } else { [228, 234, 243, 255] },
                selected,
            );
            let core = library.current_core_for(platform, &game.stem);
            let meta = text.fit(
                &format!("{}  ·  {}", platform.display_name(), core.name),
                12.0,
                text_max,
            );
            text.draw_left_centered(
                c,
                &meta,
                text_x,
                ry + 40.0,
                12.0,
                if selected && res_focus { CYAN_SOFT } else { MUTED },
                false,
            );
        }
    }
}

fn draw_search_bottombar(
    c: &mut Canvas,
    text: &mut TextRenderer,
    result_count: usize,
    keyboard_focused: bool,
) {
    c.fill_gradient_v(
        0.0,
        648.0,
        WIDTH as f32,
        72.0,
        [12, 15, 21, 51],
        [11, 14, 19, 184],
    );
    c.fill_rect(0.0, 648.0, WIDTH as f32, 1.0, [255, 255, 255, 19]);
    let cy = 684.0;
    let mut x = 48.0;
    let hints: [(&str, &str, bool); 4] = [
        (
            "A",
            if keyboard_focused { "输入" } else { "打开" },
            true,
        ),
        ("B", "关闭", false),
        ("X", "清空", false),
        ("Y", "键盘 / 结果", false),
    ];
    for (key, label, primary) in hints {
        draw_key_hint(c, text, x, cy, key, label, primary, 1.0);
        let label_w = text.measure(label, 14.0);
        x += 25.0 + 9.0 + label_w + 26.0;
    }

    // Right pill: matched count.
    let label = format!("{} 个匹配", result_count);
    let label_w = text.measure(&label, 14.0);
    let pill_w = 15.0 + 22.0 + label_w + 16.0;
    let pill_x = WIDTH as f32 - 48.0 - pill_w;
    let pill_y = 664.0;
    c.fill_rounded_rect(pill_x, pill_y, pill_w, 40.0, 20.0, [255, 255, 255, 14]);
    c.stroke_rounded_rect(pill_x, pill_y, pill_w, 40.0, 20.0, 1.0, [255, 255, 255, 24]);
    c.fill_circle(pill_x + 17.0, pill_y + 20.0, 3.5, CYAN);
    text.draw_left_centered(
        c,
        &label,
        pill_x + 28.0,
        pill_y + 20.0,
        14.0,
        [202, 211, 223, 255],
        true,
    );
}

fn draw_core_chip(
    c: &mut Canvas,
    text: &mut TextRenderer,
    cx: f32,
    cy: f32,
    core: HostCoreInfo,
    selected: bool,
) {
    let color = if selected {
        CYAN_SOFT
    } else {
        [214, 222, 233, 255]
    };
    c.fill_rounded_rect(cx - 38.0, cy - 29.0, 76.0, 58.0, 14.0, [53, 208, 224, 22]);
    c.stroke_rounded_rect(cx - 38.0, cy - 29.0, 76.0, 58.0, 14.0, 2.0, color);
    for i in 0..4 {
        let py = cy - 18.0 + i as f32 * 12.0;
        c.draw_line(cx - 49.0, py, cx - 38.0, py, 2.5, color);
        c.draw_line(cx + 38.0, py, cx + 49.0, py, 2.5, color);
    }
    let short = match core.id {
        "mgba" => "m",
        "gpsp" => "g",
        "armgba" => "A",
        "fceumm" => "F",
        "nestopia" => "N",
        "fbneo" => "B",
        _ => "G",
    };
    text.draw_centered(c, short, cx, cy, 26.0, color, true);
}

fn draw_options_page(c: &mut Canvas, text: &mut TextRenderer, page: &OptionsPage) {
    // Page heading.
    text.draw(c, "切换核心", PAD_X, 96.0, 30.0, TEXT, true);
    let subtitle = text.fit(&format!("{}  ·  选择运行核心", page.title), 13.0, 820.0);
    text.draw(c, &subtitle, PAD_X, 141.0, 13.0, MUTED, false);

    // Current saved core pill on the right, matching the shelf's sort pill.
    let current = core_info(&page.saved_core).unwrap_or(HOST_CORES[0]);
    let pill_label = format!("当前核心  {}", current.name);
    let label_w = text.measure(&pill_label, 13.0);
    let pill_w = 15.0 + 22.0 + label_w + 16.0;
    let pill_x = WIDTH as f32 - PAD_X - pill_w;
    let pill_y = 98.0;
    c.fill_rounded_rect(pill_x, pill_y, pill_w, 34.0, 17.0, [255, 255, 255, 14]);
    c.stroke_rounded_rect(pill_x, pill_y, pill_w, 34.0, 17.0, 1.0, [255, 255, 255, 23]);
    c.fill_circle(pill_x + 17.0, pill_y + 17.0, 3.5, CYAN);
    text.draw_left_centered(
        c,
        &pill_label,
        pill_x + 28.0,
        pill_y + 17.0,
        13.0,
        [202, 211, 223, 255],
        true,
    );

    // Core cards.
    let count = page.choices.len().max(1) as f32;
    let card_w = 320.0;
    let gap = 28.0;
    let total_w = count * card_w + (count - 1.0) * gap;
    let start_x = ((WIDTH as f32 - total_w) / 2.0).max(PAD_X);
    let y = 194.0;
    let card_h = 336.0;
    for (index, choice) in page.choices.iter().enumerate() {
        let x = start_x + index as f32 * (card_w + gap);
        let selected = index == page.cursor;
        let is_current = choice.info.id == page.saved_core;
        if selected {
            c.fill_rounded_rect(
                x - 6.0,
                y - 6.0,
                card_w + 12.0,
                card_h + 12.0,
                30.0,
                [53, 208, 224, 24],
            );
            c.fill_rounded_rect(
                x - 2.0,
                y + 10.0,
                card_w + 4.0,
                card_h + 8.0,
                26.0,
                [0, 0, 0, 70],
            );
        }
        c.fill_rounded_rect(x, y, card_w, card_h, 24.0, [34, 41, 51, 255]);
        c.overlay_gradient_rounded(
            x,
            y,
            card_w,
            card_h,
            24.0,
            if selected {
                [45, 55, 70, 255]
            } else {
                [41, 49, 62, 255]
            },
            [27, 33, 43, 255],
        );
        if selected {
            c.stroke_rounded_rect(x, y, card_w, card_h, 24.0, 2.5, [53, 208, 224, 230]);
        } else {
            c.stroke_rounded_rect(x, y, card_w, card_h, 24.0, 1.0, [255, 255, 255, 32]);
        }

        let cx = x + card_w / 2.0;
        draw_core_chip(c, text, cx, y + 76.0, choice.info, selected);
        text.draw_centered(
            c,
            choice.info.name,
            cx,
            y + 158.0,
            34.0,
            if selected { TEXT } else { [225, 232, 241, 255] },
            true,
        );
        text.draw_centered(
            c,
            choice.info.note,
            cx,
            y + 208.0,
            16.0,
            if selected { CYAN_SOFT } else { MUTED },
            selected,
        );
        c.fill_rect(x + 44.0, y + 248.0, card_w - 88.0, 1.0, [255, 255, 255, 24]);
        let (status, status_color) = if !choice.installed {
            ("未安装", CORAL)
        } else if is_current {
            ("当前使用", CYAN)
        } else {
            ("可选择", MUTED)
        };
        text.draw_centered(c, status, cx, y + 288.0, 14.0, status_color, is_current);
        if is_current {
            c.fill_circle(x + card_w - 28.0, y + 28.0, 4.0, CYAN);
        }
    }

    // Footer hint or a save error.
    let (message, color) = match page.notice.as_deref() {
        Some(notice) => (notice, [255, 181, 187, 255]),
        None => ("选择运行核心后按 A 保存，将在下次启动游戏时生效", FAINT),
    };
    text.draw_centered(
        c,
        &text.fit(message, 14.0, 1000.0),
        WIDTH as f32 / 2.0,
        582.0,
        14.0,
        color,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_key_hint(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    cy: f32,
    key: &str,
    label: &str,
    primary: bool,
    opacity: f32,
) {
    let alpha = |a: u8| ((a as f32) * opacity).round() as u8;
    let key_size = if key.chars().count() > 1 { 9.0 } else { 12.0 };
    if primary {
        c.fill_circle(x + 12.5, cy, 12.5, [244, 247, 251, alpha(255)]);
        text.draw_centered(c, key, x + 12.5, cy, key_size, [21, 26, 34, alpha(255)], true);
    } else {
        c.fill_circle(x + 12.5, cy, 12.5, [255, 255, 255, alpha(18)]);
        c.stroke_circle(x + 12.5, cy, 11.75, 1.5, [255, 255, 255, alpha(87)]);
        text.draw_centered(
            c,
            key,
            x + 12.5,
            cy,
            key_size,
            [238, 242, 248, alpha(255)],
            true,
        );
    }
    text.draw_left_centered(
        c,
        label,
        x + 34.0,
        cy,
        14.0,
        [214, 222, 233, alpha(255)],
        false,
    );
}

fn draw_plus(c: &mut Canvas, cx: f32, cy: f32, color: [u8; 4]) {
    c.draw_line(cx - 5.0, cy, cx + 5.0, cy, 2.0, color);
    c.draw_line(cx, cy - 5.0, cx, cy + 5.0, 2.0, color);
}

fn draw_empty_state(c: &mut Canvas, text: &mut TextRenderer, library: &HostLibrary) {
    // Ghost dock tile.
    let gx = WIDTH as f32 / 2.0 - 48.0;
    let gy = 260.0;
    c.fill_rounded_rect(gx, gy, 96.0, 96.0, 28.0, [255, 255, 255, 9]);
    draw_dashed_rounded_border(c, gx, gy, 96.0, 96.0, 28.0, [255, 255, 255, 62]);
    // Mini dock logo inside.
    c.fill_rounded_rect(gx + 29.0, gy + 31.0, 7.0, 34.0, 3.5, [53, 208, 224, 180]);
    c.fill_rounded_rect(gx + 60.0, gy + 31.0, 7.0, 34.0, 3.5, [255, 95, 109, 180]);
    c.fill_rounded_rect(gx + 43.0, gy + 37.0, 10.0, 22.0, 3.0, [244, 247, 251, 185]);

    let platform = library.platform();
    let status = library.status();
    let title = status.empty_title(platform);
    text.draw_centered(
        c,
        &title,
        WIDTH as f32 / 2.0,
        396.0,
        24.0,
        [232, 237, 245, 255],
        true,
    );

    let body = status.empty_body(platform);
    let lines = text.wrap(&body, 14.0, 720.0, 2);
    for (i, line) in lines.iter().enumerate() {
        text.draw_centered(
            c,
            line,
            WIDTH as f32 / 2.0,
            430.0 + i as f32 * 22.0,
            14.0,
            MUTED,
            false,
        );
    }
}

fn draw_dashed_rounded_border(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [u8; 4],
) {
    // Sample the rounded rect perimeter and draw short dashes every 8 px.
    let straight_h = (w - 2.0 * radius).max(0.0);
    let straight_v = (h - 2.0 * radius).max(0.0);
    let arc = std::f32::consts::FRAC_PI_2 * radius;
    let perimeter = 2.0 * straight_h + 2.0 * straight_v + 4.0 * arc;
    let steps = (perimeter / 1.5).ceil() as usize;
    let mut drawn_prev: Option<(f32, f32)> = None;
    for i in 0..=steps {
        let s = perimeter * i as f32 / steps as f32;
        let p = rounded_rect_perimeter_point(x, y, w, h, radius, s);
        let dash_on = ((i / 6) % 2) == 0;
        if dash_on {
            if let Some((px, py)) = drawn_prev {
                c.draw_line(px, py, p.0, p.1, 1.2, color);
            }
        }
        drawn_prev = if dash_on { Some(p) } else { None };
    }
}

fn rounded_rect_perimeter_point(x: f32, y: f32, w: f32, h: f32, r: f32, mut s: f32) -> (f32, f32) {
    let sh = (w - 2.0 * r).max(0.0);
    let sv = (h - 2.0 * r).max(0.0);
    let arc = std::f32::consts::FRAC_PI_2 * r;
    // Top edge, left -> right.
    if s <= sh {
        return (x + r + s, y);
    }
    s -= sh;
    if s <= arc {
        let a = -std::f32::consts::FRAC_PI_2 + s / r;
        return (x + w - r + a.cos() * r, y + r + a.sin() * r);
    }
    s -= arc;
    if s <= sv {
        return (x + w, y + r + s);
    }
    s -= sv;
    if s <= arc {
        let a = s / r;
        return (x + w - r + a.cos() * r, y + h - r + a.sin() * r);
    }
    s -= arc;
    if s <= sh {
        return (x + w - r - s, y + h);
    }
    s -= sh;
    if s <= arc {
        let a = std::f32::consts::FRAC_PI_2 + s / r;
        return (x + r + a.cos() * r, y + h - r + a.sin() * r);
    }
    s -= arc;
    if s <= sv {
        return (x, y + h - r - s);
    }
    s -= sv;
    let a = std::f32::consts::PI + s.min(arc) / r;
    (x + r + a.cos() * r, y + r + a.sin() * r)
}

fn draw_launch_dialog(c: &mut Canvas, text: &mut TextRenderer, game_title: &str, clean: bool) {
    // Dimmer over the shelf; the launch mode sheet is a compact console-style
    // dialog instead of a hidden long-press gesture.
    c.fill_rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32, [8, 10, 14, 176]);

    let dialog_w = 600.0f32;
    let dialog_x = ((WIDTH as f32 - dialog_w) / 2.0).round();
    let pad_top = 28.0f32;
    let content_x = dialog_x + 32.0;
    let content_w = dialog_w - 64.0;
    let row_h = 74.0f32;
    let row_gap = 12.0f32;
    let dialog_h = pad_top + 50.0 + 16.0 + 24.0 + 12.0 + row_h * 2.0 + row_gap + 20.0 + 22.0 + 24.0;
    let dialog_y = ((HEIGHT as f32 - dialog_h) / 2.0).round();

    // Shadow layers and panel.
    c.fill_rounded_rect(
        dialog_x - 20.0,
        dialog_y + 10.0,
        dialog_w + 40.0,
        dialog_h + 26.0,
        38.0,
        [0, 0, 0, 55],
    );
    c.fill_rounded_rect(
        dialog_x - 6.0,
        dialog_y + 18.0,
        dialog_w + 12.0,
        dialog_h + 12.0,
        30.0,
        [0, 0, 0, 90],
    );
    c.fill_rounded_rect(dialog_x, dialog_y, dialog_w, dialog_h, 26.0, [34, 41, 51, 255]);
    c.overlay_gradient_rounded(
        dialog_x,
        dialog_y,
        dialog_w,
        dialog_h,
        26.0,
        [43, 51, 65, 255],
        [33, 40, 51, 255],
    );
    c.stroke_rounded_rect(
        dialog_x,
        dialog_y,
        dialog_w,
        dialog_h,
        26.0,
        1.0,
        [255, 255, 255, 33],
    );

    let mut y = dialog_y + pad_top;
    // Cyan play icon tile.
    c.fill_rounded_rect(content_x, y, 50.0, 50.0, 15.0, [53, 208, 224, 30]);
    c.stroke_rounded_rect(content_x, y, 50.0, 50.0, 15.0, 1.0, [53, 208, 224, 88]);
    c.fill_polygon(
        &[
            (content_x + 20.0, y + 15.0),
            (content_x + 20.0, y + 35.0),
            (content_x + 36.0, y + 25.0),
        ],
        CYAN_SOFT,
    );

    text.draw(c, "启动游戏", content_x + 64.0, y + 2.0, 25.0, TEXT, true);
    let subtitle = text.fit(game_title, 14.0, content_w - 64.0);
    text.draw(c, &subtitle, content_x + 64.0, y + 33.0, 14.0, MUTED, false);
    y += 50.0 + 16.0;

    text.draw(c, "选择本次启动方式", content_x, y, 13.0, FAINT, false);
    y += 24.0 + 12.0;

    draw_launch_option(
        c,
        text,
        content_x,
        y,
        content_w,
        row_h,
        "继续游戏",
        "沿用当前启动设置，自动读取及时存档",
        false,
        !clean,
        Some("默认"),
    );
    y += row_h + row_gap;
    draw_launch_option(
        c,
        text,
        content_x,
        y,
        content_w,
        row_h,
        "从头开始",
        "不读取及时存档，从游戏开头开始",
        true,
        clean,
        None,
    );
    y += row_h + 20.0;

    let mut hx = content_x + 2.0;
    hx = draw_menu_key_hint(c, text, hx, y, "A", "启动") + 26.0;
    hx = draw_menu_key_hint(c, text, hx, y, "B", "取消") + 26.0;
    let _ = draw_menu_key_hint(c, text, hx, y, "↑↓", "选择");
}

#[allow(clippy::too_many_arguments)]
fn draw_launch_option(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    title: &str,
    sub: &str,
    clean_mode: bool,
    selected: bool,
    badge: Option<&str>,
) {
    if selected {
        c.fill_rounded_rect(x, y, w, h, 16.0, [53, 208, 224, 24]);
        c.stroke_rounded_rect(x, y, w, h, 16.0, 1.5, [53, 208, 224, 190]);
        c.fill_rounded_rect(x + 1.0, y + 15.0, 3.0, h - 30.0, 1.5, CYAN);
    } else {
        c.fill_rounded_rect(x, y, w, h, 16.0, [255, 255, 255, 10]);
        c.stroke_rounded_rect(x, y, w, h, 16.0, 1.0, [255, 255, 255, 28]);
    }

    let bs = 42.0f32;
    let bx = x + 16.0;
    let by = y + (h - bs) / 2.0;
    let (tile_bg, tile_bd, fg) = if selected {
        ([53, 208, 224, 32], [53, 208, 224, 112], CYAN_SOFT)
    } else {
        ([255, 255, 255, 14], [255, 255, 255, 40], [190, 202, 215, 255])
    };
    c.fill_rounded_rect(bx, by, bs, bs, 12.0, tile_bg);
    c.stroke_rounded_rect(bx, by, bs, bs, 12.0, 1.0, tile_bd);
    let cx = bx + bs / 2.0;
    let cy = by + bs / 2.0;
    if clean_mode {
        // Jump to the very beginning: bar + left-pointing triangle.
        c.fill_rounded_rect(cx - 11.0, cy - 8.5, 3.0, 17.0, 1.5, fg);
        c.fill_polygon(
            &[
                (cx + 10.0, cy - 8.5),
                (cx + 10.0, cy + 8.5),
                (cx - 5.0, cy),
            ],
            fg,
        );
    } else {
        // Continue: play triangle.
        c.fill_polygon(
            &[
                (cx - 8.0, cy - 9.5),
                (cx - 8.0, cy + 9.5),
                (cx + 10.0, cy),
            ],
            fg,
        );
    }

    let tx = bx + bs + 16.0;
    let text_max = if badge.is_some() { w - (tx - x) - 96.0 } else { w - (tx - x) - 24.0 };
    let title_color = if selected { TEXT } else { [228, 234, 242, 255] };
    let sub_color = MUTED;
    text.draw_left_centered(
        c,
        &text.fit(title, 17.0, text_max),
        tx,
        y + h / 2.0 - 11.0,
        17.0,
        title_color,
        true,
    );
    text.draw_left_centered(
        c,
        &text.fit(sub, 13.0, text_max),
        tx,
        y + h / 2.0 + 12.0,
        13.0,
        sub_color,
        false,
    );

    if let Some(badge_text) = badge {
        let bw = text.measure(badge_text, 11.0) + 18.0;
        let bx = x + w - 18.0 - bw;
        let by = y + h / 2.0 - 12.0;
        if selected {
            c.fill_rounded_rect(bx, by, bw, 24.0, 12.0, [53, 208, 224, 32]);
            c.stroke_rounded_rect(bx, by, bw, 24.0, 12.0, 1.0, [53, 208, 224, 130]);
            text.draw_centered(c, badge_text, bx + bw / 2.0, y + h / 2.0, 11.0, CYAN_SOFT, true);
        } else {
            c.fill_rounded_rect(bx, by, bw, 24.0, 12.0, [255, 255, 255, 14]);
            c.stroke_rounded_rect(bx, by, bw, 24.0, 12.0, 1.0, [255, 255, 255, 34]);
            text.draw_centered(c, badge_text, bx + bw / 2.0, y + h / 2.0, 11.0, MUTED, true);
        }
    }
}

fn draw_exit_dialog(c: &mut Canvas, text: &mut TextRenderer) {
    // Dimmer.
    c.fill_rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32, [8, 10, 14, 168]);

    let body =
        "将关闭电视画面并把显示切回掌机内屏。当前游戏进度不会丢失，下次进入主机模式会回到这里。";
    let lines = text.wrap(body, 14.0, 436.0, 2);
    let dialog_w = 500.0;
    let dialog_x = (WIDTH as f32 - dialog_w) / 2.0;
    let pad_top = 30.0;
    let body_h = lines.len() as f32 * 22.0;
    let dialog_h = pad_top + 50.0 + 18.0 + 31.0 + 10.0 + body_h + 24.0 + 46.0 + 26.0;
    let dialog_y = ((HEIGHT as f32 - dialog_h) / 2.0).round();

    // Shadow layers.
    c.fill_rounded_rect(
        dialog_x - 20.0,
        dialog_y + 10.0,
        dialog_w + 40.0,
        dialog_h + 26.0,
        38.0,
        [0, 0, 0, 55],
    );
    c.fill_rounded_rect(
        dialog_x - 6.0,
        dialog_y + 18.0,
        dialog_w + 12.0,
        dialog_h + 12.0,
        30.0,
        [0, 0, 0, 90],
    );
    c.fill_rounded_rect(
        dialog_x,
        dialog_y,
        dialog_w,
        dialog_h,
        26.0,
        [34, 41, 51, 255],
    );
    c.overlay_gradient_rounded(
        dialog_x,
        dialog_y,
        dialog_w,
        dialog_h,
        26.0,
        [43, 51, 65, 255],
        [33, 40, 51, 255],
    );
    c.stroke_rounded_rect(
        dialog_x,
        dialog_y,
        dialog_w,
        dialog_h,
        26.0,
        1.0,
        [255, 255, 255, 33],
    );

    let content_x = dialog_x + 32.0;
    let content_w = dialog_w - 64.0;
    let mut y = dialog_y + pad_top;

    // Coral icon tile.
    let icon = [255, 142, 152, 255];
    c.fill_rounded_rect(content_x, y, 50.0, 50.0, 15.0, [255, 95, 109, 31]);
    c.stroke_rounded_rect(content_x, y, 50.0, 50.0, 15.0, 1.0, [255, 95, 109, 71]);
    draw_dock_icon(c, content_x + 12.0, y + 11.0, icon);
    y += 50.0 + 18.0;

    text.draw(c, "退出主机模式？", content_x, y, 25.0, TEXT, true);
    y += 31.0 + 10.0;

    for line in &lines {
        text.draw(c, line, content_x, y + 2.0, 14.0, MUTED, false);
        y += 22.0;
    }
    y += 24.0;

    // Actions row.
    let gap = 12.0;
    let choice_w = (content_w - gap) / 2.0;
    let choice_h = 46.0;
    draw_dialog_choice(
        c,
        text,
        content_x,
        y,
        choice_w,
        choice_h,
        "B",
        "继续游玩",
        false,
    );
    draw_dialog_choice(
        c,
        text,
        content_x + choice_w + gap,
        y,
        choice_w,
        choice_h,
        "A",
        "返回掌机模式",
        true,
    );
}

fn draw_dock_icon(c: &mut Canvas, x: f32, y: f32, color: [u8; 4]) {
    // 26x26 icon: rounded device + up arrow over a base line.
    c.stroke_rounded_rect(x + 8.0, y + 4.0, 10.0, 10.0, 2.0, 2.0, color);
    c.draw_line(x + 3.0, y + 21.0, x + 23.0, y + 21.0, 2.0, color);
    c.draw_line(x + 13.0, y + 15.0, x + 13.0, y + 21.0, 2.0, color);
    c.draw_line(x + 9.0, y + 18.5, x + 13.0, y + 15.0, 2.0, color);
    c.draw_line(x + 13.0, y + 15.0, x + 17.0, y + 18.5, 2.0, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_dialog_choice(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    key: &str,
    label: &str,
    danger: bool,
) {
    if danger {
        c.fill_rounded_rect(x, y, w, h, 13.0, [255, 95, 109, 38]);
        c.stroke_rounded_rect(x, y, w, h, 13.0, 1.0, [255, 95, 109, 133]);
    } else {
        c.fill_rounded_rect(x, y, w, h, 13.0, [255, 255, 255, 15]);
        c.stroke_rounded_rect(x, y, w, h, 13.0, 1.0, [255, 255, 255, 36]);
    }
    let label_color = if danger {
        [255, 192, 197, 255]
    } else {
        [233, 238, 245, 255]
    };
    let label_w = text.measure(label, 14.0);
    let total_w = 22.0 + 9.0 + label_w;
    let start_x = x + (w - total_w) / 2.0;
    let cy = y + h / 2.0;
    if danger {
        c.fill_circle(start_x + 11.0, cy, 11.0, [244, 247, 251, 255]);
        text.draw_centered(c, key, start_x + 11.0, cy, 11.0, [21, 26, 34, 255], true);
    } else {
        c.fill_circle(start_x + 11.0, cy, 11.0, [255, 255, 255, 18]);
        c.stroke_circle(start_x + 11.0, cy, 10.25, 1.5, [255, 255, 255, 87]);
        text.draw_centered(c, key, start_x + 11.0, cy, 11.0, [238, 242, 248, 255], true);
    }
    text.draw_left_centered(c, label, start_x + 31.0, cy, 14.0, label_color, true);
}
