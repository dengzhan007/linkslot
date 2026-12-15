use slot_store::{Cart, Outline, Platform, ShellChoice, ShellFinish};
use slot_ui::{fc_picker, gb_picker, gba_picker, gbc_picker, md_picker, sfc_picker, CartFace};

fn cart(platform: Platform, colour: [u8; 3]) -> Cart {
    Cart {
        platform,
        stem: "Color Test".into(),
        rom: format!("Games/{}/colors.rom", platform.dir_name()).into(),
        label: None,
        code: String::new(),
        shell: Some(ShellChoice {
            outline: Outline::Auto,
            colour,
            finish: ShellFinish::Solid,
        }),
        title: "COLOR TEST".into(),
        model: Default::default(),
        front: None,
    }
}

fn px(face: &CartFace, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * face.w + x) * 4) as usize;
    [
        face.rgba[at],
        face.rgba[at + 1],
        face.rgba[at + 2],
        face.rgba[at + 3],
    ]
}

fn red_dominant(p: [u8; 4]) -> bool {
    p[3] >= 250 && p[0] as i32 > p[1] as i32 + 8 && p[0] as i32 > p[2] as i32 + 8
}

fn blue_dominant(p: [u8; 4]) -> bool {
    p[3] >= 250 && p[2] as i32 > p[0] as i32 + 8 && p[2] as i32 > p[1] as i32 + 8
}

#[test]
fn every_opened_pcb_shell_takes_the_custom_cart_colour_while_its_pcb_stays_original() {
    let red = [0xc2, 0x33, 0x2e];
    let blue = [0x2f, 0x5c, 0xc0];
    type FaceFn = fn(&Cart) -> CartFace;
    // (name, stage_face, outer-shell texture pixel, inner-PCB texture pixel)
    let cases: [(&str, FaceFn, (u32, u32), (u32, u32)); 6] = [
        ("GBA", gba_picker::stage_face, (84, 56), (424, 260)),
        ("GB", gb_picker::stage_face, (83, 750), (500, 500)),
        ("GBC", gbc_picker::stage_face, (33, 301), (100, 300)),
        ("FC", fc_picker::stage_face, (720, 873), (500, 500)),
        ("SFC", sfc_picker::stage_face, (54, 276), (400, 300)),
        ("MD", md_picker::stage_face, (46, 568), (500, 500)),
    ];
    for (name, art, (sx, sy), (bx, by)) in cases {
        let rf = art(&cart(platform(name), red));
        let bf = art(&cart(platform(name), blue));
        let r_shell = px(&rf, sx, sy);
        let b_shell = px(&bf, sx, sy);
        assert!(
            red_dominant(r_shell),
            "{name}: red assignment did not dye opened shell pixel {sx},{sy}: {r_shell:?}"
        );
        assert!(
            blue_dominant(b_shell),
            "{name}: blue assignment did not dye opened shell pixel {sx},{sy}: {b_shell:?}"
        );
        assert_ne!(
            r_shell, b_shell,
            "{name}: shell ignored the per-cart colour"
        );
        assert_eq!(
            px(&rf, bx, by),
            px(&bf, bx, by),
            "{name}: PCB pixel changed when only the plastic colour changed"
        );
        assert_eq!(
            px(&rf, bx, by)[3],
            255,
            "{name}: fixture should sample an opaque PCB pixel"
        );
    }
}

#[test]
fn md_dark_charcoal_well_inside_the_board_outline_also_takes_the_user_colour() {
    let rf = md_picker::stage_face(&cart(Platform::Md, [0xc2, 0x33, 0x2e]));
    let bf = md_picker::stage_face(&cart(Platform::Md, [0x2f, 0x5c, 0xc0]));
    // Dark charcoal recess well inside the bounding rectangle at the rounded lower-right corner.
    let (x, y) = (1420, 950);
    assert!(
        red_dominant(px(&rf, x, y)),
        "red shell left the charcoal well unpainted: {:?}",
        px(&rf, x, y)
    );
    assert!(
        blue_dominant(px(&bf, x, y)),
        "blue shell left the charcoal well unpainted: {:?}",
        px(&bf, x, y)
    );
    // A pixel in the ROM package (here neutral engraved title ink over the navy body) is not dyed.
    let rom = (310, 500);
    let rom_r = px(&rf, rom.0, rom.1);
    assert_eq!(rom_r, px(&bf, rom.0, rom.1));
    assert!(!red_dominant(rom_r) && !blue_dominant(rom_r));
    assert!(rom_r[0].abs_diff(rom_r[1]) <= 2 && rom_r[1].abs_diff(rom_r[2]) <= 2);
}

fn platform(name: &str) -> Platform {
    match name {
        "GBA" => Platform::Gba,
        "GB" => Platform::Gb,
        "GBC" => Platform::Gbc,
        "FC" => Platform::Fc,
        "SFC" => Platform::Sfc,
        "MD" => Platform::Md,
        _ => unreachable!(),
    }
}
