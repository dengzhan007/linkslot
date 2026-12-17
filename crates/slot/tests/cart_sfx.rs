//! The shared cartridge-switch tick, heard through the session's audio ring.

mod common;

use common::tmp_root_with_carts;

/// Boot a session on the in-memory sink, drain the primed silence so the next
/// `Ring::mix` lands at the head, then return the samples it mixed.
fn mixed_after(
    root: &std::path::Path,
    play: impl FnOnce(&mut slot::session::Session),
) -> Vec<i16> {
    common::clocked(root);
    let mut s = common::boot_session(root.to_path_buf());
    let ring = s.audio_ring();
    let frames = ring.capacity_frames();
    ring.fill(&mut vec![0i16; frames * 2]);
    ring.clear_priming();
    play(&mut s);
    let mut out = vec![0i16; 48_000 / 4 * 2]; // the longest cart sound is 102 ms
    ring.fill(&mut out);
    out
}

fn peak(samples: &[i16]) -> i32 {
    samples.iter().map(|s| (*s as i32).abs()).max().unwrap_or(0)
}

#[test]
fn the_configured_cart_sound_is_mixed_and_off_is_silent() {
    let d = tmp_root_with_carts(&["Alpha", "Beta"]);
    let root = d.path();

    // Default: 轻咔 (A, 50 ms) at the default 75 % switch-SFX volume.
    let tick = mixed_after(root, |s| s.play_cart_switch_sfx(None));
    let tick_peak = peak(&tick);
    // The ring applies the device output volume too, so only require a clear
    // non-silent signal here (the exact PCM is pinned in the synth tests).
    assert!(tick_peak > 1_500, "light tick was silent: peak {tick_peak}");

    // Handheld choice: 轻扫 (B, 102 ms) — a different, longer, audible sound.
    let mut cfg = slot::audio::switch_sfx::read_config(root);
    cfg.cart_sfx = "cart_slide".to_string();
    slot::audio::switch_sfx::write_config(root, &cfg).unwrap();
    let slide = mixed_after(root, |s| s.play_cart_switch_sfx(None));
    let slide_peak = peak(&slide);
    assert!(slide_peak > 1_500, "slide was silent: peak {slide_peak}");
    assert_ne!(tick, slide, "the setting did not switch the sound");

    // 复古轻点 (C, 70 ms) is a preview on the handheld row even when the saved
    // choice is off.
    cfg.cart_sfx = "off".to_string();
    slot::audio::switch_sfx::write_config(root, &cfg).unwrap();
    let off = mixed_after(root, |s| s.play_cart_switch_sfx(None));
    assert_eq!(peak(&off), 0, "关闭 still played a cart sound");
    let blip = mixed_after(root, |s| {
        s.play_cart_switch_sfx(Some("builtin:cart_blip"))
    });
    assert!(peak(&blip) > 800, "preview blip was silent");
    assert_ne!(blip, slide);
}

#[test]
fn the_platform_master_switch_does_not_mute_the_cart_tick() {
    let d = tmp_root_with_carts(&["Alpha", "Beta"]);
    let root = d.path();
    let mut cfg = slot::audio::switch_sfx::read_config(root);
    cfg.enabled = false; // 平台切换音效 = 关闭
    cfg.cart_sfx = "cart_blip".to_string();
    slot::audio::switch_sfx::write_config(root, &cfg).unwrap();

    let cart = mixed_after(root, |s| s.play_cart_switch_sfx(None));
    assert!(peak(&cart) > 800, "cart sound followed the platform master switch");
    let platform = mixed_after(root, |s| s.play_switch_sfx("gba"));
    assert_eq!(peak(&platform), 0, "platform switch SFX should be off");
}
