use slot_ui::{shader_panel_face, with_canvas, Canvas, Language};

fn alpha_at(f: &slot_ui::UndoFace, x: u32, y: u32) -> u8 {
    f.rgba[((y * f.w + x) * 4 + 3) as usize]
}

fn hash(f: &slot_ui::UndoFace) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in &f.rgba {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 不透明区域（面板底板 + 文字）的左右边界。
fn ink_span(f: &slot_ui::UndoFace) -> (u32, u32) {
    let mut lo = u32::MAX;
    let mut hi = 0;
    for y in 0..f.h {
        for x in 0..f.w {
            if alpha_at(f, x, y) > 0 {
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
    }
    (lo, hi)
}

#[test]
fn the_shader_panel_is_centered_wide_and_semi_transparent() {
    for canvas in Canvas::ALL {
        with_canvas(canvas, || {
            let f = shader_panel_face(0, "网格", "关闭", Language::ZhCn);
            assert_eq!(f.w, slot_ui::out_w());
            assert_eq!(f.h, slot_ui::out_h());
            // 面板外透明：左上、顶部中间、左下角全为 alpha=0。
            for (x, y) in [(0, 0), (f.w / 2, 0), (0, f.h - 1), (f.w / 2, f.h / 4)] {
                assert_eq!(alpha_at(&f, x, y), 0, "{canvas:?} ({x},{y}) should be clear");
            }
            // 水平居中：不透明区域左右留白相等；参考图的黑框接近整屏宽。
            let (lo, hi) = ink_span(&f);
            let left_margin = lo;
            let right_margin = f.w - 1 - hi;
            assert!(
                left_margin.abs_diff(right_margin) <= 1,
                "{canvas:?}: panel is not centered (left {left_margin}, right {right_margin})"
            );
            let width = hi - lo + 1;
            assert!(
                width * 100 >= f.w * 80,
                "{canvas:?}: panel width {width}/{} should be near full width",
                f.w
            );
            // 底部留白存在但不贴底。
            let mut bottom = 0;
            for y in (0..f.h).rev() {
                if (0..f.w).any(|x| alpha_at(&f, x, y) > 0) {
                    bottom = y;
                    break;
                }
            }
            let bottom_margin = f.h - 1 - bottom;
            assert!(
                (8..=80).contains(&bottom_margin),
                "{canvas:?}: panel bottom margin {bottom_margin} out of range"
            );
            // 面板内：存在半透明黑的底板像素（能透出游戏画面，不是不透明黑块）。
            let mut base = 0usize;
            for y in (0..f.h).rev() {
                for x in 0..f.w {
                    let a = alpha_at(&f, x, y);
                    if (110..=180).contains(&a) {
                        let at = ((y * f.w + x) * 4) as usize;
                        let max_rgb = f.rgba[at..at + 3].iter().copied().max().unwrap();
                        if max_rgb <= 48 {
                            base += 1;
                        }
                    }
                }
            }
            assert!(
                base > (f.w as usize * f.h as usize) / 20,
                "{canvas:?}: panel base is missing or opaque (only {base} translucent-dark pixels)"
            );
            // 只覆盖底部一条，不会铺满全屏。
            let opaque = f.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
            assert!(
                opaque < (f.w as usize * f.h as usize) * 2 / 5,
                "{canvas:?}: overlay covers too much of the screen ({opaque})"
            );
        });
    }
}

#[test]
fn the_shader_panel_face_reflects_selection_values_and_language() {
    with_canvas(Canvas::WIDE, || {
        let row0 = shader_panel_face(0, "网格", "关闭", Language::ZhCn);
        let row1 = shader_panel_face(1, "网格", "关闭", Language::ZhCn);
        assert_ne!(
            hash(&row0),
            hash(&row1),
            "moving the highlight must change the face"
        );
        let off = shader_panel_face(0, "网格", "关闭", Language::ZhCn);
        let ghost = shader_panel_face(0, "网格", "液晶拖影", Language::ZhCn);
        assert_ne!(hash(&off), hash(&ghost), "value text must change the face");
        let en = shader_panel_face(0, "Grid", "LCD Ghosting", Language::EnUs);
        assert_ne!(hash(&row0), hash(&en), "language must change the labels");
        // 双语言的两行标签文本不同，避免只看表情不看字。
        let zh_shader = slot_i18n::t(Language::ZhCn, "device.app.shader_panel.shader");
        let zh_blend = slot_i18n::t(Language::ZhCn, "device.app.shader_panel.blending");
        let en_shader = slot_i18n::t(Language::EnUs, "device.app.shader_panel.shader");
        assert_ne!(zh_shader, en_shader);
        assert_ne!(
            zh_blend,
            slot_i18n::t(Language::EnUs, "device.app.shader_panel.blending")
        );
    });
}

#[test]
fn the_panel_stays_centered_above_the_bottom_edge_for_every_canvas() {
    for canvas in Canvas::ALL {
        with_canvas(canvas, || {
            let f = shader_panel_face(1, "点阵", "混合", Language::ZhCn);
            let (lo, hi) = ink_span(&f);
            let left = lo;
            let right = f.w - 1 - hi;
            assert!(
                left.abs_diff(right) <= 1,
                "{canvas:?}: panel drifted off center (left {left}, right {right})"
            );
            assert_eq!(
                alpha_at(&f, 0, 0),
                0,
                "{canvas:?}: top-left should stay clear"
            );
            let mut bottom = 0;
            for y in (0..f.h).rev() {
                if (0..f.w).any(|x| alpha_at(&f, x, y) > 0) {
                    bottom = y;
                    break;
                }
            }
            assert!(
                f.h - 1 - bottom >= 8,
                "{canvas:?}: panel touches the bottom edge"
            );
        });
    }
}