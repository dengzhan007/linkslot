//! 掌机货架的「应用」架画面与启动过渡画面。
//!
//! 应用卡带不进 `Platform` / `Cart` 体系，所以不参与 3D 卡带架绘制；整屏用
//! 一张 [`UndoFace`]（720×480 CPU 光栅化，与 ONS 安装进度框同一条路径）由
//! `frontend::draw_app_shelf` 缓存上传。封面 `cover.png` 用 [`crate::art::cover`]
//! 解码缩放；失败或缺失时回到首字占位。

use std::path::PathBuf;

use crate::canvas::{out_h, out_w};
use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;
use slot_i18n::Language;

/// 一张应用卡带在货架上需要的展示字段（与 `slot_apps::catalog::AppEntry` 解耦）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppCard {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// `cover.png` 的绝对路径；`None` 时用首字占位。
    pub cover: Option<PathBuf>,
    /// `apps-data/<id>/` 是否存在（卸载后保留的存档）。
    pub has_data: bool,
}

/// 整屏画面缓存键：应用清单、光标、回架提示与语言任何一项变化都要重画。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppShelfView {
    pub apps: Vec<AppCard>,
    pub selected: usize,
    pub notice: Option<String>,
    pub language: Language,
}

const NOTICE_AMBER: [u8; 3] = [255, 210, 122];
const CARD_W: f32 = 150.0;
const CARD_H: f32 = 196.0;
const COVER: f32 = 118.0;
const CARD_GAP: f32 = 40.0;
const CARD_Y: f32 = 92.0;
const CARD_LIFT: f32 = 8.0;

fn key(lang: Language, name: &'static str, fallback: &'static str) -> &'static str {
    let text = slot_i18n::t(lang, name);
    if text.is_empty() || text == name {
        fallback
    } else {
        text
    }
}

fn hash_hue(id: &str) -> u32 {
    let mut hash = 0u32;
    for byte in id.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
    }
    hash % 360
}

/// 首字占位的底色：按 id 稳定映射到 HSV(hue, 55%, 62%)。
fn placeholder_colour(id: &str) -> [u8; 4] {
    let h = (hash_hue(id) as f32) / 60.0;
    let c = 0.62 * 0.55;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = 0.62 - c;
    [
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
        255,
    ]
}

fn first_char(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn blit_rgba(face: &mut UndoFace, src: &[u8], sw_w: u32, sh_h: u32, dx: f32, dy: f32) {
    let ox = dx.round() as i32;
    let oy = dy.round() as i32;
    let fw = face.w as i32;
    let fh = face.h as i32;
    for y in 0..sh_h as i32 {
        let ty = oy + y;
        if ty < 0 || ty >= fh {
            continue;
        }
        for x in 0..sw_w as i32 {
            let tx = ox + x;
            if tx < 0 || tx >= fw {
                continue;
            }
            let si = ((y as u32 * sw_w + x as u32) * 4) as usize;
            let a = src[si + 3] as u32;
            if a == 0 {
                continue;
            }
            let di = ((ty as u32 * face.w as u32 + tx as u32) * 4) as usize;
            let inv = 255 - a;
            for c in 0..3 {
                let dst = face.rgba[di + c] as u32;
                let out = (src[si + c] as u32 * a + dst * inv + 127) / 255;
                face.rgba[di + c] = out as u8;
            }
            face.rgba[di + 3] = 255;
        }
    }
}

fn draw_card(face: &mut UndoFace, card: &AppCard, x: f32, y: f32, selected: bool) {
    let radius = 12.0;
    let border_colour = if selected {
        let accent = sw::accent();
        [accent[0], accent[1], accent[2], 255]
    } else {
        sw::surface_border()
    };
    sw::fill_round(face, x - 2.0, y - 2.0, CARD_W + 4.0, CARD_H + 4.0, radius + 2.0, border_colour);
    sw::fill_round(face, x, y, CARD_W, CARD_H, radius, sw::surface());

    let cover_x = x + (CARD_W - COVER) / 2.0;
    let cover_y = y + 14.0;
    let mut drew_cover = false;
    if let Some(path) = &card.cover {
        if let Some(rgba) = crate::art::cover(path, COVER as u32, COVER as u32) {
            blit_rgba(face, &rgba, COVER as u32, COVER as u32, cover_x, cover_y);
            drew_cover = true;
        }
    }
    if !drew_cover {
        let placeholder = placeholder_colour(&card.id);
        sw::fill_round(face, cover_x, cover_y, COVER, COVER, 8.0, placeholder);
        kb::draw_wrapped(
            face,
            &first_char(&card.name),
            56.0,
            36.0,
            cover_x,
            cover_y,
            COVER,
            COVER,
            1,
            [255, 255, 255],
        );
    }

    let text_x = x + 10.0;
    let text_w = CARD_W - 20.0;
    kb::draw_left(face, &card.name, 15.0, 10.0, text_w, text_x, y + 140.0, 22.0, sw::ink());
    kb::draw_left(
        face,
        &format!("v{}", card.version),
        12.0,
        9.0,
        text_w,
        text_x,
        y + 164.0,
        18.0,
        sw::ink_dim(),
    );
}

fn draw_empty(face: &mut UndoFace, lang: Language) {
    let w = out_w() as f32;
    let h = out_h() as f32;
    kb::draw_wrapped(
        face,
        key(lang, "device.app.shelf.empty", "还没有安装应用"),
        17.0,
        12.0,
        0.0,
        h * 0.36,
        w,
        44.0,
        1,
        sw::ink_dim(),
    );
}

/// 应用架整屏画面：标题、横向卡带列（最多同时看 3 张，选中在中间）、
/// 下方简介面板、回架提示与底栏按键提示。
pub fn shelf_face(view: &AppShelfView) -> UndoFace {
    let w = out_w() as f32;
    let lang = view.language;
    let mut face = kb::blank(out_w(), out_h(), sw::bg());

    // Header: 标题 + 计数 + 应用色强调线。
    kb::draw_left(
        &mut face,
        key(lang, "device.app.shelf.apps", "应用"),
        24.0,
        16.0,
        w - 180.0,
        28.0,
        16.0,
        34.0,
        sw::ink(),
    );
    if !view.apps.is_empty() {
        let counter = format!("{} / {}", view.selected.min(view.apps.len() - 1) + 1, view.apps.len());
        kb::draw_left(&mut face, &counter, 15.0, 10.0, 110.0, w - 28.0 - 110.0, 20.0, 28.0, sw::ink_dim());
    }
    let accent = crate::collection_style::apps().base;
    kb::fill(&mut face, 28.0, 58.0, 44.0, 3.0, [accent[0], accent[1], accent[2], 255]);
    kb::fill(&mut face, 72.0, 58.0, w - 100.0, 1.0, sw::surface_border());

    if view.apps.is_empty() {
        draw_empty(&mut face, lang);
        return face;
    }

    let selected = view.selected.min(view.apps.len() - 1);
    let selected_card = &view.apps[selected];

    // 卡带列：选中卡居中，两侧按顺序排开，超出屏宽就画到屏幕外（裁掉）。
    let center_x = w / 2.0;
    let slot = CARD_W + CARD_GAP;
    let first = selected as i32 - 1;
    let last = selected as i32 + 1;
    for offset in first..=last {
        let len = view.apps.len() as i32;
        let mut at = offset;
        if len > 3 {
            while at < 0 {
                at += len;
            }
            at %= len;
        } else if at < 0 || at >= len {
            continue;
        }
        let card = &view.apps[at as usize];
        let is_selected = at == selected as i32;
        let cx = center_x + (offset - selected as i32) as f32 * slot;
        let x = cx - CARD_W / 2.0;
        let y = CARD_Y - if is_selected { CARD_LIFT } else { 0.0 };
        draw_card(&mut face, card, x, y, is_selected);
    }

    // 简介面板。
    let panel_x = 40.0;
    let panel_y = 312.0;
    let panel_w = w - 80.0;
    let panel_h = 104.0;
    sw::fill_round(
        &mut face,
        panel_x - 1.0,
        panel_y - 1.0,
        panel_w + 2.0,
        panel_h + 2.0,
        sw::DIALOG_RADIUS + 1.0,
        sw::surface_border(),
    );
    sw::fill_round(&mut face, panel_x, panel_y, panel_w, panel_h, sw::DIALOG_RADIUS, sw::surface());
    let accent_style = crate::collection_style::apps();
    let ink = accent_style.on_dark;
    let title = format!("{}  v{}", selected_card.name, selected_card.version);
    kb::draw_left(
        &mut face,
        &title,
        18.0,
        12.0,
        panel_w - 40.0,
        panel_x + 20.0,
        panel_y + 10.0,
        26.0,
        ink,
    );
    let meta = if selected_card.author.trim().is_empty() {
        selected_card.id.clone()
    } else {
        format!("{} · {}", selected_card.author, selected_card.id)
    };
    kb::draw_left(
        &mut face,
        &meta,
        12.0,
        9.0,
        panel_w - 40.0,
        panel_x + 20.0,
        panel_y + 36.0,
        18.0,
        sw::ink_dim(),
    );
    let description = if selected_card.description.trim().is_empty() {
        key(lang, "device.app.app_cart.no_description", "这个应用没有写简介")
    } else {
        selected_card.description.as_str()
    };
    kb::draw_wrapped(
        &mut face,
        description,
        13.0,
        9.0,
        panel_x + 20.0,
        panel_y + 56.0,
        panel_w - 40.0,
        42.0,
        2,
        sw::ink(),
    );

    // 回架提示（应用结束后第一次回到书架时显示，超时自动消失）。
    if let Some(notice) = &view.notice {
        kb::draw_left(&mut face, notice, 14.0, 10.0, w - 56.0, 28.0, 410.0, 22.0, NOTICE_AMBER);
    }

    // 底栏按键提示。
    let hint = format!(
        "{}    {}",
        key(lang, "device.app.app_cart.launch", "A 启动"),
        key(lang, "device.app.app_cart.hints", "方向键 选择   L1/R1 换架")
    );
    kb::draw_left(&mut face, &hint, 13.0, 10.0, w - 56.0, 28.0, 440.0, 24.0, sw::ink_dim());

    face
}

/// 启动过渡画面（`slot` 以 74 退出前 / 监督进程等待首帧时可用）：应用名 + 提示。
pub fn launch_face(card: &AppCard, lang: Language) -> UndoFace {
    let w = out_w() as f32;
    let h = out_h() as f32;
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    let accent = crate::collection_style::apps().base;
    kb::fill(&mut face, 0.0, h * 0.30, w, 4.0, [accent[0], accent[1], accent[2], 255]);
    kb::draw_left(
        &mut face,
        &card.name,
        34.0,
        20.0,
        w - 96.0,
        48.0,
        h * 0.30 - 62.0,
        48.0,
        sw::ink(),
    );
    kb::draw_left(
        &mut face,
        &format!("v{}", card.version),
        15.0,
        11.0,
        w - 96.0,
        48.0,
        h * 0.30 - 24.0,
        24.0,
        sw::ink_dim(),
    );
    kb::draw_left(
        &mut face,
        key(lang, "device.app.app_launch.starting", "正在启动应用"),
        20.0,
        13.0,
        w - 96.0,
        48.0,
        h * 0.30 + 26.0,
        30.0,
        sw::ink(),
    );
    face
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str) -> AppCard {
        AppCard {
            id: id.to_string(),
            name: format!("Echo {id}"),
            version: "1.0.0".into(),
            author: "tester".into(),
            description: "一个用于验证货架布局的应用。".into(),
            cover: None,
            has_data: false,
        }
    }

    #[test]
    fn shelf_face_matches_canvas_and_renders_cards() {
        let view = AppShelfView {
            apps: vec![card("alpha"), card("beta"), card("gamma"), card("delta")],
            selected: 2,
            notice: Some("已弹出卡带 · Echo gamma".into()),
            language: Language::ZhCn,
        };
        let face = shelf_face(&view);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        assert_eq!(face.rgba.len(), (face.w * face.h * 4) as usize);
    }

    #[test]
    fn empty_shelf_face_renders_without_panicking() {
        let view = AppShelfView {
            apps: Vec::new(),
            selected: 0,
            notice: None,
            language: Language::EnUs,
        };
        let face = shelf_face(&view);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
    }

    #[test]
    fn selected_index_past_the_end_is_clamped() {
        let view = AppShelfView {
            apps: vec![card("only")],
            selected: 9,
            notice: None,
            language: Language::ZhCn,
        };
        let _ = shelf_face(&view);
        let _ = launch_face(&card("only"), Language::ZhCn);
    }

    #[test]
    fn placeholder_colour_is_stable_and_opaque() {
        let a = placeholder_colour("echo");
        assert_eq!(a, placeholder_colour("echo"));
        assert_eq!(a[3], 255);
        assert_ne!(a, placeholder_colour("other"));
    }

    #[test]
    fn blit_rgba_blends_src_over_dst() {
        let mut face = kb::blank(4, 4, [0, 0, 0, 255]);
        let src = [255u8, 0, 0, 128, 0, 0, 255, 0];
        blit_rgba(&mut face, &src, 2, 1, 1.0, 1.0);
        // 半透明红叠在黑底上约 128；全透明像素不改底色。
        assert!((face.rgba[(1 * 4 + 1) * 4] as i32 - 128).abs() <= 1);
        assert_eq!(face.rgba[(1 * 4 + 2) * 4], 0);
        assert_eq!(face.rgba[(1 * 4 + 2) * 4 + 3], 255);
    }
}