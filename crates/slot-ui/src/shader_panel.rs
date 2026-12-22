//! 游戏内「着色器 / 帧混合」半透明黑框浮层。
//!
//! 画面按 720×480 设计，再按当前画布等比缩放。输出是一张带 alpha 的整屏
//! face（面板外全透明），由前端叠在游戏帧之上；浮层打开时游戏继续运行，
//! 修改档位能立刻看到画面变化。

use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::Language;

const INK: [u8; 3] = [255, 255, 255];
const INK_DIM: [u8; 3] = [228, 228, 228];

/// 构建浮层。`shader` / `blending` 是已本地化的当前值文本。
pub fn shader_panel_face(
    selected: usize,
    shader: &str,
    blending: &str,
    lang: Language,
) -> UndoFace {
    let cw = crate::out_w();
    let ch = crate::out_h();
    let mut face = kb::blank(cw, ch, [0, 0, 0, 0]);

    let s = (cw as f32 / 720.0).min(ch as f32 / 480.0).max(0.5);
    // 参考图里的黑框接近整屏宽（约 88%）且水平居中，而不是贴在右下角。
    let panel_w = (cw as f32 * 0.88).round();
    let pad = (10.0 * s).round();
    let row_h = (46.0 * s).round();
    let row_gap = (6.0 * s).round();
    let section_gap = (8.0 * s).round();
    let footer_h = (34.0 * s).round();
    let panel_h = pad + row_h * 2.0 + row_gap + section_gap + footer_h;
    let panel_x = ((cw as f32 - panel_w) / 2.0).round();
    let panel_y = ch as f32 - (20.0 * s).round() - panel_h;

    // 底板：半透明黑，透出后面的游戏画面。
    fill_round_rect(&mut face, panel_x, panel_y, panel_w, panel_h, 7.0 * s, [0, 0, 0, 132]);

    let left_w = (panel_w * 0.44).round();
    let rows_x = panel_x + pad;
    let rows_w = panel_w - pad * 2.0;
    let label_px = 24.0 * s;
    let value_px = 24.0 * s;
    let labels = [
        slot_i18n::t(lang, "device.app.shader_panel.shader"),
        slot_i18n::t(lang, "device.app.shader_panel.blending"),
    ];
    let values = [shader, blending];

    for (i, (label, value)) in labels.iter().zip(values).enumerate() {
        let selected_row = selected == i;
        let y = panel_y + pad + i as f32 * (row_h + row_gap);
        if selected_row {
            fill_round_rect(&mut face, rows_x, y, rows_w, row_h, 4.0 * s, [255, 255, 255, 30]);
            // 右侧滚动/选中指示条，呼应参考图里选中行右边的白色竖条。
            fill_round_rect(
                &mut face,
                rows_x + rows_w - 4.0 * s,
                y + 7.0 * s,
                3.0 * s,
                row_h - 14.0 * s,
                1.5 * s,
                [255, 255, 255, 235],
            );
            arrow_right(
                &mut face,
                rows_x + 10.0 * s,
                y + row_h / 2.0,
                9.0 * s,
                12.0 * s,
                [255, 255, 255, 255],
            );
        }

        // 左列：行名。
        let label_x = rows_x + 27.0 * s;
        let label_max_w = left_w - 36.0 * s;
        let (label, lp) = kb::fit_line(label, label_max_w, label_px, 12.0 * s);
        let lh = kb::line_height(lp);
        let colour = if selected_row { INK } else { INK_DIM };
        kb::draw_text(&mut face, &label, lp, label_x, y + (row_h - lh) / 2.0, colour);

        // 右列：当前值；选中行在两侧显示 ◀ ▶。
        let col_x = rows_x + left_w;
        let col_w = rows_w - left_w;
        let arrow_w = 8.0 * s;
        let arrow_pad = 14.0 * s;
        let reserve = if selected_row {
            (arrow_w + arrow_pad) * 2.0
        } else {
            0.0
        };
        let (value, vp) = kb::fit_line(value, col_w - reserve - 12.0 * s, value_px, 12.0 * s);
        let vw = kb::ink_width(&value, vp);
        let vx = col_x + (col_w - vw) / 2.0;
        let vh = kb::line_height(vp);
        kb::draw_text(&mut face, &value, vp, vx, y + (row_h - vh) / 2.0, colour);
        if selected_row {
            let cy = y + row_h / 2.0;
            arrow_left(
                &mut face,
                col_x + arrow_pad,
                cy,
                7.0 * s,
                10.0 * s,
                [255, 255, 255, 250],
            );
            arrow_right(
                &mut face,
                col_x + col_w - arrow_pad - 7.0 * s,
                cy,
                7.0 * s,
                10.0 * s,
                [255, 255, 255, 250],
            );
        }
    }

    // 页脚：A 返回   ◀▶ 调整。
    let footer_y = panel_y + pad + row_h * 2.0 + row_gap + section_gap;
    fill_round_rect(
        &mut face,
        rows_x,
        footer_y - 4.0 * s,
        rows_w,
        (1.0 * s).max(1.0),
        0.0,
        [255, 255, 255, 34],
    );
    let footer_px = 14.0 * s;
    let back = slot_i18n::t(lang, "device.app.shader_panel.back");
    let adjust = slot_i18n::t(lang, "device.app.shader_panel.adjust");
    let key_r = 8.5 * s;
    let gap = 6.0 * s;
    let back_w = key_r * 2.0 + gap + kb::ink_width(back, footer_px);
    let arrows_w = 17.0 * s;
    let adjust_w = arrows_w + gap + kb::ink_width(adjust, footer_px);
    let between = 18.0 * s;
    let mut x = panel_x + (panel_w - (back_w + between + adjust_w)) / 2.0;
    let cy = footer_y + footer_h / 2.0;
    let footer_line = kb::line_height(footer_px);

    fill_circle(&mut face, x + key_r, cy, key_r, [255, 255, 255, 235]);
    let key_px = 11.5 * s;
    let key_w = kb::ink_width("A", key_px);
    let key_h = kb::line_height(key_px);
    kb::draw_text(
        &mut face,
        "A",
        key_px,
        x + key_r - key_w / 2.0,
        cy - key_h / 2.0,
        [16, 16, 16],
    );
    x += key_r * 2.0 + gap;
    kb::draw_text(&mut face, back, footer_px, x, cy - footer_line / 2.0, INK_DIM);
    x += kb::ink_width(back, footer_px) + between;

    // ◀ ▶ 方向键示意。
    let ah = 9.0 * s;
    let aw = 6.5 * s;
    arrow_left(&mut face, x, cy, aw, ah, [255, 255, 255, 225]);
    arrow_right(&mut face, x + aw + 4.0 * s, cy, aw, ah, [255, 255, 255, 225]);
    x += arrows_w + gap;
    kb::draw_text(
        &mut face,
        adjust,
        footer_px,
        x,
        cy - footer_line / 2.0,
        INK_DIM,
    );

    face
}

/// 源覆盖到 face：`colour` 是未预乘的 RGBA。
fn over(face: &mut UndoFace, x: i32, y: i32, colour: [u8; 4]) {
    if x < 0 || y < 0 || x >= face.w as i32 || y >= face.h as i32 {
        return;
    }
    let a = colour[3] as u32;
    if a == 0 {
        return;
    }
    let at = ((y as u32 * face.w + x as u32) * 4) as usize;
    if a == 255 {
        face.rgba[at..at + 4].copy_from_slice(&colour);
        return;
    }
    let da = face.rgba[at + 3] as u32;
    let out = a + da * (255 - a) / 255;
    if out == 0 {
        return;
    }
    for c in 0..3 {
        let dst = face.rgba[at + c] as u32;
        face.rgba[at + c] =
            ((colour[c] as u32 * a + dst * da * (255 - a) / 255 + out / 2) / out) as u8;
    }
    face.rgba[at + 3] = out as u8;
}

fn fill_round_rect(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    colour: [u8; 4],
) {
    let x0 = x.round() as i32;
    let y0 = y.round() as i32;
    let x1 = (x + w).round() as i32;
    let y1 = (y + h).round() as i32;
    let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    if r <= 0.25 {
        kb::fill(face, x, y, w, h, colour);
        return;
    }
    for yy in y0..y1 {
        for xx in x0..x1 {
            // 只对四个圆角区域做距离裁剪，内部像素直接填。
            let dx = if (xx as f32) < x + r {
                x + r - xx as f32
            } else if (xx as f32) > x + w - r - 1.0 {
                xx as f32 - (x + w - r - 1.0)
            } else {
                0.0
            };
            let dy = if (yy as f32) < y + r {
                y + r - yy as f32
            } else if (yy as f32) > y + h - r - 1.0 {
                yy as f32 - (y + h - r - 1.0)
            } else {
                0.0
            };
            if dx * dx + dy * dy <= r * r {
                over(face, xx, yy, colour);
            }
        }
    }
}

fn fill_circle(face: &mut UndoFace, cx: f32, cy: f32, r: f32, colour: [u8; 4]) {
    let x0 = (cx - r - 1.0).floor() as i32;
    let x1 = (cx + r + 1.0).ceil() as i32;
    let y0 = (cy - r - 1.0).floor() as i32;
    let y1 = (cy + r + 1.0).ceil() as i32;
    for yy in y0..y1 {
        for xx in x0..x1 {
            let d = ((xx as f32 + 0.5 - cx).powi(2) + (yy as f32 + 0.5 - cy).powi(2)).sqrt();
            let cov = (r - d + 0.5).clamp(0.0, 1.0);
            if cov > 0.0 {
                let mut c = colour;
                c[3] = (colour[3] as f32 * cov).round() as u8;
                over(face, xx, yy, c);
            }
        }
    }
}

/// 右指三角形：`x` 是左边（底边），`cy` 是垂直中心。
fn arrow_right(face: &mut UndoFace, x: f32, cy: f32, w: f32, h: f32, colour: [u8; 4]) {
    let x0 = x.round() as i32;
    let w = w.max(1.0);
    let h = h.max(2.0);
    let y0 = (cy - h / 2.0).floor() as i32;
    let y1 = (cy + h / 2.0).ceil() as i32;
    for yy in y0..y1 {
        let t = ((yy as f32 + 0.5 - (cy - h / 2.0)) / h).clamp(0.0, 1.0);
        let span = (1.0 - (t * 2.0 - 1.0).abs()) * w;
        let mut xx = 0.0;
        while xx < span {
            over(face, x0 + xx as i32, yy, colour);
            xx += 1.0;
        }
    }
}

/// 左指三角形：`x` 是左边（尖端），`cy` 是垂直中心。
fn arrow_left(face: &mut UndoFace, x: f32, cy: f32, w: f32, h: f32, colour: [u8; 4]) {
    let x1 = (x + w).round() as i32;
    let w = w.max(1.0);
    let h = h.max(2.0);
    let y0 = (cy - h / 2.0).floor() as i32;
    let y1 = (cy + h / 2.0).ceil() as i32;
    for yy in y0..y1 {
        let t = ((yy as f32 + 0.5 - (cy - h / 2.0)) / h).clamp(0.0, 1.0);
        let span = (1.0 - (t * 2.0 - 1.0).abs()) * w;
        let mut xx = 0.0;
        while xx < span {
            over(face, x1 - 1 - xx as i32, yy, colour);
            xx += 1.0;
        }
    }
}