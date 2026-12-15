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
    assert_eq!((stage.w, stage.h), (848, 520));
    assert_eq!(stage.rgba.len(), (848 * 520 * 4) as usize);
    // top-left is transparent (outside the rounded cartridge shell); board centre is opaque weathered green
    assert_eq!(stage.rgba[3], 0);
    let centre = ((260 * stage.w + 424) * 4) as usize;
    assert_eq!(stage.rgba[centre + 3], 255);
    assert!(
        stage.rgba[centre + 1] > stage.rgba[centre],
        "upstream board should still read as emerald solder mask"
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
fn opened_pcb_sits_inside_original_gba_shell_geometry_and_takes_the_carts_colour() {
    let face = gba_picker::stage_face(&cart("MATCHA"));
    // Original gba_interior silhouette extends beyond the PCB at the rounded shoulder:
    // logical screen (190,160) → stage-local (84,56) in the 2× texture.
    let shoulder = ((56 * 848 + 84) * 4) as usize;
    assert_eq!(
        face.rgba[shoulder + 3],
        255,
        "translucent shoulder shell must be present"
    );
    let rgb = &face.rgba[shoulder..shoulder + 3];
    assert!(
        rgb[0].abs_diff(rgb[1]) <= 2 && rgb[1].abs_diff(rgb[2]) <= 8,
        "an uncoloured cart falls back to graphite, got {rgb:?}"
    );
    // A user-assigned colour dyes the opened shell too; the PCB underneath stays untouched.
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
    let rf = gba_picker::stage_face(&red);
    let gf = gba_picker::stage_face(&green);
    let rr = &rf.rgba[shoulder..shoulder + 3];
    let gr = &gf.rgba[shoulder..shoulder + 3];
    assert!(
        rr[0] > rr[1] && rr[0] > rr[2],
        "red cart should dye the GBA back shell red, got {rr:?}"
    );
    assert!(
        gr[1] > gr[0] && gr[1] > gr[2],
        "green cart should dye the GBA back shell green, got {gr:?}"
    );
    assert_ne!(rr, gr);
    // The upstream PCB still sits on top with its opaque emerald solder mask.
    let board = ((260 * 848 + 424) * 4) as usize;
    assert_eq!(face.rgba[board + 3], 255);
    assert!(face.rgba[board + 1] > face.rgba[board]);
    assert_eq!(
        &rf.rgba[board..board + 4],
        &gf.rgba[board..board + 4],
        "the PCB must not be recoloured with the plastic"
    );
    // The original interior's central screw bore is transparent in the shell layer; the dark UI
    // shows through the notch, while the PCB inside still covers the centre of the cart.
    let bore = ((76 * 848 + 424) * 4) as usize;
    assert!(
        face.rgba[bore + 3] < 128,
        "bore should remain an open, dark recess"
    );
}

#[test]
fn opened_gba_lid_and_shell_share_the_carts_assigned_colour() {
    let mut colored = cart("MATCHA");
    colored.shell = Some(slot_store::ShellChoice {
        outline: slot_store::Outline::Auto,
        colour: [0x24, 0x9c, 0x60],
        finish: slot_store::ShellFinish::Solid,
    });
    let lid = cart_face(&colored);
    let opened = gba_picker::stage_face(&colored);
    assert_eq!((lid.w, lid.h), (360, 202));
    let plastic = ((30 * lid.w + 20) * 4) as usize;
    let front = &lid.rgba[plastic..plastic + 3];
    assert_eq!(lid.rgba[plastic + 3], 255);
    let shoulder = ((56 * 848 + 84) * 4) as usize;
    let interior = &opened.rgba[shoulder..shoulder + 3];
    assert!(
        front[1] > front[0] && interior[1] > interior[0],
        "both opened lid and interior should be green: front {front:?}, interior {interior:?}"
    );
    assert!(interior[1] > interior[0] + 25 && front[1] > front[0] + 25);
    // The canonical original helper still gives the untouched graphite reference front.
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
