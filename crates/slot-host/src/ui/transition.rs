//! Pre-rendered launch/exit transition assets for host mode.
//!
//! The TV desktop itself is rendered on demand (only when selection or clock
//! changes), while game enter/exit transitions animate at 60 Hz on the GPU.
//! To keep that animation cheap on the H700, the static artwork is composed
//! once when a game is launched into a few small textures; host_dock only
//! moves/scales/fades those layers.

use std::f32::consts::TAU;

use super::canvas::Canvas;
use super::library::{clock_text, HostPlatform, ViewMode};
use super::render::{self, RenderContext};
use super::{HostSession, GRID_COLUMNS, GRID_PAGE_SIZE};

pub const COVER_SIZE: f32 = 456.0;
pub const COVER_PAD: f32 = 12.0;
/// Launch-card cover rect on the 1280x720 host canvas.
pub const LAUNCH_RECT: [f32; 4] = [120.0, 132.0, COVER_SIZE, COVER_SIZE];
pub const BAND_W: u32 = 1280;
pub const BAND_H: u32 = 160;
pub const SHEEN_W: u32 = 120;
pub const SHEEN_H: u32 = 456;
pub const PROGRESS_W: u32 = 540;
pub const PROGRESS_TIP: u32 = 32;
pub const SPINNER_SIZE: u32 = 40;
pub const VIGNETTE_W: u32 = 640;
pub const VIGNETTE_H: u32 = 360;
pub const PULSE_PAD: f32 = 56.0;
pub const PULSE_SIZE: u32 = (COVER_SIZE as u32) + (PULSE_PAD as u32) * 2;

/// 启动卡淡入/飞入前奏的时长（秒）。主机启动的**第一帧**直接展示已经
/// 就位的启动卡与加载进度条，不等待这段前奏，避免核心打开阻塞首帧；
/// 之后的加载进度与最短展示时间都从首帧开始按这个时间轴延续。
pub const ENTER_CARD_S: f32 = 0.36;

/// 把「首帧已经展示后经过的秒数」换算成启动过渡绘制使用的
/// 时间轴：首帧（`elapsed == 0`）直接落在卡片完全就位、进度条可见的
/// [`ENTER_CARD_S`] 位置，后续帧继续从这个位置往前走。
pub fn enter_frame_time(elapsed_since_present: f32) -> f32 {
    ENTER_CARD_S + elapsed_since_present.max(0.0)
}

/// 启动卡是否已经至少展示了一个完整前奏时长，可以揭示游戏画面。
pub fn enter_reveal_ready(elapsed_since_present: f32) -> bool {
    elapsed_since_present >= ENTER_CARD_S
}

/// 启动卡上的加载进度：核心就绪后立即到 100%，否则从首帧的 8% 开始
/// 随时间逼近 92%。
pub fn enter_progress(t: f32, ready: bool) -> f32 {
    if ready {
        return 1.0;
    }
    let load_t = (t - ENTER_CARD_S).max(0.0);
    (0.08 + 0.84 * (1.0 - (-load_t / 0.85).exp())).min(0.92)
}

const CARD_X: f32 = 644.0;
const CARD_W: f32 = 540.0;
const CARD_ACCENT_X: f32 = 644.0;

const TEXT: [u8; 4] = [244, 247, 251, 255];
const MUTED: [u8; 4] = [166, 177, 192, 255];
const FAINT: [u8; 4] = [109, 121, 138, 255];
const CYAN: [u8; 4] = [53, 208, 224, 255];
const CYAN_SOFT: [u8; 4] = [156, 234, 242, 255];

#[derive(Debug, Clone)]
pub struct Layer {
    /// Logical layout size used by GPU draw lists.
    pub width: u32,
    pub height: u32,
    /// Physical texture size (1x at 720p, 1.5x at 1080p).
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub rgba: Vec<u8>,
}

impl Layer {
    pub fn from_canvas(canvas: Canvas) -> Self {
        Layer {
            width: canvas.width,
            height: canvas.height,
            pixel_width: canvas.pixel_width(),
            pixel_height: canvas.pixel_height(),
            rgba: canvas.into_rgba(),
        }
    }
}

pub struct HostTransitionAssets {
    /// 1280x720 opaque launch card background + right-column copy + top/bottom bars.
    pub card: Vec<u8>,
    /// 480x480 RGBA styled cover (content 456x456 + 12px pad) with rings/shadow.
    pub cover: Layer,
    /// 32x32 RGBA progress tip (soft cyan glow + bright core).
    pub progress_tip: Layer,
    /// 120x456 RGBA diagonal reflection band swept over the cover.
    pub sheen: Layer,
    /// 40x40 RGBA loading spinner ring (rotated on the GPU).
    pub spinner: Layer,
    /// 1280x160 RGBA horizontal TV-signal band.
    pub band: Layer,
    /// 640x360 RGBA edge vignette (stretched to 1280x720).
    pub vignette: Layer,
    /// 568x568 RGBA triple focus ring around a 456px cover slot.
    pub pulse: Layer,
    pub pill_return: Layer,
    pub pill_home: Layer,
    pub pill_cancel: Layer,
    /// Reveal-stage copy drawn over the dimmed launch card before the game cuts in.
    pub reveal_title: Layer,
    pub reveal_sub: Layer,
    /// "0%" .. "100%" labels, composited right-aligned above the `LOADING` row.
    pub percent: Vec<Layer>,
}

fn platform_pill(platform: HostPlatform) -> String {
    format!("{} · 主机模式", platform.display_name())
}

fn platform_subtitle(platform: HostPlatform) -> &'static str {
    match platform {
        HostPlatform::Gba => "GAME BOY ADVANCE · TV OUTPUT",
        HostPlatform::Gb => "GAME BOY · TV OUTPUT",
        HostPlatform::Gbc => "GAME BOY COLOR · TV OUTPUT",
        HostPlatform::Fc => "FAMICOM · TV OUTPUT",
        HostPlatform::Sfc => "SUPER FAMICOM · TV OUTPUT",
        HostPlatform::Md => "MEGA DRIVE · TV OUTPUT",
        HostPlatform::Arcade => "ARCADE · TV OUTPUT",
        HostPlatform::Neogeo => "NEO GEO · TV OUTPUT",
        HostPlatform::Ons => "ONSCRIPTER · TV OUTPUT",
    }
}

fn platform_watermark(platform: HostPlatform) -> &'static str {
    match platform {
        HostPlatform::Gba => "GBA",
        HostPlatform::Gb => "GB",
        HostPlatform::Gbc => "GBC",
        HostPlatform::Fc => "FC",
        HostPlatform::Sfc => "SFC",
        HostPlatform::Md => "MD",
        HostPlatform::Arcade => "ARCADE",
        HostPlatform::Neogeo => "NEO",
        HostPlatform::Ons => "ONS",
    }
}

/// Screen rectangle of the selected game's cover on the current desktop view.
pub fn selected_cover_rect(session: &HostSession) -> [f32; 4] {
    match session.view {
        ViewMode::Shelf => [64.0, 199.0, 304.0, 304.0],
        ViewMode::Grid => {
            let total = session.library.games().len();
            if total == 0 {
                return [64.0, 199.0, 304.0, 304.0];
            }
            let selected = session.selected.min(total - 1);
            let page_start = (selected / GRID_PAGE_SIZE) * GRID_PAGE_SIZE;
            let pos = selected - page_start;
            let row = pos / GRID_COLUMNS;
            let col = pos % GRID_COLUMNS;
            let (start_x, _) = render::grid_geometry();
            [
                start_x + col as f32 * (render::GRID_TILE + render::GRID_GAP_X),
                render::GRID_TOP + row as f32 * render::GRID_ROW_PITCH,
                render::GRID_TILE,
                render::GRID_TILE,
            ]
        }
    }
}

pub fn build_assets(session: &mut HostSession, ctx: &RenderContext<'_>) -> HostTransitionAssets {
    let scale = session.scale();
    let HostSession {
        library,
        selected,
        background,
        text,
        cover_cache,
        ..
    } = session;
    let total = library.games().len();
    let idx = (*selected).min(total.saturating_sub(1));
    let game = library.games().get(idx).cloned();

    let card = build_card(library, background, text, game.as_ref(), ctx, scale);
    let cover = match game.as_ref() {
        Some(game) => build_cover_layer(cover_cache, text, game, scale),
        None => Layer::from_canvas(Canvas::new_layer_scaled(
            (COVER_SIZE + COVER_PAD * 2.0) as u32,
            (COVER_SIZE + COVER_PAD * 2.0) as u32,
            scale,
        )),
    };

    let percent = (0..=10)
        .map(|step| {
            let label = format!("{}%", step * 10);
            let w = text.measure(&label, 12.0).ceil() as u32 + 4;
            let mut layer = Canvas::new_layer_scaled(w, 18, scale);
            text.draw_left_centered(&mut layer, &label, 1.0, 9.0, 12.0, [142, 155, 171, 255], true);
            Layer::from_canvas(layer)
        })
        .collect();

    HostTransitionAssets {
        card,
        cover,
        progress_tip: build_progress_tip(scale),
        sheen: build_sheen(scale),
        spinner: build_spinner(scale),
        band: build_band(scale),
        vignette: build_vignette(scale),
        pulse: build_pulse(scale),
        pill_return: build_pill(text, "正在返回主机桌面", PillIcon::Home, scale),
        pill_home: build_pill(text, "已返回主机桌面", PillIcon::Home, scale),
        pill_cancel: build_pill(text, "已取消启动", PillIcon::None, scale),
        reveal_title: text_layer(text, "游戏画面已就绪", 22.0, true, TEXT, scale),
        reveal_sub: text_layer(text, "正在进入游戏", 14.0, false, MUTED, scale),
        percent,
    }
}

fn text_layer(
    text: &mut super::text::TextRenderer,
    label: &str,
    px: f32,
    bold: bool,
    color: [u8; 4],
    scale: f32,
) -> Layer {
    let w = text.measure(label, px).ceil() as u32 + 8;
    let h = (px * 1.5).ceil() as u32;
    let mut c = Canvas::new_layer_scaled(w, h, scale);
    text.draw_left_centered(&mut c, label, 4.0, h as f32 * 0.5, px, color, bold);
    Layer::from_canvas(c)
}

fn build_card(
    library: &super::library::HostLibrary,
    background: &[u8],
    text: &mut super::text::TextRenderer,
    game: Option<&super::library::HostGame>,
    ctx: &RenderContext<'_>,
    scale: f32,
) -> Vec<u8> {
    let mut card = Canvas::from_rgba_scaled(1280, 720, scale, background.to_vec());

    // Soft spotlight behind the big cover on the left.
    let sx0 = (20.0 * scale).round() as i32;
    let sx1 = (680.0 * scale).round() as i32;
    let sy0 = (40.0 * scale).round() as i32;
    let sy1 = (680.0 * scale).round() as i32;
    for py in sy0..sy1 {
        let y = (py as f32 + 0.5) / scale - 0.5;
        let dy = (y + 0.5 - 360.0) / 330.0;
        for px in sx0..sx1 {
            let x = (px as f32 + 0.5) / scale - 0.5;
            let dx = (x + 0.5 - 348.0) / 340.0;
            let d = (dx * dx + dy * dy).sqrt();
            if d < 1.0 {
                let a = ((1.0 - d).powi(2) * 46.0).round() as u8;
                if a > 0 {
                    card.blend_pixel(px, py, 53, 208, 224, a);
                }
            }
        }
    }

    let target = render::target_label(ctx.target);
    let clock = clock_text(ctx.now_secs, library.utc_offset_min);
    let render_height = (720.0 * scale).round() as u32;
    render::draw_topbar(&mut card, text, &target, &clock, render_height, ctx);

    let platform = game.map(|g| g.platform).unwrap_or(HostPlatform::Gba);
    let title = game.map(|g| g.title.clone()).unwrap_or_default();
    let core = game
        .map(|g| library.current_core(&g.stem).name)
        .unwrap_or("mGBA");

    // Oversize translucent platform watermark, right-aligned to the copy column.
    let mark = platform_watermark(platform);
    let mark_w = text.measure(mark, 120.0);
    text.draw(
        &mut card,
        mark,
        1184.0 - mark_w,
        74.0,
        120.0,
        [244, 247, 251, 16],
        false,
    );

    // Platform pill.
    let pill_text = platform_pill(platform);
    let pill_w = 12.0 + 7.0 + 8.0 + text.measure(&pill_text, 13.0) + 12.0;
    card.fill_rounded_rect(CARD_X, 169.0, pill_w, 34.0, 17.0, [53, 208, 224, 26]);
    card.stroke_rounded_rect(CARD_X, 169.0, pill_w, 34.0, 17.0, 1.0, [53, 208, 224, 77]);
    card.fill_circle(CARD_X + 15.5, 186.0, 3.5, CYAN);
    text.draw_left_centered(&mut card, &pill_text, CARD_X + 27.0, 186.0, 13.0, CYAN_SOFT, true);

    // Console / output subtitle.
    text.draw(
        &mut card,
        platform_subtitle(platform),
        CARD_X,
        226.0,
        13.0,
        [142, 155, 171, 255],
        false,
    );

    // Title: shrink then truncate so long names never collide with the watermark.
    let mut title_px = 76.0_f32;
    let fitted_title = loop {
        if text.measure(&title, title_px) <= CARD_W || title_px <= 40.0 {
            break text.fit(&title, title_px, CARD_W);
        }
        title_px -= 4.0;
    };
    let title_top = 272.0 + (76.0 - title_px) * 0.38;
    text.draw(&mut card, &fitted_title, CARD_X, title_top, title_px, TEXT, true);

    // Divider + cyan accent.
    card.fill_rect(CARD_X, 388.0, CARD_W, 1.0, [255, 255, 255, 26]);
    card.fill_rounded_rect(CARD_ACCENT_X, 386.5, 46.0, 3.0, 1.5, [53, 208, 224, 230]);

    // Status row: spinner is drawn dynamically at (653, 434).
    text.draw_left_centered(&mut card, "正在启动", 680.0, 434.0, 21.0, TEXT, true);

    // Core chip, right-aligned.
    let core_label = format!("核心 {core}");
    let core_w = text.measure(&core_label, 12.0) + 22.0;
    let core_x = 1184.0 - core_w;
    card.fill_rounded_rect(core_x, 421.0, core_w, 26.0, 8.0, [255, 255, 255, 14]);
    card.stroke_rounded_rect(core_x, 421.0, core_w, 26.0, 8.0, 1.0, [255, 255, 255, 23]);
    text.draw_centered(&mut card, &core_label, core_x + core_w / 2.0, 434.0, 12.0, [197, 206, 219, 255], false);

    // Description.
    text.draw(
        &mut card,
        "正在把游戏画面接入电视 · 请稍候",
        CARD_X,
        478.0,
        13.0,
        MUTED,
        false,
    );

    // Progress track (fill is a GPU layer drawn on top).
    card.fill_rounded_rect(CARD_X, 556.0, CARD_W, 4.0, 2.0, [255, 255, 255, 38]);

    // Loading label with a small TV glyph.
    card.stroke_rounded_rect(648.5, 578.0, 12.0, 9.5, 2.0, 1.2, FAINT);
    card.fill_rect(652.5, 589.0, 4.0, 1.6, FAINT);
    card.fill_rect(650.0, 590.4, 9.0, 1.2, FAINT);
    text.draw_left_centered(&mut card, "LOADING", 668.0, 583.0, 11.0, FAINT, true);

    // Bottom bar.
    card.fill_gradient_v(
        0.0,
        648.0,
        1280.0,
        72.0,
        [12, 15, 21, 51],
        [11, 14, 19, 184],
    );
    card.fill_rect(0.0, 648.0, 1280.0, 1.0, [255, 255, 255, 19]);
    text.draw_left_centered(&mut card, "linkSlot · TV MODE", 48.0, 684.0, 13.0, [150, 160, 175, 255], false);
    let spec = "1280×720 · 60Hz";
    let spec_w = text.measure(spec, 12.0);
    text.draw_left_centered(&mut card, spec, 1232.0 - spec_w, 684.0, 12.0, [110, 121, 136, 255], false);

    // Subtle B-cancel key hint above the bottom bar, centered.
    let hint = "B 取消";
    let hint_w = text.measure(hint, 11.0) + 18.0;
    let hint_x = 640.0 - hint_w / 2.0;
    card.fill_rounded_rect(hint_x, 670.0, hint_w, 24.0, 12.0, [255, 255, 255, 14]);
    card.stroke_rounded_rect(hint_x, 670.0, hint_w, 24.0, 12.0, 1.0, [255, 255, 255, 24]);
    text.draw_centered(&mut card, hint, 640.0, 682.0, 11.0, [166, 177, 192, 255], false);

    card.into_rgba()
}

fn build_cover_layer(
    cover_cache: &mut std::collections::HashMap<
        std::path::PathBuf,
        Option<crate::image::DecodedImage>,
    >,
    text: &mut super::text::TextRenderer,
    game: &super::library::HostGame,
    scale: f32,
) -> Layer {
    let side = (COVER_SIZE + COVER_PAD * 2.0) as u32;
    let mut c = Canvas::new_layer_scaled(side, side, scale);
    let x = COVER_PAD;
    let y = COVER_PAD;
    let size = COVER_SIZE;
    let radius = 30.0;

    // Halo + drop shadow.
    c.fill_rounded_rect(x - 4.0, y - 4.0, size + 8.0, size + 8.0, radius + 4.0, [53, 208, 224, 48]);
    c.fill_rounded_rect(x, y + 10.0, size, size, radius, [0, 0, 0, 125]);

    let image = render::load_cover(cover_cache, game.cover.as_deref());
    if let Some(img) = image {
        c.draw_image_rounded(img, x, y, size, size, radius);
        c.overlay_gradient_rounded(
            x,
            y,
            size,
            size,
            radius,
            [7, 10, 16, 0],
            [7, 10, 16, 60],
        );
    } else {
        render::draw_placeholder(&mut c, text, &game.title, game.platform, x, y, size, radius, true);
    }

    c.stroke_rounded_rect(x, y, size, size, radius, 3.0, [246, 249, 252, 240]);
    c.stroke_rounded_rect(
        x - 3.5,
        y - 3.5,
        size + 7.0,
        size + 7.0,
        radius + 3.5,
        1.6,
        [53, 208, 224, 190],
    );
    Layer::from_canvas(c)
}

fn build_progress_tip(scale: f32) -> Layer {
    let mut c = Canvas::new_layer_scaled(PROGRESS_TIP, PROGRESS_TIP, scale);
    let center = PROGRESS_TIP as f32 * 0.5;
    c.fill_circle(center, center, 9.0, [53, 208, 224, 36]);
    c.fill_circle(center, center, 5.2, [232, 251, 255, 255]);
    c.fill_circle(center, center, 2.4, [255, 255, 255, 255]);
    Layer::from_canvas(c)
}

fn build_sheen(scale: f32) -> Layer {
    let mut c = Canvas::new_layer_scaled(SHEEN_W, SHEEN_H, scale);
    let pw = c.pixel_width();
    let ph = c.pixel_height();
    for py in 0..ph {
        let fy = (py as f32 + 0.5) / scale;
        let edge_y = smoothstep(0.0, 26.0, fy)
            * (1.0 - smoothstep(SHEEN_H as f32 - 26.0, SHEEN_H as f32, fy));
        let cx = SHEEN_W as f32 * 0.5 + (fy - SHEEN_H as f32 * 0.5) * 0.16;
        for px in 0..pw {
            let x = (px as f32 + 0.5) / scale;
            let dx = (x - cx) / 42.0;
            let a = (-dx * dx).exp() * 0.24 * edge_y;
            let alpha = (a * 255.0).round() as u8;
            if alpha > 0 {
                let idx = ((py * pw + px) * 4) as usize;
                c.rgba[idx] = 255;
                c.rgba[idx + 1] = 255;
                c.rgba[idx + 2] = 255;
                c.rgba[idx + 3] = alpha;
            }
        }
    }
    Layer::from_canvas(c)
}

fn build_spinner(scale: f32) -> Layer {
    let mut c = Canvas::new_layer_scaled(SPINNER_SIZE, SPINNER_SIZE, scale);
    let center = SPINNER_SIZE as f32 * 0.5;
    for i in 0..10 {
        let angle = i as f32 / 10.0 * TAU - TAU * 0.25;
        let x = center + angle.cos() * 9.4;
        let y = center + angle.sin() * 9.4;
        let bright = i as f32 / 9.0;
        let alpha = (42.0 + bright * 196.0).round() as u8;
        c.fill_circle(x, y, 1.7, [156, 234, 242, alpha]);
    }
    Layer::from_canvas(c)
}

fn build_band(scale: f32) -> Layer {
    let mut c = Canvas::new_layer_scaled(BAND_W, BAND_H, scale);
    let pw = c.pixel_width();
    let ph = c.pixel_height();
    let cy = BAND_H as f32 * 0.5;
    for py in 0..ph {
        let y = (py as f32 + 0.5) / scale;
        let dy = y - cy;
        let core = (-(dy * dy) / (2.0 * 1.25 * 1.25)).exp();
        let glow = (-(dy * dy) / (2.0 * 8.5 * 8.5)).exp();
        let halo = (-(dy * dy) / (2.0 * 30.0 * 30.0)).exp();
        let level = (core * 0.97 + glow * 0.38 + halo * 0.10).min(1.0);
        if level < 0.003 {
            continue;
        }
        let alpha_y = (level * 255.0).round() as u8;
        let white = core.min(1.0);
        let r = (178.0 + 76.0 * white).min(255.0) as u8;
        let g = (236.0 + 18.0 * white).min(255.0) as u8;
        let b = (247.0 + 8.0 * white).min(255.0) as u8;
        for px in 0..pw {
            let fx = (px as f32 + 0.5) / scale;
            // Softly fade both ends like a CRT signal line.
            let edge = smoothstep(110.0, 205.0, fx) * (1.0 - smoothstep(1075.0, 1170.0, fx));
            let a = (alpha_y as f32 * edge).round() as u8;
            if a > 0 {
                let idx = ((py * pw + px) * 4) as usize;
                c.rgba[idx] = r;
                c.rgba[idx + 1] = g;
                c.rgba[idx + 2] = b;
                c.rgba[idx + 3] = a;
            }
        }
    }
    Layer::from_canvas(c)
}

fn build_vignette(scale: f32) -> Layer {
    let mut c = Canvas::new_layer_scaled(VIGNETTE_W, VIGNETTE_H, scale);
    let pw = c.pixel_width();
    let ph = c.pixel_height();
    for py in 0..ph {
        let ny = ((py as f32 + 0.5) / ph as f32) * 2.0 - 1.0;
        for px in 0..pw {
            let nx = ((px as f32 + 0.5) / pw as f32) * 2.0 - 1.0;
            let d = (nx * nx + ny * ny).sqrt();
            let a = 0.68 * ((d - 0.42) / 0.92).clamp(0.0, 1.0).powf(1.5);
            let alpha = (a * 255.0).round() as u8;
            let idx = ((py * pw + px) * 4) as usize;
            c.rgba[idx] = 3;
            c.rgba[idx + 1] = 5;
            c.rgba[idx + 2] = 9;
            c.rgba[idx + 3] = alpha;
        }
    }
    Layer::from_canvas(c)
}

fn build_pulse(scale: f32) -> Layer {
    let mut c = Canvas::new_layer_scaled(PULSE_SIZE, PULSE_SIZE, scale);
    for (offset, alpha) in [(14.0, 88.0), (28.0, 58.0), (44.0, 32.0)] {
        let x = PULSE_PAD - offset;
        let y = PULSE_PAD - offset;
        let side = COVER_SIZE + offset * 2.0;
        c.stroke_rounded_rect(
            x,
            y,
            side,
            side,
            30.0 + offset,
            2.4,
            [53, 208, 224, alpha as u8],
        );
    }
    Layer::from_canvas(c)
}

enum PillIcon {
    Home,
    None,
}

fn build_pill(
    text: &mut super::text::TextRenderer,
    label: &str,
    icon: PillIcon,
    scale: f32,
) -> Layer {
    let label_w = text.measure(label, 14.0);
    let icon_w = match icon {
        PillIcon::Home => 24.0,
        PillIcon::None => 8.0,
    };
    let width = (14.0 + 7.0 + icon_w + label_w + 18.0).ceil();
    let mut c = Canvas::new_layer_scaled(width as u32, 40, scale);
    c.fill_rounded_rect(0.5, 0.5, width - 1.0, 39.0, 19.5, [12, 16, 22, 224]);
    c.stroke_rounded_rect(0.5, 0.5, width - 1.0, 39.0, 19.5, 1.0, [255, 255, 255, 36]);

    c.fill_circle(17.5, 20.0, 3.0, CYAN);
    let text_x = match icon {
        PillIcon::Home => {
            // Small house glyph: roof + body + door.
            c.draw_line(27.5, 20.5, 34.0, 14.5, 1.6, CYAN_SOFT);
            c.draw_line(34.0, 14.5, 40.5, 20.5, 1.6, CYAN_SOFT);
            c.stroke_rounded_rect(29.0, 20.0, 10.0, 9.0, 1.5, 1.5, CYAN_SOFT);
            c.fill_rect(32.8, 23.5, 2.4, 5.5, CYAN_SOFT);
            48.0
        }
        PillIcon::None => 28.0,
    };
    text.draw_left_centered(
        &mut c,
        label,
        text_x,
        20.0,
        14.0,
        [238, 243, 250, 255],
        true,
    );
    Layer::from_canvas(c)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if (a - b).abs() < f32::EPSILON {
        return if x >= b { 1.0 } else { 0.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_copy_covers_every_host_platform() {
        for platform in HostPlatform::ALL {
            assert!(
                platform_subtitle(platform).ends_with("TV OUTPUT"),
                "{platform:?} needs a transition subtitle"
            );
            assert!(!platform_watermark(platform).is_empty());
            assert!(platform_pill(platform).contains(platform.display_name()));
        }
        assert_eq!(platform_subtitle(HostPlatform::Gb), "GAME BOY · TV OUTPUT");
        assert_eq!(
            platform_subtitle(HostPlatform::Gbc),
            "GAME BOY COLOR · TV OUTPUT"
        );
        assert_eq!(
            platform_subtitle(HostPlatform::Sfc),
            "SUPER FAMICOM · TV OUTPUT"
        );
        assert_eq!(platform_subtitle(HostPlatform::Md), "MEGA DRIVE · TV OUTPUT");
        assert_eq!(platform_watermark(HostPlatform::Gbc), "GBC");
        assert_eq!(platform_watermark(HostPlatform::Sfc), "SFC");
        assert_eq!(platform_watermark(HostPlatform::Md), "MD");
    }

    #[test]
    fn first_enter_frame_already_shows_the_launch_card_and_progress() {
        let first = enter_frame_time(0.0);
        assert_eq!(first, ENTER_CARD_S);
        // 首帧卡片已经淡入完成（card = smooth01((t - 0.10) / 0.26) = 1.0），
        // 进度条不是 0，而是已经可见的起步值。
        let card_x = (first - 0.10) / (ENTER_CARD_S - 0.10);
        assert!((card_x - 1.0).abs() < 1e-6);
        let p = enter_progress(first, false);
        assert!((0.08..0.12).contains(&p), "first-frame progress was {p}");
        assert!(enter_progress(first, true) == 1.0);
    }

    #[test]
    fn enter_hold_and_progress_follow_the_first_presented_frame() {
        assert!(!enter_reveal_ready(0.0));
        assert!(!enter_reveal_ready(ENTER_CARD_S - 0.01));
        assert!(enter_reveal_ready(ENTER_CARD_S));
        assert!(enter_frame_time(0.25) > ENTER_CARD_S);
        let early = enter_progress(enter_frame_time(0.0), false);
        let later = enter_progress(enter_frame_time(0.5), false);
        assert!(later > early, "loading progress must advance while loading");
    }
}
