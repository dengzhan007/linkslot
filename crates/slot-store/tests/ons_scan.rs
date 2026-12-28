use std::fs;
use std::path::Path;

use slot_store::{scan, OnsGameState, Platform};

fn activate_ons(root: &Path) {
    let core = root.join("System/linkSlot/cores/onsyuri/onsyuri_libretro.so");
    fs::create_dir_all(core.parent().unwrap()).unwrap();
    fs::write(&core, b"not-a-real-so").unwrap();
    let record = root.join("linkSlot/Config/packs/installed.json");
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(
        &record,
        r#"[{"kind":"platform","id":"ons","platforms":["ONS"],"cores":["onsyuri"]}]"#,
    )
    .unwrap();
}

#[test]
fn ons_is_invisible_without_the_platform_pack() {
    let root = tempfile::tempdir().unwrap();
    let ons = root.path().join("Games/ONS");
    fs::create_dir_all(&ons).unwrap();
    fs::write(ons.join("Game.zip"), b"zip").unwrap();
    fs::create_dir_all(ons.join("Installed")).unwrap();
    fs::write(ons.join("Installed/nscript.dat"), b"script").unwrap();
    let carts = scan(root.path()).unwrap();
    assert!(carts.iter().all(|cart| cart.platform != Platform::Ons));
}

#[test]
fn scan_maps_installed_pending_and_incomplete_directories() {
    let root = tempfile::tempdir().unwrap();
    activate_ons(root.path());
    let ons = root.path().join("Games/ONS");
    fs::create_dir_all(&ons).unwrap();
    fs::write(ons.join("Pending.zip"), b"zip").unwrap();
    fs::create_dir_all(ons.join("Installed")).unwrap();
    fs::write(ons.join("Installed/nscript.dat"), b"script").unwrap();
    fs::create_dir_all(ons.join("Nested/日文原版")).unwrap();
    fs::write(ons.join("Nested/日文原版/nscript.dat"), b"nested").unwrap();
    fs::create_dir_all(ons.join(".tmp/Whatever")).unwrap();
    fs::create_dir_all(ons.join(".trash")).unwrap();
    fs::create_dir_all(ons.join("Both")).unwrap();
    fs::write(ons.join("Both/0.txt"), b"zero").unwrap();
    fs::write(ons.join("Both.zip"), b"zip").unwrap();
    fs::create_dir_all(ons.join("Broken")).unwrap();
    fs::write(ons.join("Broken.zip"), b"zip").unwrap();

    let carts = scan(root.path()).unwrap();
    let ons_carts: Vec<_> = carts
        .into_iter()
        .filter(|cart| cart.platform == Platform::Ons)
        .collect();
    let stems: Vec<&str> = ons_carts.iter().map(|c| c.stem.as_str()).collect();
    assert_eq!(stems, vec!["Both", "Broken", "Installed", "Nested", "Pending"]);

    let pending = ons_carts.iter().find(|c| c.stem == "Pending").unwrap();
    assert_eq!(pending.rom, ons.join("Pending.zip"));
    let installed = ons_carts.iter().find(|c| c.stem == "Installed").unwrap();
    assert_eq!(installed.rom, ons.join("Installed/nscript.dat"));
    let both = ons_carts.iter().find(|c| c.stem == "Both").unwrap();
    assert_eq!(both.rom, ons.join("Both/0.txt"), "valid dir wins over zip");
    let nested = ons_carts.iter().find(|c| c.stem == "Nested").unwrap();
    assert_eq!(nested.rom, ons.join("Nested"), "nested script ignored");

    assert_eq!(
        slot_store::ons_game_state(root.path(), "Installed"),
        OnsGameState::Installed {
            dir: ons.join("Installed"),
            script: ons.join("Installed/nscript.dat"),
        }
    );
    assert_eq!(
        slot_store::ons_game_state(root.path(), "Pending"),
        OnsGameState::Pending {
            zip: ons.join("Pending.zip"),
        }
    );
    assert_eq!(
        slot_store::ons_game_state(root.path(), "Broken"),
        OnsGameState::Incomplete {
            dir: ons.join("Broken"),
            zip: Some(ons.join("Broken.zip")),
        }
    );
    assert!(!stems.contains(&".tmp"));
    assert!(!stems.contains(&".trash"));
}

#[test]
fn root_scripts_follow_declared_priority() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("Game");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("00.txt"), b"a").unwrap();
    fs::write(dir.join("0.txt"), b"b").unwrap();
    assert_eq!(slot_store::ons_root_script(&dir).unwrap(), dir.join("0.txt"));
}