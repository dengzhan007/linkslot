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
    // GBA now opens to the baked upstream-PCB picker stage (2× logical 424×260 density).
    assert_eq!((got[0].board.w, got[0].board.h), (848, 520));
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
fn gbc_and_md_picker_lids_use_the_same_original_shell_family_as_their_opened_interiors() {
    for (platform, stem) in [(Platform::Gbc, "Crystal"), (Platform::Md, "Sonic")] {
        let colored = Cart {
            platform,
            stem: stem.into(),
            rom: format!("Games/{}/{stem}.rom", platform.dir_name()).into(),
            label: None,
            code: String::new(),
            shell: Some(slot_store::ShellChoice {
                outline: slot_store::Outline::Auto,
                colour: [0x24, 0x9c, 0x60],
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
        let original = slot_ui::original_shell_face(&colored).expect("original reference cart art");
        assert_eq!(
            got[0].lid.rgba,
            slot_ui::padded(&original, TURN_PAD).rgba,
            "{platform:?}: open lid picked up the shelf dye instead of its original interior plastic family"
        );
        assert_ne!(
            got[0].lid.rgba,
            slot_ui::padded(&slot_ui::cart_face(&colored), TURN_PAD).rgba,
            "{platform:?}: fixture should exercise a non-neutral shelf colour"
        );
    }
}
