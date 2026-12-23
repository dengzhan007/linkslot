use std::fs;
use std::process::Command;

use slot_bootanim::{ANIM_REL, CONF_REL, GBA_H, GBA_W, WAV_REL};

fn write_fixture(root: &std::path::Path, mode: &str) {
    let anim_path = root.join(ANIM_REL);
    fs::create_dir_all(anim_path.parent().unwrap()).unwrap();
    fs::create_dir_all(root.join(CONF_REL).parent().unwrap()).unwrap();
    let mut blob = Vec::new();
    blob.extend_from_slice(b"SBAN");
    blob.extend_from_slice(&1u16.to_le_bytes());
    blob.extend_from_slice(&(GBA_W as u16).to_le_bytes());
    blob.extend_from_slice(&(GBA_H as u16).to_le_bytes());
    blob.extend_from_slice(&60u16.to_le_bytes());
    blob.extend_from_slice(&160u16.to_le_bytes());
    blob.extend_from_slice(&0u16.to_le_bytes());
    blob.extend_from_slice(&2u32.to_le_bytes());
    for _ in 0..160 {
        let rle = [0x80u8, 0x00, 0x00]; // 128 black pixels; repeated to 240*160 below
        let mut full = Vec::new();
        for _ in 0..((GBA_W * GBA_H) / 128) {
            full.extend_from_slice(&rle);
        }
        // Remaining 80 pixels as a literal run (ctrl = 79).
        full.push(79);
        for _ in 0..80 {
            full.extend_from_slice(&0u16.to_le_bytes());
        }
        blob.extend_from_slice(&(full.len() as u32).to_le_bytes());
        blob.extend_from_slice(&full);
    }
    fs::write(&anim_path, blob).unwrap();
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&0u32.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&8u32.to_le_bytes());
    wav.extend_from_slice(&[0u8; 8]);
    fs::write(root.join(WAV_REL), wav).unwrap();
    fs::write(
        root.join(CONF_REL),
        format!("mode={mode}\nfast_resume_only=0\nvolume_mode=fixed\nvolume=40\n"),
    )
    .unwrap();
}

#[test]
fn info_reports_the_baked_animation_and_disabled_mode() {
    let dir = tempfile::tempdir().unwrap();
    write_fixture(dir.path(), "gba_bios");
    let bin = env!("CARGO_BIN_EXE_slot-bootanim");
    let out = Command::new(bin)
        .args(["--root", dir.path().to_str().unwrap(), "--info"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("frames=160"), "{text}");
    assert!(text.contains("fps=60"), "{text}");
    assert!(text.contains("48000Hz/2ch/16bit"), "{text}");
    assert!(text.contains("volume=40"), "{text}");

    write_fixture(dir.path(), "static");
    let out = Command::new(bin)
        .args(["--root", dir.path().to_str().unwrap(), "--info"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("disabled"));
}

#[test]
fn missing_animation_exits_cleanly_so_boot_never_blocks() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(CONF_REL).parent().unwrap()).unwrap();
    fs::write(dir.path().join(CONF_REL), "mode=gba_bios\nfast_resume_only=0\n").unwrap();
    let bin = env!("CARGO_BIN_EXE_slot-bootanim");
    let out = Command::new(bin)
        .args(["--root", dir.path().to_str().unwrap(), "--info"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("no animation"));
}
