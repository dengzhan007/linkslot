//! Boot-loop state coverage for the missing-full-face path: Waiting shows the
//! skeleton, a failed worker fades to Fallback (never stays hidden), repeated
//! frames do not re-trigger, and a late Ready upgrades back to Complete.

use std::time::{Duration, Instant};

use slot::font_load::{BootReveal, FullFace, FullFaceUpdate};
use slot::frontend::{RevealTarget, TitleReveal, TITLE_FADE};

#[test]
fn waiting_then_failed_falls_back_and_never_restarts_the_fade() {
    let dir = tempfile::tempdir().expect("tempdir");
    let face = FullFace::spawn(dir.path(), Vec::new());
    let mut boot = BootReveal::new(Duration::from_secs(4));
    let mut title = TitleReveal::default();
    assert!(title.begin_wait());
    let t0 = Instant::now();
    assert_eq!(title.alpha_at(t0), 0.0);
    assert_eq!(title.skeleton_at(t0), 1.0);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut fallback = 0;
    while Instant::now() < deadline {
        match boot.poll(Some(&face), Instant::now()) {
            FullFaceUpdate::Fallback => {
                fallback += 1;
                break;
            }
            FullFaceUpdate::Ready => panic!("a missing file cannot be Ready"),
            FullFaceUpdate::None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    assert_eq!(fallback, 1, "missing file must trigger the timeout/failure fallback");
    assert!(face.failed());
    assert!(
        !boot.full_font_ready(),
        "a missing file must never mark the full-font Ready / early exit condition"
    );
    let boost_until = Some(Instant::now() + slot::boot_boost::BOOT_BOOST_CAP);
    assert_eq!(
        slot::boot_boost::boot_boost_state(
            boost_until,
            boost_until.unwrap(),
            boot.full_font_ready(),
            200,
        ),
        slot::boot_boost::BootBoostState::ExitedCap,
        "failure/timeout keeps the 3 s cap as the only boost exit"
    );

    let fade_start = Instant::now();
    assert!(title.begin_fallback(fade_start));
    assert!(!title.begin_fallback(fade_start), "fallback fade starts only once");
    let mid = fade_start + Duration::from_millis(100);
    assert!((title.alpha_at(mid) - 0.875).abs() < 1e-6);
    assert!((title.skeleton_at(mid) - 0.015625).abs() < 1e-6);
    assert!((title.title_rise_at(mid) - 0.375).abs() < 1e-6);
    assert_eq!(title.title_glint_at(mid), None, "embedded fallback has no gold landing");
    assert_eq!(title.settle(fade_start + TITLE_FADE), Some(RevealTarget::Fallback));
    assert_eq!(title, TitleReveal::Fallback);
    assert_eq!(title.alpha_at(fade_start + TITLE_FADE), 1.0);
    assert_eq!(title.skeleton_at(fade_start + TITLE_FADE), 0.0);

    for _ in 0..5 {
        assert_eq!(boot.poll(Some(&face), Instant::now()), FullFaceUpdate::None);
        assert!(!title.begin_fallback(fade_start + TITLE_FADE));
    }
}
