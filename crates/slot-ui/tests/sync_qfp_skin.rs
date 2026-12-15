use std::path::PathBuf;

use slot_store::{Cart, Core, Platform};
use slot_ui::{gb_picker, gba_picker, gbc_picker, fc_picker, md_picker, sfc_picker, CartFace};

fn cart(platform: Platform) -> Cart {
    Cart {
        platform,
        stem: "MATCHA".into(),
        rom: format!("Games/{}/matcha.gba", platform.dir_name()).into(),
        label: None,
        title: "MATCHA".into(),
        code: String::new(),
        shell: None,
        model: Default::default(),
        front: None,
    }
}

fn real_skin() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../mods/gbastation-battery-sync/sync-pcb-gba.png");
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn assert_region_changed_and_outside_untouched(
    name: &str,
    before: &CartFace,
    after: &CartFace,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) {
    assert_eq!((before.w, before.h), (after.w, after.h), "{name}: size changed");
    let pixel = |face: &CartFace, x: u32, y: u32| {
        let at = ((y * face.w + x) * 4) as usize;
        [
            face.rgba[at],
            face.rgba[at + 1],
            face.rgba[at + 2],
            face.rgba[at + 3],
        ]
    };
    let mut changed = 0usize;
    for yy in y..y + h {
        for xx in x..x + w {
            if pixel(before, xx, yy) != pixel(after, xx, yy) {
                changed += 1;
            }
        }
    }
    assert!(
        changed > (w * h / 8) as usize,
        "{name}: mod artwork only changed {changed} pixels inside its QFP body"
    );
    for yy in 0..after.h {
        for xx in 0..after.w {
            if (x..x + w).contains(&xx) && (y..y + h).contains(&yy) {
                continue;
            }
            assert_eq!(
                pixel(before, xx, yy),
                pixel(after, xx, yy),
                "{name}: pixel ({xx},{yy}) outside the QFP changed"
            );
        }
    }
}

fn dump(name: &str, face: &CartFace) {
    let Ok(dir) = std::env::var("QFP_SKIN_PREVIEW_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), face.w, face.h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&face.rgba)
        .unwrap();
}

#[test]
fn one_mod_qfp_cutout_updates_every_photographic_cloud_chip() {
    let skin = real_skin();
    let invalid = b"not a PNG";

    let gba_base = gba_picker::stage_face(&cart(Platform::Gba));
    let gba_mod =
        gba_picker::stage_face_for_mod(&cart(Platform::Gba), Core::Mgba, Some(&skin));
    let gba_bad =
        gba_picker::stage_face_for_mod(&cart(Platform::Gba), Core::Mgba, Some(invalid));
    assert_eq!(gba_bad.rgba, gba_base.rgba);
    assert_region_changed_and_outside_untouched(
        "GBA",
        &gba_base,
        &gba_mod,
        gba_picker::SYNC_PCB_GBA_X,
        gba_picker::SYNC_PCB_GBA_Y,
        gba_picker::SYNC_PCB_GBA_W,
        gba_picker::SYNC_PCB_GBA_H,
    );
    dump("gba-mod", &gba_mod);

    let gb_base = gb_picker::stage_face(&cart(Platform::Gb));
    let gb_mod = gb_picker::stage_face_for_mod(&cart(Platform::Gb), Some(&skin));
    assert_eq!(
        gb_picker::stage_face_for_mod(&cart(Platform::Gb), Some(invalid)).rgba,
        gb_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "GB",
        &gb_base,
        &gb_mod,
        gb_picker::SYNC_QFP_TEX_X,
        gb_picker::SYNC_QFP_TEX_Y,
        gb_picker::SYNC_QFP_TEX_W,
        gb_picker::SYNC_QFP_TEX_H,
    );
    dump("gb-mod", &gb_mod);

    let gbc_base = gbc_picker::stage_face(&cart(Platform::Gbc));
    let gbc_mod = gbc_picker::stage_face_for_mod(&cart(Platform::Gbc), Some(&skin));
    assert_eq!(
        gbc_picker::stage_face_for_mod(&cart(Platform::Gbc), Some(invalid)).rgba,
        gbc_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "GBC",
        &gbc_base,
        &gbc_mod,
        gbc_picker::SYNC_QFP_TEX_X,
        gbc_picker::SYNC_QFP_TEX_Y,
        gbc_picker::SYNC_QFP_TEX_W,
        gbc_picker::SYNC_QFP_TEX_H,
    );
    dump("gbc-mod", &gbc_mod);

    let fc_base = fc_picker::stage_face(&cart(Platform::Fc));
    let fc_mod = fc_picker::stage_face_for_mod(&cart(Platform::Fc), Some(&skin));
    assert_eq!(
        fc_picker::stage_face_for_mod(&cart(Platform::Fc), Some(invalid)).rgba,
        fc_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "FC",
        &fc_base,
        &fc_mod,
        fc_picker::CLOUD_QFP_TEX_X,
        fc_picker::CLOUD_QFP_TEX_Y,
        fc_picker::CLOUD_QFP_TEX_W,
        fc_picker::CLOUD_QFP_TEX_H,
    );
    dump("fc-mod", &fc_mod);

    let sfc_base = sfc_picker::stage_face(&cart(Platform::Sfc));
    let sfc_mod = sfc_picker::stage_face_for_mod(&cart(Platform::Sfc), Some(&skin));
    assert_eq!(
        sfc_picker::stage_face_for_mod(&cart(Platform::Sfc), Some(invalid)).rgba,
        sfc_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "SFC",
        &sfc_base,
        &sfc_mod,
        sfc_picker::SYNC_QFP_TEX_X,
        sfc_picker::SYNC_QFP_TEX_Y,
        sfc_picker::SYNC_QFP_TEX_W,
        sfc_picker::SYNC_QFP_TEX_H,
    );
    dump("sfc-mod", &sfc_mod);

    let md_base = md_picker::cloud_sync_face();
    let md_mod = md_picker::cloud_sync_face_with_skin(Some(&skin));
    assert_eq!(
        md_picker::cloud_sync_face_with_skin(Some(invalid)).rgba,
        md_base.rgba
    );
    assert_region_changed_and_outside_untouched("MD", &md_base, &md_mod, 26, 27, 118, 106);
    dump("md-cloud-mod", &md_mod);
}

#[test]
fn plugins_without_chip_artwork_show_their_name_on_every_photographic_qfp() {
    let label = "SaveDeck 电池存档桥";
    let invalid = b"not a PNG";
    let skin = real_skin();

    for name in [
        "GBAStation",
        "SaveDeck",
        "GBAStation 电池存档同步",
        "SaveDeck 电池存档桥",
        "AI 游戏资料补全",
        "My Custom Sync",
        "云同步助手",
    ] {
        let named = gba_picker::fallback_sync_qfp_face(name);
        assert_eq!((named.w, named.h), (118, 106));
        assert_eq!(named.rgba.len(), (118 * 106 * 4) as usize);
        dump(&format!("qfp-fallback-{name}"), &named);
    }
    assert_ne!(
        gba_picker::fallback_sync_qfp_face("GBAStation").rgba,
        gba_picker::fallback_sync_qfp_face("SaveDeck").rgba,
        "different plugin names must produce distinct QFP faces"
    );

    // GBA: no artwork -> plugin name; invalid artwork -> plugin name; valid artwork wins.
    let gba_base = gba_picker::stage_face(&cart(Platform::Gba));
    let gba_fallback =
        gba_picker::stage_face_for_sync(&cart(Platform::Gba), Core::Mgba, None, Some(label));
    let gba_broken = gba_picker::stage_face_for_sync(
        &cart(Platform::Gba),
        Core::Mgba,
        Some(invalid),
        Some(label),
    );
    assert_eq!(gba_broken.rgba, gba_fallback.rgba);
    assert_eq!(
        gba_picker::stage_face_for_sync(&cart(Platform::Gba), Core::Mgba, None, None).rgba,
        gba_base.rgba
    );
    let gba_art = gba_picker::stage_face_for_mod(&cart(Platform::Gba), Core::Mgba, Some(&skin));
    assert_eq!(
        gba_picker::stage_face_for_sync(&cart(Platform::Gba), Core::Mgba, Some(&skin), Some(label))
            .rgba,
        gba_art.rgba
    );
    assert_region_changed_and_outside_untouched(
        "GBA-fallback",
        &gba_base,
        &gba_fallback,
        gba_picker::SYNC_PCB_GBA_X,
        gba_picker::SYNC_PCB_GBA_Y,
        gba_picker::SYNC_PCB_GBA_W,
        gba_picker::SYNC_PCB_GBA_H,
    );
    dump("gba-fallback", &gba_fallback);

    // GB.
    let gb_base = gb_picker::stage_face(&cart(Platform::Gb));
    let gb_fallback = gb_picker::stage_face_for_sync(&cart(Platform::Gb), None, Some(label));
    assert_eq!(
        gb_picker::stage_face_for_sync(&cart(Platform::Gb), Some(invalid), Some(label)).rgba,
        gb_fallback.rgba
    );
    assert_eq!(
        gb_picker::stage_face_for_sync(&cart(Platform::Gb), Some(&skin), Some(label)).rgba,
        gb_picker::stage_face_for_mod(&cart(Platform::Gb), Some(&skin)).rgba
    );
    assert_eq!(
        gb_picker::stage_face_for_sync(&cart(Platform::Gb), None, None).rgba,
        gb_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "GB-fallback",
        &gb_base,
        &gb_fallback,
        gb_picker::SYNC_QFP_TEX_X,
        gb_picker::SYNC_QFP_TEX_Y,
        gb_picker::SYNC_QFP_TEX_W,
        gb_picker::SYNC_QFP_TEX_H,
    );
    dump("gb-fallback", &gb_fallback);

    // GBC.
    let gbc_base = gbc_picker::stage_face(&cart(Platform::Gbc));
    let gbc_fallback = gbc_picker::stage_face_for_sync(&cart(Platform::Gbc), None, Some(label));
    assert_eq!(
        gbc_picker::stage_face_for_sync(&cart(Platform::Gbc), Some(invalid), Some(label)).rgba,
        gbc_fallback.rgba
    );
    assert_eq!(
        gbc_picker::stage_face_for_sync(&cart(Platform::Gbc), Some(&skin), Some(label)).rgba,
        gbc_picker::stage_face_for_mod(&cart(Platform::Gbc), Some(&skin)).rgba
    );
    assert_eq!(
        gbc_picker::stage_face_for_sync(&cart(Platform::Gbc), None, None).rgba,
        gbc_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "GBC-fallback",
        &gbc_base,
        &gbc_fallback,
        gbc_picker::SYNC_QFP_TEX_X,
        gbc_picker::SYNC_QFP_TEX_Y,
        gbc_picker::SYNC_QFP_TEX_W,
        gbc_picker::SYNC_QFP_TEX_H,
    );
    dump("gbc-fallback", &gbc_fallback);

    // FC.
    let fc_base = fc_picker::stage_face(&cart(Platform::Fc));
    let fc_fallback = fc_picker::stage_face_for_sync(&cart(Platform::Fc), None, Some(label));
    assert_eq!(
        fc_picker::stage_face_for_sync(&cart(Platform::Fc), Some(invalid), Some(label)).rgba,
        fc_fallback.rgba
    );
    assert_eq!(
        fc_picker::stage_face_for_sync(&cart(Platform::Fc), Some(&skin), Some(label)).rgba,
        fc_picker::stage_face_for_mod(&cart(Platform::Fc), Some(&skin)).rgba
    );
    assert_eq!(
        fc_picker::stage_face_for_sync(&cart(Platform::Fc), None, None).rgba,
        fc_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "FC-fallback",
        &fc_base,
        &fc_fallback,
        fc_picker::CLOUD_QFP_TEX_X,
        fc_picker::CLOUD_QFP_TEX_Y,
        fc_picker::CLOUD_QFP_TEX_W,
        fc_picker::CLOUD_QFP_TEX_H,
    );
    dump("fc-fallback", &fc_fallback);

    // SFC.
    let sfc_base = sfc_picker::stage_face(&cart(Platform::Sfc));
    let sfc_fallback = sfc_picker::stage_face_for_sync(&cart(Platform::Sfc), None, Some(label));
    assert_eq!(
        sfc_picker::stage_face_for_sync(&cart(Platform::Sfc), Some(invalid), Some(label)).rgba,
        sfc_fallback.rgba
    );
    assert_eq!(
        sfc_picker::stage_face_for_sync(&cart(Platform::Sfc), Some(&skin), Some(label)).rgba,
        sfc_picker::stage_face_for_mod(&cart(Platform::Sfc), Some(&skin)).rgba
    );
    assert_eq!(
        sfc_picker::stage_face_for_sync(&cart(Platform::Sfc), None, None).rgba,
        sfc_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "SFC-fallback",
        &sfc_base,
        &sfc_fallback,
        sfc_picker::SYNC_QFP_TEX_X,
        sfc_picker::SYNC_QFP_TEX_Y,
        sfc_picker::SYNC_QFP_TEX_W,
        sfc_picker::SYNC_QFP_TEX_H,
    );
    dump("sfc-fallback", &sfc_fallback);

    // MD.
    let md_base = md_picker::cloud_sync_face();
    let md_fallback = md_picker::cloud_sync_face_with_fallback(None, Some(label));
    assert_eq!(
        md_picker::cloud_sync_face_with_fallback(Some(invalid), Some(label)).rgba,
        md_fallback.rgba
    );
    assert_eq!(
        md_picker::cloud_sync_face_with_fallback(Some(&skin), Some(label)).rgba,
        md_picker::cloud_sync_face_with_skin(Some(&skin)).rgba
    );
    assert_eq!(
        md_picker::cloud_sync_face_with_fallback(None, None).rgba,
        md_base.rgba
    );
    assert_region_changed_and_outside_untouched(
        "MD-fallback",
        &md_base,
        &md_fallback,
        26,
        27,
        118,
        106,
    );
    dump("md-cloud-fallback", &md_fallback);
}
