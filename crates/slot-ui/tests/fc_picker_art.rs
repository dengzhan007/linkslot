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
fn focus_frame_is_the_shared_gbc_white_brackets_with_transparent_centre() {
    let face = fc_picker::highlight_face();
    assert_eq!((face.w, face.h), (fc_picker::FOCUS_TEX_W, fc_picker::FOCUS_TEX_H));
    assert_eq!((face.w, face.h), (504, 232), "wide DIP brackets are rasterised at 3× density");
    // Centre of the DIP lies inside the bracket frame and stays completely transparent.
    let centre = (((face.h / 2) * face.w + face.w / 2) * 4) as usize;
    assert_eq!(face.rgba[centre + 3], 0);
    // Top-centre is the deliberate gap between the two upper corner brackets.
    let gap = (((face.h / 2) * face.w + face.w / 2) * 4) as usize;
    assert_eq!(face.rgba[gap + 3], 0);
    let mut white = 0;
    let mut shadow = 0;
    for p in face.rgba.chunks_exact(4).filter(|p| p[3] > 0) {
        let spread = p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap();
        assert!(spread <= 3, "GBC chrome is neutral white/black only, got {p:?}");
        if p[3] > 200 && p[0] > 220 {
            white += 1;
        } else if p[0] < 40 && p[3] < 170 {
            shadow += 1;
        }
    }
    assert!(white > 800, "solid white bracket ink must be present, got {white} pixels");
    assert!(shadow > 200, "soft shadow under the brackets must be present, got {shadow} pixels");
    // Four L-shaped corners leave the middle of every edge transparent (not an old closed box).
    for (x, y) in [(face.w / 2, 4), (face.w / 2, face.h - 5)] {
        let at = ((y * face.w + x) * 4) as usize;
        assert_eq!(face.rgba[at + 3], 0, "corner brackets must leave the centre of each edge open");
    }
}
