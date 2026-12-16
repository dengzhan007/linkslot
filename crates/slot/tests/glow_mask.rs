//! Reflective-overlay naming for the screen glow ported from LUCKLUCK-SLOT.
use slot::app::mask_name_reflects;

#[test]
fn only_png_stems_with_a_trailing_x_ask_for_screen_glow() {
    for reflective in [
        "FC-01x.png",
        "FC-02x.PNG",
        "GB-00x.png",
        "GB-DMGx.png",
        "gbaspx.png",
        "ALL_4-3_00x.png",
        "GBC-00x.png",
        "SFC-01x.png",
        "MD-01x.png",
        "ARCAde-07X.pNg",
    ] {
        assert!(
            mask_name_reflects(reflective),
            "{reflective} should be reflective"
        );
    }
    for plain in [
        "FC01.png",
        "FC-01.png",
        "GB01.PNG",
        "GBC-00.png",
        "SFC-01.png",
        "MD-01.png",
        "xray.png",
        "x.png.bak",
        "reflective-x.txt",
        "",
    ] {
        assert!(
            !mask_name_reflects(plain),
            "{plain:?} must not ask for glow"
        );
    }
}
