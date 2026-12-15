mod common;

use std::time::{Duration, Instant};

use slot::app::App;
use slot::face_builder::{BuiltFaces, FaceBuilder};
use slot_gfx::TexId;
use slot_input::{Action, Btn};
use slot_store::{write_slot_state, Cart, Core, Platform, SlotState};

fn racer(platform: Platform) -> Cart {
    Cart {
        platform,
        stem: "Racer".into(),
        rom: format!("Games/{}/Racer.rom", platform.dir_name()).into(),
        label: None,
        code: String::new(),
        shell: None,
        title: "RACER".into(),
        model: Default::default(),
        front: None,
    }
}

fn wait_faces(builder: &FaceBuilder) -> BuiltFaces {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(faces) = builder.take() {
            return faces;
        }
        assert!(Instant::now() < until, "face builder stalled");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn face_builder_keeps_photographic_gbc_board_when_a_gba_cart_has_the_same_stem() {
    let builder = FaceBuilder::spawn();

    // Both releases are called Racer. The GBC build must still return the portrait photographic
    // GBC board, not the landscape bright-emerald GBA board merely because the stem matches.
    let gbc_cart = racer(Platform::Gbc);
    builder.request_for_sync(gbc_cart.clone(), Some(Core::Mgba), None, None);
    let gbc = wait_faces(&builder);
    assert_eq!(gbc.stem, "Racer");
    assert_eq!(gbc.platform, Platform::Gbc);
    assert_eq!((gbc.board.w, gbc.board.h), (1443, 1634));

    let gba_cart = racer(Platform::Gba);
    builder.request_for_sync(gba_cart, Some(Core::Mgba), None, None);
    let gba = wait_faces(&builder);
    assert_eq!(gba.stem, "Racer");
    assert_eq!(gba.platform, Platform::Gba);
    assert_eq!((gba.board.w, gba.board.h), (744, 418));
    assert_ne!(
        (gbc.board.w, gbc.board.h),
        (gba.board.w, gba.board.h),
        "same-named GBA and GBC releases must never share a PCB canvas"
    );
}

#[test]
fn uploaded_gbc_board_is_not_ready_after_moving_to_a_same_named_gba_cart() {
    let d = common::tmp_root_with_gb_carts(&["Racer"]);
    let root = d.path();
    std::fs::rename(root.join("Games/GB"), root.join("Games/GBC")).unwrap();
    std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
    std::fs::copy(
        root.join("Games/GBC/Racer.gb"),
        root.join("Games/GBA/Racer.gba"),
    )
    .unwrap();
    write_slot_state(
        root,
        &SlotState {
            clock_set: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut app = App::boot(root);
    let mut seen = Vec::new();
    for _ in 0..12 {
        if let Some(cart) = app.selected_cart() {
            if !seen.contains(&cart.platform) {
                seen.push(cart.platform);
                if seen.len() == 2 {
                    break;
                }
            }
        }
        app.apply(Action::GbaDown(Btn::R1));
    }
    assert!(
        seen.contains(&Platform::Gba) && seen.contains(&Platform::Gbc),
        "fixture should expose both same-named carts on their own shelves: {seen:?}"
    );

    // Move to GBC first. Both shelves report the exact same selected stem.
    for _ in 0..12 {
        if app.selected_cart().map(|cart| cart.platform) == Some(Platform::Gbc) {
            break;
        }
        app.apply(Action::GbaDown(Btn::R1));
    }
    assert_eq!(
        app.selected_cart().map(|cart| (cart.platform, cart.stem.as_str())),
        Some((Platform::Gbc, "Racer"))
    );
    assert_eq!(app.selected_stem(), Some("Racer"));
    let gbc_tex = TexId::from_raw(0x61c0);
    app.set_core_board_faces(gbc_tex, TexId::from_raw(0x61c1));
    assert!(app.core_faces_ready());

    // Waiting GBA artwork for the same displayed name must not pass as ready GBC artwork.
    for _ in 0..12 {
        if app.selected_cart().map(|cart| cart.platform) == Some(Platform::Gba) {
            break;
        }
        app.apply(Action::GbaDown(Btn::R1));
    }
    assert_eq!(
        app.selected_cart().map(|cart| (cart.platform, cart.stem.as_str())),
        Some((Platform::Gba, "Racer"))
    );
    assert_eq!(app.selected_stem(), Some("Racer"));
    assert!(
        !app.core_faces_ready(),
        "the previous GBC portrait PCB was reported ready for a same-named GBA cartridge"
    );
    let gba_tex = TexId::from_raw(0x61a0);
    app.set_core_board_faces(gba_tex, TexId::from_raw(0x61a1));
    assert!(app.core_faces_ready());

    // Moving back must again reject the other platform's face until its own is uploaded.
    for _ in 0..12 {
        if app.selected_cart().map(|cart| cart.platform) == Some(Platform::Gbc) {
            break;
        }
        app.apply(Action::GbaDown(Btn::R1));
    }
    assert_eq!(app.selected_stem(), Some("Racer"));
    assert!(!app.core_faces_ready());
}
