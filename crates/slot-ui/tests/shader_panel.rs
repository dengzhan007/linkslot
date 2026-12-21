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

#[test]
fn the_shader_panel_is_a_transparent_overlay_with_a_dark_panel_at_the_bottom_right() {
    for canvas in Canvas::ALL {
        with_canvas(canvas, || {
            let f = shader_panel_face(0, "网格", "关闭", Language::ZhCn);
            assert_eq!(f.w, slot_ui::out_w());
            assert_eq!(f.h, slot_ui::out_h());
            // 面板外透明：左上、顶部中间、左下角全为 alpha=0。
            for (x, y) in [(0, 0), (f.w / 2, 0), (0, f.h - 1), (f.w / 2, f.h / 4)] {
                assert_eq!(alpha_at(&f, x, y), 0, "{canvas:?} ({x},{y}) should be clear");
            }
            // 面板内：右下区域是半透明黑底，能透出游戏画面（不是不透明黑块）。
            let a = alpha_at(&f, f.w - 40, f.h - 40);
            assert!(
                (110..=180).contains(&a),
                "{canvas:?}: panel alpha {a} should be semi-transparent black"
            );
            let px = ((f.h as usize - 40) * f.w as usize + (f.w as usize - 40)) * 4;
            let max_rgb = f.rgba[px..px + 3].iter().copied().max().unwrap();
            assert!(
                max_rgb <= 48,
                "{canvas:?}: panel base rgb {max_rgb} should be near black"
            );
            // 只覆盖右下角，不会铺满全屏。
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
        assert_ne!(zh_blend, slot_i18n::t(Language::EnUs, "device.app.shader_panel.blending"));
    });
}

#[test]
fn the_panel_keeps_its_bottom_right_corner_across_canvas_sizes() {
    // 不同画布下，底色 alpha 与半透明黑底保持一致，不因缩放丢失。
    for canvas in Canvas::ALL {
        with_canvas(canvas, || {
            let f = shader_panel_face(1, "点阵", "混合", Language::ZhCn);
            let a = alpha_at(&f, f.w - 40, f.h - 40);
            assert!(a >= 110, "{canvas:?}: panel missing at bottom-right (alpha {a})");
            assert_eq!(alpha_at(&f, 0, 0), 0, "{canvas:?}: top-left should stay clear");
        });
    }
}