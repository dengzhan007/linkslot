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
    let board = px(768, 440);
    assert_eq!(board[3], 255);
    assert!(
        board[1] > board[0] * 2 + 10,
        "inner PCB must read as emerald solder mask, got {board:?}"
    );
    assert!(board[0] < 40 && board[1] < 150, "weathered dark green, not legacy bright green");
}

#[test]
fn pcb_shows_static_link_save_wordmark_instead_of_game_title() {
    assert_eq!(slot_ui::pcb_mark::LINKSAVE_WORDMARK, "LinkSave");
    let a = md_picker::stage_face(&cart("MATCHA"));
    for stem in ["", "OOLONG", "A VERY LONG GAME NAME THAT USED TO SHRINK ON THE MASK ROM"] {
        assert_eq!(
            a.rgba,
            md_picker::stage_face(&cart(stem)).rgba,
            "game name must not change the opened MD PCB: {stem:?}"
        );
    }
    assert_eq!(a.rgba, md_picker::stage_face(&cart("MATCHA")).rgba);
    // Inspect the horizontal ROM bay only: the neutral LinkSave wordmark is clearly rendered.
    let mut neutral = 0usize;
    for y in 300..460 {
        for x in 324..720 {
            let at = ((y * a.w + x) * 4) as usize;
            let p = &a.rgba[at..at + 4];
            if p[0] == MARK_INK[0] && p[1] == MARK_INK[1] && p[2] == MARK_INK[2] && p[3] == 255 {
                neutral += 1;
            }
        }
    }
    assert!(neutral > 2000, "expected neutral #BDBDBD MD LinkSave glyphs, found {neutral}");
    assert_eq!(MARK_INK, [189, 189, 189]);
    let mark = md_picker::link_save_face();
    assert_eq!((mark.w, mark.h), (384, 228));
    let inked = mark.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
    assert!(inked > 3000, "LinkSave wordmark should be clearly rendered, only {inked} ink pixels");
    for p in mark.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
        assert_eq!(&p[..3], &MARK_INK, "LinkSave wordmark uses neutral MARK_INK only");
    }
}

#[test]
fn md_core_module_is_large_navy_package_with_exact_neutral_f2_ink() {
    let face = md_picker::core_chip_face(Core::Gpgx);
    assert_eq!((face.w, face.h), (324, 264), "108×88 at 3× density");
    let neutral = face
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] == CHIP_INK[0] && p[1] == CHIP_INK[1] && p[2] == CHIP_INK[2] && p[3] == 255)
        .count();
    assert!(neutral > 500, "GPGX label should be solid neutral #F2F2F2, found {neutral}");
    let body = &face.rgba[((132 * face.w + 162) * 4) as usize..((132 * face.w + 162) * 4 + 3) as usize];
    assert!(body[2] > body[0], "navy package body preserved, got {body:?}");
    // Square QFP footprint: silver gull-wing leads extend on the left AND right as well as top/bottom.
    let left_lead = &face.rgba[((126 * face.w + 8) * 4) as usize..((126 * face.w + 8) * 4 + 3) as usize];
    let right_lead = &face.rgba[((126 * face.w + face.w - 9) * 4) as usize..((126 * face.w + face.w - 9) * 4 + 3) as usize];
    assert!(left_lead[0] > 110 && right_lead[0] > 110, "expected silver side leads: {left_lead:?} {right_lead:?}");
    assert_eq!(md_picker::core_chip_face(Core::Gpgx).rgba, face.rgba);
}

#[test]
fn md_cloud_sync_uses_the_actual_photographed_gba_qfp_pixels() {
    let face = md_picker::cloud_sync_face();
    assert_eq!((face.w, face.h), (168, 158), "GBA stage crop (412,93)..(580,251), no redraw");
    let px = |x: u32, y: u32| {
        let at = ((y * face.w + x) * 4) as usize;
        [face.rgba[at], face.rgba[at + 1], face.rgba[at + 2], face.rgba[at + 3]]
    };
    assert_eq!(px(0, 0)[3], 0, "GBA green solder-mask corner is keyed transparent");
    // Exact pixels read from crates/slot-ui/assets/gba/stage.png at (450,150) and (460,160):
    // navy epoxy (37,44,56) and the pale photographically lit 云 glyph (190,199,211).
    assert_eq!(px(450 - 412, 150 - 93), [37, 44, 56, 255]);
    assert_eq!(px(460 - 412, 160 - 93), [190, 199, 211, 255]);
    // Lower bezel / LS-SYNC marking stays opaque, including the teal cloud icon area.
    assert_eq!(px(496 - 412, 170 - 93)[3], 255);
}

#[test]
fn md_reserved_bay_uses_upstream_scaled_outline_and_warm_ee_f5_e6_text() {
    let face = md_picker::empty_bay_face("预留");
    assert_eq!((face.w, face.h), (252, 183), "84×61 at 3× density");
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
fn md_focus_frame_is_the_shared_gbc_white_bracket_style() {
    let face = md_picker::highlight_face();
    assert_eq!((face.w, face.h), (md_picker::FOCUS_TEX_W, md_picker::FOCUS_TEX_H));
    assert_eq!((face.w, face.h), (336, 279), "MD bracket is rasterised at 3× density");
    let centre = (((face.h / 2) * face.w + face.w / 2) * 4) as usize;
    assert_eq!(face.rgba[centre + 3], 0, "centre over the QFP stays transparent");
    let mut white = 0;
    let mut shadow = 0;
    for p in face.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
        let spread = p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap();
        assert!(spread <= 3, "GBC chrome is neutral white/black only, got {p:?}");
        if p[3] > 200 && p[0] > 220 {
            white += 1;
        } else if p[0] < 40 && p[3] < 170 {
            shadow += 1;
        }
    }
    assert!(white > 800, "solid white bracket ink must be present, got {white} pixels");
    assert!(shadow > 200, "soft shadow under the brackets must be present, got {shadow} pixels");
    for (x, y) in [(face.w / 2, 4), (4, face.h / 2)] {
        let at = ((y * face.w + x) * 4) as usize;
        assert_eq!(face.rgba[at + 3], 0, "corner brackets must leave the middle of each edge open");
    }
    assert!(md_picker::STANDBY_FRAME_W < md_picker::FOCUS_W);
    assert!(md_picker::STANDBY_FRAME_H < md_picker::FOCUS_H);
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
