use slot_store::{Cart, Platform};
use slot_ui::gb_picker::{self, MARK_INK};

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Gb,
        stem: stem.to_string(),
        rom: format!("Games/GB/{stem}.gb").into(),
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
fn baked_gb_stage_is_the_approved_warm_smoke_opened_cartridge_with_clean_pcb() {
    let face = gb_picker::stage_face(&cart("MATCHA"));
    assert_eq!((face.w, face.h), (1388, 1500));
    assert_eq!(face.rgba.len(), (1388 * 1500 * 4) as usize);
    // Outer margin is transparent casing silhouette / contact shadow, not a rectangular dark card.
    assert_eq!(px(&face, 0, 0)[3], 0);
    // Thick translucent warm-smoke outer casing wall: opaque and warm (R >= B).
    let rim = px(&face, 80, 40);
    assert_eq!(rim[3], 255);
    assert!(
        (70..=190).contains(&rim[0]) && rim[0] >= rim[2],
        "expected warm smoky outer casing, got {rim:?}"
    );
    // Inner PCB area is old weathered emerald, slightly hazed by the smoke plastic.
    let green = px(&face, 350, 830);
    assert_eq!(green[3], 255);
    assert!(
        green[1] > green[0] && green[1] > green[2],
        "expected emerald PCB, got {green:?}"
    );
    // Dynamic GBA-style core and cloud chips are intentionally absent from the baked stage.
    let active_seat = px(&face, 462, 932);
    assert!(
        active_seat[1] > active_seat[2],
        "active-core seat must be bare green for the runtime GBA-style chip, got {active_seat:?}"
    );
    let sync_seat = px(&face, 474, 480);
    assert!(
        sync_seat[1] > sync_seat[2],
        "cloud-sync seat must be bare green for the runtime chip, got {sync_seat:?}"
    );
}

#[test]
fn the_real_game_title_is_engraved_at_runtime_only_in_the_rom_nameplate() {
    let blank = gb_picker::stage_face(&cart(""));
    let a = gb_picker::stage_face(&cart("MATCHA"));
    let b = gb_picker::stage_face(&cart("OOLONG"));
    assert_ne!(
        blank.rgba, a.rgba,
        "the real title must be engraved at runtime"
    );
    assert_ne!(
        a.rgba, b.rgba,
        "different stems must produce different engravings"
    );
    assert_eq!(
        a.rgba,
        gb_picker::stage_face(&cart("MATCHA")).rgba,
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
                (856..1032).contains(&x) && (865..993).contains(&y),
                "title pixel escaped the lower-right GB ROM nameplate at ({x},{y})"
            );
            changed += 1;
            if a.rgba[i..i + 3] == MARK_INK {
                solid_mark += 1;
            }
        }
    }
    assert!(
        changed > 250,
        "MATCHA should be visibly engraved, only {changed} pixels changed"
    );
    assert!(
        solid_mark > 100,
        "engraving should use neutral MARK_INK #BDBDBD"
    );
}

#[test]
fn the_shared_gba_runtime_faces_and_geometry_keep_the_gba_selection_style() {
    // Exact same hardware face functions and selection constants as GBA v4.
    let m = gb_picker::core_chip_face(slot_store::Core::Mgba);
    let gp = gb_picker::core_chip_face(slot_store::Core::Gpsp);
    assert_eq!((m.w, m.h), (59, 41));
    assert_eq!(
        m.rgba,
        slot_ui::gba_picker::core_chip_face(slot_store::Core::Mgba).rgba
    );
    assert_eq!(
        gp.rgba,
        slot_ui::gba_picker::core_chip_face(slot_store::Core::Gpsp).rgba
    );
    let sync = gb_picker::sync_chip_face("云存档");
    assert_eq!(
        sync.rgba,
        slot_ui::gba_picker::sync_chip_face("云存档").rgba
    );
    // The companion is the exact GBA v4 extension, not a GB-specific sidecar.
    let ext = gb_picker::extension_face();
    assert_eq!(ext.rgba, slot_ui::gba_picker::extension_face().rgba);
    // Same baked board and size, but the GB composition tucks it closer to the portrait card.
    assert_eq!(
        slot_ui::gba_picker::EXTENSION_X,
        540.0,
        "GBA's own layout is unchanged"
    );
    assert_eq!(gb_picker::EXTENSION_W, slot_ui::gba_picker::EXTENSION_W);
    let gap = gb_picker::EXTENSION_X - (gb_picker::STAGE_X + gb_picker::STAGE_W);
    assert_eq!(
        gap, 24.0,
        "GB card and expansion should read as one compact pair"
    );
    assert_eq!(
        gb_picker::EXPANSION_CENTER_X,
        gb_picker::EXTENSION_X + gb_picker::EXTENSION_W / 2.0
    );
    let centre = (gb_picker::STAGE_X + gb_picker::EXTENSION_X + gb_picker::EXTENSION_W) / 2.0;
    assert!(
        (centre - 425.0).abs() <= 2.0,
        "tightened GB pair should stay centred: {centre}"
    );
    // Active chip is a uniformly scaled GBA chip, and selection chrome uses the same scale.
    let k = gb_picker::CORE_CHROME_SCALE;
    assert!((k - gb_picker::CORE_W / 59.0).abs() < 1e-6);
    assert!(
        k > 0.7 && k < 0.9,
        "portrait card active chip stays near mock proportions: {k}"
    );
}

#[test]
fn gb_opened_front_lid_is_smaller_while_gbc_keeps_its_original_lid() {
    let shelf = slot_ui::Placed {
        x: 180.0,
        y: 139.0,
        w: 240.0,
        h: 276.0,
    };
    let (gb, _) = slot_ui::lid_from_for(Platform::Gb, shelf, 1.0);
    let (gbc, _) = slot_ui::lid_from_for(Platform::Gbc, shelf, 1.0);
    assert!(
        gb.w < gbc.w && gb.h < gbc.h,
        "GB lid should be visibly smaller than before"
    );
    assert!((gb.w - 88.0).abs() < 0.01 && (gb.h - 101.2).abs() < 0.01);
    assert_eq!((gbc.w, gbc.h), (104.0, 120.0), "GBC artwork is untouched");
    assert!(
        ((gb.w / gb.h) - (240.0 / 276.0)).abs() < 0.01,
        "GB lid keeps its portrait aspect"
    );
    // The smaller lid clears the PCB top and the companion board top.
    assert!(gb.y + gb.h < gb_picker::STAGE_Y);
    assert!(gb.y + gb.h < gb_picker::EXTENSION_Y);
    assert!(gb.x + gb.w < gb_picker::EXTENSION_X);
}

#[test]
fn longer_titles_fit_the_same_nameplate_without_overflowing() {
    let blank = gb_picker::stage_face(&cart(""));
    let long = gb_picker::stage_face(&cart("Pokemon Crystal"));
    let mut changed = 0usize;
    for i in (0..blank.rgba.len()).step_by(4) {
        if blank.rgba[i..i + 4] != long.rgba[i..i + 4] {
            let p = i / 4;
            let x = p as u32 % long.w;
            let y = p as u32 / long.w;
            assert!(
                (856..1032).contains(&x) && (865..987).contains(&y),
                "multi-line title escaped the fitted nameplate block at ({x},{y})"
            );
            changed += 1;
        }
    }
    assert!(
        changed > 250,
        "long title should remain visibly engraved, only {changed} pixels"
    );
}
