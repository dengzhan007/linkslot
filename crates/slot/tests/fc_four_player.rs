mod common;

use std::path::PathBuf;

use slot::core::LinkSetup;
use slot_retro::{ButtonMask, LibretroCore, RetroCore};
use slot_store::Core;

/// The workspace can have fceumm as a vendored Linux dylib or as the desktop
/// debug build.  Prefer the vendored one, then the debug build, and skip on a
/// host that has neither.
fn fceumm_dylib() -> Option<PathBuf> {
    let vendored = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor")
        .join(slot::core::dylib_name(Core::Nes));
    if vendored.exists() {
        return Some(vendored);
    }
    let debug = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug")
        .join(slot::core::dylib_name(Core::Nes));
    debug.exists().then_some(debug)
}

/// A mapper-0 ROM with one 16 KiB PRG bank, one 8 KiB CHR bank and a reset
/// vector that jumps to itself.  It is only here so a real core can be loaded
/// without borrowing a commercial cart.
fn tiny_nes() -> Vec<u8> {
    const PRG: usize = 16 * 1024;
    const CHR: usize = 8 * 1024;
    let mut rom = vec![0u8; 16 + PRG + CHR];
    rom[0..4].copy_from_slice(b"NES\x1a");
    rom[4] = 1; // one PRG bank
    rom[5] = 1; // one CHR bank
    let prg = &mut rom[16..16 + PRG];
    prg.fill(0xea); // NOP
    prg[0..3].copy_from_slice(&[0x4c, 0x00, 0xc0]); // JMP $C000
    prg[0x3ffc] = 0x00;
    prg[0x3ffd] = 0xc0;
    rom
}

#[test]
fn fceumm_can_add_the_extra_ports_after_load() {
    let _g = common::core_lock();
    let Some(dylib) = fceumm_dylib() else {
        eprintln!("no fceumm dylib on this host, skipping");
        return;
    };
    let card = tempfile::tempdir().expect("tempdir");
    let system = card.path().join("system");
    let saves = card.path().join("saves");
    std::fs::create_dir_all(&system).expect("system dir");
    std::fs::create_dir_all(&saves).expect("save dir");

    let mut core = LibretroCore::open_with(&dylib, &system, &saves).expect("open fceumm");
    core.set_canvas(256, 224);
    let rom = card.path().join("late-four-pads.nes");
    std::fs::write(&rom, tiny_nes()).expect("write rom");
    core.load(&rom).expect("fceumm refused a minimal NES ROM");
    for _ in 0..2 {
        core.run_frame_pads([ButtonMask::default(); 4]);
    }
    assert_eq!(
        core.polled_ports() & 0b1100,
        0,
        "the core started in four-pad mode without being asked"
    );

    core.enable_four_player(true);
    for _ in 0..2 {
        core.run_frame_pads([ButtonMask::default(); 4]);
    }
    assert_eq!(
        core.polled_ports() & 0b1100,
        0b1100,
        "the core did not add ports 2 and 3 after load"
    );
}

#[test]
fn fceumm_loads_and_runs_with_four_pads() {
    let _g = common::core_lock();
    let Some(dylib) = fceumm_dylib() else {
        eprintln!("no fceumm dylib on this host, skipping");
        return;
    };
    let card = tempfile::tempdir().expect("tempdir");
    let system = card.path().join("system");
    let saves = card.path().join("saves");
    std::fs::create_dir_all(&system).expect("system dir");
    std::fs::create_dir_all(&saves).expect("save dir");

    let mut core = LibretroCore::open_with(&dylib, &system, &saves).expect("open fceumm");
    core.set_canvas(256, 224);
    slot::core::apply_link_options(&mut core, Core::Nes, LinkSetup::FcFourPlayer);
    assert!(core.four_player(), "the four-pad flag was not set");

    let rom = card.path().join("four-pads.nes");
    std::fs::write(&rom, tiny_nes()).expect("write rom");
    core.load(&rom).expect("fceumm refused a minimal NES ROM");

    let pads = [
        ButtonMask(ButtonMask::A),
        ButtonMask(ButtonMask::B),
        ButtonMask(ButtonMask::START),
        ButtonMask(ButtonMask::SELECT),
    ];
    for _ in 0..3 {
        core.run_frame_pads(pads);
    }
    assert_eq!(
        core.frame_size(),
        (256, 224),
        "the Famicom canvas was not the one the frontend asked for"
    );
    assert_eq!(
        core.polled_ports() & 0b1100,
        0b1100,
        "fceumm never asked for controller ports 2 and 3"
    );
}
