mod common;

use slot::link_kind::{serial_option, LinkKind};
use slot_retro::{LibretroCore, RetroCore};
use slot_store::Core;

fn dylib_for(core: Core) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor")
        .join(slot::core::dylib_name(core))
}

/// The FC core may have been built into the workspace target for the desktop
/// tests instead of copied to `vendor/`.  Prefer the vendored binary, then the
/// debug build.
fn fc_dylib_for_test() -> Option<std::path::PathBuf> {
    let vendored = dylib_for(Core::Nes);
    if vendored.exists() {
        return Some(vendored);
    }
    let debug = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug")
        .join(slot::core::dylib_name(Core::Nes));
    debug.exists().then_some(debug)
}

fn every_serial_mode() -> Vec<&'static str> {
    let carts = [
        ("BPEE", "POKEMON EMER"),
        ("AWRE", "ADVANCEWARS"),
        ("AW2E", "ADVANCE WARS2"),
        ("AMFE", "METROID4"),
    ];
    let mut modes = Vec::new();
    for (code, title) in carts {
        for auto in [LinkKind::Cable, LinkKind::Wireless] {
            for chosen in [LinkKind::Cable, LinkKind::Wireless] {
                let mode = serial_option(chosen, auto, code, title);
                if !modes.contains(&mode) {
                    modes.push(mode);
                }
            }
        }
    }
    modes
}

fn every_option_is_one_the_core_has(core: &LibretroCore, what: &str) {
    let declared = core.declared_options();
    assert!(
        !declared.is_empty(),
        "{what}: the core declared no options at all, so this test would pass on anything"
    );
    let set = core.options();
    assert!(!set.is_empty(), "{what}: no options were set");
    for (key, value) in set {
        let Some(values) = declared.get(&key) else {
            let mut known: Vec<_> = declared.keys().cloned().collect();
            known.sort();
            panic!("{what}: the core declares no option {key:?}. It declares: {known:?}");
        };
        assert!(
            values.contains(&value),
            "{what}: the core declares {key:?} as {values:?}, and slot set it to {value:?}"
        );
    }
}

#[test]
fn every_option_slot_sets_is_one_the_core_declares() {
    let _g = common::core_lock();
    let mut ran = 0;
    for which in Core::ALL {
        let path = dylib_for(which);
        if !path.exists() {
            eprintln!("no {} dylib on this host, skipping", which.as_str());
            continue;
        }
        for serial in every_serial_mode() {
            for bios in [false, true] {
                for colour in [false, true] {
                    for palette in
                        std::iter::once(None).chain(slot_store::GbPalette::all().map(Some))
                    {
                        let mut core = LibretroCore::open(&path).expect("open core");
                        slot::core::apply_core_options(
                            &mut core, which, serial, bios, colour, palette,
                        );
                        every_option_is_one_the_core_has(
                            &core,
                            &format!(
                                "{} serial={serial} bios={bios} colour={colour} palette={palette:?}",
                                which.as_str()
                            ),
                        );
                        ran += 1;
                    }
                }
            }
        }
    }
    if ran == 0 {
        eprintln!("no cores on this host, nothing was checked");
    }
}

#[test]
fn both_cores_declare_a_colour_correction_option() {
    let _g = common::core_lock();
    for (which, key) in [
        (Core::Mgba, "mgba_color_correction"),
        (Core::Gpsp, "gpsp_color_correction"),
    ] {
        let path = dylib_for(which);
        if !path.exists() {
            eprintln!("no {} dylib on this host, skipping", which.as_str());
            continue;
        }
        let core = LibretroCore::open(&path).expect("open core");
        assert!(
            core.declared_options().contains_key(key),
            "{} declares no {key}",
            which.as_str()
        );
    }
}

#[test]
fn a_famicom_four_player_room_asks_for_four_pads() {
    let _g = common::core_lock();
    let Some(path) = fc_dylib_for_test() else {
        eprintln!("no fceumm dylib on this host, skipping");
        return;
    };
    let mut core = LibretroCore::open(&path).expect("open fceumm");
    assert!(!core.four_player(), "fceumm started in a four-pad room");
    slot::core::apply_link_options(
        &mut core,
        Core::Nes,
        slot::core::LinkSetup::FcFourPlayer,
    );
    assert!(core.four_player(), "the Famicom four-pad flag was not set");
}

#[test]
fn only_fceumm_gets_the_famicom_four_pad_flag() {
    let _g = common::core_lock();
    let Some(path) = fc_dylib_for_test() else {
        eprintln!("no fceumm dylib on this host, skipping");
        return;
    };
    let mut core = LibretroCore::open(&path).expect("open fceumm");
    slot::core::apply_link_options(
        &mut core,
        Core::Nestopia,
        slot::core::LinkSetup::FcFourPlayer,
    );
    assert!(
        !core.four_player(),
        "Nestopia was promised a Famicom four-pad path"
    );
}

#[test]
fn a_cable_session_leaves_the_bios_to_the_card() {
    let _g = common::core_lock();
    let path = dylib_for(Core::Mgba);
    if !path.exists() {
        eprintln!("no mgba dylib on this host, skipping");
        return;
    }
    let mut core = LibretroCore::open(&path).expect("open core");
    slot::core::apply_link_options(
        &mut core,
        Core::Mgba,
        slot::core::LinkSetup::Mgba { player: 1 },
    );
    let set: std::collections::HashMap<String, String> = core.options().into_iter().collect();
    assert_eq!(
        set.get("mgba_use_bios").map(String::as_str),
        None,
        "link mode overrode the card's BIOS"
    );
    assert_eq!(set.get("mgba_link").map(String::as_str), Some("on"));
    assert_eq!(
        set.get("mgba_link_player").map(String::as_str),
        Some("1"),
        "the port this device drives did not reach the core"
    );
    every_option_is_one_the_core_has(&core, "mgba cable session");
}

#[test]
fn a_cable_session_sets_nothing_on_gpsp() {
    let _g = common::core_lock();
    let path = dylib_for(Core::Gpsp);
    if !path.exists() {
        eprintln!("no gpsp dylib on this host, skipping");
        return;
    }
    let mut core = LibretroCore::open(&path).expect("open core");
    slot::core::apply_link_options(
        &mut core,
        Core::Gpsp,
        slot::core::LinkSetup::Mgba { player: 0 },
    );
    assert!(
        core.options().is_empty(),
        "a cable session reached into gpSP, which has no cable to offer"
    );
}

#[test]
fn a_named_palette_forces_a_plain_game_boy_without_hardware_presets() {
    let _g = common::core_lock();
    let path = dylib_for(Core::Mgba);
    if !path.exists() {
        eprintln!("no mgba dylib on this host, skipping");
        return;
    }
    let p = slot_store::GbPalette::parse("SGB 1-A").unwrap();
    let mut core = LibretroCore::open(&path).expect("open core");
    slot::core::apply_core_options(&mut core, Core::Mgba, "auto", false, false, Some(p));
    let set: std::collections::HashMap<String, String> = core.options().into_iter().collect();
    assert_eq!(
        set.get("mgba_gb_model").map(String::as_str),
        Some("Game Boy")
    );
    assert_eq!(
        set.get("mgba_gb_colors_preset").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        set.get("mgba_gb_colors").map(String::as_str),
        Some("SGB 1-A")
    );
    drop(core);

    let mut core = LibretroCore::open(&path).expect("open core");
    slot::core::apply_core_options(&mut core, Core::Mgba, "auto", false, false, None);
    let set: std::collections::HashMap<String, String> = core.options().into_iter().collect();
    assert_eq!(
        set.get("mgba_gb_model").map(String::as_str),
        Some("Autodetect")
    );
    assert_eq!(
        set.get("mgba_gb_colors_preset").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        set.get("mgba_gb_colors").map(String::as_str),
        Some("GBC Dark Green →A"),
        "palettes off changed what a Game Boy cart gets today"
    );
}

#[test]
fn only_a_cart_without_the_colour_flag_is_game_boy_only() {
    let d = tempfile::tempdir().unwrap();
    let rom = |name: &str, cgb: u8| {
        let mut bytes = vec![0u8; 0x8000];
        bytes[0x143] = cgb;
        let p = d.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    };
    assert!(slot::core::dmg_only(&rom("dmg.gb", 0x00)));
    assert!(!slot::core::dmg_only(&rom("dual.gbc", 0x80)));
    assert!(!slot::core::dmg_only(&rom("cgb.gbc", 0xC0)));
    assert!(!slot::core::dmg_only(&d.path().join("missing.gb")));
}

#[test]
fn a_linked_game_never_takes_a_named_palette() {
    let d = tempfile::tempdir().unwrap();
    let mut bytes = vec![0u8; 0x8000];
    bytes[0x146] = 0x03;
    let rom = d.path().join("sgb.gb");
    std::fs::write(&rom, bytes).unwrap();
    let p = slot_store::GbPalette::DEFAULT;
    let gb = slot_store::Platform::Gb;
    assert_eq!(slot::core::palette_for(Some(p), gb, &rom, None), Some(p));
    for player in [0, 1] {
        assert_eq!(
            slot::core::palette_for(Some(p), gb, &rom, Some(player)),
            None,
            "player {player}: a linked pair would run two models of one cart"
        );
    }
    assert_eq!(slot::core::palette_for(None, gb, &rom, None), None);
    assert_eq!(
        slot::core::palette_for(Some(p), slot_store::Platform::Gba, &rom, None),
        None
    );
}

#[test]
fn mgba_always_answers_the_game_boy_player_logo() {
    let _g = common::core_lock();
    let path = dylib_for(Core::Mgba);
    if !path.exists() {
        eprintln!("no mgba dylib on this host, skipping");
        return;
    }
    for palette in [None, slot_store::GbPalette::parse("SGB 1-A")] {
        let mut core = LibretroCore::open(&path).expect("open core");
        slot::core::apply_core_options(&mut core, Core::Mgba, "auto", false, false, palette);
        let set: std::collections::HashMap<String, String> = core.options().into_iter().collect();
        assert_eq!(
            set.get("mgba_force_gbp").map(String::as_str),
            Some("ON"),
            "Pokemon Pinball Ruby and Sapphire only rumbles on a Game Boy Player"
        );
    }
}

/// A mapper-0 ROM with one 16 KiB PRG bank and one 8 KiB CHR bank whose reset
/// vector jumps to itself: enough for a real fceumm to load without borrowing
/// a commercial cart.  Same shape as the one in `fc_four_player.rs`.
fn tiny_nes() -> Vec<u8> {
    const PRG: usize = 16 * 1024;
    const CHR: usize = 8 * 1024;
    let mut rom = vec![0u8; 16 + PRG + CHR];
    rom[0..4].copy_from_slice(b"NES\x1a");
    rom[4] = 1;
    rom[5] = 1;
    let prg = &mut rom[16..16 + PRG];
    prg.fill(0xea);
    prg[0..3].copy_from_slice(&[0x4c, 0x00, 0xc0]);
    prg[0x3ffc] = 0x00;
    prg[0x3ffd] = 0xc0;
    rom
}

/// FC 的「无精灵限制」住在卡上的 `core-options.txt`；进入游戏时读一次，
/// 默认必须是 fceumm 出厂的 hardware-accurate 值（off）。
#[test]
fn the_fc_no_sprite_limit_switch_reaches_fceumm_and_no_other_core() {
    let _g = common::core_lock();
    let Some(dylib) = fc_dylib_for_test() else {
        eprintln!("no fceumm dylib on this host, skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let system = root.join("system");
    let saves = root.join("saves");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::create_dir_all(&saves).unwrap();
    let rom = root.join("sprite-limit.nes");
    std::fs::write(&rom, tiny_nes()).unwrap();

    // 卡上没有开关：核心必须收到 disabled。
    let mut core = LibretroCore::open_with(&dylib, &system, &saves).expect("open fceumm");
    core.set_canvas(256, 224);
    slot::core::apply_card_options(&mut core, Core::Nes, root);
    core.load(&rom).expect("fceumm refused a minimal NES ROM");
    let set: std::collections::HashMap<String, String> = core.options().into_iter().collect();
    assert_eq!(
        set.get("fceumm_nospritelimit").map(String::as_str),
        Some("disabled"),
        "a card with no switch must leave the hardware limit on"
    );
    every_option_is_one_the_core_has(&core, "FC sprite limit off");
    drop(core);

    // Web 打开开关：同一个键变成 enabled。
    slot_store::set_fc_no_sprite_limit(root, true).unwrap();
    let mut core = LibretroCore::open_with(&dylib, &system, &saves).expect("open fceumm");
    core.set_canvas(256, 224);
    slot::core::apply_card_options(&mut core, Core::Nes, root);
    core.load(&rom).expect("fceumm refused a minimal NES ROM");
    let set: std::collections::HashMap<String, String> = core.options().into_iter().collect();
    assert_eq!(
        set.get("fceumm_nospritelimit").map(String::as_str),
        Some("enabled")
    );
    every_option_is_one_the_core_has(&core, "FC sprite limit on");
    drop(core);

    // 同一个卡上的开关不能漏到别的机种：mGBA 不认识 fceumm 的键。
    let mut core = LibretroCore::open(&dylib).expect("open fceumm");
    slot::core::apply_card_options(&mut core, Core::Mgba, root);
    assert!(
        core.options().is_empty(),
        "a GBA core received fceumm's sprite hack"
    );
}
