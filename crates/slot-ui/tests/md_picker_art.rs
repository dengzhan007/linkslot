use slot_store::{Cart, Core};
use slot_ui::md_picker::{self, CHIP_INK, MARK_INK, SOCKET_INK};
use slot_ui::{with_canvas, Canvas};

fn cart(stem: &str) -> Cart {
    Cart {
        platform: slot_store::Platform::Md,
        stem: stem.to_string(),
        rom: format!("Games/MD/{stem}.md").into(),
        label: None,
        code: String::new(),
        shell: None,
        title: stem.to_uppercase(),
        model: Default::default(),
        front: None,
    }
}

#[test]
fn md_stage_is_high_density_charcoal_shell_around_weathered_emerald_pcb() {
    let stage = md_picker::stage_face(&cart("MATCHA"));
    assert_eq!((stage.w, stage.h), (1536, 1137));
    assert_eq!(stage.rgba.len(), (1536 * 1137 * 4) as usize);
    let px = |x: u32, y: u32| {
        let at = ((y * stage.w + x) * 4) as usize;
        &stage.rgba[at..at + 4]
    };
    assert_eq!(px(0, 0)[3], 0, "outside the rounded shell/shadow is transparent");
    let shell = px(768, 54);
    assert_eq!(shell[3], 255, "moulded charcoal top wall is opaque");
    assert!(
        (shell[0] as i32 - shell[1] as i32).abs() < 12
            && (shell[1] as i32 - shell[2] as i32).abs() < 14
            && shell[0] < 110,
        "opened cart keeps neutral charcoal plastic, got {shell:?}"
    );
    let board = px(768, 456);
    assert_eq!(board[3], 255);
    assert!(
        board[1] > board[0] * 2 + 10,
        "inner PCB must read as emerald solder mask, got {board:?}"
    );
    assert!(board[0] < 40 && board[1] < 150, "weathered dark green, not legacy bright green");
}

#[test]
fn actual_md_game_title_is_engraved_in_neutral_mark_ink_and_static_pcb_stays_identical() {
    let a = md_picker::stage_face(&cart("MATCHA"));
    let b = md_picker::stage_face(&cart("OOLONG"));
    assert_ne!(a.rgba, b.rgba, "different stems must change the mask-ROM engraving");
    assert_eq!(a.rgba, md_picker::stage_face(&cart("MATCHA")).rgba);
    // Inspect the dynamic horizontal ROM bay only: other pixels stay byte-identical.
    let mut neutral = 0usize;
    for y in 0..a.h {
        for x in 0..a.w {
            let at = ((y * a.w + x) * 4) as usize;
            let inside_rom = (225..597).contains(&x) && (366..614).contains(&y);
            if inside_rom {
                let p = &a.rgba[at..at + 4];
                if p[0] == MARK_INK[0] && p[1] == MARK_INK[1] && p[2] == MARK_INK[2] && p[3] == 255 {
                    neutral += 1;
                }
            } else {
                assert_eq!(&a.rgba[at..at + 4], &b.rgba[at..at + 4]);
            }
        }
    }
    assert!(neutral > 200, "expected neutral #BDBDBD MD ROM glyphs, found {neutral}");
    assert_eq!(MARK_INK, [189, 189, 189]);
}

#[test]
fn md_core_module_is_large_navy_package_with_exact_neutral_f2_ink() {
    let face = md_picker::core_chip_face(Core::Gpgx);
    assert_eq!((face.w, face.h), (312, 216), "104×72 at 3× density");
    let neutral = face
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] == CHIP_INK[0] && p[1] == CHIP_INK[1] && p[2] == CHIP_INK[2] && p[3] == 255)
        .count();
    assert!(neutral > 500, "GPGX label should be solid neutral #F2F2F2, found {neutral}");
    let body = &face.rgba[((108 * face.w + 20) * 4) as usize..((108 * face.w + 22) * 4) as usize];
    assert!(body[2] > body[0], "navy package body preserved, got {body:?}");
    assert_eq!(md_picker::core_chip_face(Core::Gpgx).rgba, face.rgba);
}

#[test]
fn md_sync_chip_is_neutral_ink_with_only_its_hardware_link_lamp_green() {
    let face = md_picker::sync_chip_face("云存档");
    assert_eq!((face.w, face.h), (240, 168), "80×56 at 3× density");
    let neutral = face
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] == CHIP_INK[0] && p[1] == CHIP_INK[1] && p[2] == CHIP_INK[2])
        .count();
    assert!(neutral > 500, "cloud label must be neutral #F2F2F2, found {neutral}");
    assert_ne!(face.rgba, md_picker::sync_chip_face("4G").rgba, "Y sync label stays dynamic");
    let lamp = &face.rgba[((33 * face.w + 210) * 4) as usize..((33 * face.w + 210) * 4 + 3) as usize];
    assert!(
        lamp[1] as i32 > lamp[0] as i32 + 30 && lamp[1] as i32 > lamp[2] as i32 + 20,
        "green link LED expected at top-right, got {lamp:?}"
    );
}

#[test]
fn md_reserved_bay_uses_upstream_scaled_outline_and_warm_ee_f5_e6_text() {
    let face = md_picker::empty_bay_face("预留");
    assert_eq!((face.w, face.h), (258, 179), "86×59.8 at 3× density");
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
    assert!(warm > 100, "expected warm-white reserved-bay ink, found {warm}");
    assert!(SOCKET_INK[1] > SOCKET_INK[0], "socket ink is slightly warm, never blue");
}

#[test]
fn md_expansion_is_raw_weathered_green_pcb_with_no_modules_baked_in() {
    let ext = md_picker::extension_face();
    assert_eq!((ext.w, ext.h), (476, 716));
    let corner = &ext.rgba[..4];
    assert!(corner[3] < 32, "outside rounded board only soft shadow");
    let centre = ((358 * ext.w + 238) * 4) as usize;
    assert_eq!(ext.rgba[centre + 3], 255);
    assert!(ext.rgba[centre + 1] > ext.rgba[centre] * 2 + 10);
    // Bay centres are left blank for runtime-drawn standby modules / reserved sockets.
    for y in [244u32, 463] {
        let at = ((y * ext.w + 238) * 4) as usize;
        let p = &ext.rgba[at..at + 3];
        assert!(p[1] > p[0] * 2, "bay is raw green PCB, got {p:?}");
    }
}

#[test]
fn md_picker_geometry_centres_single_and_companion_layouts_on_all_canvases() {
    let wide = with_canvas(Canvas::WIDE, md_picker::offset);
    assert_eq!(wide, (0.0, 0.0));
    let (dx, dy) = with_canvas(Canvas::STANDARD, md_picker::offset);
    assert_eq!((dx, dy), (-40.0, 0.0));
    // Single cartridge is symmetric on 720: opaque shell spans stage-local 8..504 native.
    let shell_l = md_picker::STAGE_X + 8.0 * md_picker::DISPLAY_SCALE + dx;
    let shell_r = md_picker::STAGE_X + 504.0 * md_picker::DISPLAY_SCALE + dx;
    assert!((shell_l - (640.0 - shell_r)).abs() < 0.01);
    // With companion visible the group of shell + gap + extension board is centred together.
    let c = md_picker::COMPANION_STAGE_X + dx;
    let group_l = c + 8.0 * md_picker::DISPLAY_SCALE;
    let ext_board_r = md_picker::EXTENSION_X + dx + (476.0 - 4.0) * (9.0 / 32.0);
    assert!(group_l > 0.0 && ext_board_r < 640.0, "640 canvas must fit: {group_l}..{ext_board_r}");
    assert!((group_l - (640.0 - ext_board_r)).abs() < 0.02);
    let (dx, dy) = with_canvas(Canvas::SQUARE, md_picker::offset);
    assert_eq!((dx, dy), (0.0, 120.0));
}
