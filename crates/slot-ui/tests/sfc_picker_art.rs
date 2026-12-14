use slot_store::{Cart, Core, Platform};
use slot_ui::sfc_picker::{self, CHIP_INK, MARK_INK, SOCKET_INK};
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
fn sfc_stage_and_companion_are_high_density_rgba_assets() {
    let stage = sfc_picker::stage_face(&cart("STARFALL"));
    assert_eq!((stage.w, stage.h), (912, 552));
    assert_eq!(stage.rgba.len(), (912 * 552 * 4) as usize);
    // Outside the opened shell is transparent.
    assert_eq!(stage.rgba[3], 0);
    // Original warm-grey SFC shell interior moulding is still visible around the PCB.
    let grey = ((250 * 912 + 60) * 4) as usize;
    assert!(
        stage.rgba[grey + 3] > 120,
        "opened shell moulding must be present"
    );
    let (r, g, b) = (stage.rgba[grey], stage.rgba[grey + 1], stage.rgba[grey + 2]);
    assert!(
        r > 70 && r.abs_diff(g) < 18 && r.abs_diff(b) < 18,
        "moulded interior should be warm neutral grey, got {:?}",
        &stage.rgba[grey..grey + 3]
    );
    // New weathered-emerald SFC PCB behind the runtime modules is opaque green.
    let board = ((276 * 912 + 452) * 4) as usize;
    assert_eq!(stage.rgba[board + 3], 255);
    assert!(
        stage.rgba[board + 1] > stage.rgba[board] && stage.rgba[board + 1] > stage.rgba[board + 2],
        "SFC PCB should be weathered emerald"
    );
    // Big mask ROM package is dark navy, not green.
    let rom = ((180 * 912 + 310) * 4) as usize;
    assert!(stage.rgba[rom + 2] > stage.rgba[rom], "ROM package is navy");

    let ext = sfc_picker::extension_face();
    assert_eq!((ext.w, ext.h), (340, 472));
    assert_eq!(ext.rgba.len(), (340 * 472 * 4) as usize);
    assert_eq!(
        ext.rgba[3], 0,
        "outside graphite companion frame is transparent"
    );
    let centre = ((236 * 340 + 170) * 4) as usize;
    assert_eq!(ext.rgba[centre + 3], 255);
    assert!(
        ext.rgba[centre + 1] > ext.rgba[centre],
        "companion PCB is emerald"
    );
}

#[test]
fn actual_sfc_title_is_engraved_in_neutral_mark_ink_on_the_rom() {
    let a = sfc_picker::stage_face(&cart("STARFALL"));
    let b = sfc_picker::stage_face(&cart("CHRONO_TRIGGER"));
    assert_ne!(
        a.rgba, b.rgba,
        "different SFC stems produce different ROM engravings"
    );
    assert_eq!(
        a.rgba,
        sfc_picker::stage_face(&cart("STARFALL")).rgba,
        "deterministic"
    );
    let engraved = a
        .rgba
        .chunks_exact(4)
        .filter(|p| {
            p[0] == MARK_INK[0] && p[1] == MARK_INK[1] && p[2] == MARK_INK[2] && p[3] == 255
        })
        .count();
    assert!(
        engraved > 20,
        "expected solid neutral #BDBDBD title pixels, found {engraved}"
    );
    let blank = sfc_picker::rom_title_face("");
    assert!(blank.rgba.iter().all(|v| *v == 0));
}

#[test]
fn sfc_core_modules_reuse_neutral_upstream_chip_family() {
    let snes9x = sfc_picker::core_chip_face(Core::Snes9x);
    let supafaust = sfc_picker::core_chip_face(Core::Snes);
    for face in [&snes9x, &supafaust] {
        assert_eq!((face.w, face.h), (59, 41));
        // Lowercase glyphs are thinner than the GBA test labels, so anti-aliased stems may
        // not reach a full opaque #F2F2F2 texel; they still must be neutral bright grey-white.
        let neutral = face
            .rgba
            .chunks_exact(4)
            .filter(|p| {
                p[0] >= 180
                    && p[0].abs_diff(p[1]) <= 4
                    && p[1].abs_diff(p[2]) <= 4
                    && p[0] <= CHIP_INK[0] + 1
            })
            .count();
        assert!(
            neutral > 0,
            "SFC chips must be inked with neutral CHIP_INK #F2F2F2 over navy"
        );
    }
    assert_ne!(snes9x.rgba, supafaust.rgba);
    let sync = sfc_picker::sync_chip_face("云存档");
    assert_eq!((sync.w, sync.h), (59, 41));
    let empty = sfc_picker::empty_bay_face("空位");
    assert_eq!((empty.w, empty.h), (64, 46));
    let warm = empty
        .rgba
        .chunks_exact(4)
        .filter(|p| {
            p[0].abs_diff(SOCKET_INK[0]) <= 1
                && p[1].abs_diff(SOCKET_INK[1]) <= 1
                && p[2].abs_diff(SOCKET_INK[2]) <= 1
        })
        .count();
    assert!(
        warm > 20,
        "SFC reserved bay uses upstream warm-white SOCKET_INK"
    );
}

#[test]
fn sfc_composition_centres_on_640_and_lifts_on_square_canvas() {
    assert_eq!(with_canvas(Canvas::WIDE, sfc_picker::offset), (0.0, 0.0));
    let (dx, dy) = with_canvas(Canvas::STANDARD, sfc_picker::offset);
    assert!(dx < 0.0 && dy == 0.0);
    let left = sfc_picker::STAGE_X + dx;
    let ext_right = sfc_picker::EXTENSION_X + dx + sfc_picker::EXTENSION_W;
    assert!(
        left >= 0.0 && ext_right <= 640.0,
        "SFC composition must fit 640: {left}..{ext_right}"
    );
    assert_eq!(
        with_canvas(Canvas::SQUARE, sfc_picker::offset),
        (0.0, 120.0)
    );
}
