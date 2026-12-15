use slot_store::{Cart, Core, Platform};
use slot_ui::gb_picker;

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Gb,
        stem: stem.to_string(),
        rom: format!("Games/GB/{stem}.gb").into(),
        label: None,
        code: String::new(),
        shell: None,
        title: stem.to_uppercase(),
        model: Default::default(),
        front: None,
    }
}

fn px(face: &slot_ui::CartFace, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * face.w + x) * 4) as usize;
    [
        face.rgba[i],
        face.rgba[i + 1],
        face.rgba[i + 2],
        face.rgba[i + 3],
    ]
}

#[test]
fn gb_stage_is_the_approved_photographic_warm_smoke_portrait_board() {
    let face = gb_picker::stage_face(&cart(""));
    assert_eq!((face.w, face.h), (1388, 1500));
    assert_eq!(face.rgba.len(), (1388 * 1500 * 4) as usize);
    // Transparent studio matte outside the thick warm-smoke casing silhouette.
    assert_eq!(px(&face, 0, 0)[3], 0);
    // Warm-grey thick casing wall: opaque and warm neutral, distinct from GBC's clear shell.
    let shell = px(&face, 80, 40);
    assert_eq!(shell[3], 255);
    assert!(shell[0] >= shell[1] && shell[1] >= shell[2]);
    assert!(
        (90..=175).contains(&shell[0]),
        "unexpected warm-smoke tone {shell:?}"
    );
    // A tall pale-sage photographic PCB occupies the opened interior, not the old dark-green art.
    for (x, y) in [(300, 140), (600, 800), (700, 820), (500, 900)] {
        let p = px(&face, x, y);
        assert_eq!(p[3], 255);
        assert!(
            p[1] > p[0] && p[1] > p[2] && p[1] > 120,
            "expected photographic pale-sage solder mask at ({x},{y}), got {p:?}"
        );
    }
    // Warm cream silkscreen wordmark pixels are present just above the photographed gold fingers.
    let mut cream = 0usize;
    for y in 1080..1175 {
        for x in 850..1100 {
            let p = px(&face, x, y);
            if p[0] > 190 && p[1] > 185 && p[2] > 160 && p[0] >= p[2] {
                cream += 1;
            }
        }
    }
    assert!(
        cream > 1200,
        "linkslot silkscreen wordmark missing: only {cream} cream pixels"
    );
}

#[test]
fn gb_uses_two_diagonally_staggered_photographic_qfps_like_gbc_but_not_gbcs_layout() {
    let gb = gb_picker::stage_face(&cart(""));
    let gbc = slot_ui::gbc_picker::stage_face(&Cart {
        platform: Platform::Gbc,
        ..cart("")
    });
    // Both chips on GB are photographed dark neutral epoxy QFPs in the new upper-left and
    // lower-right seats. GBC's original coordinates remain occupied only by GB board texture.
    for (x, y) in [(350, 500), (360, 450), (470, 410), (450, 570)] {
        let p = px(&gb, x, y);
        assert!(
            p[0] < 75 && p[1] < 75 && p[2] < 75,
            "upper-left QFP body missing at ({x},{y}): {p:?}"
        );
    }
    for (x, y) in [(820, 780), (860, 740), (1000, 780), (950, 700), (950, 900)] {
        let p = px(&gb, x, y);
        assert!(
            p[0] < 75 && p[1] < 75 && p[2] < 75,
            "lower-right QFP body missing at ({x},{y}): {p:?}"
        );
    }
    // GBC's original photographed side-by-side arrangement put mGBA at (432,837) and cloud at
    // (~1040,~850). At GB's old GBC-copy location the new board is photographic green instead.
    let old_gbc_mgba_seat = px(&gb, 500, 850);
    assert!(
        old_gbc_mgba_seat[1] > old_gbc_mgba_seat[0],
        "GB must not reuse GBC's side-by-side board layout"
    );
    assert_ne!(
        gb.rgba, gbc.rgba,
        "GB photographic art must be a new motherboard, not merely GBC retinted"
    );
    // The bright LED bars of both reused photographic QFPs must be lit mint.
    let mut mint = 0usize;
    let mut cloud_mint = 0usize;
    for y in 620..665 {
        for x in 340..500 {
            let p = px(&gb, x, y);
            if p[1] > 200 && p[1] > p[0].saturating_add(30) && p[1] > p[2] {
                mint += 1;
            }
        }
    }
    for y in 940..1000 {
        for x in 900..1100 {
            let p = px(&gb, x, y);
            if p[1] > 200 && p[1] > p[0].saturating_add(30) && p[1] > p[2] {
                cloud_mint += 1;
            }
        }
    }
    assert!(
        mint > 800,
        "mGBA activity lens should be photographed lit, only {mint} mint pixels"
    );
    assert!(
        cloud_mint > 800,
        "cloud-save activity lens should be photographed lit, only {cloud_mint} mint pixels"
    );
}

#[test]
fn gb_real_title_is_stamped_at_runtime_only_in_the_bottom_silkscreen_capsule() {
    let blank = gb_picker::stage_face(&cart(""));
    let a = gb_picker::stage_face(&cart("MATCHA"));
    let b = gb_picker::stage_face(&cart("OOLONG"));
    assert_ne!(
        blank.rgba, a.rgba,
        "the real cart stem must be stamped at runtime"
    );
    assert_ne!(
        a.rgba, b.rgba,
        "different stems must produce different game titles"
    );
    assert_eq!(
        a.rgba,
        gb_picker::stage_face(&cart("MATCHA")).rgba,
        "deterministic"
    );
    let mut changed = 0usize;
    for i in (0..blank.rgba.len()).step_by(4) {
        if blank.rgba[i..i + 4] != a.rgba[i..i + 4] {
            let p = i / 4;
            let x = p as u32 % a.w;
            let y = p as u32 / a.w;
            assert!(
                (448..732).contains(&x) && (1111..1183).contains(&y),
                "runtime title ink escaped the approved GB capsule at ({x},{y})"
            );
            changed += 1;
        }
    }
    assert!(
        changed > 500,
        "MATCHA engraving should be visibly present, only {changed} pixels changed"
    );
    // Baked capsule is dark green in the blank asset and carries warm ivory ink once engraved.
    let blank_bg = px(&blank, 600, 1125);
    assert!(
        blank_bg[1] > blank_bg[0] && blank_bg[1] > blank_bg[2],
        "blank capsule should be dark green: {blank_bg:?}"
    );
    let mut ivory = 0usize;
    for y in 1111..1183 {
        for x in 448..732 {
            let p = px(&a, x, y);
            if p[0] > 195 && p[1] > 185 && p[2] > 155 {
                ivory += 1;
            }
        }
    }
    assert!(
        ivory > 350,
        "engraved title should use warm ivory silkscreen: {ivory}"
    );
}

#[test]
fn longer_gb_titles_still_fit_the_same_capsule() {
    let blank = gb_picker::stage_face(&cart(""));
    let long = gb_picker::stage_face(&cart("Pokemon Crystal"));
    let mut changed = 0usize;
    for i in (0..blank.rgba.len()).step_by(4) {
        if blank.rgba[i..i + 4] != long.rgba[i..i + 4] {
            let p = i / 4;
            let x = p as u32 % long.w;
            let y = p as u32 / long.w;
            assert!(
                (448..732).contains(&x) && (1107..1183).contains(&y),
                "multi-line title escaped its capsule block at ({x},{y})"
            );
            changed += 1;
        }
    }
    assert!(
        changed > 500,
        "long title should remain readable, only {changed} pixels"
    );
}

#[test]
fn gb_and_current_gbc_share_identical_core_label_and_companion_artwork() {
    for core in [Core::Mgba, Core::Gpsp, Core::Armgba, Core::Nes] {
        assert_eq!(
            gb_picker::core_chip_face(core).rgba,
            slot_ui::gbc_picker::core_chip_face(core).rgba
        );
        assert_eq!(
            gb_picker::extension_chip_face(core).rgba,
            slot_ui::gbc_picker::extension_chip_face(core).rgba
        );
    }
    assert_eq!(
        gb_picker::extension_face().rgba,
        slot_ui::gbc_picker::extension_face().rgba
    );
    assert_eq!(
        (gb_picker::extension_face().w, gb_picker::extension_face().h),
        (392, 856)
    );
    // The mGBA patch keeps every photographed pixel; alternate cores restamp neutral labels on
    // the cleaned dark-epoxy patch.
    assert_ne!(
        gb_picker::core_chip_face(Core::Mgba).rgba,
        gb_picker::core_chip_face(Core::Gpsp).rgba
    );
    assert_eq!(
        (
            gb_picker::core_chip_face(Core::Mgba).w,
            gb_picker::core_chip_face(Core::Mgba).h
        ),
        (248, 112)
    );
}

#[test]
fn gb_stage_keeps_the_two_reused_qfp_photographs_pixel_identical_to_current_gbc() {
    let gb = gb_picker::stage_face(&cart(""));
    let gbc = slot_ui::gbc_picker::stage_face(&Cart {
        platform: Platform::Gbc,
        ..cart("")
    });
    // The GB plate places the photographed GBC mGBA QFP at native texel density, shifted by the
    // approved (+2,-322) GB seat offset. Probe dark epoxy and lighter label pixels across the
    // body; both must be byte-identical to the current GBC production photograph.
    let mut compared = 0usize;
    for (ox, oy) in [
        (300, 700),
        (350, 750),
        (400, 720),
        (430, 800),
        (450, 850),
        (500, 850),
        (550, 900),
        (560, 970),
        (330, 790),
        (510, 730),
    ] {
        let g = px(&gb, (ox + 2) as u32, (oy - 322) as u32);
        let o = px(&gbc, ox as u32, oy as u32);
        assert_eq!(
            g, o,
            "mGBA native pixel ({ox},{oy}) drifted from the GBC photograph"
        );
        compared += 1;
    }
    assert_eq!(compared, 10);
    // Cloud QFP is independently a dark neutral photographic body with a lit mint lower lens.
    for (x, y) in [(820, 780), (860, 740), (950, 700), (1000, 780)] {
        let p = px(&gb, x, y);
        assert!(
            p[0] < 70 && p[1] < 70 && p[2] < 70,
            "cloud QFP photo missing at ({x},{y}): {p:?}"
        );
    }
}

#[test]
fn gb_restores_the_close_sage_olive_expansion_board_with_two_physical_bays() {
    // Fresh approved layout: 240 px wide GB card, 38 px gutter, 112.65 px companion board.
    let gap = gb_picker::EXTENSION_X - (gb_picker::STAGE_X + gb_picker::STAGE_W);
    assert!(
        (gap - 38.0).abs() < 0.01,
        "GB card and expansion should stay close: {gap}"
    );
    let centre = (gb_picker::STAGE_X + gb_picker::EXTENSION_X + gb_picker::EXTENSION_W) / 2.0;
    assert!(
        (centre - 361.0).abs() < 1.0,
        "GB pair should be centred on the wide canvas: {centre}"
    );
    assert_eq!(
        (gb_picker::EXTENSION_Y, gb_picker::EXTENSION_H),
        (140.0, 246.0)
    );
    assert_eq!(
        gb_picker::EXPANSION_CENTER_X,
        gb_picker::EXTENSION_X + gb_picker::EXTENSION_W / 2.0
    );
    // armGBA owns the upper bay, gpSP and fallback labels use the lower bay.
    assert_eq!(gb_picker::standby_bay(Core::Armgba), 0);
    assert_eq!(gb_picker::standby_bay(Core::Gpsp), 1);
    assert_eq!(gb_picker::standby_bay(Core::Mgba), 1);
    let (ux, uy, uw, uh) = gb_picker::extension_bay_rect(0);
    let (lx, ly, lw, lh) = gb_picker::extension_bay_rect(1);
    assert!(
        ux >= gb_picker::EXTENSION_X
            && ux + uw <= gb_picker::EXTENSION_X + gb_picker::EXTENSION_W + 0.1
    );
    assert!(
        lx >= gb_picker::EXTENSION_X
            && lx + lw <= gb_picker::EXTENSION_X + gb_picker::EXTENSION_W + 0.1
    );
    assert!(
        uy > gb_picker::EXTENSION_Y && ly > uy + uh - 2.0,
        "upper armGBA and lower gpSP bays should be distinct rows"
    );
    assert!(ly + lh < gb_picker::EXTENSION_Y + gb_picker::EXTENSION_H);
}

#[test]
fn gb_selection_chrome_is_the_gbc_bracket_texture_attached_to_the_new_mgba_seat() {
    // Native geometry came from GBC's 320×346 bracket shifted with the reused QFP. At GB's
    // 240 px display width the same full photo-density bracket is ~86×93 logical pixels.
    let (w, h) = (gb_picker::CORE_FRAME_W, gb_picker::CORE_FRAME_H);
    assert!(
        (w - 86.1).abs() < 0.2 && (h - 93.0).abs() < 0.2,
        "unexpected bracket size {w}×{h}"
    );
    assert!(gb_picker::CORE_FRAME_X > gb_picker::STAGE_X);
    assert!(gb_picker::CORE_FRAME_Y > gb_picker::STAGE_Y);
    assert!(gb_picker::CORE_FRAME_X + w < gb_picker::STAGE_X + gb_picker::STAGE_W);
    assert!(gb_picker::CORE_FRAME_Y + h < gb_picker::STAGE_Y + gb_picker::STAGE_H);
    // The downward caret points directly above the upper-left active QFP centre.
    let caret_cx = gb_picker::CARET_X + gb_picker::CARET_W / 2.0;
    let frame_cx = gb_picker::CORE_FRAME_X + w / 2.0;
    assert!((caret_cx - frame_cx).abs() < 0.2);
    // The small caret straddles the bracket's top edge at the opening between its two rounded
    // corners (exactly like GBC's approved overlay), rather than floating above the frame.
    assert!(gb_picker::CARET_Y < gb_picker::CORE_FRAME_Y);
    assert!(gb_picker::CARET_Y + gb_picker::CARET_H > gb_picker::CORE_FRAME_Y);
    assert!(gb_picker::CARET_H > 5.0);
    // It is GBC's own texture; GB introduces no custom border sprite.
    let frame = slot_ui::gbc_picker::selection_frame_face();
    assert_eq!((frame.w, frame.h), (320, 346));
    // Dynamic title label is a photo-density patch centred over the photographed mGBA label.
    assert!((gb_picker::CORE_LABEL_W - 42.89).abs() < 0.1);
    assert!((gb_picker::CORE_LABEL_H - 19.36).abs() < 0.1);
    assert!(gb_picker::CORE_LABEL_X > gb_picker::CORE_FRAME_X);
    assert!(gb_picker::CORE_LABEL_Y > gb_picker::CORE_FRAME_Y);
}

#[test]
fn gb_front_lid_returns_to_the_classic_shared_rest_geometry() {
    let shelf = slot_ui::Placed {
        x: 180.0,
        y: 139.0,
        w: 240.0,
        h: 276.0,
    };
    let (gb, _) = slot_ui::lid_from_for(Platform::Gb, shelf, 1.0);
    let (gbc, _) = slot_ui::lid_from_for(Platform::Gbc, shelf, 1.0);
    assert_eq!((gb.x, gb.y, gb.w, gb.h), (320.0, 20.0, 104.0, 120.0));
    assert_eq!((gb.x, gb.y, gb.w, gb.h), (gbc.x, gbc.y, gbc.w, gbc.h));
    assert!(((gb.w / gb.h) - (240.0 / 276.0)).abs() < 0.01);
}

#[test]
fn gb_cloud_sync_frames_apply_the_photographic_ice_blue_packet_to_its_lower_right_lens() {
    let frames = gb_picker::cloud_led_sweep_frames();
    assert_eq!(frames.len(), gb_picker::CLOUD_LED_SWEEP_FRAMES);
    assert_eq!(frames.len(), 24);
    // GB preserves the approved GBC cloud QFP photograph unfiltered at its new lower-right seat,
    // so the exact same pre-rendered packet patches must land on the right pixels.
    let gbc_frames = slot_ui::gbc_picker::cloud_led_sweep_frames();
    assert_eq!(frames.len(), gbc_frames.len());
    assert!(frames
        .iter()
        .zip(gbc_frames.iter())
        .all(|(gb, gbc)| gb.rgba == gbc.rgba));
    let reference = gb_picker::stage_face(&cart("MATCHA"));
    let w = gb_picker::CLOUD_LED_TEX_W;
    let h = gb_picker::CLOUD_LED_TEX_H;
    let ox = gb_picker::CLOUD_LED_TEX_X;
    let oy = gb_picker::CLOUD_LED_TEX_Y;
    let original = |x: u32, y: u32| px(&reference, ox + x, oy + y);
    // Neutral epoxy at the patch corner stays byte-identical: only the green-lit lens/halo moves.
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
            "frame {index} changed non-lamp corner"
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
                        "frame {index} altered a non-lamp GB pixel at ({x},{y}): {was:?} -> {got:?}"
                    );
                    changed += 1;
                }
            }
        }
        assert!(
            changed > 12_000,
            "frame {index} should relight the whole photographed lens/halo, only {changed} changed"
        );
        // Mid-row of the frosted lens on the new GB seat: GBC native (1038,956) maps to GB
        // (990,974). Every packet position is ice-blue (B > G > R), never the baked mint green.
        let lens_x = 990 - ox;
        let lens_y = 974 - oy;
        let was = original(lens_x, lens_y);
        assert!(was[1] > was[2] && was[1] > was[0] && was[1] >= 230);
        let got = px(frame, lens_x, lens_y);
        assert!(
            got[2] > got[1] && got[1] > got[0],
            "frame {index} GB lens is not ice-blue: {got:?}"
        );
        let mut best = (0i32, 0u32);
        for x in 920 - ox..=1059 - ox {
            let p = px(frame, x, lens_y);
            if p[1] as i32 > best.0 {
                best = (p[1] as i32, x + ox);
            }
        }
        peak_columns.push((index, best.1, best.0));
    }
    // The travelling bright packet follows the linear positions indexed by the runtime cosine.
    // GBC native sweep 971..1105 maps to GB 923..1057 after the (-48,+18) seat shift.
    for (index, peak, level) in peak_columns {
        if [0, 6, 12, 18, 23].contains(&index) {
            let expected = 923.0 + (1057.0 - 923.0) * index as f32 / 23.0;
            assert!(
                (peak as f32 - expected).abs() <= 4.0,
                "frame {index} highlight peaked at GB x={peak}, expected near {expected} (G={level})"
            );
            assert!(level > 180, "frame {index} highlight too weak: G={level}");
        }
    }
    assert_ne!(frames[0].rgba, frames[12].rgba);
    assert_ne!(frames[12].rgba, frames[23].rgba);
}
