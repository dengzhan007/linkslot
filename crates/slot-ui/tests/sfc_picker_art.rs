use slot_store::{Cart, Core, Platform};
use slot_ui::sfc_picker;
use slot_ui::{with_canvas, Canvas};

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Sfc,
        stem: stem.to_string(),
        rom: format!("Games/SFC/{stem}.sfc").into(),
        label: None,
        code: String::new(),
        shell: None,
        title: stem.to_uppercase(),
        model: Default::default(),
        front: None,
    }
}

#[test]
fn photographic_sfc_stage_and_companion_decode() {
    let stage = sfc_picker::stage_face(&cart("STARFALL"));
    assert_eq!((stage.w, stage.h), (912, 552));
    assert_eq!(stage.rgba[3], 0);
    let opaque = stage.rgba.chunks_exact(4).filter(|p| p[3] == 255).count();
    assert!(opaque > 280_000, "opened photographic SFC stage, got {opaque}");
    let sage = stage
        .rgba
        .chunks_exact(4)
        .filter(|p| p[3] == 255 && p[1] as i32 > p[0] as i32 + 15 && p[0] > 70)
        .count();
    assert!(sage > 20_000, "pale sage soldermask expected, got {sage}");
    let ext = sfc_picker::extension_face();
    assert_eq!((ext.w, ext.h), (340, 472));
    assert_eq!(ext.rgba[3], 0);
    let opaque = ext.rgba.chunks_exact(4).filter(|p| p[3] == 255).count();
    assert!(opaque > 40_000, "photographic sage companion expected");
    let alt = sfc_picker::extension_face_for_snes9x();
    assert_eq!((alt.w, alt.h), (340, 472));
    assert_ne!(ext.rgba, alt.rgba, "outgoing snes9x plate differs from supafaust plate");
}

#[test]
fn pcb_shows_static_link_save_wordmark_instead_of_game_title() {
    assert_eq!(slot_ui::pcb_mark::LINKSAVE_WORDMARK, "LinkSave");
    let a = sfc_picker::stage_face(&cart("STARFALL"));
    for stem in ["", "CHRONO_TRIGGER", "A VERY LONG GAME NAME THAT USED TO SHRINK IN THE CAPSULE"] {
        assert_eq!(
            a.rgba,
            sfc_picker::stage_face(&cart(stem)).rgba,
            "game name must not change the opened SFC PCB: {stem:?}"
        );
    }
    assert_eq!(a.rgba, sfc_picker::stage_face(&cart("STARFALL")).rgba);
    let ink = a
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] == 242 && p[1] == 234 && p[2] == 209 && p[3] == 255)
        .count();
    assert!(ink > 180, "expected solid warm photographic LinkSave wordmark ink, found {ink}");
    let mark = sfc_picker::link_save_face();
    assert_eq!((mark.w, mark.h), (148, 36));
    let inked = mark.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
    assert!(inked > 500, "LinkSave wordmark should be clearly rendered, only {inked} ink pixels");
    for p in mark.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
        assert_eq!(&p[..3], &[242, 234, 209], "LinkSave wordmark uses the warm SFC capsule ink only");
    }
}

#[test]
fn sfc_photographic_qfp_overlays_are_complete_and_distinct() {
    let snes9x = sfc_picker::core_chip_face(Core::Snes9x);
    let supafaust = sfc_picker::core_chip_face(Core::Snes);
    for face in [&snes9x, &supafaust] {
        assert_eq!((face.w, face.h), (291, 235));
        let silver = face
            .rgba
            .chunks_exact(4)
            .filter(|p| p[3] > 220 && p[0] > 120 && p[1] > 120 && p[2] > 110)
            .count();
        assert!(silver > 300, "complete photographed pins expected, got {silver}");
    }
    assert_ne!(snes9x.rgba, supafaust.rgba);
    let sync = sfc_picker::sync_chip_face("云存档");
    assert_eq!((sync.w, sync.h), (59, 41));
    let empty = sfc_picker::empty_bay_face("空位");
    assert_eq!((empty.w, empty.h), (64, 46));
}

#[test]
fn sfc_composition_centres_on_640_and_lifts_on_square_canvas() {
    assert_eq!(with_canvas(Canvas::WIDE, sfc_picker::offset), (0.0, 0.0));
    let (dx, dy) = with_canvas(Canvas::STANDARD, sfc_picker::offset);
    assert!(dx < 0.0 && dy == 0.0);
    let left = sfc_picker::STAGE_X + dx;
    let ext_right = sfc_picker::EXTENSION_X + dx + sfc_picker::EXTENSION_W;
    assert!(left >= 0.0 && ext_right <= 640.0);
    assert_eq!(with_canvas(Canvas::SQUARE, sfc_picker::offset), (0.0, 120.0));
}
