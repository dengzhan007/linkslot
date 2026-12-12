//! 三画幅上"黑边只允许出现在一条轴上"的护栏。
//!
//! 用户口径：最大化利用屏幕——要么左右留边，要么上下留边，绝不同时四边留。
//! 这里把每种机种在 640×480 / 720×720 上的实际画面矩形算出来，逐条断言。

use slot_gfx::{Canvas, Class};
use slot_store::Platform;

/// 与 `App::picture_aspect` 同一条判定：非 Wide + Stretch 时，主机按 4:3 铺。
fn aspect_for(class: Class, platform: Platform) -> Option<f32> {
    if class == Class::Wide {
        return None;
    }
    match platform {
        Platform::Fc | Platform::Sfc | Platform::Md => Some(4.0 / 3.0),
        _ => None,
    }
}

/// 该机种在画布上的画面矩形（`t = 1.0` 即开机动画结束后的终态）。
fn picture_rect(canvas: Canvas, platform: Platform) -> (f32, f32, f32, f32) {
    if let Some(aspect) = aspect_for(canvas.class(), platform) {
        return slot_gfx::screen_rect_aspect(canvas, aspect, 1.0);
    }
    let (w, h) = match platform {
        // GB/GBC 的帧比画面大：按裁剪后的 160×144 算（设计 D6-1）。
        Platform::Gb | Platform::Gbc => (160, 144),
        _ => platform.frame(),
    };
    slot_gfx::screen_rect_fit(canvas, w, h, 1.0)
}

fn bars(rect: (f32, f32, f32, f32), canvas: Canvas) -> (f32, f32, f32, f32) {
    let (x, y, w, h) = rect;
    let cw = canvas.w() as f32;
    let ch = canvas.h() as f32;
    (x, y, cw - (x + w), ch - (y + h))
}

#[test]
fn a_picture_leaves_bars_on_at_most_one_axis() {
    // 街机在 720×720 上走 `arcade_game_rect_for`，其余机种走 fit。
    // 这里覆盖新画幅；Wide 是历史基线（街机 600×450 就是四边留边），不在此列。
    let platforms = [
        Platform::Gba,
        Platform::Gb,
        Platform::Gbc,
        Platform::Fc,
        Platform::Sfc,
        Platform::Md,
    ];
    for canvas in [Canvas::STANDARD, Canvas::SQUARE] {
        for platform in platforms {
            let rect = picture_rect(canvas, platform);
            let (left, top, right, bottom) = bars(rect, canvas);
            let horizontal = left > 0.5 || right > 0.5;
            let vertical = top > 0.5 || bottom > 0.5;
            assert!(
                !(horizontal && vertical),
                "{canvas} {platform:?}: 四边都有黑边了（{left}/{right} 左右，{top}/{bottom} 上下）"
            );
        }
    }
}

/// 主机（FC/SFC/MD）在 4:3 画布上必须整屏。
#[test]
fn four_three_consoles_fill_the_four_three_canvas() {
    for platform in [Platform::Fc, Platform::Sfc, Platform::Md] {
        let rect = picture_rect(Canvas::STANDARD, platform);
        assert_eq!(
            rect,
            (0.0, 0.0, 640.0, 480.0),
            "{platform:?} 应该铺满 640×480"
        );
    }
}

/// 街机单独走 `arcade_game_rect_for`：三种画幅都只能在一根轴上留黑边。
///
/// 720×480 以前用历史值 600×450（四边都留）；按"最大化利用屏幕"的口径改成了
/// 640×480（左右各 40），这条护栏从此也覆盖 Wide。
#[test]
fn the_arcade_picture_never_leaves_bars_on_both_axes() {
    use slot::app::arcade_game_rect_for;
    let mut canvases: Vec<Canvas> = Canvas::ALL.to_vec();
    canvases.extend([
        Canvas::new(960, 640, slot_gfx::Class::Wide),
        Canvas::new(800, 600, slot_gfx::Class::Standard),
        Canvas::new(1024, 768, slot_gfx::Class::Standard),
        Canvas::new(1280, 960, slot_gfx::Class::Standard),
        Canvas::new(1024, 1024, slot_gfx::Class::Square),
    ]);
    for canvas in canvases {
        let r = arcade_game_rect_for(canvas.w() as f32, canvas.h() as f32);
        let (left, top, right, bottom) = bars((r[0], r[1], r[2], r[3]), canvas);
        let horizontal = left > 0.5 || right > 0.5;
        let vertical = top > 0.5 || bottom > 0.5;
        assert!(
            !(horizontal && vertical),
            "{canvas} 街机四边都有黑边了（{left}/{right} 左右，{top}/{bottom} 上下）"
        );
    }
    // 逐画幅钉死：4:3 整屏、方屏上下 90、宽屏左右 40。
    assert_eq!(arcade_game_rect_for(640.0, 480.0), [0.0, 0.0, 640.0, 480.0]);
    assert_eq!(arcade_game_rect_for(720.0, 720.0), [0.0, 90.0, 720.0, 540.0]);
    assert_eq!(arcade_game_rect_for(720.0, 480.0), [40.0, 0.0, 640.0, 480.0]);
    // 更高的同比例画布：4:3 整屏、3:2 左右各留约 53（宽度是 640 的 4/3，非整数）。
    assert_eq!(arcade_game_rect_for(1024.0, 768.0), [0.0, 0.0, 1024.0, 768.0]);
    let wide = arcade_game_rect_for(960.0, 640.0);
    assert_eq!((wide[0], wide[1], wide[3]), (53.0, 0.0, 640.0));
    assert!((wide[2] - 853.3333).abs() < 0.01, "got {wide:?}");
}

/// 把每种机种的实际结果打出来，方便人工过目（`cargo test -- --nocapture`）。
#[test]
fn the_picture_table_is_what_the_devices_should_show() {
    for canvas in [Canvas::STANDARD, Canvas::SQUARE] {
        for platform in [
            Platform::Gba,
            Platform::Gb,
            Platform::Gbc,
            Platform::Fc,
            Platform::Sfc,
            Platform::Md,
        ] {
            let (x, y, w, h) = picture_rect(canvas, platform);
            let (l, t, r, b) = bars((x, y, w, h), canvas);
            println!(
                "{canvas:9} {platform:?}\tpicture {:>4}×{:<4} at ({x:>4},{y:>4})\tbars L{r:>3} T{t:>3} R{l:>3} B{b:>3}",
                w, h
            );
        }
    }
}
