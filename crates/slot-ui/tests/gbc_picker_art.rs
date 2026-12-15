use slot_store::{Cart, Platform};
use slot_ui::gbc_picker::{self, MARK_INK};
use slot_ui::{with_canvas, Canvas};

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Gbc,
        stem: stem.to_string(),
        rom: format!("Games/GBC/{stem}.gbc").into(),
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
fn baked_gbc_stage_has_original_grey_shell_around_new_emerald_pcb() {
    let face = gbc_picker::stage_face(&cart("MATCHA"));
    assert_eq!((face.w, face.h), (560, 603));
    assert_eq!(face.rgba.len(), (560 * 603 * 4) as usize);
    // Transparent outer corner (the baked contact shadow is faintly visible at the very top).
    assert_eq!(px(&face, 0, 0)[3], 0);
    // Top shell rim: original greyscale moulded plastic, fully opaque and neutral.
    let rim = px(&face, 280, 26);
    assert_eq!(rim[3], 255);
    assert!(
        rim[0] == rim[1] && rim[1] == rim[2],
        "GBC shell must stay neutral grey: {rim:?}"
    );
    assert!(
        (70..=170).contains(&rim[0]),
        "unexpected shell tone: {rim:?}"
    );
    // PCB centre: opaque weathered emerald solder mask.
    let green = px(&face, 280, 302);
    assert_eq!(green[3], 255);
    assert!(
        green[1] > green[0] && green[1] > green[2],
        "expected emerald PCB, got {green:?}"
    );
    // Footing shadow sits below the shell, not an opaque invented frame.
    let under = px(&face, 280, 589);
    assert!(
        under[3] < 200,
        "lower outer margin is soft shadow, not solid plastic"
    );
}

#[test]
fn the_baked_stage_leaves_the_mask_rom_title_blank_for_runtime_engraving() {
    let blank = gbc_picker::stage_face(&cart(""));
    let titled = gbc_picker::stage_face(&cart("MATCHA"));
    assert_ne!(
        blank.rgba, titled.rgba,
        "runtime must engrave the real title"
    );
    // Blank centre of the right-hand navy mask ROM.
    let core = px(&blank, gbc_picker::TITLE_CENTER_X, 371);
    assert!(
        core[3] == 255 && core[0] < 20 && core[1] < 50 && core[2] < 80,
        "blank title seat should be dark navy, got {core:?}"
    );
}

#[test]
fn real_game_titles_are_engraved_only_inside_the_mask_rom_in_neutral_mark_ink() {
    let blank = gbc_picker::stage_face(&cart(""));
    let a = gbc_picker::stage_face(&cart("MATCHA"));
    let b = gbc_picker::stage_face(&cart("OOLONG"));
    assert_ne!(
        a.rgba, b.rgba,
        "different stems must produce different engravings"
    );
    assert_eq!(
        a.rgba,
        gbc_picker::stage_face(&cart("MATCHA")).rgba,
        "deterministic"
    );
    let mut changed = 0usize;
    let mut solid_mark = 0usize;
    for i in (0..blank.rgba.len()).step_by(4) {
        if blank.rgba[i..i + 4] != a.rgba[i..i + 4] {
            let p = i / 4;
            let x = p as u32 % a.w;
            let y = p as u32 / a.w;
            assert!(
                (337..447).contains(&x) && (337..399).contains(&y),
                "title pixel escaped the right-hand mask ROM title area at ({x},{y})"
            );
            changed += 1;
            if a.rgba[i..i + 3] == MARK_INK {
                solid_mark += 1;
            }
        }
    }
    assert!(
        changed > 120,
        "MATCHA should be visibly engraved, only {changed} pixels changed"
    );
    assert!(
        solid_mark > 40,
        "engraving should use neutral MARK_INK #BDBDBD"
    );
}

#[test]
fn longer_title_wraps_and_still_fits_the_approved_mask_rom_area() {
    let blank = gbc_picker::stage_face(&cart(""));
    let long = gbc_picker::stage_face(&cart("Pokemon Crystal"));
    let mut changed = 0usize;
    let mut solid_mark = 0usize;
    for i in (0..blank.rgba.len()).step_by(4) {
        if blank.rgba[i..i + 4] != long.rgba[i..i + 4] {
            let p = i / 4;
            let x = p as u32 % long.w;
            let y = p as u32 / long.w;
            assert!(
                (337..447).contains(&x) && (325..391).contains(&y),
                "multi-line title escaped the fitted title block at ({x},{y})"
            );
            changed += 1;
            if long.rgba[i..i + 3] == MARK_INK {
                solid_mark += 1;
            }
        }
    }
    assert!(
        changed > 180,
        "two-line title should be visibly engraved, got {changed} changed pixels"
    );
    assert!(
        solid_mark > 60,
        "multi-line engraving should stay neutral MARK_INK grey"
    );
}

#[test]
fn gbc_offset_centres_card_and_shared_board_on_wide_standard_and_tall_panels() {
    for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
        with_canvas(canvas, || {
            let (dx, dy) = gbc_picker::offset();
            let left = gbc_picker::STAGE_X + dx;
            let right = gbc_picker::EXTENSION_X + dx + gbc_picker::EXTENSION_W;
            let centre = (left + right) / 2.0;
            let out_w = slot_ui::out_w() as f32;
            if out_w >= 720.0 {
                // Like GBA/GB, the wide baseline keeps its chosen asymmetric composition
                // (room for the title on the left); wider panels translate it as one unit.
                assert!((dx - (out_w - 720.0) * 0.5).abs() < 0.01);
                assert!((centre - (427.0 + dx)).abs() < 0.01);
            } else {
                // On the 640-wide panel the whole card + companion-board span is centred.
                assert!((centre - out_w / 2.0).abs() < 0.01);
            }
            let bottom = gbc_picker::STAGE_Y + dy + gbc_picker::STAGE_H;
            let ext_bottom = gbc_picker::EXTENSION_Y + dy + gbc_picker::EXTENSION_H;
            assert!(
                right <= slot_ui::out_w() as f32 + 0.01,
                "shared board must stay on screen"
            );
            assert!(ext_bottom <= slot_ui::out_h() as f32 + 0.01);
            assert!(
                gbc_picker::EXTENSION_X > gbc_picker::STAGE_X + gbc_picker::STAGE_W,
                "the companion board sits independently to the right, never connected over the card"
            );
            let legend = gbc_picker::LEGEND_Y + dy;
            assert!(legend > bottom, "hints must sit below the copper fingers");
            assert!(
                legend - 26.0 > bottom,
                "the extras row must also clear the card"
            );
            assert!(
                legend + 24.0 <= slot_ui::out_h() as f32 + 0.01,
                "hints must fit the canvas"
            );
            // The dynamic active chip sits inside the card at the designed core seat.
            let core_x = gbc_picker::CORE_CENTER_X + dx;
            let core_y = gbc_picker::CORE_CENTER_Y + dy;
            assert!(core_x - gbc_picker::CORE_W / 2.0 > left);
            assert!(
                core_x + gbc_picker::CORE_W / 2.0 < gbc_picker::STAGE_X + dx + gbc_picker::STAGE_W
            );
            assert!(core_y - gbc_picker::CORE_H / 2.0 > gbc_picker::STAGE_Y + dy);
            assert!(core_y + gbc_picker::CORE_H / 2.0 < bottom);
        });
    }
}
