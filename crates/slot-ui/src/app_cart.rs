//! 掌机货架的「应用」架画面与启动过渡画面。
//!
//! 应用卡带不进 `Platform` / `Cart` 体系，所以不参与 3D 卡带架绘制；但应用架
//! 仍然属于掌机的「书架」，由原生 `Phase::Shelf` 画出状态栏、柜机背景、实体
//! 卡槽铭牌与键帽图例。这里只生成一张**透明底**的整屏叠加层
//! （[`crate::plate::UndoFace`]，720×480 CPU 光栅化），包含：
//!
//! * 紧凑标题带（应用名）与一行版本 / 作者 / 本地数据胶囊；
//! * 烧录卡式的应用卡带列（选中卡居中聚焦，邻卡 0.78× 压暗，远卡 0.62× 露边）；
//! * 最多两行的薄简介铭牌（空货架时为下载引导）；
//! * 空货架占位卡。
//!
//! 由 `frontend::draw_app_shelf` 缓存上传，并插在原生书架绘制之后、顶部通知
//! 之前。顶部通知、状态栏、卡槽、键帽图例都不在这张图里。

use std::cell::RefCell;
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

/// 应用架叠加层的缓存键：应用清单、光标、顶部通知让位状态、语言任一变化都要重画。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppShelfView {
    pub apps: Vec<AppCard>,
    pub selected: usize,
    /// 顶部通知栈占用标题带时为 true：标题与元信息让位，卡带与简介保持不动。
    pub top_up: bool,
    pub language: Language,
}

/// 应用架键帽图例的缓存键：换架按键标签、是否空货架、语言。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppLegendKey {
    /// `PreviousShelf` / `NextShelf` 的当前物理键标签（如 `L1/R1`）；都没绑定时为 `None`。
    pub switch_key: Option<String>,
    pub empty: bool,
    pub language: Language,
}

const CART_W: f32 = 204.0;
const CART_H: f32 = 220.0;
const CART_RADIUS: f32 = 14.0;
const COVER: f32 = 174.0;
const COVER_X: f32 = 15.0;
const COVER_Y: f32 = 28.0;

const NEAR_SCALE: f32 = 0.78;
const NEAR_SHIFT: f32 = 0.344;
const NEAR_BRIGHT: f32 = 0.58;
const FAR_SCALE: f32 = 0.62;
const FAR_SHIFT: f32 = 0.515;
const FAR_BRIGHT: f32 = 0.40;

const CARD_CACHE_CAP: usize = 12;

thread_local! {
    static COVER_CACHE: RefCell<Vec<(PathBuf, Vec<u8>)>> = RefCell::new(Vec::new());
    /// 卡壳模板（`[未选中, 选中]`）：外壳渐变、握持槽、标签窗、微印与状态灯
    /// 都与具体应用无关，整机生命周期里每种状态只光栅化一次。
    static SHELL_CACHE: RefCell<[Option<Vec<u8>>; 2]> = const { RefCell::new([None, None]) };
}

fn key(lang: Language, name: &'static str, fallback: &'static str) -> &'static str {
    let text = slot_i18n::t(lang, name);
    if text.is_empty() || text == name {
        fallback
    } else {
        text
    }
}

/// 键帽图例里「换架」的短标签。
pub fn switch_rack_label(lang: Language) -> &'static str {
    key(lang, "device.app.app_shelf.switch_rack", "换架")
}

/// 首字占位的底色：与游戏卡带共用 `cart::label_colour` 的 FNV 稳定散列。
fn placeholder_colour(name: &str) -> [u8; 4] {
    let [r, g, b] = crate::cart::label_colour(name);
    [r, g, b, 255]
}

fn first_char(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn cover_pixels(path: &PathBuf) -> Option<Vec<u8>> {
    if let Some(hit) = COVER_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(cached, _)| cached == path)
            .map(|(_, pixels)| pixels.clone())
    }) {
        return Some(hit);
    }
    let pixels = crate::art::cover(path, COVER as u32, COVER as u32)?;
    COVER_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= CARD_CACHE_CAP {
            cache.remove(0);
        }
        cache.push((path.clone(), pixels.clone()));
    });
    Some(pixels)
}

/// Source-over composite of one straight-alpha colour onto a transparent-capable face.
fn blend_px(face: &mut UndoFace, x: i32, y: i32, colour: [u8; 4], coverage: f32) {
    if x < 0 || y < 0 || x >= face.w as i32 || y >= face.h as i32 || coverage <= 0.0 {
        return;
    }
    let i = ((y as u32 * face.w + x as u32) * 4) as usize;
    let src = (colour[3] as f32 * coverage.clamp(0.0, 1.0) / 255.0).clamp(0.0, 1.0);
    if src <= 0.0 {
        return;
    }
    let dst = face.rgba[i + 3] as f32 / 255.0;
    let out = src + dst * (1.0 - src);
    if out <= 0.0 {
        return;
    }
    for c in 0..3 {
        let a = colour[c] as f32 / 255.0;
        let b = face.rgba[i + c] as f32 / 255.0;
        face.rgba[i + c] = (((a * src + b * dst * (1.0 - src)) / out) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    face.rgba[i + 3] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn round_cov(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    if w <= 0.0 || h <= 0.0 || px < x || py < y || px >= x + w || py >= y + h {
        return 0.0;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let cx = px.clamp(x + r, x + w - r);
    let cy = py.clamp(y + r, y + h - r);
    let dx = px - cx;
    let dy = py - cy;
    (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0)
}

/// Rounded-rect ring (border) drawn as outer coverage minus inner coverage.
#[allow(clippy::too_many_arguments)]
fn fill_round_ring(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    thickness: f32,
    colour: [u8; 4],
) {
    let x0 = x.floor().max(0.0) as i32;
    let y0 = y.floor().max(0.0) as i32;
    let x1 = (x + w).ceil().min(face.w as f32) as i32;
    let y1 = (y + h).ceil().min(face.h as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let cx = px as f32 + 0.5;
            let cy = py as f32 + 0.5;
            let outer = round_cov(cx, cy, x, y, w, h, r);
            if outer <= 0.0 {
                continue;
            }
            let inner = round_cov(
                cx,
                cy,
                x + thickness,
                y + thickness,
                (w - 2.0 * thickness).max(0.0),
                (h - 2.0 * thickness).max(0.0),
                (r - thickness).max(0.0),
            );
            let cov = (outer - inner).max(0.0);
            if cov > 0.0 {
                blend_px(face, px, py, colour, cov);
            }
        }
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn shell_gradient(t: f32, selected: bool) -> [f32; 3] {
    let (top, mid_at, mid, bottom) = if selected {
        (
            [52.0, 54.0, 65.0],
            0.50,
            [37.0, 39.0, 47.0],
            [29.0, 30.0, 37.0],
        )
    } else {
        (
            [45.0, 47.0, 56.0],
            0.55,
            [35.0, 37.0, 44.0],
            [31.0, 32.0, 39.0],
        )
    };
    if t <= mid_at {
        lerp3(top, mid, t / mid_at)
    } else {
        lerp3(mid, bottom, (t - mid_at) / (1.0 - mid_at))
    }
}

/// Cartridge shell outline: chamfered top shoulders and rounded bottom corners.
fn shell_polygon(m: f32) -> Vec<(f32, f32)> {
    let x0 = m;
    let x1 = CART_W - m;
    let y0 = m;
    let y1 = CART_H - m;
    let chamfer = (15.0 - (m - 1.0) * 0.35).max(4.0);
    let r = (13.0 - (m - 1.0) * 0.5).max(2.0);
    let mut pts = vec![
        (x0 + chamfer, y0),
        (x1 - chamfer, y0),
        (x1, y0 + chamfer),
        (x1, y1 - r),
    ];
    for i in 1..=6 {
        let a = std::f32::consts::FRAC_PI_2 * (i as f32 / 6.0);
        pts.push((x1 - r + r * a.cos(), y1 - r + r * a.sin()));
    }
    pts.push((x0 + r, y1));
    for i in 1..=6 {
        let a = std::f32::consts::FRAC_PI_2 * (1.0 + i as f32 / 6.0);
        pts.push((x0 + r + r * a.cos(), y1 - r + r * a.sin()));
    }
    pts.push((x0, y0 + chamfer));
    pts
}

fn point_in_poly(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let crosses = (yi > y) != (yj > y)
            && x < (xj - xi) * (y - yi) / (yj - yi + f32::EPSILON) + xi;
        if crosses {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn paint_shell(face: &mut UndoFace, selected: bool) {
    let outer = shell_polygon(1.0);
    let inner = shell_polygon(2.4);
    let highlight = if selected { 0.26 } else { 0.14 };
    for py in 0..CART_H as u32 {
        for px in 0..CART_W as u32 {
            let mut cov = 0.0f32;
            let mut acc = [0.0f32; 3];
            for oy in [0.25f32, 0.75f32] {
                for ox in [0.25f32, 0.75f32] {
                    let x = px as f32 + ox;
                    let y = py as f32 + oy;
                    if !point_in_poly(&outer, x, y) {
                        continue;
                    }
                    cov += 1.0;
                    let mut c = shell_gradient(y / CART_H, selected);
                    if y < 2.8 && x > 12.0 && x < CART_W - 12.0 {
                        let t = highlight * (1.0 - ((y - 1.0) / 1.8).clamp(0.0, 1.0));
                        for k in 0..3 {
                            c[k] = c[k] * (1.0 - t) + 255.0 * t;
                        }
                    }
                    if !point_in_poly(&inner, x, y) {
                        for k in 0..3 {
                            c[k] = c[k] * 0.89 + 255.0 * 0.11;
                        }
                    }
                    for k in 0..3 {
                        acc[k] += c[k];
                    }
                }
            }
            if cov <= 0.0 {
                continue;
            }
            let inv = 1.0 / cov;
            let colour = [
                (acc[0] * inv).round() as u8,
                (acc[1] * inv).round() as u8,
                (acc[2] * inv).round() as u8,
                255,
            ];
            blend_px(face, px as i32, py as i32, colour, cov / 4.0);
        }
    }
}

fn paint_cover(face: &mut UndoFace, card: &AppCard) -> bool {
    let x = COVER_X;
    let y = COVER_Y;
    if let Some(path) = &card.cover {
        if let Some(pixels) = cover_pixels(path) {
            let size = COVER as u32;
            for py in 0..size {
                for px in 0..size {
                    let cov = round_cov(px as f32 + 0.5, py as f32 + 0.5, x, y, COVER, COVER, 4.0);
                    if cov <= 0.0 {
                        continue;
                    }
                    let si = ((py * size + px) * 4) as usize;
                    let alpha = pixels[si + 3] as f32 / 255.0;
                    if alpha <= 0.0 {
                        continue;
                    }
                    blend_px(
                        face,
                        x as i32 + px as i32,
                        y as i32 + py as i32,
                        [pixels[si], pixels[si + 1], pixels[si + 2], 255],
                        cov * alpha,
                    );
                }
            }
            return true;
        }
    }
    false
}

fn paint_placeholder(face: &mut UndoFace, card: &AppCard) {
    let x = COVER_X;
    let y = COVER_Y;
    let size = COVER;
    sw::fill_round(face, x, y, size, size, 4.0, placeholder_colour(&card.name));
    // 135° 斜向高光：左上微亮、右下微暗。
    for py in 0..size as u32 {
        for px in 0..size as u32 {
            let cov = round_cov(px as f32 + 0.5, py as f32 + 0.5, x, y, size, size, 4.0);
            if cov <= 0.0 {
                continue;
            }
            let t = ((px + py) as f32) / (2.0 * size);
            let (colour, alpha) = if t < 0.5 {
                ([255, 255, 255, 255], 0.16 * (1.0 - 2.0 * t))
            } else {
                ([0, 0, 0, 255], 0.16 * (2.0 * t - 1.0))
            };
            blend_px(
                face,
                x as i32 + px as i32,
                y as i32 + py as i32,
                colour,
                cov * alpha,
            );
        }
    }
    fill_round_ring(face, x + 6.0, y + 6.0, size - 12.0, size - 12.0, 3.0, 1.0, [255, 255, 255, 51]);
    let ch = first_char(&card.name);
    kb::draw_box(face, &ch, 76.0, 40.0, x, y + 34.0, size, 78.0, [244, 244, 241]);
    kb::draw_box(face, "LINKSLOT OS", 9.0, 7.0, x, y + 122.0, size, 14.0, [232, 232, 228]);
}

/// 原生 204×220 的静态卡壳模板（透明底，尚未贴封面）。
fn cart_template(selected: bool) -> Vec<u8> {
    let index = usize::from(selected);
    let cached = SHELL_CACHE.with(|cache| cache.borrow()[index].clone());
    if let Some(rgba) = cached {
        return rgba;
    }
    let mut face = UndoFace {
        rgba: vec![0u8; 204 * 220 * 4],
        w: CART_W as u32,
        h: CART_H as u32,
    };
    paint_shell(&mut face, selected);
    // 顶部握持槽。
    sw::fill_round(&mut face, 32.0, 7.0, 140.0, 2.2, 1.1, [21, 22, 27, 204]);
    sw::fill_round(&mut face, 36.0, 12.0, 132.0, 2.0, 1.0, [21, 22, 27, 179]);
    sw::fill_round(&mut face, 40.0, 17.0, 124.0, 1.8, 0.9, [21, 22, 27, 153]);
    // 标签窗：浅描边 + 深黑内腔 + 封面底衬。
    sw::fill_round(&mut face, 11.0, 24.0, 182.0, 182.0, 8.0, [255, 255, 255, 15]);
    sw::fill_round(&mut face, 12.0, 25.0, 180.0, 180.0, 7.0, [15, 16, 20, 255]);
    sw::fill_round(&mut face, COVER_X, COVER_Y, COVER, COVER, 4.0, [22, 23, 28, 255]);
    // 底部型号微印与状态灯。
    let mark = if selected { [124, 126, 137] } else { [110, 109, 121] };
    kb::draw_text(&mut face, "LS-APP", 8.5, 15.0, 206.0, mark);
    if selected {
        sw::fill_round(&mut face, 177.0, 201.0, 16.0, 16.0, 8.0, [124, 142, 255, 56]);
    }
    let led = if selected { [169, 181, 255, 255] } else { [71, 74, 92, 255] };
    sw::fill_round(&mut face, 181.8, 205.8, 6.4, 6.4, 3.2, led);
    SHELL_CACHE.with(|cache| {
        cache.borrow_mut()[index] = Some(face.rgba.clone());
    });
    face.rgba
}

/// 渲染一张原生 204×220 的卡带贴面（透明底）：共享卡壳模板 + 本应用的封面/占位。
fn render_cart(card: &AppCard, selected: bool) -> Vec<u8> {
    let mut face = UndoFace {
        rgba: cart_template(selected),
        w: CART_W as u32,
        h: CART_H as u32,
    };
    if !paint_cover(&mut face, card) {
        paint_placeholder(&mut face, card);
    }
    face.rgba
}

fn blit_card(
    face: &mut UndoFace,
    card_rgba: &[u8],
    x: f32,
    y: f32,
    scale: f32,
    brightness: f32,
) {
    let tw = (CART_W * scale).round().max(1.0) as u32;
    let th = (CART_H * scale).round().max(1.0) as u32;
    let scaled: Vec<u8> = if (scale - 1.0).abs() < 0.001 && tw == CART_W as u32 && th == CART_H as u32 {
        card_rgba.to_vec()
    } else {
        crate::art::stretch_rgba(card_rgba, CART_W as u32, CART_H as u32, tw, th)
    };
    let ox = x.round() as i32;
    let oy = y.round() as i32;
    for sy in 0..th {
        let ty = oy + sy as i32;
        if ty < 0 || ty >= face.h as i32 {
            continue;
        }
        for sx in 0..tw {
            let tx = ox + sx as i32;
            if tx < 0 || tx >= face.w as i32 {
                continue;
            }
            let si = ((sy * tw + sx) * 4) as usize;
            let a = scaled[si + 3];
            if a == 0 {
                continue;
            }
            let colour = [
                (scaled[si] as f32 * brightness).round().clamp(0.0, 255.0) as u8,
                (scaled[si + 1] as f32 * brightness).round().clamp(0.0, 255.0) as u8,
                (scaled[si + 2] as f32 * brightness).round().clamp(0.0, 255.0) as u8,
                255,
            ];
            blend_px(face, tx, ty, colour, a as f32 / 255.0);
        }
    }
}

fn round_rect_sdf(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let qx = (px - cx).abs() - (w / 2.0 - r);
    let qy = (py - cy).abs() - (h / 2.0 - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

#[allow(clippy::too_many_arguments)]
fn draw_soft_shadow(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    spread: f32,
    offset_y: f32,
    alpha: f32,
) {
    let x0 = (x - spread).floor().max(0.0) as i32;
    let y0 = (y + offset_y - spread).floor().max(0.0) as i32;
    let x1 = (x + w + spread).ceil().min(face.w as f32) as i32;
    let y1 = (y + offset_y + h + spread).ceil().min(face.h as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let d = round_rect_sdf(px as f32 + 0.5, py as f32 + 0.5, x, y + offset_y, w, h, r);
            if d >= spread {
                continue;
            }
            let t = (1.0 - (d.max(0.0) / spread)).powf(2.2);
            blend_px(face, px, py, [0, 0, 0, 255], alpha * t);
        }
    }
}

fn draw_floor_shadow(face: &mut UndoFace, cx: f32, top: f32, rx: f32, ry: f32) {
    let x0 = (cx - rx).floor().max(0.0) as i32;
    let y0 = top.floor().max(0.0) as i32;
    let x1 = (cx + rx).ceil().min(face.w as f32) as i32;
    let y1 = (top + ry * 2.0).ceil().min(face.h as f32) as i32;
    let cy = top + ry;
    for py in y0..y1 {
        for px in x0..x1 {
            let nx = (px as f32 + 0.5 - cx) / rx;
            let ny = (py as f32 + 0.5 - cy) / ry;
            let d = (nx * nx + ny * ny).sqrt();
            if d >= 1.0 {
                continue;
            }
            let alpha = 0.58 * (1.0 - d).powf(1.2);
            blend_px(face, px, py, [0, 0, 0, 255], alpha);
        }
    }
}

/// 简介铭牌底色与描边：跟随当前主题（Warm 下即 #1B1B1E / #3A3A42 的半透明）。
fn plate_colours() -> ([u8; 4], [u8; 4]) {
    let bg = sw::bg();
    let rim = sw::surface_border();
    ([bg[0], bg[1], bg[2], 224], [rim[0], rim[1], rim[2], 235])
}

/// 「本地数据」胶囊的（底、描边、文字）配色：Warm 用靛蓝半透，Paper 用深靛蓝字。
fn badge_colours() -> ([u8; 4], [u8; 4], [u8; 3]) {
    if sw::is_light() {
        ([76, 95, 217, 46], [76, 95, 217, 140], [51, 67, 168])
    } else {
        ([76, 95, 217, 71], [155, 170, 255, 92], [212, 217, 255])
    }
}

fn draw_meta_row(face: &mut UndoFace, card: &AppCard, lang: Language, screen_w: f32, top: f32) {
    let px = 12.0;
    let version = format!("v{}", card.version);
    let author = card.author.trim();
    let mut parts: Vec<(String, [u8; 3])> = Vec::new();
    parts.push((version, sw::ink_selected()));
    if !author.is_empty() {
        parts.push(("·".to_string(), [102, 101, 113]));
        parts.push((author.to_string(), sw::ink_dim()));
    }
    let gap = 7.0;
    let mut total = 0.0;
    for (i, (text, _)) in parts.iter().enumerate() {
        if i > 0 {
            total += gap;
        }
        total += kb::ink_width(text, px);
    }
    let badge = card
        .has_data
        .then(|| key(lang, "device.app.app_shelf.has_data", "本地数据"));
    let badge_w = match badge {
        Some(text) => 14.0 + 10.0 + 4.0 + kb::ink_width(text, 10.0),
        None => 0.0,
    };
    let badge_gap = if badge.is_some() { 10.0 } else { 0.0 };
    total += badge_gap + badge_w;
    let lh = kb::line_height(px);
    let text_top = top + (20.0 - lh) / 2.0;
    let mut x = ((screen_w - total) / 2.0).max(8.0);
    for (text, colour) in &parts {
        let tw = kb::ink_width(text, px);
        kb::draw_text(face, text, px, x, text_top, *colour);
        x += tw + gap;
    }
    if let Some(text) = badge {
        let bx = x - gap + badge_gap;
        let by = top + 1.0;
        let (badge_fill, badge_rim, badge_ink) = badge_colours();
        sw::fill_round(face, bx, by, badge_w, 18.0, 4.0, badge_fill);
        fill_round_ring(face, bx, by, badge_w, 18.0, 4.0, 1.0, badge_rim);
        // 小文件夹图标（10×10）。
        let ix = bx + 7.0;
        let iy = by + 4.0;
        let ink = [badge_ink[0], badge_ink[1], badge_ink[2], 235];
        sw::fill_round(face, ix + 0.8, iy + 0.8, 4.6, 3.2, 0.8, ink);
        sw::fill_round(face, ix, iy + 2.4, 10.0, 7.6, 1.3, ink);
        let text_px = 10.0;
        let th = kb::line_height(text_px);
        kb::draw_text(
            face,
            text,
            text_px,
            ix + 10.0 + 4.0,
            by + (18.0 - th) / 2.0,
            badge_ink,
        );
    }
}

fn stamp_disc(face: &mut UndoFace, cx: f32, cy: f32, r: f32, colour: [u8; 4]) {
    let x0 = (cx - r - 1.0).floor().max(0.0) as i32;
    let y0 = (cy - r - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + r + 1.0).ceil().min(face.w as f32) as i32;
    let y1 = (cy + r + 1.0).ceil().min(face.h as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let cov = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_px(face, px, py, colour, cov);
            }
        }
    }
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let qx = ax + dx * t;
    let qy = ay + dy * t;
    ((px - qx).powi(2) + (py - qy).powi(2)).sqrt()
}

fn paint_segments(
    face: &mut UndoFace,
    segments: &[(f32, f32, f32, f32)],
    thickness: f32,
    colour: [u8; 4],
) {
    let half = thickness / 2.0;
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for &(ax, ay, bx, by) in segments {
        min_x = min_x.min(ax).min(bx);
        max_x = max_x.max(ax).max(bx);
        min_y = min_y.min(ay).min(by);
        max_y = max_y.max(ay).max(by);
    }
    let x0 = (min_x - half - 1.0).floor().max(0.0) as i32;
    let y0 = (min_y - half - 1.0).floor().max(0.0) as i32;
    let x1 = (max_x + half + 1.0).ceil().min(face.w as f32) as i32;
    let y1 = (max_y + half + 1.0).ceil().min(face.h as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let mut cov = 0.0f32;
            for &(ax, ay, bx, by) in segments {
                let d = dist_to_segment(px as f32 + 0.5, py as f32 + 0.5, ax, ay, bx, by);
                cov = cov.max((half + 0.5 - d).clamp(0.0, 1.0));
            }
            if cov > 0.0 {
                blend_px(face, px, py, colour, cov);
            }
        }
    }
}

/// 空货架的虚线占位卡（原生 204×220，透出底层壁纸）。
fn render_ghost() -> Vec<u8> {
    let mut face = UndoFace {
        rgba: vec![0u8; 204 * 220 * 4],
        w: CART_W as u32,
        h: CART_H as u32,
    };
    let poly = shell_polygon(2.0);
    for py in 0..CART_H as u32 {
        for px in 0..CART_W as u32 {
            let mut inside = 0.0f32;
            for oy in [0.25f32, 0.75f32] {
                for ox in [0.25f32, 0.75f32] {
                    if point_in_poly(&poly, px as f32 + ox, py as f32 + oy) {
                        inside += 1.0;
                    }
                }
            }
            if inside > 0.0 {
                blend_px(
                    &mut face,
                    px as i32,
                    py as i32,
                    [38, 38, 43, 255],
                    inside / 4.0 * (140.0 / 255.0),
                );
            }
        }
    }
    // 虚线轮廓（dash 7 / gap 6）。
    let dash = 7.0f32;
    let gap = 6.0f32;
    let period = dash + gap;
    let mut walked = 0.0f32;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let mut t = 0.0f32;
        while t <= len {
            if (walked + t) % period < dash && len > 0.0 {
                let k = t / len;
                stamp_disc(
                    &mut face,
                    a.0 + (b.0 - a.0) * k,
                    a.1 + (b.1 - a.1) * k,
                    1.0,
                    [90, 89, 102, 255],
                );
            }
            t += 0.5;
        }
        walked += len;
    }
    // 空标签窗与朝下的下载箭头。
    sw::fill_round(&mut face, 15.0, 28.0, 174.0, 174.0, 8.0, [22, 22, 26, 140]);
    fill_round_ring(&mut face, 15.0, 28.0, 174.0, 174.0, 8.0, 1.5, [70, 69, 80, 255]);
    paint_segments(
        &mut face,
        &[
            (102.0, 77.0, 102.0, 142.0),
            (81.0, 123.0, 102.0, 144.0),
            (123.0, 123.0, 102.0, 144.0),
        ],
        5.0,
        [155, 170, 255, 217],
    );
    sw::fill_round(&mut face, 82.0, 154.0, 40.0, 4.0, 2.0, [119, 118, 138, 255]);
    kb::draw_text(&mut face, "LS-APP", 8.5, 15.0, 206.0, [110, 109, 121]);
    face.rgba
}

fn draw_plate(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fill: [u8; 4],
    rim: [u8; 4],
) {
    sw::fill_round(face, x, y, w, h, 11.0, fill);
    fill_round_ring(face, x, y, w, h, 11.0, 1.0, rim);
}

/// 应用架叠加层：透明底，只画标题带、卡带列与简介铭牌。
///
/// 调用方需要把它叠在原生书架（背景 + 实体卡槽 + 状态栏 + 键帽图例）之上，
/// 并把原生顶部通知 / Toast 画在它之上。
pub fn shelf_face(view: &AppShelfView) -> UndoFace {
    let w = out_w() as f32;
    let h = out_h() as f32;
    let square = out_w() == out_h();
    let off = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    let title_y = 36.0 + off * 0.52;
    let meta_bottom = title_y + 48.0;
    let base_k = if w < 700.0 { 0.94 } else { 1.0 };
    let sq_boost = if square { 1.08 } else { 1.0 };
    let cart_w = (CART_W * base_k * sq_boost).round();
    let cart_h = (CART_H * base_k * sq_boost).round();
    let cart_top = (meta_bottom + if square { 34.0 } else { 32.0 }).round();
    let card_scale = cart_w / CART_W;

    let mut face = kb::blank(out_w(), out_h(), [0, 0, 0, 0]);
    let lang = view.language;
    let (plate_fill, plate_rim) = plate_colours();

    if view.apps.is_empty() {
        // 空货架：虚线占位卡 + 上传引导铭牌，不画标题与 A 启动。
        let gx = (w / 2.0 - cart_w / 2.0).round();
        let gy = cart_top + 6.0;
        blit_card(&mut face, &render_ghost(), gx, gy, card_scale, 1.0);

        let plate_w = w - 96.0;
        let plate_x = (w - plate_w) / 2.0;
        let plate_y = cart_top + cart_h + 14.0;
        draw_plate(
            &mut face,
            plate_x,
            plate_y,
            plate_w,
            68.0,
            plate_fill,
            plate_rim,
        );
        kb::draw_box(
            &mut face,
            key(lang, "device.app.shelf.empty", "还没有安装应用"),
            16.0,
            11.0,
            plate_x + 20.0,
            plate_y + 14.0,
            plate_w - 40.0,
            20.0,
            sw::ink(),
        );
        kb::draw_box(
            &mut face,
            key(
                lang,
                "device.app.app_shelf.empty_hint",
                "在电脑浏览器打开设备管理网页，上传 .lsa 应用卡带",
            ),
            12.0,
            9.0,
            plate_x + 20.0,
            plate_y + 38.0,
            plate_w - 40.0,
            16.0,
            sw::ink_dim(),
        );
        return face;
    }

    let selected = view.selected.min(view.apps.len() - 1);
    let selected_card = &view.apps[selected];
    let len = view.apps.len() as i32;

    // 标题带与元信息行（顶部通知上来时让位）。
    if !view.top_up {
        kb::draw_box(
            &mut face,
            &selected_card.name,
            20.0,
            15.0,
            28.0,
            title_y,
            w - 56.0,
            24.0,
            sw::ink(),
        );
        draw_meta_row(&mut face, selected_card, lang, w, title_y + 26.0);
    }

    // 地面投影。
    draw_floor_shadow(
        &mut face,
        w / 2.0,
        cart_top + cart_h - 10.0,
        cart_w * 0.7,
        13.0,
    );

    // 两侧邻卡 / 远卡：按真实列表下标取，不重复绘制，不循环回绕。
    for rel in [-2i32, 2, -1, 1] {
        let idx = selected as i32 + rel;
        if idx < 0 || idx >= len {
            continue;
        }
        if len < 4 && rel.abs() == 2 {
            continue;
        }
        let (shift, sc, bright) = match rel {
            -2 | 2 => (if rel < 0 { -FAR_SHIFT } else { FAR_SHIFT }, FAR_SCALE, FAR_BRIGHT),
            _ => (if rel < 0 { -NEAR_SHIFT } else { NEAR_SHIFT }, NEAR_SCALE, NEAR_BRIGHT),
        };
        let scale = card_scale * sc;
        let cw = (CART_W * scale).round();
        let ch = (CART_H * scale).round();
        let cx = w / 2.0 + w * shift;
        let left = (cx - cw / 2.0).round();
        let top = cart_top + (cart_h - ch);
        let rgba = render_cart(&view.apps[idx as usize], false);
        blit_card(&mut face, &rgba, left, top, scale, bright);
    }

    // 选中卡：靛蓝柔光 + 投影 + 暖白细圈聚焦。
    let sel_left = (w / 2.0 - cart_w / 2.0).round();
    let radius = CART_RADIUS * card_scale;
    sw::fill_round(
        &mut face,
        sel_left - 6.0,
        cart_top - 6.0,
        cart_w + 12.0,
        cart_h + 12.0,
        radius + 6.0,
        [76, 95, 217, 61],
    );
    draw_soft_shadow(
        &mut face,
        sel_left,
        cart_top,
        cart_w,
        cart_h,
        radius,
        18.0,
        14.0,
        0.52,
    );
    let rgba = render_cart(selected_card, true);
    blit_card(&mut face, &rgba, sel_left, cart_top, card_scale, 1.0);
    fill_round_ring(
        &mut face,
        sel_left - 5.0,
        cart_top - 5.0,
        cart_w + 10.0,
        cart_h + 10.0,
        radius + 5.0,
        2.0,
        [244, 244, 241, 240],
    );

    // 简介薄铭牌：最多两行 14px。
    let plate_w = w - 96.0;
    let plate_x = (w - plate_w) / 2.0;
    let plate_y = cart_top + cart_h + 10.0;
    draw_plate(
        &mut face,
        plate_x,
        plate_y,
        plate_w,
        60.0,
        plate_fill,
        plate_rim,
    );
    let description = if selected_card.description.trim().is_empty() {
        key(lang, "device.app.app_cart.no_description", "这个应用没有写简介")
    } else {
        selected_card.description.as_str()
    };
    kb::draw_wrapped(
        &mut face,
        description,
        14.0,
        9.0,
        plate_x + 18.0,
        plate_y + 4.0,
        plate_w - 36.0,
        52.0,
        2,
        sw::ink(),
    );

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
    fn shelf_face_is_a_transparent_canvas_overlay_and_renders_cards() {
        let view = AppShelfView {
            apps: vec![card("alpha"), card("beta"), card("gamma"), card("delta")],
            selected: 2,
            top_up: false,
            language: Language::ZhCn,
        };
        let face = shelf_face(&view);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        assert_eq!(face.rgba.len(), (face.w * face.h * 4) as usize);
        // 透明底：状态栏左缘与底栏原样留给原生层。
        assert_eq!(face.rgba[3], 0);
        let bottom = ((face.h - 2) * face.w * 4) as usize;
        assert_eq!(face.rgba[bottom + 3], 0);
        // 舞台中央的选中卡是不透明的。
        let mid = (((face.h / 2) * face.w + face.w / 2) * 4) as usize;
        assert_eq!(face.rgba[mid + 3], 255);
    }

    #[test]
    fn top_up_hides_header_but_keeps_cards() {
        let view = AppShelfView {
            apps: vec![card("alpha"), card("beta")],
            selected: 0,
            top_up: false,
            language: Language::ZhCn,
        };
        let with_header = shelf_face(&view);
        let mut quiet = view.clone();
        quiet.top_up = true;
        let without_header = shelf_face(&quiet);
        assert_ne!(with_header.rgba, without_header.rgba);
        // 选中卡区域保持不变。
        let w = out_w() as u32;
        let at = |face: &UndoFace, x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            face.rgba[i..i + 4].to_vec()
        };
        assert_eq!(at(&with_header, w / 2, 230), at(&without_header, w / 2, 230));
    }

    #[test]
    fn empty_shelf_face_renders_without_panicking() {
        let view = AppShelfView {
            apps: Vec::new(),
            selected: 0,
            top_up: false,
            language: Language::EnUs,
        };
        let face = shelf_face(&view);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        assert_eq!(face.rgba[3], 0);
    }

    #[test]
    fn selected_index_past_the_end_is_clamped() {
        let view = AppShelfView {
            apps: vec![card("only")],
            selected: 9,
            top_up: false,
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
    fn blit_card_composites_scaled_alpha() {
        let mut face = kb::blank(40, 40, [0, 0, 0, 0]);
        let mut src = vec![0u8; 204 * 220 * 4];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        blit_card(&mut face, &src, 2.0, 3.0, 0.1, 0.5);
        let at = ((5 * 40 + 5) * 4) as usize;
        assert!((face.rgba[at] as i32 - 128).abs() <= 2);
        assert_eq!(face.rgba[at + 3], 255);
        // 画布外和未覆盖区域保持透明。
        assert_eq!(face.rgba[39 * 40 * 4 + 3], 0);
    }

    #[test]
    fn placeholder_colour_follows_cart_label_hash() {
        let colour = placeholder_colour("文件工具");
        assert_eq!(&colour[..3], &crate::cart::label_colour("文件工具"));
    }
}
