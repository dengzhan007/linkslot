use slot_store::{Cart, Core};
use slot_ui::gba_picker::{self, CHIP_INK, MARK_INK, SOCKET_INK};
use slot_ui::{cart_face, original_shell_face, with_canvas, Canvas};

fn cart(stem: &str) -> Cart {
    Cart {
        platform: slot_store::Platform::Gba,
        stem: stem.to_string(),
        rom: format!("Games/GBA/{stem}.gba").into(),
        label: None,
        code: String::new(),
        shell: None,
        title: stem.to_uppercase(),
        model: Default::default(),
        front: None,
    }
}

#[test]
fn baked_stage_and_expansion_assets_are_the_expected_high_density_rgba_faces() {
    let stage = gba_picker::stage_face(&cart("MATCHA"));
    assert_eq!((stage.w, stage.h), (744, 418));
    assert_eq!(stage.rgba.len(), (744 * 418 * 4) as usize);
    // top-left is transparent (outside the photographed smoky cartridge shell); PCB centre is opaque emerald
    assert_eq!(stage.rgba[3], 0);
    let centre = ((246 * stage.w + 372) * 4) as usize;
    assert_eq!(stage.rgba[centre + 3], 255);
    assert!(
        stage.rgba[centre + 1] > stage.rgba[centre],
        "bright-emerald PCB should read as green solder mask"
    );

    let ext = gba_picker::extension_face();
    assert_eq!((ext.w, ext.h), (340, 472));
    assert_eq!(ext.rgba.len(), (340 * 472 * 4) as usize);
    assert_eq!(
        ext.rgba[3], 0,
        "outside rounded expansion frame is transparent"
    );
    let centre = ((236 * ext.w + 170) * 4) as usize;
    assert_eq!(ext.rgba[centre + 3], 255);
    assert!(
        ext.rgba[centre + 1] > ext.rgba[centre],
        "extension is weathered emerald"
    );

    let bright = gba_picker::bright_extension_face();
    assert_eq!((bright.w, bright.h), (300, 474));
    assert_eq!(
        bright.rgba[0 + 3],
        0,
        "outside GBA companion carrier is transparent"
    );
    let ext = ((35 * bright.w + 150) * 4) as usize;
    assert_eq!(bright.rgba[ext + 3], 255);
    assert!(
        bright.rgba[ext + 1] > bright.rgba[ext],
        "new companion is bright emerald"
    );
    let led = ((170 * bright.w + 148) * 4) as usize;
    assert!(
        bright.rgba[led + 1] > bright.rgba[led] + 50,
        "runtime standby LED is shallow green"
    );
    let off = gba_picker::bright_extension_face_unlit();
    assert_eq!(
        off.rgba[led + 3],
        0,
        "without runtime power the LED area stays transparent"
    );
    assert_eq!(bright.rgba[led + 3], 255, "runtime lights the LED");
}

#[test]
fn bright_companion_board_variants_follow_the_active_and_standby_cores() {
    use gba_picker::{bright_bays, bright_extension_face_for, bright_tray_variant, BrightBays};

    let all = [Core::Mgba, Core::Gpsp, Core::Armgba];
    // Default mGBA active: armGBA stays upper, gpSP lower (the approved photograph).
    assert_eq!(
        bright_bays(Core::Mgba, &[Core::Gpsp, Core::Armgba]),
        BrightBays { top: Some(Core::Armgba), bottom: Some(Core::Gpsp) }
    );
    assert_eq!(bright_tray_variant(Core::Mgba, &[Core::Gpsp, Core::Armgba]), Some(0));

    // Promoting gpSP: mGBA returns to the lower bay gpSP vacated, armGBA stays upper.
    assert_eq!(
        bright_bays(Core::Gpsp, &[Core::Mgba, Core::Armgba]),
        BrightBays { top: Some(Core::Armgba), bottom: Some(Core::Mgba) }
    );
    assert_eq!(bright_tray_variant(Core::Gpsp, &[Core::Mgba, Core::Armgba]), Some(1));

    // Promoting armGBA: mGBA returns to the upper bay armGBA vacated, gpSP stays lower.
    assert_eq!(
        bright_bays(Core::Armgba, &[Core::Mgba, Core::Gpsp]),
        BrightBays { top: Some(Core::Mgba), bottom: Some(Core::Gpsp) }
    );
    assert_eq!(bright_tray_variant(Core::Armgba, &[Core::Mgba, Core::Gpsp]), Some(2));
    assert_eq!(bright_tray_variant(Core::Armgba, &all[..2]), Some(2));

    // Two-core installs never invent the optional armGBA for an absent module.
    assert_eq!(
        bright_bays(Core::Mgba, &[Core::Gpsp]),
        BrightBays { top: None, bottom: Some(Core::Gpsp) }
    );
    assert_eq!(bright_tray_variant(Core::Mgba, &[Core::Gpsp]), Some(3));
    assert_eq!(
        bright_bays(Core::Gpsp, &[Core::Mgba]),
        BrightBays { top: None, bottom: Some(Core::Mgba) }
    );
    assert_eq!(bright_tray_variant(Core::Gpsp, &[Core::Mgba]), Some(6));
    // mGBA + optional armGBA, gpSP missing: only the installed module is drawn.
    assert_eq!(
        bright_bays(Core::Mgba, &[Core::Armgba]),
        BrightBays { top: Some(Core::Armgba), bottom: None }
    );
    assert_eq!(bright_tray_variant(Core::Mgba, &[Core::Armgba]), Some(4));
    assert_eq!(
        bright_bays(Core::Armgba, &[Core::Mgba]),
        BrightBays { top: Some(Core::Mgba), bottom: None }
    );
    assert_eq!(bright_tray_variant(Core::Armgba, &[Core::Mgba]), Some(5));
    // Only mGBA installed: no standby board at all.
    assert_eq!(
        bright_bays(Core::Mgba, &[]),
        BrightBays { top: None, bottom: None }
    );
    assert_eq!(bright_tray_variant(Core::Mgba, &[]), None);

    let variants = gba_picker::bright_extension_face_variants();
    assert_eq!(variants.len(), gba_picker::BRIGHT_TRAY_LAYOUTS.len());
    for (index, face) in variants.iter().enumerate() {
        assert_eq!((face.w, face.h), (300, 474), "variant {index} is the full companion plate");
        assert_eq!(face.rgba.len(), (300 * 474 * 4) as usize);
        assert_eq!(
            face.rgba,
            bright_extension_face_for(gba_picker::BRIGHT_TRAY_LAYOUTS[index]).rgba
        );
        for earlier in &variants[..index] {
            assert_ne!(
                face.rgba, earlier.rgba,
                "every occupied-bay layout needs its own photographed modules"
            );
        }
    }
    assert_eq!(variants[0].rgba, gba_picker::bright_extension_face().rgba);

    // Only occupied bays light their green indicator. Empty bays stay as bare solder mask.
    let pixel = |face: &slot_ui::CartFace, x: u32, y: u32| {
        let at = ((y * face.w + x) * 4) as usize;
        [face.rgba[at], face.rgba[at + 1], face.rgba[at + 2], face.rgba[at + 3]]
    };
    let lit = |p: [u8; 4]| p[3] == 255 && p[0] >= 90 && p[1] >= 200;
    let only_gpsp = variants[3].rgba.as_slice();
    let only_gpsp_face = slot_ui::CartFace { rgba: only_gpsp.to_vec(), w: 300, h: 474 };
    let top = pixel(&only_gpsp_face, 148, 170);
    let bottom = pixel(&only_gpsp_face, 148, 334);
    assert!(!lit(top) && top[3] == 255, "empty upper bay is bare PCB, never a lit module: {top:?}");
    assert!(lit(bottom), "installed gpSP lights the lower bay: {bottom:?}");

    let only_top = slot_ui::CartFace { rgba: variants[4].rgba.clone(), w: 300, h: 474 };
    let top = pixel(&only_top, 148, 170);
    let bottom = pixel(&only_top, 148, 334);
    assert!(lit(top), "installed armGBA lights the upper bay: {top:?}");
    assert!(!lit(bottom) && bottom[3] == 255, "empty lower bay is bare PCB: {bottom:?}");

    // The mGBA labels are visibly restamped where gpSP / armGBA used to be baked.
    let label_diff = |a: &slot_ui::CartFace, b: &slot_ui::CartFace, x0: u32, y0: u32, x1: u32, y1: u32| {
        let mut changed = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if pixel(a, x, y) != pixel(b, x, y) {
                    changed += 1;
                }
            }
        }
        changed
    };
    assert!(label_diff(&variants[1], &variants[0], 110, 288, 190, 316) > 100);
    assert!(label_diff(&variants[2], &variants[0], 100, 122, 198, 147) > 100);
}

#[test]
fn pcb_shows_static_link_save_wordmark_instead_of_game_title() {
    assert_eq!(slot_ui::pcb_mark::LINKSAVE_WORDMARK, "LinkSave");
    let a = gba_picker::stage_face(&cart("MATCHA"));
    for stem in ["", "OOLONG", "POKEMON EMERALD OVERDRIVE"] {
        assert_eq!(
            a.rgba,
            gba_picker::stage_face(&cart(stem)).rgba,
            "game name must not change the opened GBA PCB: {stem:?}"
        );
    }
    let same = gba_picker::stage_face(&cart("MATCHA"));
    assert_eq!(a.rgba, same.rgba, "stage rendering is deterministic");
    let mark = gba_picker::link_save_face();
    assert_eq!((mark.w, mark.h), (180, 40));
    let mut inked = 0usize;
    let mut solid = 0usize;
    for (index, p) in mark.rgba.chunks_exact(4).enumerate() {
        if p[3] == 0 {
            continue;
        }
        let x = index as u32 % mark.w;
        let y = index as u32 / mark.w;
        assert_eq!(
            &p[..3],
            &gba_picker::CAPSULE_INK,
            "LinkSave wordmark must use the capsule silkscreen ink only"
        );
        assert!(
            (15..166).contains(&x) && (5..36).contains(&y),
            "wordmark ink escaped the white GBA capsule interior at ({x},{y})"
        );
        inked += 1;
        if p[3] == 255 {
            solid += 1;
        }
    }
    assert!(inked > 800, "LinkSave wordmark should be clearly rendered, only {inked} ink pixels");
    assert!(solid > 400, "LinkSave wordmark should have solid glyph strokes, only {solid} solid pixels");
}

#[test]
fn bright_emerald_pcb_is_photographic_and_interior_shell_follows_the_carts_colour() {
    let face = gba_picker::stage_face(&cart("MATCHA"));
    let shoulder = ((18 * 744 + 30) * 4) as usize;
    assert_eq!(
        face.rgba[shoulder + 3],
        255,
        "photographed smoky shell must be opaque"
    );
    // Bright-emerald solder mask inside the rectangular board area.
    let board = ((250 * 744 + 372) * 4) as usize;
    assert_eq!(face.rgba[board + 3], 255);
    assert!(face.rgba[board + 1] > face.rgba[board] + 30);
    // Art masks are not baked colours: off-state LED lenses are transparent. In the ordinary
    // picker only the active left core is lit; the mounted cloud-save lamp stays off until sync.
    let unlit = gba_picker::stage_face_unlit(&cart("MATCHA"), Core::Mgba);
    let mut active_green = 0;
    let mut cloud_green = 0;
    let mut magenta = 0;
    for (ys, xs) in [(198..219, 176..244), (196..219, 465..532)] {
        let is_cloud = xs.start >= 400;
        for y in ys.clone() {
            for x in xs.clone() {
                let at = ((y * 744 + x) * 4) as usize;
                let lit = &face.rgba[at..at + 4];
                if lit[1] > lit[0] + 40 && lit[1] > lit[2] + 20 && lit[0] > 70 {
                    if is_cloud {
                        cloud_green += 1;
                    } else {
                        active_green += 1;
                    }
                }
                if lit[0] > 180 && lit[2] > 140 && lit[1] < 110 {
                    magenta += 1;
                }
            }
        }
        let c = ((ys.start + 7) * 744 + (xs.start + xs.end) / 2) * 4;
        // Centre sample is inside both lens masks. The active core has a clear transparent
        // window while off; the ordinary cloud-save lens is frosted translucent glass, not black.
        if is_cloud {
            let lens = &unlit.rgba[c..c + 4];
            assert!(
                (120..=220).contains(&lens[3]),
                "unlit cloud lens should be translucent, got alpha {}",
                lens[3]
            );
            assert!(
                lens[0] > 70 && lens[1] > 100 && lens[2] > 90,
                "unlit cloud lens should read as pale frosted glass, not black: {lens:?}"
            );
        } else {
            assert_eq!(unlit.rgba[c + 3], 0, "active-core lens mask stays clear");
        }
    }
    assert_eq!(
        magenta, 0,
        "no magenta template paint may leak into the runtime face"
    );
    assert!(
        active_green > 600,
        "active core LED should be shallow green, got {active_green} pixels"
    );
    assert_eq!(cloud_green, 0, "cloud-save lamp must normally be off");
    // The exposed cartridge interior rim/walls take the user's assigned plastic colour just like
    // the exterior lid, while the photographic PCB stays untouched.
    let mut red = cart("MATCHA");
    red.shell = Some(slot_store::ShellChoice {
        outline: slot_store::Outline::Auto,
        colour: [0xc2, 0x33, 0x2e],
        finish: slot_store::ShellFinish::Solid,
    });
    let mut green = cart("MATCHA");
    green.shell = Some(slot_store::ShellChoice {
        outline: slot_store::Outline::Auto,
        colour: [0x24, 0x9c, 0x60],
        finish: slot_store::ShellFinish::Solid,
    });
    let red_face = gba_picker::stage_face(&red);
    let green_face = gba_picker::stage_face(&green);
    let rr = &red_face.rgba[shoulder..shoulder + 3];
    let gr = &green_face.rgba[shoulder..shoulder + 3];
    assert!(
        rr[0] > rr[1] + 20 && rr[0] > rr[2] + 20,
        "red exterior should dye interior rim red: {rr:?}"
    );
    assert!(
        gr[1] > gr[0] + 20 && gr[1] > gr[2] + 10,
        "green exterior should dye interior rim green: {gr:?}"
    );
    assert_ne!(
        face.rgba, red_face.rgba,
        "default exterior colour still applies to opened interior"
    );
    assert_eq!(
        &red_face.rgba[board..board + 4],
        &green_face.rgba[board..board + 4],
        "cartridge dye must never recolour the photographic PCB"
    );
}

#[test]
fn active_core_is_dynamic_while_the_pcb_art_and_link_save_wordmark_stay_static() {
    let base = gba_picker::stage_face(&cart("MATCHA"));
    let mgba = gba_picker::stage_face_for(&cart("MATCHA"), Core::Mgba);
    let gpsp = gba_picker::stage_face_for(&cart("MATCHA"), Core::Gpsp);
    let arm = gba_picker::stage_face_for(&cart("MATCHA"), Core::Armgba);
    assert_eq!(mgba.rgba, base.rgba);
    assert_ne!(mgba.rgba, gpsp.rgba);
    assert_ne!(gpsp.rgba, arm.rgba);
    assert_eq!(
        &mgba.rgba[((250 * 744 + 400) * 4) as usize..][..4],
        &gpsp.rgba[((250 * 744 + 400) * 4) as usize..][..4],
        "changing active core must not alter fixed PCB pixels"
    );
    // The capsule wordmark is identical regardless of which active core or cart is selected.
    let capsule = |face: &slot_ui::CartFace| {
        let mut pixels = Vec::new();
        for y in 284..317 {
            for x in 222..384 {
                let at = ((y * face.w + x) * 4) as usize;
                pixels.extend_from_slice(&face.rgba[at..at + 4]);
            }
        }
        pixels
    };
    let reference = capsule(&mgba);
    assert_eq!(reference, capsule(&gpsp));
    assert_eq!(reference, capsule(&arm));
    assert_eq!(reference, capsule(&gba_picker::stage_face(&cart("POKEMON EMERALD OVERDRIVE"))));
}

#[test]
fn cloud_save_led_keeps_its_fixed_native_lens_position_and_shape() {
    let off = gba_picker::stage_face(&cart("MATCHA"));
    let off_lens = &off.rgba[((208 * 744 + 498) * 4) as usize..][..4];
    assert!(
        (120..=220).contains(&off_lens[3]),
        "mounted cloud-save lens is semi-transparent frosted clear glass at rest: {off_lens:?}"
    );
    assert!(
        off_lens[1] > 100 && off_lens[0] > 70,
        "unlit lens is a transparent colour, not a black void: {off_lens:?}"
    );
    let face = gba_picker::cloud_led_solid_face();
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 190..225 {
        for x in 450..545 {
            let p = &face.rgba[((y * 744 + x) * 4) as usize..][..4];
            // Opaque shallow-green lens core of the runtime-lit cloud-save LED.
            if p[3] == 255
                && p[1] > 235
                && (90..=150).contains(&p[0])
                && (150..=205).contains(&p[2])
            {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    assert_eq!(
        (x0, y0, x1, y1),
        (469, 200, 528, 216),
        "restyling the mounted QFP must not move or resize the cloud-save LED lens"
    );
    // The activity animation uses the very same lens silhouette at every travel position.
    let frames = gba_picker::cloud_led_sweep_frames();
    assert_eq!(frames.len(), 24);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(
            (frame.w, frame.h),
            (gba_picker::CLOUD_LED_TEX_W, gba_picker::CLOUD_LED_TEX_H)
        );
        let mut crest = 0.0_f32;
        let mut mass = 0.0_f32;
        for y in 0..frame.h {
            for x in 0..frame.w {
                let at = ((y * frame.w + x) * 4) as usize;
                let bright = frame.rgba[at + 1] as f32 / 255.0;
                if frame.rgba[at + 3] == 255 && bright > 0.55 {
                    crest += (x + gba_picker::CLOUD_LED_TEX_X) as f32 * bright;
                    mass += bright;
                }
            }
        }
        assert!(mass > 10.0, "each activity frame has a lit moving packet");
        if index == 0 {
            assert!(
                crest / mass < 482.0,
                "first sweep packet starts near the left end"
            );
        }
        if index == frames.len() - 1 {
            assert!(
                crest / mass > 514.0,
                "last sweep packet reaches the right end"
            );
        }
    }
    let a = &frames[0].rgba;
    let b = &frames[12].rgba;
    assert_ne!(
        a, b,
        "the same lens carries a moving light, not static decorations"
    );
}

#[test]
fn mod_supplied_pcb_artwork_is_generic_and_falls_back_cleanly() {
    use gba_picker::{
        decode_sync_pcb_gba, stage_face_for_mod, SYNC_PCB_GBA_H, SYNC_PCB_GBA_W, SYNC_PCB_GBA_X,
        SYNC_PCB_GBA_Y,
    };

    fn png_rgba(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(rgba).unwrap();
        }
        bytes
    }

    let cartridge = cart("MATCHA");
    let baseline = gba_picker::stage_face(&cartridge);
    // No file, garbage, and wrong-sized PNGs all keep the built-in LS-SYNC finish.
    assert!(decode_sync_pcb_gba(b"not a png").is_none());
    let wrong = png_rgba(2, 2, &[255; 16]);
    assert!(decode_sync_pcb_gba(&wrong).is_none());
    assert_eq!(
        stage_face_for_mod(&cartridge, Core::Mgba, Some(&wrong)).rgba,
        baseline.rgba
    );
    assert_eq!(
        stage_face_for_mod(&cartridge, Core::Mgba, None).rgba,
        baseline.rgba
    );

    // Any mod may ship this cut-out: core knows only its dimensions and placement, no mod ids,
    // colours or style names. Transparent pixels keep core art; partial alpha is preserved for
    // the frosted lens. The active-core light and shell tint are still applied after compositing.
    let mut rgba = vec![0u8; (SYNC_PCB_GBA_W * SYNC_PCB_GBA_H * 4) as usize];
    for y in 2..SYNC_PCB_GBA_H - 2 {
        for x in 2..SYNC_PCB_GBA_W - 2 {
            let at = ((y * SYNC_PCB_GBA_W + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[21, (x / 2) as u8, (y * 2) as u8, 255]);
        }
    }
    let lens = (((208 - SYNC_PCB_GBA_Y) * SYNC_PCB_GBA_W + (498 - SYNC_PCB_GBA_X)) * 4) as usize;
    rgba[lens..lens + 4].copy_from_slice(&[128, 116, 164, 173]);
    // Explicitly transparent interior paint must not erase the neutral core surface either.
    let skip = (((200 - SYNC_PCB_GBA_Y) * SYNC_PCB_GBA_W + (498 - SYNC_PCB_GBA_X)) * 4) as usize;
    rgba[skip..skip + 4].copy_from_slice(&[255, 0, 255, 0]);
    let asset = png_rgba(SYNC_PCB_GBA_W, SYNC_PCB_GBA_H, &rgba);
    let patch = decode_sync_pcb_gba(&asset).expect("contract-sized RGBA PNG is accepted");
    assert_eq!((patch.w, patch.h), (SYNC_PCB_GBA_W, SYNC_PCB_GBA_H));
    let skinned = stage_face_for_mod(&cartridge, Core::Mgba, Some(&asset));

    let sample = |face: &slot_ui::CartFace, x: u32, y: u32| {
        let at = ((y * face.w + x) * 4) as usize;
        [
            face.rgba[at],
            face.rgba[at + 1],
            face.rgba[at + 2],
            face.rgba[at + 3],
        ]
    };
    assert_eq!(
        sample(&skinned, 498, 208),
        [128, 116, 164, 173],
        "lens RGBA and opacity stay owned by the mod artwork"
    );
    assert_eq!(
        sample(&skinned, 498, 200),
        sample(&baseline, 498, 200),
        "alpha-0 paint leaves the core texture visible"
    );
    assert_eq!(
        sample(&skinned, 470, 160),
        [21, 16, 80, 255],
        "opaque mod paint replaces the QFP texel exactly"
    );
    assert_eq!(
        sample(&skinned, SYNC_PCB_GBA_X, SYNC_PCB_GBA_Y),
        sample(&baseline, SYNC_PCB_GBA_X, SYNC_PCB_GBA_Y),
        "outside cut-out bounds must stay core-owned"
    );
    let active = sample(&skinned, 210, 208);
    assert!(
        active[3] == 255 && active[1] > active[0] + 40,
        "active-core LED is still lit after mod paint: {active:?}"
    );
    // Everything outside the advertised 118×106 rectangle stays byte-identical to the baseline.
    for y in 0..418u32 {
        for x in 0..744u32 {
            if (SYNC_PCB_GBA_X..SYNC_PCB_GBA_X + SYNC_PCB_GBA_W).contains(&x)
                && (SYNC_PCB_GBA_Y..SYNC_PCB_GBA_Y + SYNC_PCB_GBA_H).contains(&y)
            {
                continue;
            }
            let at = ((y * 744 + x) * 4) as usize;
            assert_eq!(
                &skinned.rgba[at..at + 4],
                &baseline.rgba[at..at + 4],
                "graphics outside the soldered cloud QFP are core-owned"
            );
        }
    }
}

#[test]
fn opened_gba_lid_still_uses_the_carts_assigned_colour() {
    let mut colored = cart("MATCHA");
    colored.shell = Some(slot_store::ShellChoice {
        outline: slot_store::Outline::Auto,
        colour: [0x24, 0x9c, 0x60],
        finish: slot_store::ShellFinish::Solid,
    });
    let lid = cart_face(&colored);
    assert_eq!((lid.w, lid.h), (360, 202));
    let plastic = ((30 * lid.w + 20) * 4) as usize;
    let front = &lid.rgba[plastic..plastic + 3];
    assert_eq!(lid.rgba[plastic + 3], 255);
    assert!(
        front[1] > front[0] + 25 && front[1] > front[2],
        "front lid should stay green: {front:?}"
    );
    let original = original_shell_face(&colored).expect("GBA reference art exists");
    assert!((original.rgba[plastic] as i32 - original.rgba[plastic + 1] as i32).abs() <= 2);
}

#[test]
fn every_core_chip_is_a_raw_upstream_sprite_with_neutral_f2_text() {
    let faces: Vec<_> = [Core::Mgba, Core::Gpsp, Core::Armgba]
        .into_iter()
        .map(gba_picker::core_chip_face)
        .collect();
    for face in &faces {
        assert_eq!(
            (face.w, face.h),
            (59, 41),
            "raw upstream chip.png, no legacy turn padding"
        );
        let neutral = face
            .rgba
            .chunks_exact(4)
            .filter(|p| p[0] == CHIP_INK[0] && p[1] == CHIP_INK[1] && p[2] == CHIP_INK[2])
            .count();
        assert!(
            neutral > 0,
            "expected solid neutral #F2F2F2 glyph pixels, found {neutral}"
        );
    }
    assert_ne!(faces[0].rgba, faces[1].rgba);
    assert_ne!(faces[1].rgba, faces[2].rgba);
    // The body is still the upstream dark navy, not a mint-tinted recolor.
    let body = ((20 * 59 + 8) * 4) as usize;
    assert!(
        faces[0].rgba[body + 2] >= faces[0].rgba[body],
        "upstream navy chip body preserved"
    );
}

#[test]
fn sync_chip_uses_neutral_ink_and_only_its_hardware_lamp_is_green() {
    let normal = gba_picker::sync_chip_face("云存档");
    let other = gba_picker::sync_chip_face("4G");
    assert_eq!((normal.w, normal.h), (59, 41));
    let neutral = normal
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] == CHIP_INK[0] && p[1] == CHIP_INK[1] && p[2] == CHIP_INK[2])
        .count();
    assert!(
        neutral > 0,
        "sync label must use upstream CHIP_INK #F2F2F2, found {neutral}"
    );
    assert_ne!(
        normal.rgba, other.rgba,
        "Y-selected network label is dynamic"
    );
    // hardware link lamp: green channel dominates strongly at the LED body
    let lamp = ((8 * 59 + 52) * 4) as usize;
    let p = &normal.rgba[lamp..lamp + 3];
    assert!(
        p[1] as i32 > p[0] as i32 + 30 && p[1] as i32 > p[2] as i32 + 20,
        "LED pixels {p:?}"
    );
}

#[test]
fn empty_bay_is_the_real_upstream_socket_with_neutral_warm_ee_f5_e6_text() {
    let face = gba_picker::empty_bay_face("空位");
    assert_eq!((face.w, face.h), (64, 46));
    let warm = face
        .rgba
        .chunks_exact(4)
        .filter(|p| {
            (p[0] as i32 - SOCKET_INK[0] as i32).abs() <= 1
                && (p[1] as i32 - SOCKET_INK[1] as i32).abs() <= 1
                && (p[2] as i32 - SOCKET_INK[2] as i32).abs() <= 1
                && p[3] > 200
        })
        .count();
    assert!(
        warm > 20,
        "expected SOCKET_INK #EEF5E6 label pixels, found {warm}"
    );
    assert!(
        SOCKET_INK[1] > SOCKET_INK[0],
        "socket ink is slightly warm white, never blue"
    );
    assert_eq!(
        MARK_INK,
        [189, 189, 189],
        "upstream ROM ink remains neutral grey"
    );
}

#[test]
fn picker_composition_centres_on_640_and_lifts_on_taller_square_canvas() {
    let wide = with_canvas(Canvas::WIDE, gba_picker::offset);
    assert_eq!(wide, (0.0, 0.0));
    let (dx, dy) = with_canvas(Canvas::STANDARD, gba_picker::offset);
    assert!(dx < 0.0 && dy == 0.0);
    let stage_x = gba_picker::STAGE_X + dx;
    let ext_right = gba_picker::EXTENSION_X + dx + gba_picker::EXTENSION_W;
    assert!(
        stage_x >= 0.0 && ext_right <= 640.0,
        "640 canvas composition must fit: {stage_x}..{ext_right}"
    );
    let (dx, dy) = with_canvas(Canvas::SQUARE, gba_picker::offset);
    assert_eq!((dx, dy), (0.0, 120.0));
}
