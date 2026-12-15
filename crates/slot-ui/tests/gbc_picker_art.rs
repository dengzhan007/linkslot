use slot_store::{Cart, Core, Outline, Platform, ShellChoice, ShellFinish};
use slot_ui::gbc_picker::{self, CHIP_INK, MARK_INK};
use slot_ui::{with_canvas, Canvas, CartFace};

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Gbc,
        stem: stem.to_string(),
        rom: format!("Games/GBC/{stem}.gbc").into(),
        label: None,
        code: String::new(),
        // Approved reference state: transparent clear shell.
        shell: Some(ShellChoice {
            outline: Outline::Auto,
            colour: [0xd9, 0xdb, 0xd8],
            finish: ShellFinish::Clear,
        }),
        title: stem.to_uppercase(),
        model: Default::default(),
        front: None,
    }
}

fn px(face: &CartFace, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * face.w + x) * 4) as usize;
    [
        face.rgba[i],
        face.rgba[i + 1],
        face.rgba[i + 2],
        face.rgba[i + 3],
    ]
}

fn near_rgb(actual: [u8; 4], expected: [u8; 3], tolerance: i32) -> bool {
    actual[3] == 255
        && actual[..3]
            .iter()
            .zip(expected)
            .all(|(&a, e)| (a as i32 - e as i32).abs() <= tolerance)
}

fn ink_pixels(face: &CartFace, ink: [u8; 3]) -> usize {
    face.rgba
        .chunks_exact(4)
        .filter(|p| p[3] == 255 && p[..3] == ink)
        .count()
}

#[test]
fn photographic_stage_is_native_density_rgba_with_grey_shell_and_emerald_pcb() {
    let face = gbc_picker::stage_face(&cart("MATCHA"));
    assert_eq!((face.w, face.h), (1443, 1634));
    assert_eq!(face.rgba.len(), (1443 * 1634 * 4) as usize);
    // White studio backdrop is cut to transparent at the outer corner.
    assert_eq!(px(&face, 0, 0)[3], 0);
    // Native clear polycarbonate stays neutral grey-white, opaque, low chroma.
    let shell = px(&face, 700, 250);
    assert!(
        near_rgb(shell, [198, 196, 194], 8),
        "clear shell pixel changed: {shell:?}"
    );
    assert!(shell[..3].iter().max().unwrap() - shell[..3].iter().min().unwrap() <= 10);
    // Emerald solder mask survives underneath (never dyed with the plastic).
    let pcb = px(&face, 700, 500);
    assert!(
        near_rgb(pcb, [149, 175, 127], 10),
        "PCB pixel changed: {pcb:?}"
    );
    assert!(pcb[1] > pcb[0] && pcb[1] > pcb[2]);
    // Anti-aliased silhouette edges are decontaminated from the white studio matte:
    // partial coverage pixels carry foreground plastic colour instead of bright white fringe.
    let partial: Vec<[u8; 4]> = face
        .rgba
        .chunks_exact(4)
        .filter_map(|p| {
            let a = p[3];
            (a > 0 && a < 255).then_some([p[0], p[1], p[2], a])
        })
        .collect();
    assert_eq!(
        partial.len(),
        880,
        "native anti-aliased silhouette edge coverage"
    );
    let mean_r = partial.iter().map(|p| p[0] as u32).sum::<u32>() as f32 / partial.len() as f32;
    let max_r = partial.iter().map(|p| p[0]).max().unwrap();
    assert!(
        mean_r < 208.0 && max_r < 236,
        "white-matte fringe remains: mean R {mean_r}, max R {max_r}"
    );
}

#[test]
fn title_capsule_is_blank_green_pcb_before_runtime_engraving() {
    let blank = gbc_picker::stage_face(&cart(""));
    let titled = gbc_picker::stage_face(&cart("MATCHA"));
    assert_ne!(
        blank.rgba, titled.rgba,
        "runtime must engrave the real cart title"
    );
    // The cleaned capsule centre is bare green solder mask, not the old navy ROM body.
    let centre = px(
        &blank,
        gbc_picker::TITLE_CENTER_X,
        gbc_picker::TITLE_CENTER_Y,
    );
    assert_eq!(centre[3], 255);
    assert!(
        centre[1] > centre[0] && centre[1] > centre[2],
        "blank capsule should be green PCB, got {centre:?}"
    );
}

#[test]
fn actual_game_titles_are_engraved_only_inside_the_capsule_in_warm_mark_ink() {
    let blank = gbc_picker::stage_face(&cart(""));
    let a = gbc_picker::stage_face(&cart("MATCHA"));
    let b = gbc_picker::stage_face(&cart("OOLONG"));
    assert_ne!(
        a.rgba, b.rgba,
        "different stems must produce different engravings"
    );
    let a_vs_b = a
        .rgba
        .chunks_exact(4)
        .zip(b.rgba.chunks_exact(4))
        .filter(|(p, q)| p != q)
        .count();
    assert!(
        a_vs_b > 100,
        "MATCHA vs OOLONG should visibly replace the glyphs, only {a_vs_b} pixels differ"
    );
    assert_eq!(
        a.rgba,
        gbc_picker::stage_face(&cart("MATCHA")).rgba,
        "deterministic"
    );
    assert_eq!(MARK_INK, [239, 231, 212], "approved warm silkscreen ink");
    let mut changed = 0usize;
    let mut solid_ink = 0usize;
    for i in (0..blank.rgba.len()).step_by(4) {
        if blank.rgba[i..i + 4] != a.rgba[i..i + 4] {
            let p = i / 4;
            let x = p as u32 % a.w;
            let y = p as u32 / a.w;
            assert!(
                (520..830).contains(&x) && (1270..1340).contains(&y),
                "title pixel escaped the silkscreen capsule at ({x},{y})"
            );
            changed += 1;
            if a.rgba[i..i + 3] == MARK_INK {
                solid_ink += 1;
            }
        }
    }
    assert!(
        changed > 300,
        "MATCHA should be clearly engraved, only {changed} pixels changed"
    );
    assert!(
        solid_ink > 120,
        "engraving should use warm MARK_INK, got {solid_ink} solid pixels"
    );
}

#[test]
fn longer_title_wraps_and_still_fits_the_same_capsule() {
    let blank = gbc_picker::stage_face(&cart(""));
    let long = gbc_picker::stage_face(&cart("Pokemon Crystal"));
    let mut changed = 0usize;
    let mut solid_ink = 0usize;
    for i in (0..blank.rgba.len()).step_by(4) {
        if blank.rgba[i..i + 4] != long.rgba[i..i + 4] {
            let p = i / 4;
            let x = p as u32 % long.w;
            let y = p as u32 / long.w;
            assert!(
                (520..830).contains(&x) && (1270..1340).contains(&y),
                "multi-line title escaped the capsule at ({x},{y})"
            );
            changed += 1;
            if long.rgba[i..i + 3] == MARK_INK {
                solid_ink += 1;
            }
        }
    }
    assert!(
        changed > 350,
        "two-line title should be visible, got {changed} changed pixels"
    );
    assert!(
        solid_ink > 120,
        "multi-line engraving should use warm MARK_INK"
    );
}

#[test]
fn photographic_layout_geometry_keeps_core_frame_and_companion_board_on_screen() {
    // Approved baseline composition: portrait card left, independent extension to the right.
    assert!((gbc_picker::STAGE_X - 149.3).abs() < 0.01);
    assert!((gbc_picker::STAGE_Y - 116.0).abs() < 0.01);
    assert!((gbc_picker::STAGE_W - 250.8).abs() < 0.01);
    assert!((gbc_picker::STAGE_H - 284.0).abs() < 0.15);
    assert!((gbc_picker::EXTENSION_X - 458.3).abs() < 0.01);
    assert!((gbc_picker::EXTENSION_Y - 140.0).abs() < 0.01);
    assert!((gbc_picker::EXTENSION_H - 246.0).abs() < 0.01);
    assert!((gbc_picker::EXTENSION_W - 112.65).abs() < 0.05);
    assert!(
        gbc_picker::EXTENSION_X > gbc_picker::STAGE_X + gbc_picker::STAGE_W + 50.0,
        "the companion board stays separate with a clear gutter"
    );

    // Active label patch lies inside the photographed left QFP area of the main card.
    for (name, x, y, w, h, stage) in [
        (
            "label",
            gbc_picker::CORE_LABEL_X,
            gbc_picker::CORE_LABEL_Y,
            gbc_picker::CORE_LABEL_W,
            gbc_picker::CORE_LABEL_H,
            (
                gbc_picker::STAGE_X,
                gbc_picker::STAGE_Y,
                gbc_picker::STAGE_W,
                gbc_picker::STAGE_H,
            ),
        ),
        (
            "frame",
            gbc_picker::CORE_FRAME_X,
            gbc_picker::CORE_FRAME_Y,
            gbc_picker::CORE_FRAME_W,
            gbc_picker::CORE_FRAME_H,
            (
                gbc_picker::STAGE_X,
                gbc_picker::STAGE_Y,
                gbc_picker::STAGE_W,
                gbc_picker::STAGE_H,
            ),
        ),
        (
            "caret",
            gbc_picker::CARET_X,
            gbc_picker::CARET_Y,
            gbc_picker::CARET_W,
            gbc_picker::CARET_H,
            (0.0, 0.0, 720.0, 480.0),
        ),
    ] {
        assert!(w > 0.0 && h > 0.0, "{name} must have positive size");
        assert!(x > stage.0, "{name} left {x} escaped stage {}", stage.0);
        assert!(y > stage.1, "{name} top {y} escaped stage {}", stage.1);
        assert!(x + w < stage.0 + stage.2, "{name} right escaped stage");
        assert!(y + h < stage.1 + stage.3, "{name} bottom escaped stage");
    }
}

#[test]
fn gbc_offset_keeps_the_card_and_companion_board_together_on_all_canvases() {
    for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
        with_canvas(canvas, || {
            let (dx, dy) = gbc_picker::offset();
            let left = gbc_picker::STAGE_X + dx;
            let right = gbc_picker::EXTENSION_X + dx + gbc_picker::EXTENSION_W;
            let centre = (left + right) / 2.0;
            let out_w = slot_ui::out_w() as f32;
            assert!(
                (centre - out_w / 2.0).abs() < 0.2,
                "composition not centred: {centre} vs {out_w}/2"
            );
            let bottom = gbc_picker::STAGE_Y + dy + gbc_picker::STAGE_H;
            let ext_bottom = gbc_picker::EXTENSION_Y + dy + gbc_picker::EXTENSION_H;
            let out_h = slot_ui::out_h() as f32;
            assert!(left > 0.0 && right < out_w);
            assert!(gbc_picker::STAGE_Y + dy > 0.0);
            assert!(bottom < out_h && ext_bottom < out_h);
            let legend = gbc_picker::LEGEND_Y + dy;
            assert!(legend > bottom, "hints clear the copper fingers");
            assert!(legend + 24.0 <= out_h + 0.01, "main hint row fits");
        });
    }
}

#[test]
fn photographic_core_patches_and_selection_chrome_have_expected_dimensions_and_ink() {
    let mgba = gbc_picker::core_chip_face(Core::Mgba);
    let gpsp = gbc_picker::core_chip_face(Core::Gpsp);
    let armgba = gbc_picker::core_chip_face(Core::Armgba);
    for (name, face) in [("mGBA", &mgba), ("gpSP", &gpsp), ("armGBA", &armgba)] {
        assert_eq!(
            (face.w, face.h),
            (248, 112),
            "{name} active label patch size"
        );
        assert_eq!(face.rgba.len(), (248 * 112 * 4) as usize);
    }
    assert_ne!(mgba.rgba, gpsp.rgba, "gpSP must redraw the QFP label");
    assert_ne!(mgba.rgba, armgba.rgba, "armGBA must redraw the QFP label");
    assert_ne!(gpsp.rgba, armgba.rgba);
    let neutral = CHIP_INK;
    assert!(
        ink_pixels(&gpsp, neutral) > 250,
        "gpSP label must use neutral CHIP_INK"
    );
    assert!(
        ink_pixels(&armgba, neutral) > 250,
        "armGBA label must use neutral CHIP_INK"
    );

    let ext = gbc_picker::extension_face();
    assert_eq!((ext.w, ext.h), (392, 856));
    assert_eq!(ext.rgba.len(), (392 * 856 * 4) as usize);
    let arm = gbc_picker::extension_chip_face(Core::Armgba);
    let gp = gbc_picker::extension_chip_face(Core::Gpsp);
    let mgba_standby = gbc_picker::extension_chip_face(Core::Mgba);
    assert_eq!((arm.w, arm.h), (292, 280));
    assert_eq!((gp.w, gp.h), (284, 280));
    assert_eq!((mgba_standby.w, mgba_standby.h), (284, 280));
    assert_ne!(arm.rgba, gp.rgba);
    assert_ne!(
        mgba_standby.rgba, gp.rgba,
        "rare mGBA standby clears the old gpSP lettering"
    );
    assert!(ink_pixels(&mgba_standby, neutral) > 120);

    let frame = gbc_picker::selection_frame_face();
    let caret = gbc_picker::selection_caret_face();
    assert!(frame.w >= 100 && frame.h >= 100);
    assert!(caret.w >= 16 && caret.h >= 4);
    assert!(
        frame.rgba.chunks_exact(4).any(|p| p[3] > 200 && p[0] > 220),
        "white frame not blank"
    );
    assert!(
        caret.rgba.chunks_exact(4).any(|p| p[3] > 200 && p[0] > 220),
        "white caret not blank"
    );
}

#[test]
fn cloud_sync_led_frames_relight_only_the_photographic_lens_with_a_travelling_ice_band() {
    let frames = gbc_picker::cloud_led_sweep_frames();
    assert_eq!(frames.len(), gbc_picker::CLOUD_LED_SWEEP_FRAMES);
    assert_eq!(frames.len(), 24);
    let reference = gbc_picker::stage_face(&cart("MATCHA"));
    let w = gbc_picker::CLOUD_LED_TEX_W;
    let h = gbc_picker::CLOUD_LED_TEX_H;
    let ox = gbc_picker::CLOUD_LED_TEX_X;
    let oy = gbc_picker::CLOUD_LED_TEX_Y;
    let original = |x: u32, y: u32| px(&reference, ox + x, oy + y);
    // Neutral chip epoxy on the patch corner is byte-identical: only the green-lit lamp is
    // recoloured, never the QFP moulding, QR code, revision line or surrounding PCB.
    let corner = original(0, 0);
    assert!(
        corner[1] <= corner[0] + 10 || corner[1] <= corner[2] + 5 || corner[1] <= 38,
        "test corner should be outside the lamp mask"
    );
    let mut peak_columns = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!((frame.w, frame.h), (w, h), "frame {index} photo patch size");
        assert_eq!(frame.rgba.len(), (w * h * 4) as usize);
        assert_eq!(
            px(frame, 0, 0),
            corner,
            "frame {index} changed non-lamp pixels"
        );
        assert!(frame.rgba.chunks_exact(4).all(|p| p[3] == 255));
        let mut changed = 0usize;
        for y in 0..h {
            for x in 0..w {
                let got = px(frame, x, y);
                let was = original(x, y);
                if got != was {
                    let (r, g, b) = (was[0] as i32, was[1] as i32, was[2] as i32);
                    assert!(
                        g > r + 10 && g > b + 5 && g > 38,
                        "frame {index} altered a non-lamp pixel at ({x},{y}): {was:?} -> {got:?}"
                    );
                    changed += 1;
                }
            }
        }
        assert!(
            changed > 12_000,
            "frame {index} should relight the whole photographed lens/halo, only {changed} changed"
        );
        // Middle row of the frosted lens: the original is strongly green-lit; every animated
        // packet position is ice-blue (B > G > R), including both dark slate and hot cyan.
        let lens_x = 1038 - ox;
        let lens_y = 956 - oy;
        let was = original(lens_x, lens_y);
        assert!(was[1] > was[2] && was[1] > was[0] && was[1] >= 230);
        let got = px(frame, lens_x, lens_y);
        assert!(
            got[2] > got[1] && got[1] > got[0],
            "frame {index} lens is not ice-blue: {got:?}"
        );
        let mut best = (0i32, 0u32);
        for x in 968 - ox..=1107 - ox {
            let p = px(frame, x, lens_y);
            if p[1] as i32 > best.0 {
                best = (p[1] as i32, x + ox);
            }
        }
        peak_columns.push((index, best.1, best.0));
    }
    // The bright packet follows the linear 0..=1 positions used by runtime cosine indexing.
    for (index, peak, level) in peak_columns {
        if [0, 6, 12, 18, 23].contains(&index) {
            let expected = 971.0 + (1105.0 - 971.0) * index as f32 / 23.0;
            assert!(
                (peak as f32 - expected).abs() <= 4.0,
                "frame {index} highlight peaked at {peak}, expected near {expected} (G={level})"
            );
            assert!(level > 180, "frame {index} highlight too weak: G={level}");
        }
    }
    assert_ne!(frames[0].rgba, frames[12].rgba);
    assert_ne!(frames[12].rgba, frames[23].rgba);
}
