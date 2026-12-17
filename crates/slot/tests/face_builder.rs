use std::time::{Duration, Instant};

use slot::face_builder::{BuiltFaces, FaceBuilder};
use slot_store::{Cart, Platform};
use slot_ui::{CART_H, CART_W, TURN_PAD};

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Gba,
        stem: stem.into(),
        rom: format!("Games/GBA/{stem}.gba").into(),
        label: None,
        title: stem.to_uppercase(),
        code: String::new(),
        shell: None,
        model: Default::default(),
        front: None,
    }
}

fn collect(builder: &FaceBuilder, want: usize) -> Vec<BuiltFaces> {
    let mut got = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while got.len() < want && Instant::now() < deadline {
        if let Some(faces) = builder.take() {
            got.push(faces);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    got
}

#[test]
fn a_request_comes_back_as_the_open_carts_faces() {
    let builder = FaceBuilder::spawn();
    builder.request(cart("Metroid Fusion"));
    let got = collect(&builder, 1);
    assert_eq!(got.len(), 1, "the worker never answered");
    assert_eq!(got[0].stem, "Metroid Fusion");
    // GBA now opens to the bright-emerald photographic stage (744×418 native texture).
    assert_eq!((got[0].board.w, got[0].board.h), (744, 418));
    assert_eq!(got[0].core, slot_store::Core::Mgba);
    assert_eq!(
        (got[0].lid.w, got[0].lid.h),
        (CART_W + 2 * TURN_PAD, CART_H + 2 * TURN_PAD)
    );
}

#[test]
fn the_newest_request_of_a_burst_is_the_last_built() {
    let builder = FaceBuilder::spawn();
    for stem in ["Advance Wars", "Drill Dozer", "Metroid Fusion"] {
        builder.request(cart(stem));
    }
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(faces) = builder.take() {
            let done = faces.stem == "Metroid Fusion";
            seen.push(faces.stem);
            if done {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(seen.last().map(String::as_str), Some("Metroid Fusion"));
    assert!(
        seen.len() <= 2,
        "the burst did not collapse to its newest: {seen:?} came back"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        builder.take().is_none(),
        "a build older than the newest came back after it"
    );
}

#[test]
fn every_picker_lid_keeps_the_carts_assigned_colour_to_match_its_opened_shell() {
    for platform in [
        Platform::Gba,
        Platform::Gb,
        Platform::Gbc,
        Platform::Fc,
        Platform::Sfc,
        Platform::Md,
    ] {
        let stem = "Color Test";
        let colored = Cart {
            platform,
            stem: stem.into(),
            rom: format!("Games/{}/colors.gba", platform.dir_name()).into(),
            label: None,
            code: String::new(),
            shell: Some(slot_store::ShellChoice {
                outline: slot_store::Outline::Auto,
                colour: [0xc2, 0x33, 0x2e],
                finish: slot_store::ShellFinish::Solid,
            }),
            title: stem.to_uppercase(),
            model: Default::default(),
            front: None,
        };
        let builder = FaceBuilder::spawn();
        builder.request(colored.clone());
        let got = collect(&builder, 1);
        assert_eq!(got.len(), 1, "{platform:?}: builder did not answer");
        let expected = slot_ui::padded(&slot_ui::cart_face(&colored), TURN_PAD);
        assert_eq!(
            got[0].lid.rgba, expected.rgba,
            "{platform:?}: opened lid did not keep the cart's assigned plastic colour"
        );
        if let Some(canonical) = slot_ui::original_shell_face(&colored) {
            assert_ne!(
                got[0].lid.rgba,
                slot_ui::padded(&canonical, TURN_PAD).rgba,
                "{platform:?}: fixture colour should differ from the canonical untinted lid"
            );
        }
    }
}

#[test]
fn every_photographic_picker_builds_with_the_selected_sync_mods_qfp_artwork() {
    let skin_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../mods/gbastation-battery-sync/sync-pcb-gba.png");
    let skin = std::fs::read(&skin_path).expect("bundled sync mod QFP artwork");
    for platform in [
        Platform::Gba,
        Platform::Gb,
        Platform::Gbc,
        Platform::Fc,
        Platform::Sfc,
    ] {
        let c = Cart {
            platform,
            ..cart("Color Test")
        };
        let baseline = match platform {
            Platform::Gba => slot_ui::gba_picker::stage_face(&c),
            Platform::Gb => slot_ui::gb_picker::stage_face(&c),
            Platform::Gbc => slot_ui::gbc_picker::stage_face(&c),
            Platform::Fc => slot_ui::fc_picker::stage_face(&c),
            Platform::Sfc => slot_ui::sfc_picker::stage_face(&c),
            _ => unreachable!(),
        };
        let expected = match platform {
            Platform::Gba => {
                slot_ui::gba_picker::stage_face_for_mod(&c, slot_store::Core::Mgba, Some(&skin))
            }
            Platform::Gb => slot_ui::gb_picker::stage_face_for_mod(&c, Some(&skin)),
            Platform::Gbc => slot_ui::gbc_picker::stage_face_for_mod(&c, Some(&skin)),
            Platform::Fc => slot_ui::fc_picker::stage_face_for_mod(&c, Some(&skin)),
            Platform::Sfc => slot_ui::sfc_picker::stage_face_for_mod(&c, Some(&skin)),
            _ => unreachable!(),
        };
        assert_ne!(
            baseline.rgba, expected.rgba,
            "{platform:?}: fixture asset should visibly replace the baked 云存档 QFP"
        );

        let builder = FaceBuilder::spawn();
        builder.request_for_sync(
            c,
            Some(slot_store::Core::Mgba),
            Some(skin_path.clone()),
            Some("mod:gbastation-battery-sync".into()),
        );
        let got = collect(&builder, 1);
        assert_eq!(got.len(), 1, "{platform:?}: builder did not answer");
        assert_eq!(
            got[0].sync_skin_revision.as_deref(),
            Some("mod:gbastation-battery-sync"),
            "{platform:?}: revision token was not carried through"
        );
        assert_eq!(
            got[0].board.rgba, expected.rgba,
            "{platform:?}: FaceBuilder ignored the selected sync mod artwork"
        );
    }
}

#[test]
fn photographic_pickers_fall_back_to_the_plugin_name_when_it_ships_no_qfp_artwork() {
    let label = "My Custom Sync";
    for platform in [
        Platform::Gba,
        Platform::Gb,
        Platform::Gbc,
        Platform::Fc,
        Platform::Sfc,
    ] {
        let c = Cart {
            platform,
            ..cart("Color Test")
        };
        let baseline = match platform {
            Platform::Gba => slot_ui::gba_picker::stage_face(&c),
            Platform::Gb => slot_ui::gb_picker::stage_face(&c),
            Platform::Gbc => slot_ui::gbc_picker::stage_face(&c),
            Platform::Fc => slot_ui::fc_picker::stage_face(&c),
            Platform::Sfc => slot_ui::sfc_picker::stage_face(&c),
            _ => unreachable!(),
        };
        let expected = match platform {
            Platform::Gba => slot_ui::gba_picker::stage_face_for_sync(
                &c,
                slot_store::Core::Mgba,
                None,
                Some(label),
            ),
            Platform::Gb => slot_ui::gb_picker::stage_face_for_sync(&c, None, Some(label)),
            Platform::Gbc => slot_ui::gbc_picker::stage_face_for_sync(&c, None, Some(label)),
            Platform::Fc => slot_ui::fc_picker::stage_face_for_sync(&c, None, Some(label)),
            Platform::Sfc => slot_ui::sfc_picker::stage_face_for_sync(&c, None, Some(label)),
            _ => unreachable!(),
        };
        assert_ne!(
            baseline.rgba, expected.rgba,
            "{platform:?}: a plugin without artwork must not leave the generic 云存档 face"
        );

        let builder = FaceBuilder::spawn();
        builder.request_for_sync_chip(
            c,
            Some(slot_store::Core::Mgba),
            None,
            None,
            Some(label.into()),
        );
        let got = collect(&builder, 1);
        assert_eq!(got.len(), 1, "{platform:?}: builder did not answer");
        assert_eq!(got[0].sync_skin_revision, None);
        assert_eq!(got[0].sync_fallback_label.as_deref(), Some(label));
        assert_eq!(
            got[0].board.rgba, expected.rgba,
            "{platform:?}: FaceBuilder did not stamp the plugin-name fallback"
        );
    }
}
