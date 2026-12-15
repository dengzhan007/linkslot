use slot_store::{Cart, Core, Platform};
use slot_ui::fc_picker;

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Fc,
        stem: stem.to_string(),
        rom: format!("Games/FC/{stem}.nes").into(),
        label: None,
        code: String::new(),
        shell: None,
        title: stem.to_uppercase(),
        model: Default::default(),
        front: None,
    }
}

#[test]
fn cold_assets_are_high_density_rgba_and_keep_gold_shell_and_emerald_pcb() {
    let stage = fc_picker::stage_face(&cart("MATCHA"));
    assert_eq!((stage.w, stage.h), (1440, 960));
    assert_eq!(stage.rgba.len(), (1440 * 960 * 4) as usize);
    // outside the original rounded cartridge shell is transparent
    assert_eq!(stage.rgba[3], 0);
    // photographed original FC PCB: bright emerald solder mask at texture (500,450)
    let pcb = ((450 * stage.w + 500) * 4) as usize;
    assert_eq!(stage.rgba[pcb + 3], 255);
    assert!(stage.rgba[pcb + 1] > stage.rgba[pcb] && stage.rgba[pcb + 1] > stage.rgba[pcb + 2], "PCB must keep the photographic emerald solder mask");
    // texture (600,560): the real photographed original large DIP is neutral charcoal epoxy (not the old drawn navy package)
    let dip = ((560 * stage.w + 600) * 4) as usize;
    assert_eq!(stage.rgba[dip + 3], 255);
    assert!(stage.rgba[dip] < 90 && stage.rgba[dip + 1] < 90 && stage.rgba[dip + 2] < 95, "large original DIP must remain dark photographed epoxy");
    // texture (800,850): golden/amber lower cartridge shell lip
    let shell = ((850 * stage.w + 800) * 4) as usize;
    assert_eq!(stage.rgba[shell + 3], 255);
    assert!(stage.rgba[shell] > stage.rgba[shell + 1] && stage.rgba[shell + 1] > stage.rgba[shell + 2]);

    let ext = fc_picker::extension_face();
    assert_eq!((ext.w, ext.h), (420, 664));
    assert_eq!(ext.rgba.len(), (420 * 664 * 4) as usize);
    assert_eq!(ext.rgba[3], 0);
    let center = ((300 * ext.w + 200) * 4) as usize;
    assert_eq!(ext.rgba[center + 3], 255);
    assert!(ext.rgba[center + 1] > ext.rgba[center], "companion board is weathered emerald");
}

#[test]
fn rom_title_is_dynamic_and_stage_is_deterministic() {
    let a = fc_picker::stage_face(&cart("MATCHA"));
    let b = fc_picker::stage_face(&cart("CONTRA"));
    assert_ne!(a.rgba, b.rgba, "different FC stems must change the engraved ROM title");
    assert_eq!(a.rgba, fc_picker::stage_face(&cart("MATCHA")).rgba);
    let blank = fc_picker::rom_title_face("");
    assert!(blank.rgba.iter().all(|v| *v == 0));
    let mark = fc_picker::rom_title_face("MATCHA");
    assert_eq!((mark.w, mark.h), (fc_picker::ROM_TITLE_TEX_W, fc_picker::ROM_TITLE_TEX_H));
    assert!(mark.rgba.chunks_exact(4).any(|p| p[3] > 0));
    for p in mark.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
        assert_eq!(&p[..3], &fc_picker::MARK_INK, "ROM engraving uses neutral upstream MARK_INK only");
    }
}

#[test]
fn active_core_and_cloud_sync_labels_are_neutral_and_case_preserving() {
    for core in [Core::Nes, Core::Nestopia] {
        let face = fc_picker::core_label_face(core);
        assert_eq!((face.w, face.h), (fc_picker::CORE_LABEL_TEX_W, fc_picker::CORE_LABEL_TEX_H));
        assert!(face.rgba.chunks_exact(4).any(|p| p[3] > 0), "label must render");
        for p in face.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
            assert_eq!(&p[..3], &fc_picker::CHIP_INK, "active DIP label must be neutral #F2F2F2");
        }
    }
    let a = fc_picker::core_label_face(Core::Nes);
    let b = fc_picker::core_label_face(Core::Nestopia);
    assert_ne!(a.rgba, b.rgba);
    for label in ["云存档", "4G", "WiFi"] {
        let face = fc_picker::sync_label_face(label);
        assert_eq!((face.w, face.h), (fc_picker::SYNC_LABEL_TEX_W, fc_picker::SYNC_LABEL_TEX_H));
        assert!(face.rgba.chunks_exact(4).any(|p| p[3] > 0), "{label} must render");
        for p in face.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
            assert_eq!(&p[..3], &fc_picker::CHIP_INK, "cloud-sync label must stay neutral");
        }
    }
}

#[test]
fn focus_rim_is_thin_transparent_ice_mint_with_no_dark_fill_over_the_dip() {
    let face = fc_picker::highlight_face();
    assert_eq!((face.w, face.h), (fc_picker::FOCUS_TEX_W, fc_picker::FOCUS_TEX_H));
    // centre of the face lies inside the DIP body and must stay transparent
    let centre = (((face.h / 2) * face.w + face.w / 2) * 4) as usize;
    assert_eq!(face.rgba[centre + 3], 0);
    // there are both soft teal and bright ice-mint rim pixels, and no dark ink fill
    let mut teal = 0;
    let mut ice = 0;
    for p in face.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
        assert!(p[1] > 180, "rim must be light mint, not dark");
        if p[0] == 210 {
            ice += 1;
        } else {
            teal += 1;
        }
    }
    assert!(teal > 100 && ice > 100, "both thin rim bands must be present");
}
