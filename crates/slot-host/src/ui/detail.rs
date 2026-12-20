//! Host-mode game detail page (opened by A on the TV library).
//!
//! Layout follows `mydock/linkdock-host-game-detail-design.md` /
//! `linkdock-host-game-detail.html` in logical 1280x720 coordinates.  The
//! session owns the interaction state; this module renders the page and keeps
//! the video-frame plumbing in one place.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::image::DecodedImage;

use super::canvas::Canvas;
use super::library::{
    format_duration, format_last_played, format_saved_ago, HostGame, HostLibrary,
};
use super::render::{self, RenderContext, HEIGHT, WIDTH};
use super::text::TextRenderer;
use super::HostSession;

const TEXT: [u8; 4] = [244, 247, 251, 255];
const MUTED: [u8; 4] = [156, 168, 185, 255];
const FAINT: [u8; 4] = [127, 141, 161, 255];
const CYAN: [u8; 4] = [53, 208, 224, 255];
const CYAN_SOFT: [u8; 4] = [156, 234, 242, 255];
const GREEN: [u8; 4] = [75, 220, 134, 255];

pub const INTRO_FONT_PX: f32 = 13.33;
pub const INTRO_LINE_HEIGHT: f32 = 22.9;
pub const INTRO_MAX_WIDTH: f32 = 780.0;
pub const INTRO_VISIBLE_LINES: usize = 4;
pub const INTRO_SCROLL_STEP: usize = 3;
/// Decode budget for the TV detail card.  Web uploads are capped at 640x480;
/// 640x360 keeps 16:9 clips crisp at 1080p output without huge memory use.
pub const VIDEO_MAX_W: u32 = 640;
pub const VIDEO_MAX_H: u32 = 360;

const VIDEO_CARD_X: f32 = 365.33;
const VIDEO_CARD_Y: f32 = 158.67;
const VIDEO_CARD_W: f32 = 506.67;
const VIDEO_CARD_H: f32 = 285.33;
const VIDEO_CARD_RADIUS: f32 = 18.67;
// The video card's drop shadow extends 4 px left/right and 20 px down. The
// intro card starts at y = 461.33 and paints over the bottom of that shadow,
// so the cached overlay stops exactly at the intro card's top edge.
const VIDEO_LAYER_X: f32 = VIDEO_CARD_X - 4.0;
const VIDEO_LAYER_Y: f32 = 157.67;
const VIDEO_LAYER_W: f32 = VIDEO_CARD_W + 8.0;
const VIDEO_LAYER_H: f32 = 461.33 - VIDEO_LAYER_Y;

/// Cropped transparent layer for the detail page's video card. The host loop
/// keeps the rest of the page in a cached base texture and only refreshes this
/// small texture while a clip is playing.
pub struct DetailVideoLayer {
    pub rgba: Vec<u8>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

/// Snapshot handed to the host loop so it can manage the streaming decoder
/// without reaching into `HostSession` internals.
#[derive(Clone, Debug)]
pub struct DetailVideoRequest {
    pub path: PathBuf,
    pub playing: bool,
    pub has_frame: bool,
    pub failed: bool,
}

#[derive(Clone, Debug)]
pub struct DetailVideoFrame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Installation state of an ONS card on the host detail page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnsState {
    Installed,
    Pending,
    Incomplete,
}

/// Interaction state for the currently open game detail page.
#[derive(Clone, Debug)]
pub struct DetailState {
    pub game: HostGame,
    pub core_name: String,
    /// `Some` when this is an ONS card (no quick-save / restart choice).
    pub ons_state: Option<OnsState>,
    /// Timestamp of the auto-resume state, resolved when the page opens.
    pub quick_save_at: Option<u64>,
    /// 0 = 继续游戏 (instant save), 1 = 重新开始.  When no quick save exists
    /// the cursor starts on 1 and option 0 is rendered disabled.
    pub cursor: usize,
    pub intro_max_scroll: usize,
    pub intro_scroll: usize,
    pub video_playing: bool,
    pub video_ended: bool,
    pub video_failed: bool,
    pub video_frame: Option<DetailVideoFrame>,
    pub video_elapsed_ms: u64,
    pub video_total_ms: u64,
}

impl DetailState {
    pub fn new(library: &HostLibrary, game: HostGame, text: &TextRenderer) -> Self {
        let ons_state = if game.platform.is_ons() {
            Some(match slot_store::ons_game_state(&library.root, &game.stem) {
                slot_store::OnsGameState::Installed { .. } => OnsState::Installed,
                slot_store::OnsGameState::Pending { .. } => OnsState::Pending,
                slot_store::OnsGameState::Incomplete { .. } => OnsState::Incomplete,
            })
        } else {
            None
        };
        let quick_save_at = if game.platform.is_ons() {
            None
        } else {
            library.quick_save_at(game.platform, &game.stem)
        };
        let lines = wrap_intro_lines(text, game.intro.as_deref().unwrap_or(""));
        let intro_max_scroll = lines.len().saturating_sub(INTRO_VISIBLE_LINES);
        Self {
            core_name: library.current_core_for(game.platform, &game.stem).name.to_string(),
            ons_state,
            game,
            quick_save_at,
            cursor: if quick_save_at.is_some() { 0 } else { 1 },
            intro_max_scroll,
            intro_scroll: 0,
            video_playing: false,
            video_ended: false,
            video_failed: false,
            video_frame: None,
            video_elapsed_ms: 0,
            video_total_ms: 0,
        }
    }

    pub fn has_quick_save(&self) -> bool {
        self.quick_save_at.is_some()
    }

    pub fn is_ons(&self) -> bool {
        self.ons_state.is_some()
    }

    pub fn selected_clean(&self) -> bool {
        self.is_ons() || self.cursor == 1 || !self.has_quick_save()
    }

    pub fn video_available(&self) -> bool {
        self.game.video.is_some() && !self.video_failed
    }

    pub fn video_path(&self) -> Option<&PathBuf> {
        self.game.video.as_ref()
    }

    /// Toggle X playback.  Finishing a clip leaves the last frame on screen;
    /// pressing X again rewinds to the poster and restarts the stream.
    pub fn toggle_video(&mut self) -> bool {
        if !self.video_available() {
            return false;
        }
        if self.video_ended {
            self.video_ended = false;
            self.video_playing = true;
            self.video_frame = None;
            self.video_elapsed_ms = 0;
        } else {
            self.video_playing = !self.video_playing;
        }
        true
    }

    pub fn pause_video(&mut self) {
        self.video_playing = false;
    }

    pub fn scroll_intro(&mut self, delta: isize) -> bool {
        if self.intro_max_scroll == 0 {
            return false;
        }
        let next = (self.intro_scroll as isize + delta)
            .clamp(0, self.intro_max_scroll as isize) as usize;
        if next == self.intro_scroll {
            return false;
        }
        self.intro_scroll = next;
        true
    }

    pub fn set_video_frame(&mut self, rgba: Vec<u8>, width: u32, height: u32) {
        self.video_frame = Some(DetailVideoFrame {
            rgba,
            width,
            height,
        });
    }

    pub fn set_video_progress(&mut self, elapsed_ms: u64, total_ms: u64) {
        self.video_elapsed_ms = elapsed_ms;
        if total_ms > 0 {
            self.video_total_ms = total_ms;
        }
    }

    pub fn finish_video(&mut self, elapsed_ms: u64, total_ms: u64) {
        self.video_playing = false;
        self.video_ended = true;
        let total = if total_ms > 0 { total_ms } else { elapsed_ms };
        self.video_total_ms = total;
        self.video_elapsed_ms = total;
    }

    pub fn fail_video(&mut self) {
        self.video_playing = false;
        self.video_ended = false;
        self.video_failed = true;
        self.video_frame = None;
    }

    pub fn video_progress(&self) -> f32 {
        if self.video_total_ms == 0 {
            return 0.0;
        }
        (self.video_elapsed_ms as f32 / self.video_total_ms as f32).clamp(0.0, 1.0)
    }
}

pub fn wrap_intro_lines(text: &TextRenderer, intro: &str) -> Vec<String> {
    let trimmed = intro.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    text.wrap(trimmed, INTRO_FONT_PX, INTRO_MAX_WIDTH, 400)
}

fn clock_mmss(ms: u64) -> String {
    let total = (ms + 500) / 1000;
    format!("{:02}:{:02}", total / 60, total % 60)
}

pub fn draw_detail_body(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
    detail: &DetailState,
    ctx: &RenderContext<'_>,
) {
    draw_detail_body_inner(c, text, library, cover_cache, detail, ctx, true);
}

/// Draw the detail page without the video card; paired with the cropped video
/// layer so GPU composition produces the same page without a full CPU redraw
/// on every video frame.
pub fn draw_detail_body_without_video(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
    detail: &DetailState,
    ctx: &RenderContext<'_>,
) {
    draw_detail_body_inner(c, text, library, cover_cache, detail, ctx, false);
}

fn draw_detail_body_inner(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
    detail: &DetailState,
    ctx: &RenderContext<'_>,
    include_video: bool,
) {
    draw_page_head(c, text);
    draw_cover(c, text, detail, cover_cache);
    draw_title_row(c, text, detail);
    draw_info_card(c, text, library, detail, ctx.now_secs);
    if include_video {
        draw_video_card(c, text, detail, cover_cache);
    }
    draw_launch_panel(c, text, detail, ctx.now_secs, library.utc_offset_min);
    draw_intro_card(c, text, detail);
    draw_detail_bottombar(c, text, detail);
}

/// Render only the video card as a transparent, cropped layer in logical
/// 1280x720 coordinates for GPU composition over a cached detail-page base.
pub(crate) fn render_video_layer(session: &mut HostSession) -> Option<DetailVideoLayer> {
    let scale = session.scale();
    let HostSession {
        detail,
        text,
        cover_cache,
        ..
    } = session;
    let detail = detail.as_ref()?;
    let sx = (VIDEO_LAYER_X * scale).round() as u32;
    let sy = (VIDEO_LAYER_Y * scale).round() as u32;
    let pixel_w = (VIDEO_LAYER_W * scale).round() as u32;
    let pixel_h = (VIDEO_LAYER_H * scale).round() as u32;
    let mut layer =
        Canvas::new_layer_region_scaled(WIDTH, HEIGHT, scale, sx, sy, pixel_w, pixel_h);
    draw_video_card(&mut layer, text, detail, cover_cache);
    let (backing_w, backing_h) = layer.backing_size();
    // Keep the GPU quad on exact physical pixel boundaries so the cropped
    // texture maps 1:1 without a sub-pixel bilinear blur.
    Some(DetailVideoLayer {
        rgba: layer.into_rgba(),
        x: sx as f32 / scale,
        y: sy as f32 / scale,
        w: backing_w as f32 / scale,
        h: backing_h as f32 / scale,
        pixel_w: backing_w,
        pixel_h: backing_h,
    })
}

fn draw_page_head(c: &mut Canvas, text: &mut TextRenderer) {
    text.draw(c, "游戏详情", 60.0, 92.0, 28.0, TEXT, true);
    text.draw(
        c,
        "查看游戏简介与演示视频，选择本次启动方式",
        60.0,
        132.0,
        12.0,
        MUTED,
        false,
    );

    // Breadcrumb pill on the right.
    let left = "游戏库";
    let slash = "/";
    let right = "游戏详情";
    let lw = text.measure(left, 10.0);
    let sw = text.measure(slash, 10.0);
    let rw = text.measure(right, 10.0);
    let w = 10.67 + lw + 5.33 + sw + 5.33 + rw + 10.67;
    let x = 1220.0 - w;
    let y = 105.3;
    c.fill_rounded_rect(x, y, w, 24.0, 12.0, [255, 255, 255, 7]);
    c.stroke_rounded_rect(x, y, w, 24.0, 12.0, 1.0, [255, 255, 255, 23]);
    let cy = y + 12.0;
    let mut pen = x + 10.67;
    text.draw_left_centered(c, left, pen, cy, 10.0, [149, 164, 184, 255], false);
    pen += lw + 5.33;
    text.draw_left_centered(c, slash, pen, cy, 10.0, FAINT, false);
    pen += sw + 5.33;
    text.draw_left_centered(c, right, pen, cy, 10.0, [203, 213, 226, 255], true);
}

fn draw_cover(
    c: &mut Canvas,
    text: &mut TextRenderer,
    detail: &DetailState,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
) {
    let (x, y, w, h, radius) = (60.0, 158.67, 266.67, 266.67, 20.0);
    c.fill_rounded_rect(x - 5.0, y - 5.0, w + 10.0, h + 10.0, radius + 5.0, [53, 208, 224, 16]);
    c.fill_rounded_rect(x - 2.0, y + 10.0, w + 4.0, h + 8.0, radius + 2.0, [0, 0, 0, 92]);
    c.fill_rounded_rect(x, y + 6.0, w, h, radius, [0, 0, 0, 120]);

    let image = render::load_cover(cover_cache, detail.game.cover.as_deref());
    if let Some(img) = image {
        c.draw_image_rounded(img, x, y, w, h, radius);
        c.overlay_gradient_rounded(x, y, w, h, radius, [7, 10, 16, 0], [7, 10, 16, 42]);
    } else {
        c.fill_rounded_rect(x, y, w, h, radius, [28, 35, 49, 255]);
        c.overlay_gradient_rounded(
            x,
            y,
            w,
            h,
            radius,
            [43, 54, 73, 255],
            [18, 24, 34, 255],
        );
        let monogram: String = detail.game.title.chars().take(2).collect();
        text.draw_centered(
            c,
            &monogram,
            x + w / 2.0,
            y + h / 2.0 - 4.0,
            74.0,
            [143, 155, 172, 255],
            false,
        );
        text.draw(
            c,
            detail.game.platform.label(),
            x + 20.0,
            y + h - 32.0,
            13.33,
            [125, 138, 158, 255],
            false,
        );
    }
    // Inner hairline + bright outer frame, matching the design's cover card.
    c.stroke_rounded_rect(x + 9.33, y + 9.33, w - 18.67, h - 18.67, 13.33, 1.0, [255, 255, 255, 18]);
    c.stroke_rounded_rect(x, y, w, h, radius, 2.0, [246, 249, 252, 235]);
}

fn draw_title_row(c: &mut Canvas, text: &mut TextRenderer, detail: &DetailState) {
    let tag = detail.game.platform.label();
    let tag_font = 12.0;
    let tag_w = text.measure(tag, tag_font) + 17.33;
    let tag_h = 21.33;
    let title_max = 266.67 - tag_w - 9.33;
    let title = text.fit(&detail.game.title, 29.33, title_max.max(40.0));
    let title_w = text.measure(&title, 29.33);
    text.draw(c, &title, 60.0, 440.0, 29.33, TEXT, true);

    let tag_x = 60.0 + title_w + 9.33;
    let tag_y = 444.0;
    c.fill_rounded_rect(tag_x, tag_y, tag_w, tag_h, 6.67, [53, 208, 224, 26]);
    c.stroke_rounded_rect(tag_x, tag_y, tag_w, tag_h, 6.67, 1.0, [53, 208, 224, 115]);
    text.draw_centered(
        c,
        tag,
        tag_x + tag_w / 2.0,
        tag_y + tag_h / 2.0,
        12.0,
        CYAN_SOFT,
        false,
    );

    let play = if detail.game.playtime_seconds > 0 {
        format!("已游玩 {}", format_duration(detail.game.playtime_seconds))
    } else {
        "尚未游玩".to_string()
    };
    let meta = format!(
        "{} · 核心 {} · {}",
        detail.game.platform.display_name(),
        detail.core_name,
        play
    );
    let meta = text.fit(&meta, 12.67, 266.67);
    text.draw(c, &meta, 60.0, 485.33, 12.67, [155, 169, 188, 255], false);
}

fn draw_info_card(
    c: &mut Canvas,
    text: &mut TextRenderer,
    library: &HostLibrary,
    detail: &DetailState,
    now_secs: u64,
) {
    let (x, y, w, h, radius) = (60.0, 524.0, 266.67, 92.0, 14.67);
    c.fill_rounded_rect(x - 2.0, y + 8.0, w + 4.0, h + 4.0, radius + 2.0, [0, 0, 0, 46]);
    c.fill_rounded_rect(x, y, w, h, radius, [19, 26, 37, 228]);
    c.overlay_gradient_rounded(
        x,
        y,
        w,
        h,
        radius,
        [24, 32, 45, 232],
        [15, 21, 31, 220],
    );
    c.stroke_rounded_rect(x, y, w, h, radius, 1.0, [255, 255, 255, 22]);

    let pad_x = 16.0;
    let pad_y = 12.0;
    let col_w = (w - pad_x * 2.0 - 12.0) / 2.0;
    let row_ys = [y + pad_y, y + pad_y + 41.0];

    let last_text = match detail.game.last_played_at {
        Some(last) => format_last_played(last, now_secs, library.utc_offset_min),
        None => "尚未启动".to_string(),
    };
    let save_text = match (detail.ons_state, detail.quick_save_at) {
        (Some(OnsState::Installed), _) => "游戏内保存".to_string(),
        (Some(OnsState::Pending), _) => "待安装".to_string(),
        (Some(OnsState::Incomplete), _) => "不完整".to_string(),
        (None, Some(saved)) => {
            format!("可用 · {}", format_saved_ago(saved, now_secs, library.utc_offset_min))
        }
        (None, None) => "暂无即时存档".to_string(),
    };
    let save_label = if detail.is_ons() { "安装状态" } else { "即时存档" };
    let cells = [
        ("游戏平台", detail.game.platform.display_name().to_string()),
        ("当前核心", detail.core_name.clone()),
        ("上次启动", last_text),
        (save_label, save_text),
    ];
    for (i, (label, value)) in cells.iter().enumerate() {
        let col = i % 2;
        let row = i / 2;
        let cx = x + pad_x + col as f32 * (col_w + 12.0);
        let top = row_ys[row];
        text.draw(c, label, cx, top, 8.67, FAINT, false);
        let value_y = top + 14.0;
        if i == 3 {
            let dot = match detail.ons_state {
                Some(OnsState::Installed) => GREEN,
                Some(OnsState::Pending) => [245, 179, 80, 255],
                Some(OnsState::Incomplete) => [235, 110, 110, 255],
                None if detail.has_quick_save() => GREEN,
                None => [102, 115, 135, 255],
            };
            c.fill_circle(cx + 3.5, value_y + 7.0, 2.6, dot);
            let value = text.fit(value, 11.67, col_w - 10.0);
            text.draw_left_centered(c, &value, cx + 9.5, value_y + 7.0, 11.67, [223, 231, 241, 255], false);
        } else {
            let value = text.fit(value, 12.0, col_w);
            text.draw(c, &value, cx, value_y, 12.0, [223, 231, 241, 255], false);
        }
    }
}

fn draw_video_icon(c: &mut Canvas, x: f32, cy: f32, color: [u8; 4]) {
    c.stroke_rounded_rect(x, cy - 5.0, 12.0, 10.0, 2.0, 1.2, color);
    c.fill_polygon(
        &[(x + 4.6, cy - 2.7), (x + 4.6, cy + 2.7), (x + 8.6, cy)],
        color,
    );
}

fn draw_video_card(
    c: &mut Canvas,
    text: &mut TextRenderer,
    detail: &DetailState,
    cover_cache: &mut HashMap<PathBuf, Option<DecodedImage>>,
) {
    let (x, y, w, h, radius) = (
        VIDEO_CARD_X,
        VIDEO_CARD_Y,
        VIDEO_CARD_W,
        VIDEO_CARD_H,
        VIDEO_CARD_RADIUS,
    );
    if !detail.video_available() {
        c.fill_rounded_rect(x, y, w, h, radius, [17, 24, 35, 210]);
        c.overlay_gradient_rounded(
            x,
            y,
            w,
            h,
            radius,
            [26, 36, 48, 200],
            [14, 20, 29, 230],
        );
        render::draw_dashed_rounded_border(c, x, y, w, h, radius, [255, 255, 255, 38]);

        let box_w = 45.33;
        let box_y = y + h * 0.30;
        let box_x = x + w / 2.0 - box_w / 2.0;
        c.fill_rounded_rect(box_x, box_y, box_w, box_w, 13.33, [255, 255, 255, 10]);
        c.stroke_rounded_rect(box_x, box_y, box_w, box_w, 13.33, 1.0, [255, 255, 255, 34]);
        // Filmstrip icon.
        let fx = box_x + 12.0;
        let fy = box_y + 13.33;
        c.stroke_rounded_rect(fx, fy, 21.33, 18.67, 3.0, 1.6, [127, 141, 161, 255]);
        c.draw_line(fx + 5.0, fy + 0.5, fx + 5.0, fy + 18.2, 1.2, [127, 141, 161, 255]);
        c.draw_line(fx + 16.33, fy + 0.5, fx + 16.33, fy + 18.2, 1.2, [127, 141, 161, 255]);
        c.draw_line(fx + 0.5, fy + 6.2, fx + 5.0, fy + 6.2, 1.2, [127, 141, 161, 255]);
        c.draw_line(fx + 0.5, fy + 12.5, fx + 5.0, fy + 12.5, 1.2, [127, 141, 161, 255]);
        c.draw_line(fx + 16.33, fy + 6.2, fx + 20.8, fy + 6.2, 1.2, [127, 141, 161, 255]);
        c.draw_line(fx + 16.33, fy + 12.5, fx + 20.8, fy + 12.5, 1.2, [127, 141, 161, 255]);

        text.draw_centered(c, "暂无游戏视频", x + w / 2.0, box_y + box_w + 17.0, 15.33, [207, 216, 228, 255], true);
        text.draw_centered(
            c,
            "可在 Web 端游戏详情上传 MP4 演示视频",
            x + w / 2.0,
            box_y + box_w + 39.0,
            10.0,
            [127, 141, 161, 255],
            false,
        );
        return;
    }

    // Drop shadow + dark backing plate.
    c.fill_rounded_rect(x - 4.0, y + 12.0, w + 8.0, h + 8.0, radius + 4.0, [0, 0, 0, 66]);
    c.fill_rounded_rect(x, y, w, h, radius, [16, 21, 29, 255]);
    if let Some(frame) = detail.video_frame.as_ref() {
        c.draw_rgba_cover_rounded(
            &frame.rgba,
            frame.width,
            frame.height,
            x,
            y,
            w,
            h,
            radius,
        );
    } else if let Some(img) = render::load_cover(cover_cache, detail.game.cover.as_deref()) {
        c.draw_image_rounded(img, x, y, w, h, radius);
        c.fill_rounded_rect(x, y, w, h, radius, [6, 10, 15, 150]);
    } else {
        c.overlay_gradient_rounded(
            x,
            y,
            w,
            h,
            radius,
            [38, 48, 65, 255],
            [15, 21, 30, 255],
        );
    }
    c.overlay_gradient_rounded(x, y, w, h, radius, [6, 10, 15, 24], [6, 10, 15, 204]);

    // Top-left mode label.
    let label = "游戏视频";
    let label_w = text.measure(label, 10.0);
    let chip_h = 22.67;
    let chip_w = 8.67 + 12.0 + 5.33 + label_w + 8.67;
    let lx = x + 14.67;
    let ly = y + 13.33;
    c.fill_rounded_rect(lx, ly, chip_w, chip_h, 7.33, [8, 12, 18, 176]);
    c.stroke_rounded_rect(lx, ly, chip_w, chip_h, 7.33, 1.0, [255, 255, 255, 46]);
    draw_video_icon(c, lx + 8.67, ly + chip_h / 2.0, CYAN_SOFT);
    text.draw_left_centered(c, label, lx + 8.67 + 12.0 + 5.33, ly + chip_h / 2.0, 10.0, [228, 236, 245, 255], false);

    // Top-right X hint.
    let key_label = if detail.video_playing {
        "暂停视频"
    } else if detail.video_ended {
        "重新播放"
    } else {
        "播放视频"
    };
    let kl_w = text.measure(key_label, 9.33);
    let key_chip_w = 7.33 + 15.33 + 5.33 + kl_w + 7.33;
    let kx = x + w - 14.67 - key_chip_w;
    let ky = y + 12.67;
    let key_chip_h = 23.33;
    c.fill_rounded_rect(kx, ky, key_chip_w, key_chip_h, 7.33, [8, 12, 18, 150]);
    c.stroke_rounded_rect(kx, ky, key_chip_w, key_chip_h, 7.33, 1.0, [255, 255, 255, 36]);
    c.fill_rounded_rect(kx + 7.33, ky + 4.0, 15.33, 15.33, 4.67, [255, 255, 255, 16]);
    c.stroke_rounded_rect(kx + 7.33, ky + 4.0, 15.33, 15.33, 4.67, 1.0, [255, 255, 255, 112]);
    text.draw_centered(c, "X", kx + 7.33 + 7.67, ky + key_chip_h / 2.0, 8.67, TEXT, true);
    text.draw_left_centered(
        c,
        key_label,
        kx + 7.33 + 15.33 + 5.33,
        ky + key_chip_h / 2.0,
        9.33,
        [200, 211, 224, 255],
        false,
    );

    // Centre play / pause disc.
    let pcx = x + w / 2.0;
    let pcy = y + h * 0.46;
    c.fill_circle(pcx, pcy, 33.5, [255, 255, 255, if detail.video_playing { 8 } else { 15 }]);
    c.fill_circle(pcx, pcy, 28.67, [9, 13, 20, if detail.video_playing { 116 } else { 152 }]);
    c.stroke_circle(pcx, pcy, 27.67, 2.0, [255, 255, 255, if detail.video_playing { 145 } else { 198 }]);
    if detail.video_playing {
        c.fill_rounded_rect(pcx - 8.5, pcy - 9.0, 5.5, 18.0, 2.0, [223, 251, 255, 235]);
        c.fill_rounded_rect(pcx + 3.0, pcy - 9.0, 5.5, 18.0, 2.0, [223, 251, 255, 235]);
    } else {
        c.fill_polygon(
            &[(pcx - 7.0, pcy - 10.5), (pcx - 7.0, pcy + 10.5), (pcx + 11.0, pcy)],
            [223, 251, 255, 255],
        );
    }

    // Bottom title, hint line, duration chip and progress track.
    let title = text.fit(&format!("{} · 演示视频", detail.game.title), 14.67, 386.0);
    text.draw(c, &title, x + 17.33, y + h - 52.0, 14.67, TEXT, true);
    let sub = if detail.video_playing {
        "按 X 暂停视频，返回游戏库后自动停止"
    } else {
        "按 X 播放 / 暂停，返回游戏库后自动停止"
    };
    text.draw(c, sub, x + 17.33, y + h - 29.33, 9.33, [185, 198, 214, 255], false);

    let duration = if detail.video_total_ms > 0 {
        clock_mmss(detail.video_total_ms)
    } else {
        "--:--".to_string()
    };
    let dur_w = text.measure(&duration, 10.0) + 16.0;
    let dur_x = x + w - 17.33 - dur_w;
    let dur_y = y + h - 14.67 - 21.33;
    c.fill_rounded_rect(dur_x, dur_y, dur_w, 21.33, 6.67, [7, 11, 17, 184]);
    c.stroke_rounded_rect(dur_x, dur_y, dur_w, 21.33, 6.67, 1.0, [255, 255, 255, 36]);
    text.draw_centered(c, &duration, dur_x + dur_w / 2.0, dur_y + 10.67, 10.0, [238, 244, 251, 255], false);

    let bar_h = 2.67;
    let bar_y = y + h - bar_h;
    c.fill_rounded_rect(x + 2.0, bar_y, w - 4.0, bar_h, 1.33, [255, 255, 255, 36]);
    let progress = detail.video_progress();
    if progress > 0.0 {
        let fill_w = ((w - 4.0) * progress).max(3.0);
        c.fill_gradient_h(
            x + 2.0,
            bar_y,
            fill_w,
            bar_h,
            CYAN,
            CYAN_SOFT,
        );
    }
    c.stroke_rounded_rect(x, y, w, h, radius, 1.0, [255, 255, 255, 33]);
}

fn draw_icon_continue(c: &mut Canvas, cx: f32, cy: f32, color: [u8; 4]) {
    c.fill_polygon(
        &[(cx - 5.0, cy - 7.5), (cx - 5.0, cy + 7.5), (cx + 7.5, cy)],
        color,
    );
}

fn draw_icon_restart(c: &mut Canvas, cx: f32, cy: f32, color: [u8; 4]) {
    c.fill_rounded_rect(cx - 9.0, cy - 7.5, 2.4, 15.0, 1.0, color);
    c.fill_polygon(
        &[(cx + 8.0, cy - 7.5), (cx + 8.0, cy + 7.5), (cx - 4.0, cy)],
        color,
    );
}

fn draw_info_icon(c: &mut Canvas, cx: f32, cy: f32, color: [u8; 4]) {
    c.stroke_circle(cx, cy, 5.2, 1.0, color);
    c.draw_line(cx, cy - 2.4, cx, cy + 2.1, 1.2, color);
    c.fill_circle(cx, cy - 3.9, 0.65, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_launch_option(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    selected: bool,
    disabled: bool,
    restart: bool,
    default_badge: bool,
    title: &str,
    tag: Option<(&str, bool)>,
    desc: &str,
    extra: Option<&str>,
) {
    let radius = 13.33;
    if selected {
        c.fill_rounded_rect(x - 2.0, y - 2.0, w + 4.0, h + 4.0, radius + 2.0, [53, 208, 224, 16]);
        c.fill_rounded_rect(x, y, w, h, radius, [21, 44, 53, 235]);
        c.overlay_gradient_rounded(
            x,
            y,
            w,
            h,
            radius,
            [53, 208, 224, 34],
            [53, 208, 224, 8],
        );
        c.stroke_rounded_rect(x, y, w, h, radius, 1.33, [53, 208, 224, 217]);
        c.fill_rounded_rect(x - 1.33, y + 17.33, 2.67, 56.0, 1.33, [127, 230, 241, 255]);
    } else if disabled {
        c.fill_rounded_rect(x, y, w, h, radius, [255, 255, 255, 4]);
        render::draw_dashed_rounded_border(c, x, y, w, h, radius, [255, 255, 255, 26]);
    } else {
        c.fill_rounded_rect(x, y, w, h, radius, [255, 255, 255, 8]);
        c.stroke_rounded_rect(x, y, w, h, radius, 1.0, [255, 255, 255, 29]);
    }

    // Icon tile.
    let icon = if selected { 34.67 } else { 32.0 };
    let icon_x = x + 11.33;
    let icon_y = y + if selected { 11.33 } else { 10.0 };
    let icon_color = if disabled {
        [100, 113, 133, 255]
    } else if selected {
        CYAN_SOFT
    } else {
        [197, 207, 221, 255]
    };
    if selected {
        c.fill_rounded_rect(icon_x, icon_y, icon, icon, 10.0, [53, 208, 224, 38]);
        c.stroke_rounded_rect(icon_x, icon_y, icon, icon, 10.0, 1.0, [53, 208, 224, 97]);
    } else {
        c.fill_rounded_rect(icon_x, icon_y, icon, icon, 9.33, [255, 255, 255, 11]);
        c.stroke_rounded_rect(icon_x, icon_y, icon, icon, 9.33, 1.0, [255, 255, 255, 31]);
    }
    let icx = icon_x + icon / 2.0;
    let icy = icon_y + icon / 2.0;
    if restart {
        draw_icon_restart(c, icx, icy, icon_color);
    } else {
        draw_icon_continue(c, icx, icy, icon_color);
    }

    let body_x = icon_x + icon + 10.0;
    let title_font = if selected { 16.33 } else { 15.67 };
    let title_top = y + if selected { 11.33 } else { 10.0 };
    let title_color = if disabled { [135, 148, 168, 255] } else { TEXT };
    text.draw(c, title, body_x, title_top, title_font, title_color, true);
    let title_w = text.measure(title, title_font);
    let tag_x = body_x + title_w + 6.0;
    if let Some((tag, muted)) = tag {
        let trig = 8.33;
        let tg_w = text.measure(tag, trig) + 10.67;
        let tg_y = title_top + 2.0;
        if muted {
            c.fill_rounded_rect(tag_x, tg_y, tg_w, 16.0, 4.67, [255, 255, 255, 9]);
            c.stroke_rounded_rect(tag_x, tg_y, tg_w, 16.0, 4.67, 1.0, [255, 255, 255, 36]);
            text.draw_centered(c, tag, tag_x + tg_w / 2.0, tg_y + 8.0, trig, [142, 155, 174, 255], false);
        } else {
            c.fill_rounded_rect(tag_x, tg_y, tg_w, 16.0, 4.67, [53, 208, 224, 26]);
            c.stroke_rounded_rect(tag_x, tg_y, tg_w, 16.0, 4.67, 1.0, [53, 208, 224, 102]);
            text.draw_centered(c, tag, tag_x + tg_w / 2.0, tg_y + 8.0, trig, CYAN_SOFT, false);
        }
    }
    if selected && default_badge {
        let badge = "默认";
        let bf = 8.33;
        let bw = text.measure(badge, bf) + 10.67;
        let bx = x + w - 11.33 - bw;
        let by = title_top + 2.0;
        c.fill_rounded_rect(bx, by, bw, 16.0, 4.67, [255, 255, 255, 14]);
        c.stroke_rounded_rect(bx, by, bw, 16.0, 4.67, 1.0, [255, 255, 255, 51]);
        text.draw_centered(c, badge, bx + bw / 2.0, by + 8.0, bf, [216, 226, 238, 255], false);
    }

    let desc_font = if selected { 10.33 } else { 10.0 };
    let desc_top = title_top + 23.0;
    let desc = text.fit(desc, desc_font, x + w - 11.33 - body_x);
    let desc_color = if disabled {
        [115, 128, 149, 255]
    } else if selected {
        [197, 207, 221, 255]
    } else {
        [170, 182, 199, 255]
    };
    text.draw(c, &desc, body_x, desc_top, desc_font, desc_color, false);

    if let Some(extra) = extra {
        let ey = desc_top + 17.5;
        c.fill_circle(body_x + 2.0, ey + 4.8, 2.0, GREEN);
        let extra = text.fit(extra, 9.0, x + w - 11.33 - body_x - 8.0);
        text.draw_left_centered(c, &extra, body_x + 7.5, ey + 4.8, 9.0, [143, 223, 233, 255], false);
    }
}


fn draw_launch_panel(
    c: &mut Canvas,
    text: &mut TextRenderer,
    detail: &DetailState,
    now_secs: u64,
    utc_offset_min: i32,
) {
    let (x, y, w, h, radius) = (893.33, 158.67, 326.67, 285.33, 18.67);
    c.fill_rounded_rect(x - 4.0, y + 12.0, w + 8.0, h + 10.0, radius + 4.0, [0, 0, 0, 58]);
    c.fill_rounded_rect(x, y, w, h, radius, [19, 26, 37, 232]);
    c.overlay_gradient_rounded(
        x,
        y,
        w,
        h,
        radius,
        [24, 32, 45, 236],
        [15, 21, 31, 228],
    );
    c.stroke_rounded_rect(x, y, w, h, radius, 1.0, [255, 255, 255, 26]);

    let inner_x = x + 17.33;
    let inner_w = w - 34.67;
    // Section header.
    let head_y = y + 16.67;
    c.fill_gradient_v(inner_x, head_y + 0.5, 2.67, 16.0, CYAN_SOFT, CYAN);
    text.draw(c, "开始游戏", inner_x + 8.67, head_y, 17.33, TEXT, true);
    let hint = "A 确认";
    let hint_font = 8.67;
    let hint_w = text.measure(hint, hint_font) + 12.0;
    let hint_x = x + w - 17.33 - hint_w;
    let hint_y = head_y + 1.0;
    c.stroke_rounded_rect(hint_x, hint_y, hint_w, 20.0, 5.33, 1.0, [255, 255, 255, 33]);
    text.draw_centered(c, hint, hint_x + hint_w / 2.0, hint_y + 10.0, hint_font, [145, 160, 181, 255], false);

    if let Some(state) = detail.ons_state {
        let (sub, title, desc, foot, disabled) = match state {
            OnsState::Installed => (
                "ONS 视觉小说 · 从游戏内存档继续或重新开始",
                "开始游戏",
                "进入 ONS 视觉小说",
                "存档在游戏内进行；脚本编码可在掌机详情页切换",
                false,
            ),
            OnsState::Pending => (
                "首次启动会先解压游戏资源，完成后再进入游戏",
                "安装并开始",
                "安装到 Games/ONS 并自动启动，原压缩包保留",
                "安装期间可在游戏画面中长按 B 取消",
                false,
            ),
            OnsState::Incomplete => (
                "未找到 ONS 脚本或可用压缩包",
                "无法启动",
                "请重新放入 Games/ONS/<名称>.zip 或完整解压目录",
                "可先在掌机或 Web 端重新安装",
                true,
            ),
        };
        text.draw(c, sub, inner_x + 10.0, head_y + 22.67, 10.33, [146, 161, 181, 255], false);
        let opt_top = y + 61.7;
        draw_launch_option(
            c,
            text,
            inner_x,
            opt_top,
            inner_w,
            90.67,
            !disabled,
            disabled,
            false,
            !disabled,
            title,
            None,
            desc,
            None,
        );
        let foot_y = y + 249.0;
        draw_info_icon(c, inner_x + 5.0, foot_y + 5.0, [130, 145, 166, 255]);
        let foot = text.fit(foot, 8.67, inner_w - 16.0);
        text.draw_left_centered(c, &foot, inner_x + 14.0, foot_y + 5.0, 8.67, [130, 145, 166, 255], false);
        return;
    }

    let sub = if detail.has_quick_save() {
        "选择本次启动方式"
    } else {
        "还没有即时存档，可直接从头开始"
    };
    text.draw(c, sub, inner_x + 10.0, head_y + 22.67, 10.33, [146, 161, 181, 255], false);

    let opt_x = inner_x;
    let opt_w = inner_w;
    let opt_top = y + 61.7;
    let selected_h = 90.67;
    let plain_h = 78.67;

    let save_text = detail
        .quick_save_at
        .map(|saved| format!("最近存档：{}", format_saved_ago(saved, now_secs, utc_offset_min)));
    let first_selected = detail.cursor == 0 && detail.has_quick_save();
    let second_selected = detail.cursor == 1 || !detail.has_quick_save();

    let first_h = if first_selected { selected_h } else { plain_h };
    let (first_tag, first_desc, first_extra) = if detail.has_quick_save() {
        (
            Some(("即时存档", false)),
            "读取最近即时存档，回到上次游玩进度",
            save_text.as_deref(),
        )
    } else {
        (
            Some(("暂无即时存档", true)),
            "游玩一次后，即可从即时存档继续",
            None,
        )
    };
    draw_launch_option(
        c,
        text,
        opt_x,
        opt_top,
        opt_w,
        first_h,
        first_selected,
        !detail.has_quick_save(),
        false,
        first_selected,
        "继续游戏",
        first_tag,
        first_desc,
        first_extra,
    );

    let second_y = opt_top + first_h + 8.0;
    let second_h = if second_selected { selected_h } else { plain_h };
    let (second_desc, second_extra) = if detail.has_quick_save() {
        ("不读取即时存档，从游戏开头开始", None)
    } else {
        ("从游戏开头开始新的旅程", Some("首次游玩 · 尚无即时存档"))
    };
    draw_launch_option(
        c,
        text,
        opt_x,
        second_y,
        opt_w,
        second_h,
        second_selected,
        false,
        true,
        second_selected,
        "重新开始",
        None,
        second_desc,
        second_extra,
    );

    // Footer note inside the panel.
    let foot_y = y + 249.0;
    draw_info_icon(c, inner_x + 5.0, foot_y + 5.0, [130, 145, 166, 255]);
    let foot = if detail.has_quick_save() {
        "重新开始不会删除即时存档，之后仍可在游戏内继续"
    } else {
        "进入游戏后，可通过游戏内菜单保存即时存档"
    };
    let foot = text.fit(foot, 8.67, inner_w - 16.0);
    text.draw_left_centered(c, &foot, inner_x + 14.0, foot_y + 5.0, 8.67, [130, 145, 166, 255], false);
}

fn draw_intro_card(c: &mut Canvas, text: &mut TextRenderer, detail: &DetailState) {
    let (x, y, w, h, radius) = (365.33, 461.33, 854.67, 154.67, 18.67);
    c.fill_rounded_rect(x - 4.0, y + 10.0, w + 8.0, h + 6.0, radius + 4.0, [0, 0, 0, 44]);
    c.fill_rounded_rect(x, y, w, h, radius, [19, 26, 37, 200]);
    c.overlay_gradient_rounded(
        x,
        y,
        w,
        h,
        radius,
        [24, 32, 44, 205],
        [15, 21, 31, 185],
    );
    c.stroke_rounded_rect(x, y, w, h, radius, 1.0, [255, 255, 255, 22]);

    let inner_x = x + 21.33;
    let head_y = y + 16.67;
    c.fill_gradient_v(inner_x, head_y + 1.0, 2.67, 15.33, CYAN_SOFT, CYAN);
    text.draw(c, "游戏简介", inner_x + 8.67, head_y, 16.67, TEXT, true);

    let lines = wrap_intro_lines(text, detail.game.intro.as_deref().unwrap_or(""));
    if lines.is_empty() {
        let cy = y + h * 0.61;
        text.draw_centered(c, "暂无游戏简介", x + w / 2.0, cy - 11.0, 14.0, [184, 196, 211, 255], true);
        text.draw_centered(
            c,
            "可在 Web 端游戏详情上传 TXT 介绍文件，上传后会自动显示在这里",
            x + w / 2.0,
            cy + 14.0,
            10.33,
            [124, 138, 159, 255],
            false,
        );
        return;
    }

    let start = detail.intro_scroll.min(detail.intro_max_scroll);
    if detail.intro_max_scroll > 0 {
        let hint = "L1 / R1 滚动简介";
        let hw = text.measure(hint, 9.0);
        let hx = x + w - 21.33 - hw;
        text.draw_left_centered(c, hint, hx, head_y + 8.0, 9.0, [131, 147, 168, 255], false);
        // Tiny arrow reflects whether more text is below or above.
        let ax = hx - 9.0;
        let ay = head_y + 8.0;
        if start < detail.intro_max_scroll {
            c.fill_polygon(&[(ax - 3.5, ay - 2.0), (ax + 3.5, ay - 2.0), (ax, ay + 3.0)], [131, 147, 168, 255]);
        } else {
            c.fill_polygon(&[(ax - 3.5, ay + 2.0), (ax + 3.5, ay + 2.0), (ax, ay - 3.0)], [131, 147, 168, 255]);
        }
    }

    let body_top = y + 42.0;
    let visible = INTRO_VISIBLE_LINES.min(lines.len().saturating_sub(start));
    for i in 0..visible {
        let line = &lines[start + i];
        let top = body_top + i as f32 * INTRO_LINE_HEIGHT;
        text.draw(c, line, inner_x, top, INTRO_FONT_PX, [203, 213, 226, 255], false);
    }

    // Slim scrollbar when the description overflows.
    if detail.intro_max_scroll > 0 {
        let track_x = x + w - 11.0;
        let track_y = body_top;
        let track_h = (INTRO_VISIBLE_LINES as f32 * INTRO_LINE_HEIGHT) - 4.0;
        c.fill_rounded_rect(track_x, track_y, 2.67, track_h, 1.33, [255, 255, 255, 18]);
        let total = lines.len().max(1) as f32;
        let thumb_h = (track_h * INTRO_VISIBLE_LINES as f32 / total).max(14.0);
        let max_scroll = detail.intro_max_scroll.max(1) as f32;
        let thumb_y = track_y + (track_h - thumb_h) * (start as f32 / max_scroll);
        c.fill_rounded_rect(track_x, thumb_y, 2.67, thumb_h, 1.33, [156, 234, 242, 170]);
    }
}

fn draw_footer_key(
    c: &mut Canvas,
    text: &mut TextRenderer,
    x: f32,
    cy: f32,
    key: &str,
    wide: bool,
    primary: bool,
) -> f32 {
    if wide {
        let kw = (text.measure(key, 9.33) + 15.0).max(27.0);
        c.fill_rounded_rect(x, cy - 11.33, kw, 22.67, 6.67, [255, 255, 255, if primary { 235 } else { 12 }]);
        c.stroke_rounded_rect(x, cy - 11.33, kw, 22.67, 6.67, 1.5, [244, 247, 251, if primary { 235 } else { 120 }]);
        let color = if primary { [21, 26, 34, 255] } else { [238, 242, 248, 255] };
        text.draw_centered(c, key, x + kw / 2.0, cy, 9.33, color, true);
        kw
    } else {
        let r = 11.33;
        if primary {
            c.fill_circle(x + r, cy, r, [244, 247, 251, 255]);
            text.draw_centered(c, key, x + r, cy, 11.33, [21, 26, 34, 255], true);
        } else {
            c.fill_circle(x + r, cy, r, [255, 255, 255, 18]);
            c.stroke_circle(x + r, cy, r - 0.75, 1.5, [255, 255, 255, 122]);
            text.draw_centered(c, key, x + r, cy, 11.33, [238, 242, 248, 255], true);
        }
        r * 2.0
    }
}

fn draw_detail_bottombar(c: &mut Canvas, text: &mut TextRenderer, detail: &DetailState) {
    let top = 642.67;
    c.fill_gradient_v(
        0.0,
        top,
        1280.0,
        720.0 - top,
        [8, 12, 18, 46],
        [7, 10, 15, 190],
    );
    c.fill_rect(0.0, top, 1280.0, 1.0, [255, 255, 255, 17]);

    let cy = 681.33;
    let mut x = 60.0;
    let mut hints: Vec<(&str, &str, bool, bool)> = vec![
        ("A", if detail.is_ons() { "开始游戏 / 安装" } else { "启动" }, false, true),
        ("B", "返回游戏库", false, false),
    ];
    if !detail.is_ons() {
        hints.push(("↑ ↓", "选择启动方式", true, false));
    }
    if detail.video_available() {
        hints.push(("X", "播放 / 暂停视频", false, false));
    }
    if detail.intro_max_scroll > 0 {
        hints.push(("L1 / R1", "滚动简介", true, false));
    }
    for (key, label, wide, primary) in hints {
        let kw = draw_footer_key(c, text, x, cy, key, wide, primary);
        x += kw + 7.33;
        text.draw_left_centered(c, label, x, cy, 12.0, [203, 213, 226, 255], false);
        x += text.measure(label, 12.0) + 22.67;
    }
    render::draw_exit_pill(c, text);
}