use std::process::Command;

#[test]
fn info_advertises_protocol_and_baked_frame_without_touching_display() {
    let out = Command::new(env!("CARGO_BIN_EXE_slot-quickboot"))
        .arg("--info")
        .output()
        .expect("run --info");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("protocol=1"), "{text}");
    assert!(text.contains("frame=640x480"), "{text}");
    assert!(text.contains("static_baked=1"), "{text}");
    assert!(text.contains("wave=1"), "{text}");
}

#[test]
fn wave_flag_is_accepted_and_still_fails_closed_without_a_framebuffer() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_slot-quickboot"))
        .args(["--fb", "/definitely/not/a/framebuffer", "--run-dir"])
        .arg(dir.path())
        .args(["--protocol", "1", "--lease-ms", "50", "--wave"])
        .status()
        .expect("run helper");
    assert!(status.success(), "helper must not break startup");
    let exit = std::fs::read_to_string(dir.path().join("exit")).unwrap();
    assert!(exit.contains("reason=unsupported"), "{exit}");
    assert!(!dir.path().join("ready").exists());
}

#[test]
fn unavailable_display_is_a_harmless_unsupported_report() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_slot-quickboot"))
        .args(["--fb", "/definitely/not/a/framebuffer", "--run-dir"])
        .arg(dir.path())
        .args(["--protocol", "1", "--lease-ms", "50"])
        .status()
        .expect("run helper");
    assert!(status.success(), "helper must not break startup");
    let exit = std::fs::read_to_string(dir.path().join("exit")).unwrap();
    assert!(exit.contains("reason=unsupported"), "{exit}");
    assert!(!dir.path().join("ready").exists());
    assert!(!dir.path().join("committed").exists());
}

#[test]
fn wrong_protocol_exits_successfully_without_drawing() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_slot-quickboot"))
        .arg("--run-dir")
        .arg(dir.path())
        .args(["--protocol", "99"])
        .status()
        .expect("run helper");
    assert!(status.success());
    let exit = std::fs::read_to_string(dir.path().join("exit")).unwrap();
    assert!(exit.contains("reason=unsupported"), "{exit}");
}
