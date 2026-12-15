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
}

#[test]
fn actual_game_title_is_engraved_per_cart_without_changing_the_static_pcb() {
    let a = gba_picker::stage_face(&cart("MATCHA"));
    let b = gba_picker::stage_face(&cart("OOLONG"));
    assert_ne!(
        a.rgba, b.rgba,
        "different cart stems must produce different ROM markings"
    );
    let same = gba_picker::stage_face(&cart("MATCHA"));
    assert_eq!(a.rgba, same.rgba, "stage rendering is deterministic");
}

#[test]
fn bright_emerald_pcb_is_photographic_opaque_and_independent_of_shelf_dye() {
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
    // Fixed cloud-save QFP retains its native lit magenta indicator (not a mint decorative bar).
    let mut magenta = 0;
    for y in 198..218 {
        for x in 465..532 {
            let p = &face.rgba[((y * 744 + x) * 4) as usize..][..3];
            if p[0] > 180 && p[2] > 140 && p[1] < 110 {
                magenta += 1;
            }
        }
    }
    assert!(
        magenta > 350,
        "cloud-save chip should retain its lit magenta bar, got {magenta} pixels"
    );
    // The bright photographic PCB is the same regardless of the shelf's assigned plastic dye.
    let mut red = cart("MATCHA");
    red.shell = Some(slot_store::ShellChoice {
        outline: slot_store::Outline::Auto,
        colour: [0xc2, 0x33, 0x2e],
        finish: slot_store::ShellFinish::Solid,
    });
    let red_face = gba_picker::stage_face(&red);
    assert_eq!(
        face.rgba, red_face.rgba,
        "shelf dye must not recolour the photographic PCB"
    );
}

#[test]
fn active_core_and_game_name_are_dynamic_while_the_pcb_art_stays_static() {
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
    assert_eq!(gba_picker::fitted_cart_name("MATCHA").0, "MATCHA");
    let (long, _) = gba_picker::fitted_cart_name("POKEMON EMERALD OVERDRIVE");
    assert!(
        long.ends_with('…'),
        "very long game name must be visibly truncated: {long}"
    );
    assert!(long.chars().count() < "POKEMON EMERALD OVERDRIVE".chars().count());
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
