//! The full-face worker's success path: installs a valid face once, reports
//! Ready through `BootReveal` exactly once, and keeps `take_done` compatible.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use slot::font_load::{BootReveal, FullFace, FullFaceUpdate};
use slot::frontend::{RevealTarget, TitleReveal, TITLE_FADE};

fn embedded_face() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../slot-ui/assets/SlotSimplifiedChinese-ui.ttf");
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

#[test]
fn a_valid_full_face_reports_ready_once_and_consumes_take_done_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir
        .path()
        .join("System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, embedded_face()).unwrap();

    let face = FullFace::spawn(dir.path(), Vec::new());
    let mut reveal = BootReveal::new(Duration::from_secs(4));
    let mut title = TitleReveal::default();
    assert!(title.begin_wait(), "boot enters Waiting first");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ready = 0;
    while Instant::now() < deadline {
        match reveal.poll(Some(&face), Instant::now()) {
            FullFaceUpdate::Ready => {
                ready += 1;
                break;
            }
            FullFaceUpdate::Fallback => panic!("valid face must not fall back"),
            FullFaceUpdate::None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    assert_eq!(ready, 1, "worker did not install the valid face");
    let t0 = Instant::now();
    assert!(title.begin_full(t0), "Ready starts the Waiting -> Full fade");
    assert!(!title.begin_full(t0), "a repeated Ready must not restart the fade");
    assert_eq!(title.alpha_at(t0), 0.0);
    assert_eq!(title.skeleton_at(t0), 1.0);
    assert_eq!(title.settle(t0 + TITLE_FADE), Some(RevealTarget::Full));
    assert_eq!(title, TitleReveal::Complete);
    assert!(face.ready());
    assert!(!face.failed());
    assert!(slot_ui::full_face_loaded());
    assert!(!face.take_done(), "take_done must only report the result once");
    for _ in 0..5 {
        assert_eq!(reveal.poll(Some(&face), Instant::now()), FullFaceUpdate::None);
    }
}
