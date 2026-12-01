//! 护栏：浅色主题下键帽条必须还看得见。
//!
//! `plate.rs` 曾经把胶囊底色和文字写死成奶油白；`surface()` 在纸本主题是近白，
//! 于是整条提示栏（七个页面 + 所有弹窗都用的组件）在浅色下几乎不可见。这个
//! 测试把主题固定成 Paper，确认键帽仍然用主题的 `ink()` 画在卡片上、并且和
//! 卡片底色对比足够。

use slot_store::{Theme, ThemePreset};
use slot_ui::switch_style as sw;
use slot_ui::{draw_hint_bar, set_theme, HintCap, UndoFace, OUT_H, OUT_W};

fn blank() -> UndoFace {
    UndoFace {
        rgba: vec![0u8; (OUT_W * OUT_H * 4) as usize],
        w: OUT_W,
        h: OUT_H,
    }
}

#[test]
fn the_keycap_bar_stays_readable_on_the_light_preset() {
    set_theme(Theme::preset(ThemePreset::Paper));

    let mut face = blank();
    // 弹窗卡片底：浅色主题下是近白。
    sw::fill_round(
        &mut face,
        0.0,
        0.0,
        OUT_W as f32,
        OUT_H as f32,
        0.0,
        sw::surface(),
    );
    draw_hint_bar(
        &mut face,
        40.0,
        400.0,
        640.0,
        &[
            (HintCap::Key("A"), "确认"),
            (HintCap::VerticalArrows, "选择"),
        ],
    );

    let ink = sw::ink();
    let surface = sw::surface();
    let mut caps = 0u32;
    for y in 400..430u32 {
        for x in 0..OUT_W {
            let at = ((y * OUT_W + x) * 4) as usize;
            if face.rgba[at] == ink[0] && face.rgba[at + 1] == ink[1] && face.rgba[at + 2] == ink[2]
            {
                caps += 1;
            }
        }
    }
    assert!(
        caps > 300,
        "浅色主题下键帽没有用主题墨水画出来：{caps} 个键帽像素"
    );

    // 键帽（ink）与卡片（surface）必须拉开对比，否则等于没画。
    let contrast = (ink[0] as i32 - surface[0] as i32).abs()
        + (ink[1] as i32 - surface[1] as i32).abs()
        + (ink[2] as i32 - surface[2] as i32).abs();
    assert!(
        contrast > 200,
        "键帽与卡片底色的对比只有 {contrast}，浅色主题下糊成一片"
    );
}
