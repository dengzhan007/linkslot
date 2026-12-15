use slot_store::{Cart, Outline, Platform, ShellChoice, ShellFinish};
use slot_ui::{fc_picker, gb_picker, gbc_picker, md_picker, sfc_picker, CartFace};

fn cart_with(platform: Platform, colour: [u8; 3], finish: ShellFinish) -> Cart {
    Cart {
        platform,
        stem: "Color Test".into(),
        rom: format!("Games/{}/colors.rom", platform.dir_name()).into(),
        label: None,
        code: String::new(),
        shell: Some(ShellChoice {
            outline: Outline::Auto,
            colour,
            finish,
        }),
        title: "COLOR TEST".into(),
        model: Default::default(),
        front: None,
    }
}

fn cart(platform: Platform, colour: [u8; 3]) -> Cart {
    cart_with(platform, colour, ShellFinish::Solid)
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
fn gb_gbc_md_opened_shells_take_the_custom_cart_colour_while_their_pcbs_stay_original() {
    let red = [0xc2, 0x33, 0x2e];
    let blue = [0x2f, 0x5c, 0xc0];
    type FaceFn = fn(&Cart) -> CartFace;
    // (name, stage_face, outer-shell texture pixel, inner-PCB texture pixel)
    let cases: [(&str, FaceFn, (u32, u32), (u32, u32)); 3] = [
        ("GB", gb_picker::stage_face, (83, 750), (500, 500)),
        ("GBC", gbc_picker::stage_face, (700, 250), (700, 500)),
        ("MD", md_picker::stage_face, (46, 568), (768, 440)),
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
fn fc_opened_picker_uses_cart_colour_on_shell_and_rear_tray_but_keeps_pcb_and_gold_contacts() {
    let red = fc_picker::stage_face(&cart(Platform::Fc, [0xc2, 0x33, 0x2e]));
    let blue = fc_picker::stage_face(&cart(Platform::Fc, [0x2f, 0x5c, 0xc0]));
    for (name, x, y) in [("outer shell lip", 720, 873), ("rear plastic tray", 720, 790)] {
        let r_shell = px(&red, x, y);
        let b_shell = px(&blue, x, y);
        assert!(
            red_dominant(r_shell),
            "FC {name} did not take the red cart colour: {r_shell:?}"
        );
        assert!(
            blue_dominant(b_shell),
            "FC {name} did not take the blue cart colour: {b_shell:?}"
        );
        assert_ne!(r_shell, b_shell, "FC {name} ignored the per-cart plastic colour");
    }
    for (name, x, y) in [
        ("emerald solder-mask PCB", 500, 500),
        ("gold edge contacts", 720, 715),
        ("moulded ROM/DIP body", 868, 560),
    ] {
        let r = px(&red, x, y);
        let b = px(&blue, x, y);
        assert_eq!(r, b, "FC {name} must stay byte-identical when only plastic colour changes");
        assert_eq!(r[3], 255, "FC {name} fixture should be opaque");
    }
    let pcb = px(&red, 500, 500);
    assert!(pcb[1] > pcb[0] && pcb[1] > pcb[2], "PCB stays the original emerald photo");
    let gold = px(&red, 720, 715);
    assert!(gold[0] > gold[2] && gold[1] > gold[2], "gold contacts keep their original material");
}

#[test]
fn sfc_opened_picker_uses_cart_colour_on_rim_and_clips_but_keeps_pcb_and_gold_contacts() {
    let red = sfc_picker::stage_face(&cart(Platform::Sfc, [0xc2, 0x33, 0x2e]));
    let blue = sfc_picker::stage_face(&cart(Platform::Sfc, [0x2f, 0x5c, 0xc0]));
    for (name, x, y) in [("outer shell rim", 125, 350), ("foreground retaining clip", 130, 230)] {
        let r_shell = px(&red, x, y);
        let b_shell = px(&blue, x, y);
        assert!(
            red_dominant(r_shell),
            "SFC {name} did not take the red cart colour: {r_shell:?}"
        );
        assert!(
            blue_dominant(b_shell),
            "SFC {name} did not take the blue cart colour: {b_shell:?}"
        );
        assert_ne!(r_shell, b_shell, "SFC {name} ignored the per-cart plastic colour");
    }
    for (name, x, y) in [
        ("pale-sage PCB", 450, 350),
        ("gold edge contacts", 450, 450),
        ("photographed QFP", 250, 230),
    ] {
        let r = px(&red, x, y);
        let b = px(&blue, x, y);
        assert_eq!(r, b, "SFC {name} must stay byte-identical when only plastic colour changes");
        assert_eq!(r[3], 255, "SFC {name} fixture should be opaque");
    }
    let pcb = px(&red, 450, 350);
    assert!(
        pcb[1] > pcb[0] && pcb[1] > pcb[2],
        "SFC PCB stays the original pale-sage photo, got {pcb:?}"
    );
    let gold = px(&red, 450, 450);
    assert!(gold[0] > gold[2] && gold[1] > gold[2], "gold contacts keep their original material");
}

#[test]
fn gbc_clear_shell_keeps_the_native_transparent_grey_white_photo_without_colour_cast() {
    // Both an explicit Clear finish and the neutral default clear plastic stay as photographed,
    // even if a stale colour value is attached to the Clear choice.
    for choice in [
        ShellChoice {
            outline: Outline::Auto,
            colour: [0xd9, 0xdb, 0xd8],
            finish: ShellFinish::Clear,
        },
        ShellChoice {
            outline: Outline::Auto,
            colour: [0xc2, 0x33, 0x2e],
            finish: ShellFinish::Clear,
        },
    ] {
        let mut clear = cart(Platform::Gbc, [0, 0, 0]);
        clear.shell = Some(choice);
        assert!(gbc_picker::uses_native_clear_shell(&clear));
        let face = gbc_picker::stage_face(&clear);
        let shell = px(&face, 700, 250);
        assert!(
            (shell[0] as i32 - 198).abs() <= 4
                && (shell[1] as i32 - 196).abs() <= 4
                && (shell[2] as i32 - 194).abs() <= 4
                && shell[3] == 255,
            "clear shell should keep native grey-white photo pixels: {shell:?}"
        );
        assert!(
            shell[..3].iter().max().unwrap() - shell[..3].iter().min().unwrap() <= 6,
            "clear shell must not acquire a colour cast: {shell:?}"
        );
        let pcb = px(&face, 700, 500);
        assert_eq!(pcb[3], 255);
        assert!(pcb[1] > pcb[0] && pcb[1] > pcb[2]);
        assert_eq!(
            pcb,
            [149, 175, 127, 255],
            "PCB pixels must be byte-identical to the photo"
        );
    }
    let solid_red = cart(Platform::Gbc, [0xc2, 0x33, 0x2e]);
    assert!(!gbc_picker::uses_native_clear_shell(&solid_red));
    let tinted = gbc_picker::stage_face(&solid_red);
    assert!(red_dominant(px(&tinted, 700, 250)));
    let solid_green = cart(Platform::Gbc, [0x24, 0x9c, 0x60]);
    let green = px(&gbc_picker::stage_face(&solid_green), 700, 250);
    assert!(
        green[3] == 255
            && green[1] as i32 > green[0] as i32 + 8
            && green[1] as i32 > green[2] as i32 + 8,
        "custom green GBC plastic was not applied to the opened shell: {green:?}"
    );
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
    // Neutral baked linkslot wordmark ink on the v2 PCB is a real hardware legend and is not dyed.
    let rom = (760, 780);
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
