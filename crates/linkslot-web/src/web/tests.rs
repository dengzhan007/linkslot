//! Inline integration tests for the Web service: HTTP framing, routing, path
//! safety, writable/header guards and the JSON shapes the page consumes.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;

use super::http::{Method, Response};
use super::test_support::{self, body_json, json_request, request, with_slot_header};
use super::{route, Shared, WebServer};
use crate::web::util;

static PORT_BASE: AtomicU16 = AtomicU16::new(18100);

fn next_ports() -> std::ops::RangeInclusive<u16> {
    let base = PORT_BASE.fetch_add(10, Ordering::SeqCst);
    base..=base + 9
}

fn start_server(root: &Path) -> WebServer {
    WebServer::bind(
        root.to_path_buf(),
        "127.0.0.1".to_string(),
        next_ports(),
        super::DEFAULT_CANVAS,
    )
    .expect("loopback Web server starts")
}

/// A server that believes the frontend draws on `canvas`, for the mask tests.
fn start_server_on(root: &Path, canvas: (u32, u32)) -> WebServer {
    WebServer::bind(root.to_path_buf(), "127.0.0.1".to_string(), next_ports(), canvas)
        .expect("loopback Web server starts")
}

fn write_file(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn temp_root() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// A root with one save unit and a battery save to exercise every endpoint.
fn save_fixture() -> tempfile::TempDir {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "States/GBA/mgba/宝可梦/resume.state", b"resume-state");
    write_file(root, "States/GBA/mgba/宝可梦/resume.png", b"png");
    write_file(
        root,
        "States/GBA/mgba/宝可梦/2026-10-21_10-00-00.state",
        b"snapshot",
    );
    write_file(
        root,
        "States/GBA/mgba/宝可梦/2026-10-21_10-00-00.png",
        b"thumb",
    );
    write_file(
        root,
        "States/GBA/mgba/宝可梦/playtime.json",
        br#"{"schema":1,"seconds":7200,"total_seconds":10800,"devices":{"dev-a":7200,"dev-b":3600}}"#,
    );
    write_file(root, "Saves/GBA/宝可梦.sav", b"battery");
    write_file(root, "linkSlot/Config/cache/deadbeef.json", b"{}");
    dir
}

fn png_bytes(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            rgba.extend_from_slice(&pixel);
        }
        writer.write_image_data(&rgba).unwrap();
    }
    out
}

fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
    (
        u32::from_be_bytes(bytes[16..20].try_into().unwrap()),
        u32::from_be_bytes(bytes[20..24].try_into().unwrap()),
    )
}

fn rom_fixture() -> tempfile::TempDir {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "Games/GBA/宝可梦.gba", b"old-gba-rom");
    write_file(root, "Games/GB/Tetris.gb", b"old-gb-rom");
    write_file(
        root,
        "Labels/GBA/宝可梦.png",
        &png_bytes(4, 2, [220, 20, 20, 255]),
    );
    dir
}

fn rom_query(rom: &str) -> String {
    format!("rom={}", util::encode_query(rom))
}

fn add_query(platform: &str, name: &str) -> String {
    format!(
        "platform={}&name={}",
        util::encode_query(platform),
        util::encode_query(name)
    )
}

#[test]
fn adds_a_rom_to_the_chosen_platform() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("GBA", "龙珠大冒险.gba"),
        b"new-gba-rom",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(dir.path().join("Games/GBA/龙珠大冒险.gba").is_file());

    let games = response_json(&get(&shared, "/api/roms", ""));
    let names: Vec<String> = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|game| game["stem"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(names.iter().any(|name| name == "龙珠大冒险"), "{names:?}");
    let added = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["stem"] == "龙珠大冒险")
        .unwrap();
    assert_eq!(added["platform"], "GBA");
}

#[test]
fn a_deleted_rom_row_does_not_block_reuploading_the_same_bytes() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let body = b"same-rom-bytes-after-delete";
    let query = add_query("GBA", "Reload.gba");
    let first = post_bytes(&shared, "/api/rom/add", &query, body, true);
    assert_eq!(first.status, 200, "{}", body_text(&first));

    let path = dir.path().join("Games/GBA/Reload.gba");
    assert!(path.is_file());
    let digest = crate::rom_id::sha256_hex(body);
    assert!(
        slot_store::cart_meta::read_by_sha(
            dir.path(),
            slot_store::Platform::Gba,
            &digest
        )
        .is_some(),
        "the first add did not leave a metadata row"
    );

    // Delete the file only, as the Web delete endpoint does.  The metadata row
    // remains as a tombstone and must not reject the replacement.
    std::fs::remove_file(&path).unwrap();
    assert!(
        slot_store::cart_meta::read_by_sha(
            dir.path(),
            slot_store::Platform::Gba,
            &digest
        )
        .is_some(),
        "the stale row disappeared too early to exercise the bug"
    );
    let second = post_bytes(&shared, "/api/rom/add", &query, body, true);
    assert_eq!(second.status, 200, "{}", body_text(&second));
    assert!(path.is_file());
}

fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;

    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn a_variant_container_the_core_cannot_read_is_refused() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    // 66SLOT-style container: ROMs only under folders that are not the set name.
    let upload = zip_bytes(&[
        ("ddonpacha/rom.bin", b"asia"),
        ("ddonpachj/rom.bin", b"japan"),
    ]);
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("Arcade", "ddonpach.zip"),
        &upload,
        true,
    );
    assert_eq!(response.status, 400, "{}", body_text(&response));
    assert!(
        body_text(&response).contains("No romset found"),
        "the error has to say why the set would not boot: {}",
        body_text(&response)
    );
    assert!(
        !dir.path().join("Games/Arcade/ddonpach.zip").exists(),
        "a set that cannot boot must not be stored"
    );
}

#[test]
fn an_arcade_set_with_root_roms_is_stored_byte_for_byte() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let upload = zip_bytes(&[("41_01.bin", b"rom")]);
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("Arcade", "1941.zip"),
        &upload,
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let stored = std::fs::read(dir.path().join("Games/Arcade/1941.zip")).unwrap();
    assert_eq!(stored, upload, "an accepted archive is never rewritten");
}

#[test]
fn a_folder_named_after_the_set_is_accepted() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let upload = zip_bytes(&[("mslug/201-p1.p1", b"rom")]);
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("NeoGeo", "mslug.zip"),
        &upload,
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(dir.path().join("Games/NeoGeo/mslug.zip").is_file());
}

#[test]
fn deletes_a_batch_of_roms_and_reports_the_misses() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    // The fixture ships a couple of GBA games; add one more so the batch has a
    // survivor to check.
    for stem in ["BatchA", "BatchB", "BatchKeep"] {
        // Distinct bodies: the add endpoint refuses duplicate content.
        let body = format!("{stem}-bytes");
        let response = post_bytes(
            &shared,
            "/api/rom/add",
            &add_query("GBA", &format!("{stem}.gba")),
            body.as_bytes(),
            true,
        );
        assert_eq!(response.status, 200, "{}: {}", stem, body_text(&response));
    }
    let response = post(
        &shared,
        "/api/roms/delete",
        serde_json::json!({
            "roms": [
                "Games/GBA/BatchA.gba",
                "Games/GBA/BatchB.gba",
                "Games/GBA/Missing.gba"
            ]
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let body = response_json(&response);
    assert_eq!(body["count"], 2, "{body}");
    assert_eq!(body["failed"].as_array().unwrap().len(), 1, "{body}");
    assert!(!dir.path().join("Games/GBA/BatchA.gba").exists());
    assert!(!dir.path().join("Games/GBA/BatchB.gba").exists());
    assert!(dir.path().join("Games/GBA/BatchKeep.gba").is_file());

    // Escape attempts never reach the filesystem.
    let response = post(
        &shared,
        "/api/roms/delete",
        serde_json::json!({ "roms": ["Games/GBA/../GBA/BatchKeep.gba"] }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["count"], 0);
    assert!(dir.path().join("Games/GBA/BatchKeep.gba").is_file());
}

#[test]
fn adds_an_arcade_set_to_the_arcade_directory() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("Arcade", "sf2.zip"),
        b"PK\x03\x04 fake fbneo set",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(dir.path().join("Games/Arcade/sf2.zip").is_file());

    // The set stays invisible to the library until a platform pack activates
    // the machine (the device does the same: no pack, no cabinet rack).
    let games = response_json(&get(&shared, "/api/roms", ""));
    assert!(
        !games["games"]
            .as_array()
            .unwrap()
            .iter()
            .any(|game| game["stem"] == "sf2"),
        "an inactive arcade machine leaked into the library listing"
    );

    // The NeoGeo cabinet has its own directory.
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("NeoGeo", "mslug.zip"),
        b"PK\x03\x04 fake neogeo set",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(dir.path().join("Games/NeoGeo/mslug.zip").is_file());
}

#[test]
fn arcade_games_show_their_readable_title_in_the_library() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let dat = r#"{"schema":1,"platform":"arcade","sets":[
        {"set":"nbbatman","title":"Ninja Baseball Bat Man (World)","system":"Irem","year":"1993","parent":"","is_bios":false}
    ]}"#;
    let titles = r#"{"schema":1,"language":"zh-CN","titles":{"nbbatman":"忍者棒球"}}"#;
    let mut install = with_slot_header(request(Method::Post, "/api/packs/install", ""));
    install.body =
        slot_card_ops::test_support::platform_pack_with_dat(b"\x7fELF fbneo", dat, Some(titles));
    let response = route(&shared, &install);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    write_file(dir.path(), "Games/Arcade/nbbatman.zip", b"PK\x03\x04 set");

    let library = response_json(&get(&shared, "/api/roms", ""));
    let game = library["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["stem"] == "nbbatman")
        .expect("the arcade set is missing from the library");
    assert_eq!(
        game["rom"], "Games/Arcade/nbbatman.zip",
        "the Web still needs the real path for every edit"
    );
    assert_eq!(
        game["title"], "忍者棒球",
        "the Chinese page should show the short Chinese title, not the set name"
    );

    // The same table is Chinese-only: an English page keeps the DAT title.
    slot_store::write_language(dir.path(), slot_i18n::Language::EnUs).unwrap();
    let library = response_json(&get(&shared, "/api/roms", ""));
    let game = library["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["stem"] == "nbbatman")
        .expect("the cached answer was reused after the language changed");
    assert_eq!(game["title"], "Ninja Baseball Bat Man (World)");
}

#[test]
fn renames_a_rom_and_moves_its_sidecars() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/GBA/OldGame.gba", b"old-gba-rom");
    write_file(root, "Games/GBA/Taken.gba", b"already-there");
    write_file(root, "Saves/GBA/OldGame.sav", b"battery");
    write_file(root, "States/GBA/mgba/OldGame/resume.state", b"state");
    write_file(root, "Info/GBA/OldGame.txt", b"intro");
    write_file(root, "Guides/GBA/OldGame.txt", b"guide");
    write_file(root, "Cheats/GBA/mgba/OldGame.cht", b"cheat");
    write_file(root, "BoxFronts/GBA/OldGame.png", b"box front");
    write_file(root, "BoxFronts/GBA/OldGame.webp", b"hand-copied box front");
    let shared = test_support::test_shared(root.to_path_buf());

    let response = post(
        &shared,
        "/api/rom/rename",
        serde_json::json!({
            "rom": "Games/GBA/OldGame.gba",
            "name": "New Game"
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(!root.join("Games/GBA/OldGame.gba").exists());
    assert!(root.join("Games/GBA/New Game.gba").is_file());
    assert!(root.join("Saves/GBA/New Game.sav").is_file());
    assert!(root.join("States/GBA/mgba/New Game/resume.state").is_file());
    assert!(root.join("Info/GBA/New Game.txt").is_file());
    assert!(root.join("Guides/GBA/New Game.txt").is_file());
    assert!(root.join("Cheats/GBA/mgba/New Game.cht").is_file());
    assert_eq!(
        std::fs::read(root.join("BoxFronts/GBA/New Game.png")).unwrap(),
        b"box front",
        "the square box front did not follow the rename"
    );
    assert_eq!(
        std::fs::read(root.join("BoxFronts/GBA/New Game.webp")).unwrap(),
        b"hand-copied box front"
    );
    assert!(!root.join("BoxFronts/GBA/OldGame.png").exists());
    assert!(!root.join("BoxFronts/GBA/OldGame.webp").exists());

    let body = body_json(&response);
    assert_eq!(body["stem"], "New Game");
    let games = response_json(&get(&shared, "/api/roms", ""));
    assert!(
        games["games"]
            .as_array()
            .unwrap()
            .iter()
            .any(|game| game["stem"] == "New Game"),
        "{games}"
    );

    // A collision leaves both the source and destination untouched.
    let collision = post(
        &shared,
        "/api/rom/rename",
        serde_json::json!({
            "rom": "Games/GBA/New Game.gba",
            "name": "Taken"
        }),
        true,
    );
    assert_eq!(collision.status, 409, "{}", body_text(&collision));
    assert!(root.join("Games/GBA/New Game.gba").is_file());
    assert!(root.join("BoxFronts/GBA/New Game.png").is_file());
    assert!(!root.join("BoxFronts/GBA/Taken.png").exists());
}

#[test]
fn fc_games_can_switch_between_famicom_and_nes_models() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/FC/Test.nes", b"nes-rom");
    let shared = test_support::test_shared(root.to_path_buf());

    let response = put_json(
        &shared,
        "/api/rom/model",
        &rom_query("Games/FC/Test.nes"),
        serde_json::json!({ "model": "nes" }),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["model"], "nes");

    let games = response_json(&get(&shared, "/api/roms", ""));
    let game = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/FC/Test.nes")
        .expect("the FC game disappeared");
    assert_eq!(game["model"], "nes");

    // GBA has one shell; the model endpoint must not pretend otherwise.
    let rejected = put_json(
        &shared,
        "/api/rom/model",
        &rom_query("Games/GB/Tetris.gb"),
        serde_json::json!({ "model": "nes" }),
    );
    assert_eq!(rejected.status, 400, "{}", body_text(&rejected));
}

#[test]
fn every_cartridge_platform_can_pick_the_66slot_shell() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/FC/Test.nes", b"nes-rom");
    let shared = test_support::test_shared(root.to_path_buf());

    // FC exposes both models inside the 66SLOT set.
    let response = put_json(
        &shared,
        "/api/rom/model",
        &rom_query("Games/FC/Test.nes"),
        serde_json::json!({ "model": "66slot-nes" }),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["model"], "66slot-nes");

    // Every cartridge platform can opt into the 66SLOT set; the classic
    // shells stay the default when no model is recorded.
    let response = put_json(
        &shared,
        "/api/rom/model",
        &rom_query("Games/GB/Tetris.gb"),
        serde_json::json!({ "model": "66slot" }),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["model"], "66slot");

    let games = response_json(&get(&shared, "/api/roms", ""));
    let game = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GB/Tetris.gb")
        .expect("the GB game disappeared");
    assert_eq!(game["model"], "66slot");

    // A model that does not exist for the platform is refused.
    let rejected = put_json(
        &shared,
        "/api/rom/model",
        &rom_query("Games/FC/Test.nes"),
        serde_json::json!({ "model": "66slot-snes" }),
    );
    assert_eq!(rejected.status, 400, "{}", body_text(&rejected));

    // Back to the classic default: the record is cleared, so the card uses
    // the old shells again.
    let response = put_json(
        &shared,
        "/api/rom/model",
        &rom_query("Games/GB/Tetris.gb"),
        serde_json::json!({ "model": "famicom" }),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["model"], "famicom");
}

#[test]
fn fronts_can_be_uploaded_selected_and_deleted() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/FC/Test.nes", b"nes-rom");
    let shared = test_support::test_shared(root.to_path_buf());
    let png = png_bytes(4, 4, [90, 20, 30, 255]);
    let rom = "Games/FC/Test.nes";

    let first = post_bytes(
        &shared,
        "/api/rom/fronts",
        &format!("{}&name=First&model=any", rom_query(rom)),
        &png,
        true,
    );
    assert_eq!(first.status, 200, "{}", body_text(&first));
    let first_id = body_json(&first)["id"].as_str().unwrap().to_string();

    let list = response_json(&get(&shared, "/api/rom/fronts", &rom_query(rom)));
    assert_eq!(list["faces"].as_array().unwrap().len(), 1);
    assert_eq!(list["selected"], first_id);
    let carts = slot_store::scan_quiet(root).unwrap();
    assert!(
        carts.iter().any(|cart| cart.front.is_some()),
        "the selected front did not reach the scanned cart"
    );
    let image = get(
        &shared,
        "/api/rom/front",
        &format!("{}&id={first_id}", rom_query(rom)),
    );
    assert_eq!(image.status, 200);
    assert_eq!(image.content_type, "image/png");

    let second = post_bytes(
        &shared,
        "/api/rom/fronts",
        &format!("{}&name=Second&model=any", rom_query(rom)),
        &png,
        true,
    );
    assert_eq!(second.status, 200, "{}", body_text(&second));
    let second_id = body_json(&second)["id"].as_str().unwrap().to_string();
    let selected = put(
        &shared,
        "/api/rom/fronts/select",
        &format!("{}&id={second_id}", rom_query(rom)),
        b"",
        true,
    );
    assert_eq!(selected.status, 200, "{}", body_text(&selected));
    let list = response_json(&get(&shared, "/api/rom/fronts", &rom_query(rom)));
    assert_eq!(list["selected"], second_id);

    for index in 0..3 {
        let more = post_bytes(
            &shared,
            "/api/rom/fronts",
            &format!("{}&name=More{index}&model=any", rom_query(rom)),
            &png,
            true,
        );
        assert_eq!(more.status, 200, "{}", body_text(&more));
    }
    let sixth = post_bytes(
        &shared,
        "/api/rom/fronts",
        &format!("{}&name=Sixth&model=any", rom_query(rom)),
        &png,
        true,
    );
    assert_eq!(sixth.status, 409, "{}", body_text(&sixth));

    let removed = post_query(
        &shared,
        "/api/rom/fronts/delete",
        &format!("{}&id={second_id}", rom_query(rom)),
        true,
    );
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
    let list = response_json(&get(&shared, "/api/rom/fronts", &rom_query(rom)));
    assert_eq!(list["faces"].as_array().unwrap().len(), 4);
    assert!(root.join("linkSlot/Fronts/FC/Test").is_dir());
}

#[test]
fn the_default_front_can_be_switched_back_on() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/FC/Test.nes", b"nes-rom");
    let shared = test_support::test_shared(root.to_path_buf());
    let png = png_bytes(4, 4, [90, 20, 30, 255]);
    let rom = "Games/FC/Test.nes";
    let uploaded = post_bytes(
        &shared,
        "/api/rom/fronts",
        &format!("{}&name=One&model=any", rom_query(rom)),
        &png,
        true,
    );
    assert_eq!(uploaded.status, 200, "{}", body_text(&uploaded));
    let id = body_json(&uploaded)["id"].as_str().unwrap().to_string();
    let selected = put(
        &shared,
        "/api/rom/fronts/select",
        &format!("{}&id={id}", rom_query(rom)),
        b"",
        true,
    );
    assert_eq!(selected.status, 200, "{}", body_text(&selected));

    // No `id` (the Web "默认外壳" card) clears the selection and puts the
    // cartridge back on its own shell.
    let cleared = put(&shared, "/api/rom/fronts/select", &rom_query(rom), b"", true);
    assert_eq!(cleared.status, 200, "{}", body_text(&cleared));
    assert!(body_json(&cleared)["id"].is_null());
    let list = response_json(&get(&shared, "/api/rom/fronts", &rom_query(rom)));
    assert!(list["selected"].is_null());
    let carts = slot_store::scan_quiet(root).unwrap();
    assert!(
        carts.iter().all(|cart| cart.front.is_none()),
        "the old front is still applied after switching back to default"
    );
    // The front itself is not deleted by switching away.
    assert_eq!(list["faces"].as_array().unwrap().len(), 1);
}

#[test]
fn front_projects_round_trip_with_revision_checks() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/FC/Test.nes", b"nes-rom");
    let shared = test_support::test_shared(root.to_path_buf());
    let (width, height) =
        crate::geometry::front_size(slot_store::Platform::Fc, slot_store::CartModel::Famicom);
    let png = png_bytes(width, height, [90, 20, 30, 255]);
    let render = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    );
    let project = serde_json::json!({
        "schema": 1,
        "canvas": {"width": width, "height": height},
        "platform": "FC",
        "model": "any",
        "name": "Projected",
        "background": "#101014",
        "layers": []
    });
    let body = serde_json::json!({
        "revision": 0,
        "project": project,
        "render": render
    });
    let rom = "Games/FC/Test.nes";
    let first = put_json(
        &shared,
        "/api/rom/fronts/project",
        &format!("{}&name=Projected&model=any", rom_query(rom)),
        body,
    );
    assert_eq!(first.status, 200, "{}", body_text(&first));
    let first_body = body_json(&first);
    let id = first_body["id"].as_str().unwrap().to_string();
    assert_eq!(first_body["revision"], 1);
    assert!(root
        .join(format!("linkSlot/Fronts/FC/Test/{id}.json"))
        .is_file());
    assert!(root
        .join(format!("linkSlot/Fronts/FC/Test/{id}.png"))
        .is_file());

    let loaded = get(
        &shared,
        "/api/rom/fronts/project",
        &format!("{}&id={id}", rom_query(rom)),
    );
    assert_eq!(loaded.status, 200, "{}", body_text(&loaded));
    assert_eq!(body_json(&loaded)["project"]["name"], "Projected");

    let project2 = serde_json::json!({
        "schema": 1,
        "canvas": {"width": width, "height": height},
        "platform": "FC",
        "model": "any",
        "name": "Projected v2",
        "background": "#181820",
        "layers": []
    });
    let second = put_json(
        &shared,
        "/api/rom/fronts/project",
        &format!("{}&id={id}&name=Projected%20v2&model=any", rom_query(rom)),
        serde_json::json!({
            "revision": 1,
            "project": project2,
            "render": render
        }),
    );
    assert_eq!(second.status, 200, "{}", body_text(&second));
    assert_eq!(body_json(&second)["revision"], 2);

    let stale = put_json(
        &shared,
        "/api/rom/fronts/project",
        &format!("{}&id={id}&name=Stale&model=any", rom_query(rom)),
        serde_json::json!({
            "revision": 0,
            "project": project2,
            "render": render
        }),
    );
    assert_eq!(stale.status, 409, "{}", body_text(&stale));
    let copied = post_query(
        &shared,
        "/api/rom/fronts/copy",
        &format!("{}&id={id}", rom_query(rom)),
        true,
    );
    assert_eq!(copied.status, 200, "{}", body_text(&copied));
    let list = response_json(&get(&shared, "/api/rom/fronts", &rom_query(rom)));
    assert_eq!(list["faces"].as_array().unwrap().len(), 2);
    assert_eq!(list["faces"][0]["source"], "project");
    assert_eq!(list["faces"][1]["source"], "project");

    let exported = get(
        &shared,
        "/api/rom/fronts/export",
        &format!("{}&id={id}", rom_query(rom)),
    );
    assert_eq!(exported.status, 200, "{}", body_text(&exported));
    let package = body_json(&exported);
    let imported = post_bytes(
        &shared,
        "/api/rom/fronts/import",
        &rom_query(rom),
        &serde_json::to_vec(&package).unwrap(),
        true,
    );
    assert_eq!(imported.status, 200, "{}", body_text(&imported));
    let list = response_json(&get(&shared, "/api/rom/fronts", &rom_query(rom)));
    assert_eq!(list["faces"].as_array().unwrap().len(), 3);
}

#[test]
fn front_template_exposes_the_real_cart_shape() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/FC/Test.nes", b"nes-rom");
    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(
        &shared,
        "/api/rom/front/template",
        &rom_query("Games/FC/Test.nes"),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response.content_type, "image/png");
    let decoder = png::Decoder::new(response.body.as_slice());
    let reader = decoder.read_info().unwrap();
    assert_eq!(
        (reader.info().width, reader.info().height),
        crate::geometry::front_size(slot_store::Platform::Fc, slot_store::CartModel::Famicom)
    );
}

#[test]
fn the_default_front_endpoint_draws_the_cart_as_shipped() {
    let dir = rom_fixture();
    let root = dir.path();
    write_file(root, "Games/FC/Test.nes", b"nes-rom");
    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(
        &shared,
        "/api/rom/front/default",
        &rom_query("Games/FC/Test.nes"),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response.content_type, "image/png");
    let decoder = png::Decoder::new(response.body.as_slice());
    let reader = decoder.read_info().unwrap();
    assert_eq!(
        (reader.info().width, reader.info().height),
        crate::geometry::front_size(slot_store::Platform::Fc, slot_store::CartModel::Famicom)
    );
}

#[test]
fn adds_an_sfc_rom_to_the_chosen_platform() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("SFC", "超级马里奥世界.sfc"),
        b"new-sfc-rom",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(dir.path().join("Games/SFC/超级马里奥世界.sfc").is_file());

    let games = response_json(&get(&shared, "/api/roms", ""));
    let added = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["stem"] == "超级马里奥世界")
        .expect("the SFC upload did not reach the library");
    assert_eq!(added["platform"], "SFC");

    // The SFC directory accepts exactly its own three extensions.
    let wrong = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("SFC", "Tetris.nes"),
        b"nes-rom",
        true,
    );
    assert_eq!(wrong.status, 400, "{}", body_text(&wrong));
    assert!(!dir.path().join("Games/SFC/Tetris.nes").exists());
}

#[test]
fn adds_a_mega_drive_rom_to_the_chosen_platform() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("MD", "Sonic.md"),
        b"new-md-rom",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(dir.path().join("Games/MD/Sonic.md").is_file());

    let games = response_json(&get(&shared, "/api/roms", ""));
    let added = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["stem"] == "Sonic")
        .expect("the MD upload did not reach the library");
    assert_eq!(added["platform"], "MD");

    // `.bin` is shared with other machines; inside the MD upload it is
    // still an MD ROM because the folder, not the extension, decided.
    let bin = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("MD", "Streets.bin"),
        b"new-md-bin",
        true,
    );
    assert_eq!(bin.status, 200, "{}", body_text(&bin));
    assert!(dir.path().join("Games/MD/Streets.bin").is_file());

    let wrong = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("MD", "Tetris.gb"),
        b"gb-rom",
        true,
    );
    assert_eq!(wrong.status, 400, "{}", body_text(&wrong));
    assert!(!dir.path().join("Games/MD/Tetris.gb").exists());
}

#[test]
fn adding_a_rom_checks_the_platform_extension() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let wrong = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("GBA", "Tetris.gb"),
        b"gb-rom-bytes",
        true,
    );
    assert_eq!(wrong.status, 400, "{}", body_text(&wrong));
    assert!(!dir.path().join("Games/GBA/Tetris.gb").exists());

    let missing = post_bytes(&shared, "/api/rom/add", "name=x.gba", b"x", true);
    assert_eq!(missing.status, 400, "a missing platform was accepted");
    let unknown = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("PSP", "x.gba"),
        b"x",
        true,
    );
    assert_eq!(unknown.status, 400, "an unknown platform was accepted");
}

#[test]
fn adding_a_rom_refuses_a_name_or_a_body_already_present() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let same_name = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("GBA", "宝可梦.gba"),
        b"something-else",
        true,
    );
    assert_eq!(same_name.status, 409, "{}", body_text(&same_name));

    // A real card has been scanned at boot, so the importer sees a metadata
    // row (size known, hash not) instead of rescanning the library.
    let existing = slot_store::Cart {
        platform: slot_store::Platform::Gba,
        stem: "宝可梦".into(),
        rom: dir.path().join("Games/GBA/宝可梦.gba"),
        label: None,
        code: String::new(),
        shell: None,
        title: String::new(),
        model: Default::default(),
        front: None,
    };
    slot_store::cart_meta::ensure(dir.path(), &existing).expect("metadata row");
    let same_body = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("GBA", "副本.gba"),
        b"old-gba-rom",
        true,
    );
    assert_eq!(same_body.status, 409, "{}", body_text(&same_body));
    assert!(!dir.path().join("Games/GBA/副本.gba").exists());
}

#[test]
fn adding_a_rom_cannot_escape_the_platform_directory() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("GBA", "../../escape.gba"),
        b"escape-rom",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(dir.path().join("Games/GBA/escape.gba").is_file());
    assert!(!dir.path().join("escape.gba").exists());
    assert!(!dir.path().parent().unwrap().join("escape.gba").exists());
}

#[test]
fn adding_a_rom_requires_the_web_write_header() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/rom/add",
        &add_query("GBA", "no-header.gba"),
        b"no-header",
        false,
    );
    assert_ne!(response.status, 200, "the write guard was skipped");
    assert!(!dir.path().join("Games/GBA/no-header.gba").exists());
}

fn get(shared: &Arc<Shared>, path: &str, query: &str) -> Response {
    route(shared, &request(Method::Get, path, query))
}

fn put(shared: &Arc<Shared>, path: &str, query: &str, body: &[u8], slot_header: bool) -> Response {
    let mut builder = request(Method::Put, path, query);
    builder.body = body.to_vec();
    if slot_header {
        builder = with_slot_header(builder);
    }
    route(shared, &builder)
}

fn put_json(shared: &Arc<Shared>, path: &str, query: &str, body: Value) -> Response {
    let mut builder = request(Method::Put, path, query);
    builder.body = serde_json::to_vec(&body).unwrap();
    route(shared, &with_slot_header(builder))
}

fn post_bytes(
    shared: &Arc<Shared>,
    path: &str,
    query: &str,
    body: &[u8],
    slot_header: bool,
) -> Response {
    let mut builder = request(Method::Post, path, query);
    builder.body = body.to_vec();
    if slot_header {
        builder = with_slot_header(builder);
    }
    route(shared, &builder)
}

fn post(shared: &Arc<Shared>, path: &str, body: Value, slot_header: bool) -> Response {
    let builder = json_request(Method::Post, path, body);
    let builder = if slot_header {
        with_slot_header(builder)
    } else {
        builder
    };
    route(shared, &builder)
}

fn post_query(shared: &Arc<Shared>, path: &str, query: &str, slot_header: bool) -> Response {
    let mut builder = request(Method::Post, path, query);
    if slot_header {
        builder = with_slot_header(builder);
    }
    route(shared, &builder)
}

fn body_text(response: &Response) -> String {
    String::from_utf8_lossy(&response.body).into_owned()
}

fn response_json(response: &Response) -> Value {
    serde_json::from_slice(&response.body).unwrap_or(Value::Null)
}

// ------------------------------------------------------------ covers + list

#[test]
fn covers_resolve_without_scanning_the_library() {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "Games/GBA/A.gba", b"rom");
    write_file(root, "Games/GBA/子目录/B.gba", b"rom");
    write_file(root, "Labels/GBA/A.png", b"png-a");
    write_file(root, "Labels/GBA/子目录/B.png", b"png-b");
    let shared = test_support::test_shared(root.to_path_buf());

    let flat = get(&shared, "/api/rom/cover", &rom_query("Games/GBA/A.gba"));
    assert_eq!(flat.status, 200, "{}", body_text(&flat));
    assert_eq!(flat.body, b"png-a");

    let nested = get(
        &shared,
        "/api/rom/cover",
        &rom_query("Games/GBA/子目录/B.gba"),
    );
    assert_eq!(nested.status, 200, "{}", body_text(&nested));
    assert_eq!(nested.body, b"png-b");

    let missing = get(&shared, "/api/rom/cover", &rom_query("Games/GBA/没有.gba"));
    assert_eq!(missing.status, 404, "a missing cover became an error page");

    // Conditional GET: the page revalidates instead of re-reading from the card.
    let etag = flat
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
        .map(|(_, value)| value.clone())
        .expect("the cover reply carries no ETag");
    let mut conditional = request(Method::Get, "/api/rom/cover", &rom_query("Games/GBA/A.gba"));
    conditional.headers.insert("if-none-match".into(), etag);
    let not_modified = route(&shared, &conditional);
    assert_eq!(not_modified.status, 304, "{}", body_text(&not_modified));
    assert!(not_modified.body.is_empty());
}

#[test]
fn a_cover_from_the_metadata_row_wins_over_the_conventional_path() {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "Games/GBA/宝可梦.gba", b"rom");
    write_file(root, "Labels/GBA/宝可梦.png", b"conventional");
    write_file(root, "Labels/GBA/custom.png", b"custom");
    let cart = slot_store::Cart {
        platform: slot_store::Platform::Gba,
        stem: "宝可梦".into(),
        rom: root.join("Games/GBA/宝可梦.gba"),
        label: None,
        code: String::new(),
        shell: None,
        title: String::new(),
        model: Default::default(),
        front: None,
    };
    slot_store::cart_meta::ensure(root, &cart).unwrap();
    slot_store::cart_meta::update(root, &cart, |meta| {
        meta.cover = Some("Labels/GBA/custom.png".into());
    })
    .unwrap();
    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(
        &shared,
        "/api/rom/cover",
        &rom_query("Games/GBA/宝可梦.gba"),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response.body, b"custom");
}

#[test]
fn the_game_list_is_cached_until_the_library_changes() {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "Games/GBA/A.gba", b"rom");
    let shared = test_support::test_shared(root.to_path_buf());
    let first = get(&shared, "/api/roms", "");
    let games = response_json(&first)["games"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(games.len(), 1);

    // A file appearing on the card without the page knowing keeps the cached
    // answer until the generation changes.
    write_file(root, "Games/GBA/B.gba", b"rom");
    let cached = get(&shared, "/api/roms", "");
    let cached_games = response_json(&cached)["games"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        cached_games.len(),
        1,
        "the list was rebuilt although nothing invalidated it"
    );

    shared.touch_library_changed();
    let fresh = get(&shared, "/api/roms", "");
    let fresh_games = response_json(&fresh)["games"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        fresh_games.len(),
        2,
        "the cached list survived an invalidation"
    );
}

#[test]
fn the_detail_page_reads_the_intro_text() {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "Games/GBA/A.gba", b"rom");
    write_file(root, "Games/GBA/子目录/B.gba", b"rom");
    write_file(
        root,
        "Info/GBA/A.txt",
        "这是一段介绍。\n第二行。".as_bytes(),
    );
    write_file(root, "Info/GBA/子目录/B.txt", b"nested intro");
    let shared = test_support::test_shared(root.to_path_buf());

    let flat = get(&shared, "/api/rom/intro", &rom_query("Games/GBA/A.gba"));
    assert_eq!(flat.status, 200, "{}", body_text(&flat));
    let text = response_json(&flat)["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(text, "这是一段介绍。\n第二行。");

    let nested = get(
        &shared,
        "/api/rom/intro",
        &rom_query("Games/GBA/子目录/B.gba"),
    );
    assert_eq!(nested.status, 200, "{}", body_text(&nested));
    assert_eq!(response_json(&nested)["text"], "nested intro");

    let missing = get(&shared, "/api/rom/intro", &rom_query("Games/GBA/A.gba"));
    assert_eq!(missing.status, 200);

    let none = get(&shared, "/api/rom/intro", &rom_query("Games/GBA/没有.gba"));
    assert_eq!(
        none.status, 404,
        "a game without an intro became an error page"
    );
}

#[test]
fn an_intro_from_the_metadata_row_wins_over_the_conventional_file() {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "Games/GBA/宝可梦.gba", b"rom");
    write_file(root, "Labels/GBA/宝可梦.txt", b"conventional");
    write_file(root, "Labels/GBA/custom.txt", b"custom-intro");
    let cart = slot_store::Cart {
        platform: slot_store::Platform::Gba,
        stem: "宝可梦".into(),
        rom: root.join("Games/GBA/宝可梦.gba"),
        label: None,
        code: String::new(),
        shell: None,
        title: String::new(),
        model: Default::default(),
        front: None,
    };
    slot_store::cart_meta::ensure(root, &cart).unwrap();
    slot_store::cart_meta::update(root, &cart, |meta| {
        meta.intro = Some("Labels/GBA/custom.txt".into());
    })
    .unwrap();
    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(
        &shared,
        "/api/rom/intro",
        &rom_query("Games/GBA/宝可梦.gba"),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["text"], "custom-intro");
}

// ------------------------------------------------------------- browser play

fn play_fixture() -> tempfile::TempDir {
    let dir = temp_root();
    write_file(dir.path(), "Games/GBA/宝可梦.gba", b"gba-rom-bytes");
    write_file(dir.path(), "Games/GBA/整合包/火红.gba", b"nested-rom");
    write_file(dir.path(), "Games/GB/俄罗斯方块.gb", b"gb-rom");
    write_file(dir.path(), "Games/GBC/口袋妖怪.gbc", b"gbc-rom");
    write_file(dir.path(), "Games/FC/马里奥.nes", b"nes-rom");
    dir
}

/// The browser-play page has to work over the real TCP stack, not just
/// through `route()`: the page, its offline runtime and the ROM all come from
/// the same server, and HEAD must not hang.
#[test]
fn the_play_page_is_served_over_http() {
    let dir = play_fixture();
    let server = start_server(dir.path());
    let port = server.port();
    let page = String::from_utf8_lossy(&send_raw(
        port,
        "GET /play?rom=Games/GBA/%E5%AE%9D%E5%8F%AF%E6%A2%A6.gba HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    ))
    .into_owned();
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("text/html; charset=utf-8"), "{page}");
    assert!(page.contains("/play/app.js"), "the page lost its script");

    let loader = String::from_utf8_lossy(&send_raw(
        port,
        "GET /play/data/loader.js HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    ))
    .into_owned();
    assert!(loader.starts_with("HTTP/1.1 200"), "{loader}");

    let head = String::from_utf8_lossy(&send_raw(
        port,
        "HEAD /play/data/cores/mgba-legacy-wasm.data HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    ))
    .into_owned();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");

    let rom = String::from_utf8_lossy(&send_raw(
        port,
        "GET /api/play/rom?rom=Games/GBA/%E5%AE%9D%E5%8F%AF%E6%A2%A6.gba HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    ))
    .into_owned();
    assert!(rom.starts_with("HTTP/1.1 200"), "{rom}");
    assert!(rom.ends_with("gba-rom-bytes"), "the ROM body is missing");
}

#[test]
fn browser_play_serves_the_rom_and_the_battery_save() {
    let dir = play_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let rom = get(&shared, "/api/play/rom", &rom_query("Games/GBA/宝可梦.gba"));
    assert_eq!(rom.status, 200, "{}", body_text(&rom));
    assert_eq!(rom.body, b"gba-rom-bytes");
    assert_eq!(rom.content_type, "application/octet-stream");
    let rom_bytes = rom
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("x-rom-bytes"))
        .map(|(_, value)| value.clone())
        .expect("the ROM reply carries no length header");
    assert_eq!(rom_bytes, rom.body.len().to_string());

    let missing_save = get(
        &shared,
        "/api/play/save",
        &rom_query("Games/GBA/宝可梦.gba"),
    );
    assert_eq!(
        missing_save.status, 204,
        "a cart without a save is not an error"
    );

    write_file(dir.path(), "Saves/GBA/宝可梦.sav", b"old-save");
    let save = get(
        &shared,
        "/api/play/save",
        &rom_query("Games/GBA/宝可梦.gba"),
    );
    assert_eq!(save.status, 200);
    assert_eq!(save.body, b"old-save");
    let stamp = save
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("x-save-stamp"))
        .map(|(_, value)| value.clone())
        .expect("the save reply carries no stamp");
    assert!(!stamp.is_empty());
}

#[test]
fn browser_play_writes_the_save_back_with_a_backup_and_a_stamp_check() {
    let dir = play_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");

    let denied = put(&shared, "/api/play/save", &query, b"new", false);
    assert_eq!(denied.status, 403, "the write guard was skipped");

    write_file(dir.path(), "Saves/GBA/宝可梦.sav", b"old-save");
    let stamp = get(&shared, "/api/play/save", &query)
        .headers
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("x-save-stamp"))
        .map(|(_, value)| value)
        .expect("no stamp");

    let mut write = request(Method::Put, "/api/play/save", &query);
    write.body = b"new-save".to_vec();
    write.headers.insert("x-save-stamp".into(), stamp.clone());
    let stored = route(&shared, &with_slot_header(write));
    assert_eq!(stored.status, 200, "{}", body_text(&stored));
    assert_eq!(
        std::fs::read(dir.path().join("Saves/GBA/宝可梦.sav")).unwrap(),
        b"new-save"
    );
    assert_eq!(
        std::fs::read(dir.path().join("Saves/GBA/宝可梦.sav.bak")).unwrap(),
        b"old-save",
        "the previous save was not backed up"
    );

    let mut stale = test_support::request(Method::Put, "/api/play/save", &query);
    stale.body = b"even-newer".to_vec();
    stale.headers.insert("x-save-stamp".into(), stamp);
    let conflict = route(&shared, &with_slot_header(stale));
    assert_eq!(
        conflict.status, 409,
        "a stale stamp overwrote the card save"
    );
    assert_eq!(
        std::fs::read(dir.path().join("Saves/GBA/宝可梦.sav")).unwrap(),
        b"new-save"
    );
}

#[test]
fn browser_play_serves_every_supported_platform() {
    let dir = play_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    for (rom, save_dir, bytes) in [
        ("Games/GB/俄罗斯方块.gb", "GB", b"gb-rom".as_slice()),
        ("Games/GBC/口袋妖怪.gbc", "GBC", b"gbc-rom".as_slice()),
        ("Games/FC/马里奥.nes", "FC", b"nes-rom".as_slice()),
    ] {
        let response = get(&shared, "/api/play/rom", &rom_query(rom));
        assert_eq!(response.status, 200, "{rom}: {}", body_text(&response));
        assert_eq!(response.body, bytes);
        let write = put(&shared, "/api/play/save", &rom_query(rom), b"save", true);
        assert_eq!(write.status, 200, "{rom}: {}", body_text(&write));
        let stem = rom.rsplit('/').next().unwrap().rsplit_once('.').unwrap().0;
        assert!(
            dir.path()
                .join(format!("Saves/{save_dir}/{stem}.sav"))
                .is_file(),
            "{rom} did not get a {save_dir} save"
        );
    }
}

#[test]
fn browser_play_accepts_roms_in_subfolders_with_a_flat_save_name() {
    let dir = play_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let query = rom_query("Games/GBA/整合包/火红.gba");
    let rom = get(&shared, "/api/play/rom", &query);
    assert_eq!(rom.status, 200, "{}", body_text(&rom));
    assert_eq!(rom.body, b"nested-rom");

    let write = put(&shared, "/api/play/save", &query, b"fire-red-save", true);
    assert_eq!(write.status, 200, "{}", body_text(&write));
    assert_eq!(
        std::fs::read(dir.path().join("Saves/GBA/火红.sav")).unwrap(),
        b"fire-red-save",
        "a nested ROM did not get the flat save path"
    );
}

#[test]
fn browser_play_rejects_paths_outside_games_or_unknown_platforms() {
    let dir = play_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    for query in [
        rom_query("Games/GBA/../secret.gba"),
        rom_query("Games/PSP/宝可梦.gba"),
        rom_query("Saves/GBA/宝可梦.sav"),
        rom_query("Games/GBA/宝可梦.gb"),
    ] {
        let response = get(&shared, "/api/play/rom", &query);
        assert_eq!(response.status, 400, "{query} was accepted");
    }
    let missing = get(&shared, "/api/play/rom", &rom_query("Games/GBA/没有.gba"));
    assert_eq!(missing.status, 404);
}

// ------------------------------------------------------------------ HTTP

fn send_raw(port: u16, raw: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    stream.write_all(raw.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    bytes
}

fn split_response(raw: &[u8]) -> (String, Vec<u8>) {
    let position = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response has header terminator");
    (
        String::from_utf8_lossy(&raw[..position]).into_owned(),
        raw[position + 4..].to_vec(),
    )
}

#[test]
fn serves_static_page_and_api_over_tcp() {
    let dir = save_fixture();
    let mut server = start_server(dir.path());
    assert!(server.running());
    let port = server.port();
    assert_eq!(server.url(), format!("http://127.0.0.1:{port}"));

    let raw = send_raw(port, "GET / HTTP/1.1\r\nHost: slot\r\n\r\n");
    let (header, body) = split_response(&raw);
    assert!(header.starts_with("HTTP/1.1 200 OK"), "{header}");
    assert!(header.contains("Content-Type: text/html; charset=utf-8"));
    assert!(header.contains("Connection: close"));
    assert!(!header.to_ascii_lowercase().contains("access-control-allow"));
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains("linkSlot"));
    // The per-machine mask editor ships with the page: a canvas whose backing
    // size the server fills in, and the platform sub-tab bar it hangs off.
    assert!(html.contains("id=\"maskCanvas\""));
    assert!(html.contains("id=\"platformTabs\""));

    let raw = send_raw(port, "GET /app.js HTTP/1.1\r\nHost: slot\r\n\r\n");
    let (header, body) = split_response(&raw);
    assert!(header.contains("application/javascript"));
    assert!(!body.is_empty());
    assert!(String::from_utf8_lossy(&body).contains("loadMasks"));

    let raw = send_raw(port, "GET /api/status HTTP/1.1\r\nHost: slot\r\n\r\n");
    let (header, body) = split_response(&raw);
    assert!(header.starts_with("HTTP/1.1 200 OK"), "{header}");
    assert!(header.contains("application/json"));
    let status: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status["web"]["port"], port);
    assert_eq!(status["storage"]["states"], 2);

    // HEAD returns headers only.
    let raw = send_raw(port, "HEAD / HTTP/1.1\r\nHost: slot\r\n\r\n");
    let (header, body) = split_response(&raw);
    assert!(header.starts_with("HTTP/1.1 200 OK"));
    assert!(body.is_empty());

    server.stop();
    assert!(!server.running());
    server.stop();
    // The port must be released after stop.
    std::net::TcpListener::bind(("127.0.0.1", port)).expect("port released");
}

#[test]
fn serve_stops_without_a_loopback_wakeup() {
    let dir = temp_root();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let shared = Shared::new(
        dir.path().to_path_buf(),
        "127.0.0.1",
        port,
        super::DEFAULT_CANVAS,
    );
    let stop = shared.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        super::serve(listener, shared);
        let _ = done_tx.send(());
    });
    std::thread::sleep(Duration::from_millis(60));
    let started = std::time::Instant::now();
    stop.request_shutdown();
    done_rx
        .recv_timeout(Duration::from_secs(1))
        .expect("serve() must exit by polling stop flag without loopback wake-up");
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn rejects_oversized_and_malformed_requests_over_tcp() {
    let dir = temp_root();
    let server = start_server(dir.path());
    let port = server.port();

    let raw = send_raw(port, "GET / HTTP/1.1\r\nContent-Length: bad\r\n\r\n");
    let (header, _) = split_response(&raw);
    assert!(header.starts_with("HTTP/1.1 400"), "{header}");

    let raw = send_raw(port, "BREW / HTTP/1.1\r\n\r\n");
    let (header, _) = split_response(&raw);
    assert!(header.starts_with("HTTP/1.1 405"), "{header}");

    let raw = send_raw(port, "GET /api/nope HTTP/1.1\r\n\r\n");
    let (header, _) = split_response(&raw);
    assert!(header.starts_with("HTTP/1.1 404"), "{header}");
}

// ------------------------------------------------------------------ 概览

#[test]
fn status_json_shape() {
    let dir = save_fixture();
    write_file(dir.path(), "States/GBC/mgba/Legend/resume.state", b"x");
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = get(&shared, "/api/status", "");
    assert_eq!(response.status, 200);
    let value = body_json(&response);

    assert_eq!(value["slot"], crate::PROJECT_VERSION);
    assert!(
        value["slot_dev"].is_null(),
        "a card without a matching DEV manifest must stay a plain semantic version: {value}"
    );
    assert!(value["linkslot"].is_string());
    assert_eq!(value["platform"], "paperplane");
    assert!(
        value.get("paperplane_build").is_some(),
        "status must carry paperplane_build (or null off-device): {value}"
    );
    assert!(
        value["paperplane_build"].is_null() || value["paperplane_build"].is_string(),
        "paperplane_build must be a string or null, not an object: {value}"
    );
    assert!(
        value["build"]["serial"].is_string() && value["build"]["date"].is_string(),
        "status must carry the build stamp for the Web About author card: {value}"
    );
    assert!(
        value["build"]["dirty"].is_boolean(),
        "build.dirty must be a boolean: {value}"
    );
    assert!(value["uptime_secs"].as_u64().is_some());
    assert_eq!(value["web"]["port"], 18080);
    assert!(value["web"]["url"].as_str().unwrap().starts_with("http://"));
    assert_eq!(
        value["web"]["asset_version"],
        crate::web::assets::asset_version(),
        "status must identify the embedded manager build so open pages can prompt for refresh"
    );
    assert_eq!(value["network"]["connected"], false);
    assert_eq!(value["storage"]["games"], 2);
    assert_eq!(value["storage"]["states"], 3);
    assert_eq!(value["storage"]["battery"], 1);
    // Cross-device playtime of the only unit that has playtime.json.
    assert_eq!(value["storage"]["playtime_seconds"], 10800);
    assert_eq!(value["writable"], true);
    assert_eq!(value["collection_folders"], true);

    shared.writable.store(false, Ordering::Relaxed);
    let value = body_json(&get(&shared, "/api/status", ""));
    assert_eq!(value["writable"], false);
}

#[test]
fn status_reports_dev_build_label_for_matching_manifest() {
    let dir = temp_root();
    let commit = crate::build_info::Build::current().hash;
    let manifest = serde_json::json!({
        "version": crate::PROJECT_VERSION,
        "commit": commit,
        "dev": "dev-004",
    });
    write_file(
        dir.path(),
        "linkSlot/version.json",
        manifest.to_string().as_bytes(),
    );
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/status", ""));
    assert_eq!(value["slot"], crate::PROJECT_VERSION);
    assert_eq!(value["slot_dev"], "dev-004");
}

#[test]
fn status_never_relabels_from_stale_or_invalid_version_manifests() {
    let commit = crate::build_info::Build::current().hash;
    let cases = [
        // Release manifest: no dev field.
        serde_json::json!({"version": crate::PROJECT_VERSION, "commit": commit}),
        // Old package left on the card after a version bump.
        serde_json::json!({"version": "1.0.0", "commit": commit, "dev": "dev-004"}),
        // Same base version from a different commit (binary-only update).
        serde_json::json!({"version": crate::PROJECT_VERSION, "commit": "0000000", "dev": "dev-004"}),
        // Same version/commit but malformed label.
        serde_json::json!({"version": crate::PROJECT_VERSION, "commit": commit, "dev": "dev-<b>004</b>"}),
        serde_json::json!({"version": crate::PROJECT_VERSION, "commit": commit, "dev": ""}),
    ];
    for (index, manifest) in cases.iter().enumerate() {
        let dir = temp_root();
        write_file(
            dir.path(),
            "linkSlot/version.json",
            manifest.to_string().as_bytes(),
        );
        let shared = test_support::test_shared(dir.path().to_path_buf());
        let value = body_json(&get(&shared, "/api/status", ""));
        assert_eq!(value["slot"], crate::PROJECT_VERSION, "case {index}");
        assert!(
            value["slot_dev"].is_null(),
            "case {index} must not append a stale/invalid DEV label: {value}"
        );
    }
}

#[test]
fn unknown_api_and_wrong_methods_are_structured_errors() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = get(&shared, "/api/nope", "");
    assert_eq!(response.status, 404);
    assert!(response_json(&response)["error"]
        .as_str()
        .unwrap()
        .contains("接口"));
    let response = route(&shared, &request(Method::Post, "/api/status", ""));
    assert_eq!(response.status, 405);
    assert!(response_json(&response)["error"].is_string());
}

// ------------------------------------------------------------------ 存档

#[test]
fn saves_json_shape() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = get(&shared, "/api/saves", "");
    assert_eq!(response.status, 200);
    let value = body_json(&response);
    let units = value["units"].as_array().unwrap();
    assert_eq!(units.len(), 1);
    let unit = &units[0];
    assert_eq!(unit["platform"], "GBA");
    assert_eq!(unit["emulator"], "mgba");
    assert_eq!(unit["game"], "宝可梦");
    let states = unit["states"].as_array().unwrap();
    assert_eq!(states.len(), 2);
    assert_eq!(states[0]["name"], "resume");
    assert_eq!(states[0]["resume"], true);
    assert!(states[0]["stamp"].is_null());
    assert!(states[0]["thumb"]
        .as_str()
        .unwrap()
        .starts_with("/api/file?path="));
    assert_eq!(states[1]["name"], "2026-10-21_10-00-00");
    assert_eq!(states[1]["resume"], false);
    assert_eq!(states[1]["stamp"], "2026-10-21_10-00-00");
    assert!(states[1]["size"].as_u64().unwrap() > 0);
    assert!(states[1]["mtime"].as_u64().is_some());
    assert_eq!(unit["playtime_seconds"], 7200);
    assert_eq!(unit["playtime_total_seconds"], 10800);
    assert_eq!(unit["battery"][0]["path"], "Saves/GBA/宝可梦.sav");
}

#[test]
fn saves_json_playtime_defaults_for_bad_or_missing_file() {
    let dir = save_fixture();
    let root = dir.path();
    // Corrupt playtime.json: read as 0, never fail the listing.
    write_file(root, "States/GBC/mgba/Legend/resume.state", b"x");
    write_file(root, "States/GBC/mgba/Legend/playtime.json", b"{broken");
    // Missing playtime.json: 0 as well.
    write_file(root, "States/GB/mgba/Tetris/resume.state", b"x");

    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(&shared, "/api/saves", "");
    assert_eq!(response.status, 200);
    let value = body_json(&response);
    let units = value["units"].as_array().unwrap();
    assert_eq!(units.len(), 3);
    let pokemon = units
        .iter()
        .find(|unit| unit["game"] == "宝可梦")
        .expect("宝可梦 unit");
    assert_eq!(pokemon["playtime_seconds"], 7200);
    assert_eq!(pokemon["playtime_total_seconds"], 10800);
    let legend = units
        .iter()
        .find(|unit| unit["game"] == "Legend")
        .expect("Legend unit");
    assert_eq!(legend["playtime_seconds"], 0);
    assert_eq!(legend["playtime_total_seconds"], 0);
    let tetris = units
        .iter()
        .find(|unit| unit["game"] == "Tetris")
        .expect("Tetris unit");
    assert_eq!(tetris["playtime_seconds"], 0);
    assert_eq!(tetris["playtime_total_seconds"], 0);

    let status = body_json(&get(&shared, "/api/status", ""));
    assert_eq!(status["storage"]["playtime_seconds"], 10800);
}

// ------------------------------------------------------------------ 文件

#[test]
fn downloads_state_with_attachment_and_png_inline() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let state_path = util::encode_query("States/GBA/mgba/宝可梦/resume.state");
    let response = get(&shared, "/api/file", &format!("path={state_path}"));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "application/octet-stream");
    assert_eq!(response.body, b"resume-state");
    let disposition = response
        .headers
        .iter()
        .find(|(name, _)| name == "Content-Disposition")
        .map(|(_, value)| value.clone())
        .unwrap();
    assert!(disposition.starts_with("attachment;"));
    assert!(disposition.contains("filename=\"resume.state\""));
    assert!(disposition.contains("filename*=UTF-8''resume.state"));

    let thumb_path = util::encode_query("States/GBA/mgba/宝可梦/resume.png");
    let response = get(&shared, "/api/file", &format!("path={thumb_path}"));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "image/png");
    assert_eq!(response.body, b"png");
    let disposition = response
        .headers
        .iter()
        .find(|(name, _)| name == "Content-Disposition")
        .map(|(_, value)| value.clone())
        .unwrap();
    assert!(disposition.starts_with("inline;"));

    let response = get(
        &shared,
        "/api/file",
        "path=Saves%2FGBA%2F%E5%AE%9D%E5%8F%AF%E6%A2%A6.sav",
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"battery");
    let disposition = response
        .headers
        .iter()
        .find(|(name, _)| name == "Content-Disposition")
        .map(|(_, value)| value.clone())
        .unwrap();
    assert!(
        disposition.contains("filename*=UTF-8''%E5%AE%9D%E5%8F%AF%E6%A2%A6.sav"),
        "{disposition}"
    );
}

#[test]
fn file_paths_are_locked_to_states_and_saves() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    for query in [
        "path=%2Fetc%2Fpasswd",
        "path=States%2F..%2Fetc%2Fpasswd",
        "path=States%2FGBA%2F..%2F..%2FConfig%2Fx.sav",
        "path=linkSlot%2FConfig%2Fcache%2Fdeadbeef.json",
        "path=States%2FGBA%2Fmgba%2F%E5%AE%9D%E5%8F%AF%E6%A2%A6%2Fnotes.txt",
        "path=",
        "",
    ] {
        let response = get(&shared, "/api/file", query);
        assert!(
            response.status == 400 || response.status == 403,
            "{query}: {}",
            body_text(&response)
        );
        assert!(response_json(&response)["error"].is_string());
    }
    let response = get(
        &shared,
        "/api/file",
        "path=States%2FGBA%2Fmgba%2F%E5%AE%9D%E5%8F%AF%E6%A2%A6%2Fmissing.state",
    );
    assert_eq!(response.status, 404);
}

// ------------------------------------------------------------------ 上传

#[test]
fn upload_requires_header_and_writable() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let query = format!(
        "path={}",
        util::encode_query("States/GBA/mgba/宝可梦/resume.state")
    );

    let response = put(&shared, "/api/file", &query, b"new", false);
    assert_eq!(response.status, 403);
    assert!(body_text(&response).contains("X-Slot-Web"));

    shared.writable.store(false, Ordering::Relaxed);
    let response = put(&shared, "/api/file", &query, b"new", true);
    assert_eq!(response.status, 409);
    assert!(body_text(&response).contains("设备正在游戏中或同步中"));

    shared.writable.store(true, Ordering::Relaxed);
    let response = put(&shared, "/api/file", &query, b"new-state", true);
    assert_eq!(response.status, 200);
    let value = response_json(&response);
    assert_eq!(value["ok"], true);
    assert_eq!(value["size"], 9);
    assert_eq!(
        std::fs::read(dir.path().join("States/GBA/mgba/宝可梦/resume.state")).unwrap(),
        b"new-state"
    );
    // The response header is still required when the body is empty.
    let response = put(&shared, "/api/file", &query, b"", true);
    assert_eq!(response.status, 200);
}

#[test]
fn upload_creates_missing_directories_and_leaves_no_temp_files() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let query = format!(
        "path={}",
        util::encode_query("States/GBA/mgba/New Game/resume.state")
    );
    let response = put(&shared, "/api/file", &query, b"fresh", true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let target = dir.path().join("States/GBA/mgba/New Game/resume.state");
    assert_eq!(std::fs::read(&target).unwrap(), b"fresh");
    let leftovers: Vec<String> = std::fs::read_dir(target.parent().unwrap())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp") || name.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn upload_rejects_traversal_and_foreign_extensions() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    for query in [
        format!("path={}", util::encode_query("States/../../etc/passwd")),
        format!("path={}", util::encode_query("/etc/passwd.state")),
        format!("path={}", util::encode_query("linkSlot/Config/config.toml")),
        format!("path={}", util::encode_query("States/GBA/mgba/x.jpg")),
    ] {
        let response = put(&shared, "/api/file", &query, b"x", true);
        assert!(
            response.status == 400 || response.status == 403,
            "{query}: {}",
            body_text(&response)
        );
    }
}

#[test]
fn delete_save_requires_header_writable_and_removes_state_thumbnail() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let root = dir.path();
    let state = "States/GBA/mgba/宝可梦/resume.state";
    let query = format!("path={}", util::encode_query(state));

    let response = post_query(&shared, "/api/saves/delete", &query, false);
    assert_eq!(response.status, 403);
    assert!(root.join(state).exists());

    shared.writable.store(false, Ordering::Relaxed);
    let response = post_query(&shared, "/api/saves/delete", &query, true);
    assert_eq!(response.status, 409);
    assert!(root.join(state).exists());

    shared.writable.store(true, Ordering::Relaxed);
    let response = post_query(&shared, "/api/saves/delete", &query, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = response_json(&response);
    assert_eq!(value["ok"], true);
    assert_eq!(value["thumbnail_removed"], true);
    assert!(!root.join(state).exists());
    assert!(!root.join("States/GBA/mgba/宝可梦/resume.png").exists());
    assert!(root
        .join("States/GBA/mgba/宝可梦/2026-10-21_10-00-00.state")
        .exists());

    let battery = "Saves/GBA/宝可梦.sav";
    let query = format!("path={}", util::encode_query(battery));
    let response = post_query(&shared, "/api/saves/delete", &query, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(!root.join(battery).exists());

    let response = post_query(
        &shared,
        "/api/saves/delete",
        &format!("path={}", util::encode_query("linkSlot/Config/config.toml")),
        true,
    );
    assert!(response.status == 400 || response.status == 403);
    assert!(root.join("linkSlot/Config/cache/deadbeef.json").exists());
}

// ------------------------------------------------------------------ 云同步

#[test]
fn sync_info_shape() {
    let dir = save_fixture();
    let root = dir.path();
    write_file(
        root,
        "linkSlot/Config/cache/deadbeef.json",
        r#"{"unit":{"platform":"GBA","emulator":"mgba","game":"宝可梦"},
             "version":2,"synced_at":"2026-10-21T10:00:00Z",
             "remote":{"url":"https://nas/dav","remote_root":"/linkSlot"}}"#
            .as_bytes(),
    );
    write_file(root, "linkSlot/Config/cache/corrupt.json", b"{not json");
    let mut log = String::new();
    for index in 0..300 {
        log.push_str(&format!("log-line-{index}\n"));
    }
    write_file(root, "linkSlot/Logs/linkSlot.log", log.as_bytes());

    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(&shared, "/api/sync", "");
    assert_eq!(response.status, 200);
    let value = body_json(&response);
    assert!(value["webdav"]["url"].is_string());
    assert!(value["webdav"]["remote_root"].is_string());
    assert!(value["webdav"]["username"].is_string());
    assert!(value["webdav"]["password_set"].is_boolean());
    assert!(value["active_storage"].is_string());
    assert!(value["storages"].is_array());
    assert_eq!(value["storages"].as_array().unwrap().len(), 1);
    assert_eq!(value["storages"][0]["id"], "default");
    assert!(value["webdav"]["ca_cert"].is_string());
    assert!(value["webdav"]["insecure"].is_boolean());
    assert!(value["keep_remote"].is_boolean());
    assert_eq!(value["log_level"], "info");
    let caches = value["caches"].as_array().unwrap();
    assert_eq!(caches.len(), 1);
    assert_eq!(caches[0]["game"], "宝可梦");
    assert_eq!(caches[0]["version"], 2);
    let log_tail = value["log_tail"].as_array().unwrap();
    assert_eq!(log_tail.len(), 200);
    assert_eq!(log_tail[199], "log-line-299");
}

#[test]
fn web_upload_limit_defaults_to_512_and_is_saved_per_game_card() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(value["max_upload_mb"], 512);
    assert_eq!(value["min_upload_mb"], 1);
    assert_eq!(value["max_limit_mb"], 4096);
    // 单次请求的内存硬顶：分块上传（游戏包 / 整合包）不受它限制。
    assert_eq!(value["max_body_mb"], 256);
    // 升级包走独立磁盘流式通道，硬上限 1024 MiB（仍受普通上传设置约束），普通整包仍受 256 MiB 限制。
    assert_eq!(value["upgrade_max_mb"], 1024);
    assert_eq!(shared.upload_limit(), 512 * 1024 * 1024);

    let refused = post(
        &shared,
        "/api/settings",
        serde_json::json!({"max_upload_mb": 48}),
        false,
    );
    assert_eq!(refused.status, 403);
    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"max_upload_mb": 48}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert_eq!(body_json(&saved)["upgrade_max_mb"], 1024);
    assert!(dir.path().join("linkSlot/Config/web.toml").is_file());
    assert_eq!(shared.upload_limit(), 48 * 1024 * 1024);
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["max_upload_mb"],
        48
    );

    for bad in [
        serde_json::json!({"max_upload_mb": 0}),
        serde_json::json!({"max_upload_mb": 4097}),
    ] {
        assert_eq!(post(&shared, "/api/settings", bad, true).status, 400);
    }
}

#[test]
fn mod_permission_grants_are_subset_checked_and_saved() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let root = dir.path().join("linkSlot/mods/demo");
    std::fs::create_dir_all(root.join("actions/sync")).unwrap();
    std::fs::write(
        root.join("mod.json"),
        r#"{"schema":2,"name":"Demo","enabled":true,"permissions":["context:read","sync:run"]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("actions/sync/action.json"),
        r#"{"schema":1,"name":"Sync","timing":"manual","enabled":true}"#,
    )
    .unwrap();
    std::fs::write(root.join("actions/sync/main.lua"), "return true").unwrap();

    let info = body_json(&get(&shared, "/api/mods/permissions", "id=demo"));
    assert_eq!(info["declared"][0], "context:read", "{info}");
    let saved = post(
        &shared,
        "/api/mods/permissions",
        serde_json::json!({"id": "demo", "granted": ["context:read"]}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert_eq!(
        body_json(&get(&shared, "/api/mods/permissions", "id=demo"))["granted"][0],
        "context:read"
    );
    let bad = post(
        &shared,
        "/api/mods/permissions",
        serde_json::json!({"id": "demo", "granted": ["files:any"]}),
        true,
    );
    assert_eq!(bad.status, 400);
}

#[test]
fn the_forced_network_time_switch_is_saved_and_read_back() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(value["auto_sync_time"], true, "自动校时默认开启");
    assert_eq!(value["force_network_time"], false);
    assert_eq!(value["timezone_explicit"], false);

    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"force_network_time": true}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("linkSlot/Config/clock.toml").is_file());
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["force_network_time"],
        true
    );

    let bad = post(
        &shared,
        "/api/settings",
        serde_json::json!({"force_network_time": "yes"}),
        true,
    );
    assert_eq!(bad.status, 400);
}

#[test]
fn automatic_network_time_switch_is_saved_and_controls_forced_sync() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(value["auto_sync_time"], true, "默认开启");
    assert_eq!(value["force_network_time"], false);
    assert_eq!(
        body_json(&get(&shared, "/api/clock", ""))["auto_sync_time"],
        true
    );

    // Turning automatic time sync off is persisted and clears the dependent
    // force-timezone option.
    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"auto_sync_time": false, "force_network_time": true}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    let after = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(after["auto_sync_time"], false);
    assert_eq!(after["force_network_time"], false);
    let on_disk = crate::linkcfg::read_clock_settings(dir.path());
    assert!(!on_disk.auto_sync_time);
    assert!(!on_disk.force_network_time);
    assert_eq!(
        body_json(&get(&shared, "/api/clock", ""))["auto_sync_time"],
        false
    );

    // An older client may send only force=true: asking for forced sync means
    // automatic sync must be enabled too.
    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"force_network_time": true}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    let after = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(after["auto_sync_time"], true);
    assert_eq!(after["force_network_time"], true);

    // Switching automatic sync off again clears the override, and merely
    // switching it back on does not resurrect the previous override.
    for (auto, force, want_force) in [(false, false, false), (true, false, false)] {
        let saved = post(
            &shared,
            "/api/settings",
            serde_json::json!({"auto_sync_time": auto, "force_network_time": force}),
            true,
        );
        assert_eq!(saved.status, 200, "{}", body_text(&saved));
        let after = body_json(&get(&shared, "/api/settings", ""));
        assert_eq!(after["auto_sync_time"], auto);
        assert_eq!(after["force_network_time"], want_force);
    }

    let bad = post(
        &shared,
        "/api/settings",
        serde_json::json!({"auto_sync_time": "yes"}),
        true,
    );
    assert_eq!(bad.status, 400);
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["auto_sync_time"],
        true,
        "非法值不改变已保存设置"
    );
}

#[test]
fn the_boot_wifi_auto_connect_is_saved_for_the_next_boot() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(value["auto_connect_on_boot"], false, "默认关闭");

    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"auto_connect_on_boot": true}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    // 掌机启动时读的是 config.toml 的 [wifi] 段。
    assert!(crate::linkcfg::read(dir.path()).wifi.auto_connect_on_boot);
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["auto_connect_on_boot"],
        true
    );

    let off = post(
        &shared,
        "/api/settings",
        serde_json::json!({"auto_connect_on_boot": false}),
        true,
    );
    assert_eq!(off.status, 200, "{}", body_text(&off));
    assert!(!crate::linkcfg::read(dir.path()).wifi.auto_connect_on_boot);

    let bad = post(
        &shared,
        "/api/settings",
        serde_json::json!({"auto_connect_on_boot": "on"}),
        true,
    );
    assert_eq!(bad.status, 400);
}

#[test]
fn the_fc_no_sprite_limit_switch_is_saved_for_the_device_launch() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(value["fc_no_sprite_limit"], false, "hardware default");

    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"fc_no_sprite_limit": true}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("linkSlot/Config/core-options.txt").is_file());
    // 掌机启动游戏时读的就是这个文件。
    assert!(slot_store::fc_no_sprite_limit(dir.path()));
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["fc_no_sprite_limit"],
        true
    );

    let off = post(
        &shared,
        "/api/settings",
        serde_json::json!({"fc_no_sprite_limit": false}),
        true,
    );
    assert_eq!(off.status, 200, "{}", body_text(&off));
    assert!(!slot_store::fc_no_sprite_limit(dir.path()));

    let bad = post(
        &shared,
        "/api/settings",
        serde_json::json!({"fc_no_sprite_limit": "on"}),
        true,
    );
    assert_eq!(bad.status, 400);
}

#[test]
fn the_host_mode_fps_switch_defaults_off_and_is_saved_for_the_next_launch() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(
        value["host_show_fps"], false,
        "host FPS overlay is off by default"
    );

    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"host_show_fps": true}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert_eq!(body_json(&saved)["host_show_fps"], true);
    assert!(dir.path().join("linkSlot/Config/host.toml").is_file());
    // `linkslot --host` reads this file when host mode starts.
    assert!(crate::host_settings::show_fps(dir.path()));
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["host_show_fps"],
        true
    );

    let bad = post(
        &shared,
        "/api/settings",
        serde_json::json!({"host_show_fps": "on"}),
        true,
    );
    assert_eq!(bad.status, 400);
    assert!(
        crate::host_settings::show_fps(dir.path()),
        "rejected write changed the file"
    );

    let off = post(
        &shared,
        "/api/settings",
        serde_json::json!({"host_show_fps": false}),
        true,
    );
    assert_eq!(off.status, 200, "{}", body_text(&off));
    assert!(!crate::host_settings::show_fps(dir.path()));
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["host_show_fps"],
        false
    );
}

#[test]
fn the_console_picture_aspect_is_saved_for_the_next_launch() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(value["picture_aspect"], "4:3", "the CRT fill is the default");
    // 页面靠这个判断要不要显示那个选项（只有 4:3 的屏才有意义）。
    assert_eq!(value["canvas"]["width"], 720);
    assert_eq!(value["canvas"]["height"], 480);

    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({"picture_aspect": "8:7"}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("linkSlot/Config/picture_aspect.txt").is_file());
    // 掌机开局时读的就是这个文件。
    assert_eq!(
        crate::picture_aspect::read(dir.path()),
        crate::picture_aspect::ConsoleAspect::Pixel
    );
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["picture_aspect"],
        "8:7"
    );

    let back = post(
        &shared,
        "/api/settings",
        serde_json::json!({"picture_aspect": "4:3"}),
        true,
    );
    assert_eq!(back.status, 200, "{}", body_text(&back));
    assert_eq!(
        crate::picture_aspect::read(dir.path()),
        crate::picture_aspect::ConsoleAspect::Crt
    );

    let bad = post(
        &shared,
        "/api/settings",
        serde_json::json!({"picture_aspect": "16:9"}),
        true,
    );
    assert_eq!(bad.status, 400, "{}", body_text(&bad));
}

#[test]
fn fastrom_cache_setting_defaults_on_and_disabling_removes_saved_cache() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(
        value["fastrom_cache"], true,
        "Fast-Resume sparse cache is on by default"
    );

    let cache = dir
        .path()
        .join(slot_card_ops::settings::FASTROM_CACHE_REL);
    std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
    std::fs::write(&cache, b"saved cache").unwrap();
    std::fs::write(cache.with_extension("tmp"), b"partial").unwrap();
    let off = post(
        &shared,
        "/api/settings",
        serde_json::json!({"fastrom_cache": false}),
        true,
    );
    assert_eq!(off.status, 200, "{}", body_text(&off));
    assert_eq!(body_json(&off)["fastrom_cache"], false);
    assert!(!slot_card_ops::settings::fastrom_cache(dir.path()));
    assert!(!cache.exists(), "disabling removes the cached image");
    assert!(!cache.with_extension("tmp").exists());
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["fastrom_cache"],
        false
    );

    let on = post(
        &shared,
        "/api/settings",
        serde_json::json!({"fastrom_cache": true}),
        true,
    );
    assert_eq!(on.status, 200, "{}", body_text(&on));
    assert_eq!(body_json(&on)["fastrom_cache"], true);
    assert!(slot_card_ops::settings::fastrom_cache(dir.path()));

    let bad = post(
        &shared,
        "/api/settings",
        serde_json::json!({"fastrom_cache": "yes"}),
        true,
    );
    assert_eq!(bad.status, 400);
    assert!(
        slot_card_ops::settings::fastrom_cache(dir.path()),
        "rejected write must not change the saved setting"
    );
}

#[test]
fn the_clock_endpoint_queues_a_validated_request() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let value = body_json(&get(&shared, "/api/clock", ""));
    assert!(value["utc"].as_i64().unwrap() > 0);
    assert!(value["offset_min"].is_i64());

    // Missing header, read-only device, bad offset and valid request.
    let no_header = post(
        &shared,
        "/api/clock",
        serde_json::json!({"utc": 1_700_000_000, "offset_min": 480}),
        false,
    );
    assert_eq!(no_header.status, 403);
    shared.writable.store(false, Ordering::Relaxed);
    let readonly = post(
        &shared,
        "/api/clock",
        serde_json::json!({"utc": 1_700_000_000, "offset_min": 480}),
        true,
    );
    assert_eq!(readonly.status, 409);
    shared.writable.store(true, Ordering::Relaxed);
    let bad_offset = post(
        &shared,
        "/api/clock",
        serde_json::json!({"utc": 1_700_000_000, "offset_min": 4800}),
        true,
    );
    assert_eq!(bad_offset.status, 400);
    let queued = post(
        &shared,
        "/api/clock",
        serde_json::json!({"utc": 1_700_000_000, "offset_min": 480}),
        true,
    );
    assert_eq!(queued.status, 200, "{}", body_text(&queued));
    assert_eq!(
        shared.clock_request.lock().unwrap().take(),
        Some((1_700_000_000, 480))
    );
}

#[test]
fn the_i18n_endpoint_follows_the_language_file() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let value = body_json(&get(&shared, "/api/i18n", ""));
    assert_eq!(
        value["language"], "zh-CN",
        "a card without the file is Chinese"
    );
    assert_eq!(value["strings"]["device.quick.label.language"], "语言");

    // The device writes the file; the page must follow without a restart.
    slot_store::write_language(dir.path(), slot_i18n::Language::EnUs).unwrap();
    let value = body_json(&get(&shared, "/api/i18n", ""));
    assert_eq!(value["language"], "en-US");
    assert_eq!(value["strings"]["device.quick.label.language"], "Language");
    assert_eq!(
        value["strings"].as_object().unwrap().len(),
        slot_i18n::len(slot_i18n::Language::EnUs),
        "the page gets the whole table, not a per-page slice"
    );
    // The management page needs its own domain, or every label falls back.
    let strings = value["strings"].as_object().unwrap();
    let web = strings.keys().filter(|key| key.starts_with("web.")).count();
    assert!(web > 100, "only {web} web.* keys reached the page");
}

#[test]
fn the_i18n_endpoint_can_preview_a_language_and_rejects_unknown_codes() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let value = body_json(&get(&shared, "/api/i18n", "lang=en_US"));
    assert_eq!(value["language"], "en-US");
    assert_eq!(
        value["strings"]["device.quick.value.language_en"],
        "English"
    );

    let refused = get(&shared, "/api/i18n", "lang=fr-FR");
    assert_eq!(refused.status, 400);
    let message = body_json(&refused)["error"].as_str().unwrap().to_string();
    assert!(message.contains("fr-FR"), "{message}");
}

#[test]
fn api_errors_follow_the_language_file() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let missing = get(&shared, "/api/does-not-exist", "");
    assert_eq!(missing.status, 404);
    assert!(body_text(&missing).contains("接口不存在"));

    slot_store::write_language(dir.path(), slot_i18n::Language::EnUs).unwrap();

    let missing = get(&shared, "/api/does-not-exist", "");
    assert_eq!(missing.status, 404);
    assert!(
        body_text(&missing).contains("Unknown API route"),
        "{}",
        body_text(&missing)
    );

    let settings = post(
        &shared,
        "/api/settings",
        serde_json::json!({ "language": "en-US" }),
        false,
    );
    assert_eq!(settings.status, 403);
    assert!(
        body_text(&settings).contains("X-Slot-Web: 1"),
        "{}",
        body_text(&settings)
    );

    let bad_rom = get(&shared, "/api/play/rom", "rom=not-a-game");
    assert_eq!(bad_rom.status, 400);
    assert!(
        body_text(&bad_rom).contains("Only ROMs under Games/"),
        "{}",
        body_text(&bad_rom)
    );

    // A deep file-browser error still has a Chinese detail internally; English
    // mode gets the generic translated error instead of leaking it.
    let deep = get(&shared, "/api/files", "path=..");
    assert_eq!(deep.status, 400, "{}", body_text(&deep));
    let deep_error = body_json(&deep)["error"].as_str().unwrap_or("").to_string();
    assert!(
        !deep_error
            .chars()
            .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
        "{deep_error}"
    );
    assert!(deep_error.contains("Request failed"), "{deep_error}");
}

#[test]
fn status_reports_developer_mode_from_the_saved_setting() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    assert_eq!(
        body_json(&get(&shared, "/api/status", ""))["developer_mode"],
        false
    );

    shared.set_developer_mode(true);
    assert_eq!(
        body_json(&get(&shared, "/api/status", ""))["developer_mode"],
        true
    );

    crate::linkcfg::write_developer_mode(dir.path(), true).unwrap();
    let restarted = test_support::test_shared(dir.path().to_path_buf());
    assert_eq!(
        body_json(&get(&restarted, "/api/status", ""))["developer_mode"],
        true
    );
}

#[test]
fn the_web_page_can_read_and_set_the_language() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let value = body_json(&get(&shared, "/api/settings", ""));
    assert_eq!(value["language"], "zh-CN");
    let codes: Vec<&str> = value["languages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["zh-CN", "en-US"]);

    // Writes need the page's header, like every other mutating endpoint.
    let refused = post(
        &shared,
        "/api/settings",
        serde_json::json!({ "language": "en-US" }),
        false,
    );
    assert_eq!(refused.status, 403);
    assert_eq!(
        slot_store::read_language(dir.path()),
        slot_i18n::Language::ZhCn
    );

    let saved = post(
        &shared,
        "/api/settings",
        serde_json::json!({ "language": "en-US" }),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert_eq!(body_json(&saved)["language"], "en-US");
    assert!(dir.path().join("linkSlot/Config/language.txt").is_file());
    assert_eq!(
        slot_store::read_language(dir.path()),
        slot_i18n::Language::EnUs
    );

    // Changing the language must not disturb the upload ceiling.
    assert_eq!(
        body_json(&get(&shared, "/api/settings", ""))["max_upload_mb"],
        512
    );
}

#[test]
fn an_unknown_language_from_the_page_is_refused() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let refused = post(
        &shared,
        "/api/settings",
        serde_json::json!({ "language": "fr-FR" }),
        true,
    );
    assert_eq!(refused.status, 400);
    let message = body_json(&refused)["error"].as_str().unwrap().to_string();
    assert!(message.contains("fr-FR"), "{message}");
    assert!(!dir.path().join("linkSlot/Config/language.txt").exists());
}

#[test]
fn an_empty_settings_body_is_refused_and_writes_nothing() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    for body in [serde_json::json!({}), serde_json::json!({ "unrelated": 1 })] {
        let refused = post(&shared, "/api/settings", body.clone(), true);
        assert_eq!(refused.status, 400, "{body}");
        // The message must say "nothing to save", not "language is missing":
        // an empty body never mentioned a language.
        let message = body_json(&refused)["error"].as_str().unwrap().to_string();
        assert!(
            message.contains("没有任何可保存"),
            "wrong message for {body}: {message}"
        );
    }
    assert!(!dir.path().join("linkSlot/Config/language.txt").exists());
    assert!(!dir.path().join("linkSlot/Config/web.toml").exists());

    // A `language` field of the wrong JSON type is still a client error, but a
    // different one: the value is missing rather than unrecognised.
    let refused = post(
        &shared,
        "/api/settings",
        serde_json::json!({ "language": 5 }),
        true,
    );
    assert_eq!(refused.status, 400);
    let message = body_json(&refused)["error"].as_str().unwrap().to_string();
    assert!(message.contains("language"), "{message}");
}

#[test]
fn log_level_can_be_changed_from_the_web_page() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post(
        &shared,
        "/api/log/level",
        serde_json::json!({ "level": "debug" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        crate::linkcfg::read_log_level(dir.path()),
        crate::linkcfg::LogLevel::Debug
    );
    let value = body_json(&get(&shared, "/api/sync", ""));
    assert_eq!(value["log_level"], "debug");

    let response = post(
        &shared,
        "/api/log/level",
        serde_json::json!({ "level": "verbose" }),
        true,
    );
    assert_eq!(response.status, 400);
}

#[test]
fn sync_test_is_guarded_like_the_other_write_endpoints() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post(&shared, "/api/sync/test", serde_json::json!({}), false);
    assert_eq!(response.status, 403);
    shared.writable.store(false, Ordering::Relaxed);
    let response = post(&shared, "/api/sync/test", serde_json::json!({}), true);
    assert_eq!(response.status, 409);
}

#[test]
fn sync_migrate_is_guarded_like_the_other_write_endpoints() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post(&shared, "/api/sync/migrate", serde_json::json!({}), false);
    assert_eq!(response.status, 403);
    shared.writable.store(false, Ordering::Relaxed);
    let response = post(&shared, "/api/sync/migrate", serde_json::json!({}), true);
    assert_eq!(response.status, 409);
}

#[test]
fn sync_profile_reports_the_engine_answer_or_fails_to_start_it() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = get(&shared, "/api/sync/profile", "");
    let value = body_json(&response);
    // Without the aarch64 card scripts the host cannot always spawn the engine;
    // either way the endpoint must answer instead of panicking.
    assert!(
        response.status == 500 || value.get("ok").is_some(),
        "unexpected profile reply: {value}"
    );
}

#[test]
fn sync_config_and_run_are_guarded() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let body = serde_json::json!({ "url": "https://nas/dav", "remote_root": "/linkSlot" });

    let response = post(&shared, "/api/sync/config", body.clone(), false);
    assert_eq!(response.status, 403);
    shared.writable.store(false, Ordering::Relaxed);
    let response = post(&shared, "/api/sync/config", body.clone(), true);
    assert_eq!(response.status, 409);
    shared.writable.store(true, Ordering::Relaxed);
    // Validation happens before linkcfg is touched.
    let response = post(
        &shared,
        "/api/sync/config",
        serde_json::json!({ "url": "ftp://bad" }),
        true,
    );
    assert_eq!(response.status, 400);
    assert!(body_text(&response).contains("http://"));

    let response = post(&shared, "/api/sync/run", serde_json::json!({}), true);
    assert_eq!(response.status, 400);
    let response = post(
        &shared,
        "/api/sync/run",
        serde_json::json!({ "platform": "GBA", "emulator": "mgba", "game": "a/b" }),
        true,
    );
    assert_eq!(response.status, 400);
}

#[cfg(unix)]
#[test]
fn sync_run_reports_conflict_exit_code() {
    let dir = save_fixture();
    let root = dir.path();
    write_file(
        root,
        "System/linkSlot/shell/linkslot.sh",
        b"#!/bin/sh\necho 'LINKSLOT_CONFLICT=1'\necho 'conflict detected' >&2\nexit 2\n",
    );
    let shared = test_support::test_shared(root.to_path_buf());
    let response = post(
        &shared,
        "/api/sync/run",
        serde_json::json!({ "platform": "GBA", "emulator": "mgba", "game": "宝可梦" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["ok"], false);
    assert_eq!(value["code"], 2);
    assert!(value["hint"].as_str().unwrap().contains("冲突"));

    write_file(
        root,
        "System/linkSlot/shell/linkslot.sh",
        b"#!/bin/sh\necho RESULT=ok\nexit 0\n",
    );
    let response = post(
        &shared,
        "/api/sync/run",
        serde_json::json!({ "platform": "GBA", "emulator": "mgba", "game": "宝可梦" }),
        true,
    );
    let value = body_json(&response);
    assert_eq!(value["ok"], true);
    assert_eq!(value["code"], 0);
}

// ------------------------------------------------------------------ 网络

#[test]
fn crypto_endpoints_round_trip_and_reject_wrong_keys() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let encrypted = post(
        &shared,
        "/api/crypto/encrypt",
        serde_json::json!({"text": "secret"}),
        true,
    );
    assert_eq!(encrypted.status, 200, "{}", body_text(&encrypted));
    let token = body_json(&encrypted)["token"].as_str().unwrap().to_string();
    let decrypted = post(
        &shared,
        "/api/crypto/decrypt",
        serde_json::json!({"token": token}),
        true,
    );
    assert_eq!(decrypted.status, 200, "{}", body_text(&decrypted));
    assert_eq!(body_json(&decrypted)["text"], "secret");

    let wrong = post(
        &shared,
        "/api/crypto/decrypt",
        serde_json::json!({"token": token, "key": "wrong-passphrase"}),
        true,
    );
    assert_eq!(wrong.status, 400);
}

#[test]
fn backdrop_upload_is_scoped_and_can_be_deleted() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAFUlEQVR4nGMUkdP4z4AHMOGTHD4KAGhbAWkfkDthAAAAAElFTkSuQmCC")
        .unwrap();
    let saved = put(&shared, "/api/backdrops", "platform=GBA", &png, true);
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("linkSlot/Backdrops/gba.png").is_file());
    let list = body_json(&get(&shared, "/api/backdrops", ""));
    let gba = list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["platform"] == "GBA")
        .unwrap();
    assert_eq!(gba["configured"], true);

    let removed = post(
        &shared,
        "/api/backdrops/delete",
        serde_json::json!({"platform": "GBA"}),
        true,
    );
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
    assert!(!dir.path().join("linkSlot/Backdrops/gba.png").exists());
}

fn tiny_png() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAFUlEQVR4nGMUkdP4z4AHMOGTHD4KAGhbAWkfkDthAAAAAElFTkSuQmCC")
        .unwrap()
}

fn png_4x3() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAYAAAD+Bd/7AAAAFUlEQVR4nGP8z8DQwIAHMOGTHCwKACq0AYu5g3q4AAAAAElFTkSuQmCC")
        .unwrap()
}

fn png_1x1() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAEUlEQVR4nGNgYGD4TwCPBAUAgkg/weiby3kAAAAASUVORK5CYII=")
        .unwrap()
}

fn png_16x9() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAYAAAA7KqwyAAAAGklEQVR4nGNkYPjfwEABYKJE86gBEDAMAhEAfUEBkeh8HyQAAAAASUVORK5CYII=")
        .unwrap()
}

#[test]
fn every_backdrop_can_be_restored_to_the_default() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let png = tiny_png();
    for platform in ["GBA", "GB"] {
        let saved = put(
            &shared,
            "/api/backdrops",
            &format!("platform={platform}"),
            &png,
            true,
        );
        assert_eq!(saved.status, 200, "{}", body_text(&saved));
    }
    let reset = post(&shared, "/api/backdrops/reset", serde_json::json!({}), true);
    assert_eq!(reset.status, 200, "{}", body_text(&reset));
    assert!(!dir.path().join("linkSlot/Backdrops/gba.png").exists());
    assert!(!dir.path().join("linkSlot/Backdrops/gb.png").exists());
    let list = body_json(&get(&shared, "/api/backdrops", ""));
    assert!(list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["configured"] == false));
}

#[test]
fn a_screen_overlay_can_be_uploaded_and_removed() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let saved = put(&shared, "/api/bezel", "", &png_4x3(), true);
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("linkSlot/Bezel/8x6.png").is_file());
    let info = body_json(&get(&shared, "/api/bezel", ""));
    assert_eq!(info["configured"], true);
    assert_eq!(info["width"], 8);
    assert_eq!(info["height"], 6);
    let removed = post(&shared, "/api/bezel/delete", serde_json::json!({}), true);
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
    assert!(!dir.path().join("linkSlot/Bezel/8x6.png").exists());
    assert_eq!(
        body_json(&get(&shared, "/api/bezel", ""))["configured"],
        false
    );
}

#[test]
fn a_square_screen_overlay_is_accepted_for_the_1x1_panel() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let saved = put(&shared, "/api/bezel", "", &png_1x1(), true);
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("linkSlot/Bezel/8x8.png").is_file());
    let info = body_json(&get(&shared, "/api/bezel", ""));
    assert_eq!(info["configured"], true);
    assert_eq!(info["width"], 8);
    assert_eq!(info["height"], 8);
    let removed = post(&shared, "/api/bezel/delete", serde_json::json!({}), true);
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
}

#[test]
fn an_overlay_that_is_neither_4x3_nor_1x1_is_refused() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let refused = put(&shared, "/api/bezel", "", &png_16x9(), true);
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
    assert!(!dir.path().join("linkSlot/Bezel").exists());
}

#[test]
fn a_non_png_screen_overlay_is_refused() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let refused = put(&shared, "/api/bezel", "", b"GIF89a not a png", true);
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
    assert!(!dir.path().join("linkSlot/Bezel").exists());
}

/// A valid, opaque PNG of exactly `w`×`h`, for the canvas-sized mask tests.
fn png_of(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            rgba.extend_from_slice(&if edge { [255, 0, 0, 255] } else { [0, 0, 0, 0] });
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgba).unwrap();
    }
    out
}

/// 上传电池存档 → `Saves/<平台>/<stem>.sav`。
#[test]
fn a_battery_save_lands_where_the_device_reads_it() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/saves/upload",
        "platform=GBA&stem=%E5%AE%9D%E5%8F%AF%E6%A2%A6&kind=sav",
        b"battery-bytes",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["kind"], "sav");
    assert_eq!(
        std::fs::read(dir.path().join("Saves/GBA/宝可梦.sav")).expect("the battery save"),
        b"battery-bytes"
    );
    // 存档页也能看到它。
    let units = response_json(&get(&shared, "/api/saves", ""));
    let unit = units["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["game"] == "宝可梦")
        .expect("the unit");
    assert_eq!(unit["battery"][0]["name"], "宝可梦.sav", "{unit}");
}

/// 上传即时存档 → `States/<平台>/<核心>/<stem>/<stamp>.state`。
#[test]
fn a_state_save_lands_in_the_cores_ring() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post_bytes(
        &shared,
        "/api/saves/upload",
        "platform=GBA&stem=%E5%AE%9D%E5%8F%AF%E6%A2%A6&kind=state",
        b"state-bytes",
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let body = response_json(&response);
    assert_eq!(body["kind"], "state");
    let stamp = body["stamp"].as_str().expect("a stamp");
    let path = dir
        .path()
        .join("States")
        .join("GBA")
        .join(body["path"].as_str().unwrap().split('/').nth(2).unwrap())
        .join("宝可梦")
        .join(format!("{stamp}.state"));
    assert_eq!(std::fs::read(&path).expect("the state file"), b"state-bytes");
    assert!(crate::web::saves::is_stamp(stamp), "the stamp shape: {stamp}");
}

/// 上传的即时存档时间戳用卡里的本地墙钟（`slot.state` 的时区偏移，默认 +480），
/// 和掌机 `wall_secs()` 同一口径，不能是 UTC（否则在中国时区会比掌机新存的档差 8 小时）。
#[test]
fn an_uploaded_state_uses_the_cards_local_clock_not_utc() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let local_secs = || -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + 480 * 60
    };
    let before = local_secs();
    let response = post_bytes(
        &shared,
        "/api/saves/upload",
        "platform=GBA&stem=%E5%AE%9D%E5%8F%AF%E6%A2%A6&kind=state",
        b"state-bytes",
        true,
    );
    let after = local_secs();
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let body = response_json(&response);
    let stamp = body["stamp"].as_str().expect("a stamp");
    let secs = slot_store::parse_stamp(stamp).unwrap_or_else(|| panic!("bad stamp {stamp}"));
    assert!(
        secs >= before && secs <= after,
        "{stamp} is not local wall clock ({before}..{after})"
    );
}

/// 相册里已有云同步回来、时间戳比本机时钟靠前的即时存档时，新上传的档必须排在它后面
/// （字符串倒序第一），否则快速读档永远读到那份云端档、新档还会先被淘汰。
#[test]
fn an_uploaded_state_sorts_after_a_synced_state_from_the_future() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let upload = || {
        post_bytes(
            &shared,
            "/api/saves/upload",
            "platform=GBA&stem=%E5%AE%9D%E5%8F%AF%E6%A2%A6&kind=state",
            b"state-bytes",
            true,
        )
    };
    let first = response_json(&upload());
    let first_path = first["path"].as_str().expect("a path").to_string();
    let states_dir = first_path.rsplit_once('/').expect("a file name").0.to_string();
    let future = "2099-01-01_00-00-00";
    std::fs::write(
        dir.path().join(&states_dir).join(format!("{future}.state")),
        b"cloud-state",
    )
    .unwrap();

    let response = upload();
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let second = response_json(&response);
    let stamp = second["stamp"].as_str().expect("a stamp");
    assert_eq!(stamp, "2099-01-01_00-00-01");
    assert_eq!(
        std::fs::read(dir.path().join(second["path"].as_str().unwrap())).unwrap(),
        b"state-bytes"
    );
    // 既有的同步档没被覆盖。
    assert_eq!(
        std::fs::read(dir.path().join(&states_dir).join(format!("{future}.state"))).unwrap(),
        b"cloud-state"
    );
}

/// 游戏不存在 / 未知类型 / 想爬目录，一律拒绝，不写任何文件。
#[test]
fn a_save_upload_refuses_unknown_games_and_bad_names() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    for query in [
        "platform=GBA&stem=nosuchgame&kind=sav",
        "platform=GBA&stem=%E5%AE%9D%E5%8F%AF%E6%A2%A6&kind=zip",
        "platform=GBA&stem=..%2Fevil&kind=sav",
        "platform=GBA&stem=%E5%AE%9D%E5%8F%AF%E6%A2%A6",
    ] {
        let response = post_bytes(&shared, "/api/saves/upload", query, b"x", true);
        assert!(
            response.status >= 400,
            "{query} was accepted: {}",
            body_text(&response)
        );
    }
    assert!(!dir.path().join("Saves/GBA/evil.sav").exists());
}

/// 写一份最小的街机平台包记录（两台机种 + 一个真在卡上的核心），
/// `platform_packs::active` 才会点亮 ARCADE / NEOGEO。
fn install_arcade_pack(root: &std::path::Path) {
    let record = root.join("linkSlot/Config/packs");
    std::fs::create_dir_all(&record).unwrap();
    std::fs::write(
        record.join("installed.json"),
        br#"[{"id":"arcade-neogeo","kind":"platform","name":"Arcade","version":"1.0.0",
             "installed_at":1700000000,"platforms":["arcade","neogeo"],"cores":["fbneo"],"files":[]}]"#,
    )
    .unwrap();
    let core = root.join("System/linkSlot/cores/fbneo/fbneo_libretro.so");
    std::fs::create_dir_all(core.parent().unwrap()).unwrap();
    std::fs::write(core, b"\x7fELF fake").unwrap();
}

/// 「添加游戏」的机种列表跟着已装平台包走：没装街机包就不给 Arcade / NeoGeo。
#[test]
fn the_add_game_platforms_follow_the_installed_packs() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (720, 480));
    let shared = &server.shared;
    let hosted = |shared: &std::sync::Arc<Shared>| -> Vec<String> {
        body_json(&get(shared, "/api/settings", ""))["hosted_platforms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        hosted(shared).is_empty(),
        "a console-only card must not offer arcade platforms in 添加游戏"
    );

    install_arcade_pack(dir.path());
    // 名字必须和「添加游戏」下拉框的 value 对得上（`Platform::dir_name`）。
    assert_eq!(hosted(shared), vec!["Arcade", "NeoGeo"]);
}

/// 街机 / NeoGeo 的遮罩页只在装了平台包时给出来。
#[test]
fn the_arcade_mask_rows_appear_only_with_the_platform_pack() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (720, 480));
    let shared = &server.shared;
    let platforms = |shared: &std::sync::Arc<Shared>| -> Vec<String> {
        body_json(&get(shared, "/api/masks", ""))["platforms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["platform"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        platforms(&shared),
        vec!["FC", "GB", "GBC", "SFC", "GBA", "MD"],
        "a console-only card must not offer arcade masks"
    );

    // 装一份平台包记录：街机 + NeoGeo 出现，并且带着画面矩形。
    install_arcade_pack(dir.path());
    let rows = platforms(&shared);
    assert!(rows.contains(&"ARCADE".to_string()), "{rows:?}");
    assert!(rows.contains(&"NEOGEO".to_string()), "{rows:?}");
    let list = body_json(&get(&shared, "/api/masks", ""));
    let arcade = list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["platform"] == "ARCADE")
        .unwrap();
    assert!(arcade["game"]["w"].as_f64().unwrap() > 0.0, "{arcade}");
}

/// 装了街机包时，ARCADE / NEOGEO 的遮罩和六台主机一样能传、能列、能删；
/// 文件写进设备端扫描的 `Overlay/ARCADE`、`Overlay/NEOGEO`。
#[test]
fn arcade_and_neogeo_masks_take_uploads() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (64, 48));
    let shared = &server.shared;
    let body = png_of(64, 48);

    // 没装包：机种列表里没有这两台，写接口和列表走同一道门。
    let refused = put(
        shared,
        "/api/masks",
        "platform=ARCADE&name=Arcade01.png",
        &body,
        true,
    );
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
    let message = body_json(&refused)["error"].as_str().unwrap().to_string();
    assert!(message.contains("平台包"), "unexpected error: {message}");
    assert!(!dir.path().join("Overlay/ARCADE").exists());

    install_arcade_pack(dir.path());

    for platform in ["ARCADE", "NEOGEO"] {
        let query = format!("platform={platform}&name={platform}01.png");
        let saved = put(shared, "/api/masks", &query, &body, true);
        assert_eq!(saved.status, 200, "{}", body_text(&saved));
        assert!(
            dir.path()
                .join(format!("Overlay/{platform}/{platform}01.png"))
                .is_file(),
            "{platform} mask did not land in Overlay/{platform}"
        );
    }

    let list = body_json(&get(shared, "/api/masks", ""));
    let rows = list["platforms"].as_array().unwrap();
    for platform in ["ARCADE", "NEOGEO"] {
        let row = rows
            .iter()
            .find(|row| row["platform"] == platform)
            .unwrap_or_else(|| panic!("{platform} missing from the mask list: {list}"));
        assert_eq!(row["masks"][0]["name"], format!("{platform}01.png"));
        // 设备端还没选过，`selected` 是 无。
        assert_eq!(row["selected"], serde_json::Value::Null);
        assert!(row["game"]["w"].as_f64().unwrap() > 0.0, "{row}");
    }

    // 删除同样落在平台包目录里，不影响另一台。
    let removed = post(
        shared,
        "/api/masks/delete",
        serde_json::json!({ "platform": "NEOGEO", "name": "NEOGEO01.png" }),
        true,
    );
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
    assert!(!dir.path().join("Overlay/NEOGEO/NEOGEO01.png").exists());
    assert!(dir.path().join("Overlay/ARCADE/ARCADE01.png").is_file());
}

/// 设备端已经选过的街机遮罩要在列表里显示为「已选中」——`slot.state` 的
/// `arcade_mask` / `neogeo_mask` 和六台主机同一套解析。
#[test]
fn the_selected_arcade_mask_is_reported_back() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (64, 48));
    let shared = &server.shared;
    install_arcade_pack(dir.path());
    write_file(dir.path(), "Overlay/ARCADE/CRT.png", &png_of(64, 48));
    let mut state = slot_store::SlotState::default();
    state.arcade_mask = Some("CRT.png".to_string());
    slot_store::write_slot_state(dir.path(), &state).unwrap();

    let list = body_json(&get(shared, "/api/masks", ""));
    let arcade = list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["platform"] == "ARCADE")
        .unwrap();
    assert_eq!(arcade["selected"], "CRT.png", "{arcade}");
}

#[test]
fn a_mask_is_uploaded_per_machine_and_listed_back() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (64, 48));
    let shared = &server.shared;
    let body = png_of(64, 48);
    let saved = put(
        &shared,
        "/api/masks",
        "platform=GBA&name=My%20GBA.png",
        &body,
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("Overlay/GBA/My GBA.png").is_file());

    let list = body_json(&get(&shared, "/api/masks", ""));
    assert_eq!(list["canvas"]["width"], 64);
    assert_eq!(list["canvas"]["height"], 48);
    let rows = list["platforms"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    let gba = rows.iter().find(|row| row["platform"] == "GBA").unwrap();
    assert_eq!(gba["masks"][0]["name"], "My GBA.png");
    assert_eq!(gba["selected"], serde_json::Value::Null);
    // 预览用的画面矩形由服务端按实机规则给出（以前 Web 端自己写死比例表，
    // FC 按 8:7 画、实机按 4:3 出，遮罩对不上）。
    for row in rows {
        let game = &row["game"];
        assert!(game["w"].as_f64().unwrap() > 0.0, "{row}");
        assert!(game["h"].as_f64().unwrap() > 0.0, "{row}");
        assert!(
            game["x"].as_f64().unwrap() + game["w"].as_f64().unwrap() <= 64.0 + 0.5,
            "{row}: the preview rect leaves the canvas"
        );
    }
    // 这块测试画布是 4:3，FC 默认就是 4:3 铺满。
    let fc = rows.iter().find(|row| row["platform"] == "FC").unwrap();
    assert_eq!(fc["game"]["w"], 64.0, "{fc}");
    assert_eq!(fc["game"]["h"], 48.0, "{fc}");
    // Uploading twice under the same name replaces it, it does not duplicate.
    let again = put(&shared, "/api/masks", "platform=GBA&name=My%20GBA.png", &body, true);
    assert_eq!(again.status, 200, "{}", body_text(&again));
    let rows = body_json(&get(&shared, "/api/masks", ""))["platforms"]
        .as_array()
        .unwrap()
        .clone();
    let gba = rows.iter().find(|row| row["platform"] == "GBA").unwrap();
    assert_eq!(gba["masks"].as_array().unwrap().len(), 1);

    let removed = post(
        &shared,
        "/api/masks/delete",
        serde_json::json!({ "platform": "GBA", "name": "My GBA.png" }),
        true,
    );
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
    assert!(!dir.path().join("Overlay/GBA/My GBA.png").exists());
}

#[test]
fn a_mask_must_match_the_canvas_exactly() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (64, 48));
    let shared = &server.shared;
    // A 32×24 picture has the right 4:3 aspect but the wrong size: it would be
    // stretched on the device, so the upload is refused.
    let refused = put(&shared, "/api/masks", "platform=FC&name=Small.png", &png_of(32, 24), true);
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
    assert!(body_text(&refused).contains("64×48"));
    assert!(!dir.path().join("Overlay/FC/Small.png").exists());
    let refused = put(&shared, "/api/masks", "platform=FC&name=Small.png", b"not a png", true);
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
}

#[test]
fn a_mask_name_cannot_escape_its_machine_directory() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (64, 48));
    let shared = &server.shared;
    let saved = put(
        &shared,
        "/api/masks",
        "platform=GB&name=..%2F..%2Fescape.png",
        &png_of(64, 48),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("Overlay/GB/escape.png").is_file());
    assert!(!dir.path().join("escape.png").exists());
    assert!(!dir.path().join("Overlay/escape.png").exists());

    for platform in ["arcade", "", "nope"] {
        let refused = put(
            &shared,
            "/api/masks",
            &format!("platform={platform}&name=A.png"),
            &png_of(64, 48),
            true,
        );
        assert_eq!(refused.status, 400, "platform {platform:?} was accepted");
    }
}

#[test]
fn a_mask_upload_needs_the_slot_header() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (64, 48));
    let refused = put(
        &server.shared,
        "/api/masks",
        "platform=FC&name=A.png",
        &png_of(64, 48),
        false,
    );
    assert_eq!(refused.status, 403, "{}", body_text(&refused));
    assert!(!dir.path().join("Overlay/FC/A.png").exists());
}

/// 自定义画面窗口：`GET /api/masks` 报能力与每张遮罩的窗口，`PUT` 带 `picture`
/// 落 sidecar、不带则清除。画布取 128×96，好放一个真正小于画布的窗口。
#[test]
fn mask_picture_windows_round_trip_and_clear() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (128, 96));
    let shared = &server.shared;
    let body = png_of(128, 96);

    // 没传过窗口时：六台卡带机都支持，遮罩列表为空；装了街机包后 ARCADE 不支持。
    let list = body_json(&get(&shared, "/api/masks", ""));
    for row in list["platforms"].as_array().unwrap() {
        assert_eq!(row["window_supported"], true, "{row}");
    }
    install_arcade_pack(dir.path());
    let list = body_json(&get(&shared, "/api/masks", ""));
    let rows = list["platforms"].as_array().unwrap();
    for platform in ["ARCADE", "NEOGEO"] {
        let row = rows.iter().find(|row| row["platform"] == platform).unwrap();
        assert_eq!(row["window_supported"], false, "{row}");
    }

    let saved = put(
        &shared,
        "/api/masks",
        "platform=GBA&name=My%20GBA.png&picture=8,4,112,84",
        &body,
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    let saved = body_json(&saved);
    assert_eq!(saved["picture"]["x"], 8);
    assert_eq!(saved["picture"]["y"], 4);
    assert_eq!(saved["picture"]["w"], 112);
    assert_eq!(saved["picture"]["h"], 84);
    assert!(dir.path().join("Overlay/GBA/My GBA.json").is_file());
    assert_eq!(
        crate::mask_window::read(
            &dir.path().join("Overlay/GBA"),
            "My GBA.png",
            (128, 96)
        ),
        Some(crate::mask_window::Picture {
            x: 8,
            y: 4,
            w: 112,
            h: 84
        })
    );

    let list = body_json(&get(&shared, "/api/masks", ""));
    let gba = list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["platform"] == "GBA")
        .unwrap();
    assert_eq!(gba["masks"][0]["picture"]["x"], 8, "{gba}");
    assert_eq!(gba["masks"][0]["picture"]["h"], 84, "{gba}");

    // 老前端 / 恢复自动：不带 picture 再保存同名遮罩，窗口被清掉。
    let cleared = put(
        &shared,
        "/api/masks",
        "platform=GBA&name=My%20GBA.png",
        &body,
        true,
    );
    assert_eq!(cleared.status, 200, "{}", body_text(&cleared));
    assert!(body_json(&cleared)["picture"].is_null());
    assert!(!dir.path().join("Overlay/GBA/My GBA.json").exists());
    let list = body_json(&get(&shared, "/api/masks", ""));
    let gba = list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["platform"] == "GBA")
        .unwrap();
    assert!(gba["masks"][0]["picture"].is_null(), "{gba}");
}

#[test]
fn bad_mask_picture_parameters_are_refused_before_writing() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (128, 96));
    let shared = &server.shared;
    let body = png_of(128, 96);
    for picture in ["0,0,200,96", "0,0,40,40", "1,2,3", "a,b,c,d", "1,2,3,4,5"] {
        let refused = put(
            &shared,
            "/api/masks",
            &format!("platform=GBA&name=Bad.png&picture={picture}"),
            &body,
            true,
        );
        assert_eq!(refused.status, 400, "picture={picture}: {}", body_text(&refused));
    }
    let gba = dir.path().join("Overlay/GBA");
    let leftovers: Vec<String> = std::fs::read_dir(&gba)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "refused uploads left files: {leftovers:?}");

    // 空字符串等价于「不带 picture」：保存 PNG，清掉窗口。
    let empty = put(
        &shared,
        "/api/masks",
        "platform=GBA&name=Empty.png&picture=",
        &body,
        true,
    );
    assert_eq!(empty.status, 200, "{}", body_text(&empty));
    assert!(body_json(&empty)["picture"].is_null());
    assert!(gba.join("Empty.png").is_file());
    assert!(!gba.join("Empty.json").exists());
}

#[test]
fn arcade_masks_refuse_a_custom_picture_window() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (128, 96));
    let shared = &server.shared;
    install_arcade_pack(dir.path());

    let refused = put(
        shared,
        "/api/masks",
        "platform=ARCADE&name=Arcade01.png&picture=0,0,128,96",
        &png_of(128, 96),
        true,
    );
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
    assert!(!dir.path().join("Overlay/ARCADE/Arcade01.png").exists());
    assert!(!dir.path().join("Overlay/ARCADE/Arcade01.json").exists());

    // 没带 picture 仍然能正常上传街机遮罩。
    let saved = put(
        shared,
        "/api/masks",
        "platform=ARCADE&name=Arcade01.png",
        &png_of(128, 96),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));

    let refused = post(
        shared,
        "/api/masks/window",
        serde_json::json!({
            "platform": "ARCADE",
            "name": "Arcade01.png",
            "picture": { "x": 0, "y": 0, "w": 128, "h": 96 }
        }),
        true,
    );
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
}

#[test]
fn a_mask_window_can_be_changed_without_reuploading_the_png() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (128, 96));
    let shared = &server.shared;
    let body = png_of(128, 96);
    let saved = put(shared, "/api/masks", "platform=GBA&name=GBA01.png", &body, true);
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    let png = dir.path().join("Overlay/GBA/GBA01.png");
    let before = std::fs::read(&png).unwrap();

    let changed = post(
        shared,
        "/api/masks/window",
        serde_json::json!({
            "platform": "GBA",
            "name": "GBA01.png",
            "picture": { "x": 0, "y": 0, "w": 128, "h": 80 }
        }),
        true,
    );
    assert_eq!(changed.status, 200, "{}", body_text(&changed));
    let changed = body_json(&changed);
    assert_eq!(changed["picture"]["w"], 128);
    assert_eq!(changed["picture"]["h"], 80);
    assert_eq!(std::fs::read(&png).unwrap(), before, "PNG was rewritten");
    assert_eq!(
        crate::mask_window::read(&dir.path().join("Overlay/GBA"), "GBA01.png", (128, 96))
            .map(|p| (p.x, p.y, p.w, p.h)),
        Some((0, 0, 128, 80))
    );

    let list = body_json(&get(shared, "/api/masks", ""));
    let gba = list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["platform"] == "GBA")
        .unwrap();
    assert_eq!(gba["masks"][0]["picture"]["h"], 80, "{gba}");

    // 非法窗口拒绝且不破坏已有 sidecar。
    let refused = post(
        shared,
        "/api/masks/window",
        serde_json::json!({
            "platform": "GBA",
            "name": "GBA01.png",
            "picture": { "x": 0, "y": 0, "w": 10, "h": 10 }
        }),
        true,
    );
    assert_eq!(refused.status, 400, "{}", body_text(&refused));
    assert_eq!(
        crate::mask_window::read(&dir.path().join("Overlay/GBA"), "GBA01.png", (128, 96))
            .map(|p| (p.w, p.h)),
        Some((128, 80))
    );

    // picture: null 删 sidecar，PNG 还在。
    let cleared = post(
        shared,
        "/api/masks/window",
        serde_json::json!({
            "platform": "GBA",
            "name": "GBA01.png",
            "picture": serde_json::Value::Null
        }),
        true,
    );
    assert_eq!(cleared.status, 200, "{}", body_text(&cleared));
    assert!(body_json(&cleared)["picture"].is_null());
    assert!(!dir.path().join("Overlay/GBA/GBA01.json").exists());
    assert_eq!(std::fs::read(&png).unwrap(), before);

    // 遮罩 PNG 不存在 → 404。
    let missing = post(
        shared,
        "/api/masks/window",
        serde_json::json!({
            "platform": "GBA",
            "name": "Gone.png",
            "picture": { "x": 0, "y": 0, "w": 128, "h": 96 }
        }),
        true,
    );
    assert_eq!(missing.status, 404, "{}", body_text(&missing));
}

#[test]
fn deleting_a_mask_removes_its_picture_window_and_bad_json_is_ignored() {
    let dir = rom_fixture();
    let server = start_server_on(dir.path(), (128, 96));
    let shared = &server.shared;
    let body = png_of(128, 96);
    let saved = put(
        shared,
        "/api/masks",
        "platform=GBA&name=GBA01.png&picture=8,4,112,84",
        &body,
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert!(dir.path().join("Overlay/GBA/GBA01.json").is_file());

    let removed = post(
        shared,
        "/api/masks/delete",
        serde_json::json!({ "platform": "GBA", "name": "GBA01.png" }),
        true,
    );
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
    assert!(!dir.path().join("Overlay/GBA/GBA01.png").exists());
    assert!(!dir.path().join("Overlay/GBA/GBA01.json").exists());

    // 手写坏 JSON 与为别的画布保存的 JSON 都只算「自动居中」，列表不能 500。
    write_file(dir.path(), "Overlay/GBA/Broken.png", &body);
    write_file(dir.path(), "Overlay/GBA/Broken.json", b"{broken");
    write_file(dir.path(), "Overlay/GBA/Small.png", &body);
    // 为一块不存在的 200×200 画布写的窗口，对 128×96 必须被忽略。
    write_file(
        dir.path(),
        "Overlay/GBA/Small.json",
        br#"{"version":1,"canvas":{"width":200,"height":200},"picture":{"x":0,"y":0,"w":128,"h":80}}"#,
    );
    let list = body_json(&get(shared, "/api/masks", ""));
    let gba = list["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["platform"] == "GBA")
        .unwrap();
    let masks = gba["masks"].as_array().unwrap();
    assert_eq!(masks.len(), 2, "{gba}");
    for mask in masks {
        assert!(mask["picture"].is_null(), "{mask}");
    }
}

#[test]
fn a_user_crypto_key_is_persisted_and_used_by_default() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    assert_eq!(
        body_json(&get(&shared, "/api/crypto/user-key", ""))["configured"],
        false
    );
    let saved = post(
        &shared,
        "/api/crypto/user-key",
        serde_json::json!({"key": "travel-passphrase"}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    assert_eq!(
        body_json(&get(&shared, "/api/crypto/user-key", ""))["configured"],
        true
    );
    let encrypted = post(
        &shared,
        "/api/crypto/encrypt",
        serde_json::json!({"text": "secret"}),
        true,
    );
    let token = body_json(&encrypted)["token"].as_str().unwrap().to_string();
    let decrypted = post(
        &shared,
        "/api/crypto/decrypt",
        serde_json::json!({"token": token}),
        true,
    );
    assert_eq!(body_json(&decrypted)["text"], "secret");

    let cleared = post(
        &shared,
        "/api/crypto/user-key",
        serde_json::json!({"key": ""}),
        true,
    );
    assert_eq!(cleared.status, 200, "{}", body_text(&cleared));
    assert_eq!(
        body_json(&get(&shared, "/api/crypto/user-key", ""))["configured"],
        false
    );
}

#[test]
fn crypto_scope_is_bound_to_the_mod_header() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let request = |path: &str, body: Value, mod_id: Option<&str>| {
        let mut req = json_request(Method::Post, path, body);
        req = with_slot_header(req);
        if let Some(id) = mod_id {
            req.headers.insert("x-slot-mod".to_string(), id.to_string());
        }
        route(&shared, &req)
    };

    let encrypted = request(
        "/api/crypto/encrypt",
        serde_json::json!({"text": "mod secret"}),
        Some("demo"),
    );
    assert_eq!(encrypted.status, 200, "{}", body_text(&encrypted));
    let token = body_json(&encrypted)["token"].as_str().unwrap().to_string();
    let same_scope = request(
        "/api/crypto/decrypt",
        serde_json::json!({"token": token}),
        Some("demo"),
    );
    assert_eq!(same_scope.status, 200, "{}", body_text(&same_scope));
    let other_scope = request(
        "/api/crypto/decrypt",
        serde_json::json!({"token": token}),
        Some("other"),
    );
    assert_eq!(other_scope.status, 400);
}

#[test]
fn saving_a_wifi_does_not_connect_it() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let saved = post(
        &shared,
        "/api/network/save",
        serde_json::json!({"ssid": "TravelNet", "psk": "secret123"}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    let saved = body_json(&saved);
    assert_eq!(saved["ssid"], "TravelNet");
    assert_eq!(saved["saved"], true);
    assert!(dir.path().join("linkSlot/Config/wifi_saved.toml").is_file());
    assert!(
        !dir.path().join("linkSlot/Config/wifi-up").exists(),
        "save-only must not run the connect script"
    );
}

#[test]
fn network_writes_are_guarded() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post(
        &shared,
        "/api/network/connect",
        serde_json::json!({ "ssid": "home", "psk": "pw" }),
        false,
    );
    assert_eq!(response.status, 403);
    let response = post(
        &shared,
        "/api/network/forget",
        serde_json::json!({ "ssid": "home" }),
        false,
    );
    assert_eq!(response.status, 403);
    shared.writable.store(false, Ordering::Relaxed);
    let response = post(
        &shared,
        "/api/network/forget",
        serde_json::json!({ "ssid": "home" }),
        true,
    );
    assert_eq!(response.status, 409);
    let response = post(
        &shared,
        "/api/network/connect",
        serde_json::json!({ "ssid": "home", "psk": "pw" }),
        true,
    );
    assert_eq!(response.status, 409);
    shared.writable.store(true, Ordering::Relaxed);
    let response = post(
        &shared,
        "/api/network/connect",
        serde_json::json!({ "psk": "pw" }),
        true,
    );
    assert_eq!(response.status, 400);
    // Without a slot-wifi.sh in the temp root the network reads fail cleanly.
    let response = get(&shared, "/api/network", "");
    assert!(response.status == 200 || response.status == 500);
    assert!(response_json(&response).is_object());
}

// ------------------------------------------------- 真实 linkcfg / wifi_job 集成

#[test]
fn sync_config_roundtrips_through_linkcfg() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let response = post(
        &shared,
        "/api/sync/config",
        serde_json::json!({
            "url": "https://nas.example.com/dav",
            "remote_root": "/linkSlot",
            "username": "bob",
            "password": "secret",
            "ca_cert": "",
            "insecure": false,
            "keep_remote": true,
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let info = body_json(&get(&shared, "/api/sync", ""));
    assert_eq!(info["webdav"]["url"], "https://nas.example.com/dav");
    assert_eq!(info["webdav"]["username"], "bob");
    assert_eq!(info["webdav"]["password_set"], true);
    assert_eq!(info["keep_remote"], true);

    // Omitting the password keeps the stored one.
    let response = post(
        &shared,
        "/api/sync/config",
        serde_json::json!({
            "url": "https://nas.example.com/dav",
            "remote_root": "/linkSlot",
            "username": "bob",
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let info = body_json(&get(&shared, "/api/sync", ""));
    assert_eq!(info["webdav"]["password_set"], true);

    // clear_password erases it (linkcfg stores `password = ""`).
    let response = post(
        &shared,
        "/api/sync/config",
        serde_json::json!({
            "url": "https://nas.example.com/dav",
            "remote_root": "/linkSlot",
            "username": "bob",
            "clear_password": true,
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let info = body_json(&get(&shared, "/api/sync", ""));
    assert_eq!(info["webdav"]["password_set"], false);
}

#[test]
fn sync_config_saves_named_storages_and_one_active() {
    let dir = save_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = post(
        &shared,
        "/api/sync/config",
        serde_json::json!({
            "active": "work",
            "keep_remote": true,
            "profiles": [
                {
                    "id": "home", "name": "家里", "kind": "webdav",
                    "url": "https://home.example/dav", "remote_root": "/home",
                    "username": "u1", "password": "p1", "ca_cert": "", "insecure": false
                },
                {
                    "id": "work", "name": "公司", "kind": "webdav",
                    "url": "https://work.example/dav", "remote_root": "/work",
                    "username": "u2", "password": "p2", "ca_cert": "", "insecure": false
                }
            ]
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let info = body_json(&get(&shared, "/api/sync", ""));
    assert_eq!(info["active_storage"], "work");
    assert_eq!(info["storages"].as_array().unwrap().len(), 2);
    assert_eq!(info["webdav"]["url"], "https://work.example/dav");
    assert_eq!(info["webdav"]["username"], "u2");
    assert_eq!(info["webdav"]["password_set"], true);
    assert!(dir.path().join("linkSlot/Config/storages.toml").is_file());

    let response = post(
        &shared,
        "/api/sync/config",
        serde_json::json!({
            "active": "home",
            "profiles": [
                {
                    "id": "home", "name": "家里", "kind": "webdav",
                    "url": "https://home.example/dav", "remote_root": "/home",
                    "username": "u1", "ca_cert": "", "insecure": false
                },
                {
                    "id": "work", "name": "公司", "kind": "webdav",
                    "url": "https://work.example/dav", "remote_root": "/work",
                    "username": "u2", "ca_cert": "", "insecure": false
                }
            ]
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let info = body_json(&get(&shared, "/api/sync", ""));
    assert_eq!(info["active_storage"], "home");
    assert_eq!(info["webdav"]["url"], "https://home.example/dav");

    let response = post(
        &shared,
        "/api/sync/config",
        serde_json::json!({
            "active": "missing",
            "profiles": [{
                "id": "home", "name": "家里", "kind": "webdav",
                "url": "https://home.example/dav", "remote_root": "/home"
            }]
        }),
        true,
    );
    assert_eq!(response.status, 400);
    assert!(body_text(&response).contains("生效"));
}

#[cfg(feature = "device")]
#[test]
fn start_without_wifi_reports_chinese_hint() {
    let dir = temp_root();
    let error = match WebServer::start(dir.path().to_path_buf()) {
        Ok(_) => panic!("start must fail without a connected Wi-Fi"),
        Err(error) => error,
    };
    assert_eq!(error, "请先在 网络 → WiFi 连接 中连接 WiFi");
}

#[cfg(not(feature = "device"))]
#[test]
fn start_without_wifi_uses_the_pc_network() {
    let dir = temp_root();
    let server = WebServer::start(dir.path().to_path_buf())
        .expect("the desktop web server must not depend on slot-wifi.sh");
    assert!(
        server.url().starts_with("http://"),
        "the desktop server has no URL: {}",
        server.url()
    );
    drop(server);
}

#[cfg(unix)]
fn install_wifi_script(root: &Path) {
    // status / scan / connect fake implementing net-core's slot-wifi.sh contract.
    write_file(
        root,
        "System/linkSlot/shell/slot-wifi.sh",
        b"#!/bin/sh\n\
          dir=$(dirname \"$0\")\n\
          case \"$1\" in\n\
          status)\n\
            if [ -f \"$dir/wifi-up\" ]; then\n\
              printf 'state=connected\\nssid=home\\nip=192.168.1.42\\n'\n\
            else\n\
              printf 'state=disconnected\\nssid=\\nip=\\n'\n\
            fi\n\
            ;;\n\
          scan)\n\
            printf 'HomeNet\\t-52\\t1\\nOpenNet\\t-78\\t0\\nHomeNet\\t-70\\t1\\n'\n\
            ;;\n\
          connect)\n\
            : > \"$dir/wifi-up\"\n\
            ;;\n\
          esac\n",
    );
}

#[cfg(unix)]
#[test]
fn network_status_scan_and_connect_use_the_real_script() {
    let dir = save_fixture();
    let root = dir.path();
    install_wifi_script(root);
    let shared = test_support::test_shared(root.to_path_buf());

    let response = get(&shared, "/api/network", "");
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["connected"], false);

    let response = get(&shared, "/api/network/scan", "");
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let networks = body_json(&response)["networks"].as_array().unwrap().clone();
    assert_eq!(
        networks.len(),
        2,
        "duplicate SSIDs are merged: {networks:?}"
    );
    assert_eq!(networks[0]["ssid"], "HomeNet");
    assert_eq!(networks[0]["signal"], -52);
    assert_eq!(networks[0]["secured"], true);
    assert_eq!(networks[1]["ssid"], "OpenNet");

    let response = post(
        &shared,
        "/api/network/connect",
        serde_json::json!({ "ssid": "home", "psk": "secret-pass" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["ok"], true);
    assert_eq!(value["connected"], true);
    assert_eq!(value["ip"], "192.168.1.42");

    // The Wi-Fi settings are persisted through linkcfg.
    let config = crate::linkcfg::read(root);
    assert_eq!(config.wifi.ssid, "home");
    assert!(config.wifi.psk_set);
    assert!(config.wifi.manage);
}

#[test]
fn network_forget_drops_saved_credentials_but_keeps_the_others() {
    let dir = save_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    crate::linkcfg::write_wifi(root, "home", "secretpass").unwrap();
    crate::linkcfg::write_wifi(root, "nas", "secret2pass").unwrap();

    let response = post(
        &shared,
        "/api/network/forget",
        serde_json::json!({ "ssid": "nas" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let saved = crate::linkcfg::read_saved_wifi(root);
    assert!(
        saved.iter().all(|entry| entry.ssid != "nas"),
        "nas was not forgotten: {saved:?}"
    );
    assert!(
        saved.iter().any(|entry| entry.ssid == "home"),
        "forgetting one network must keep the others: {saved:?}"
    );

    let response = post(
        &shared,
        "/api/network/forget",
        serde_json::json!({ "ssid": "missing" }),
        true,
    );
    assert_eq!(response.status, 404, "{}", body_text(&response));
}

#[cfg(unix)]
#[test]
fn status_reads_and_caches_the_link_slot_cli_version() {
    let dir = save_fixture();
    let root = dir.path();
    write_file(
        root,
        "System/linkSlot/bin/linksave",
        b"#!/bin/sh\nprintf 'linksave 0.4.0\\n'\n",
    );
    let shared = test_support::test_shared(root.to_path_buf());
    let value = body_json(&get(&shared, "/api/status", ""));
    assert_eq!(value["linkslot"], "0.4.0");
    // Cached: a second request still reports the version even after removal.
    std::fs::remove_file(root.join("System/linkSlot/bin/linksave")).unwrap();
    let value = body_json(&get(&shared, "/api/status", ""));
    assert_eq!(value["linkslot"], "0.4.0");
}

#[test]
fn uploaded_state_shows_up_in_the_saves_listing() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let query = format!(
        "path={}",
        util::encode_query("States/GBC/mgba/Legend/resume.state")
    );
    let response = put(&shared, "/api/file", &query, b"fresh-state", true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&get(&shared, "/api/saves", ""));
    let units = value["units"].as_array().unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0]["platform"], "GBC");
    assert_eq!(units[0]["game"], "Legend");
    assert_eq!(units[0]["states"][0]["resume"], true);
    assert_eq!(units[0]["states"][0]["size"], 11);
}

#[test]
fn rom_library_lists_relative_paths_and_label_geometry() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(&shared, "/api/roms", "");
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response.content_type, "application/json; charset=utf-8");
    let value = body_json(&response);
    let games = value["games"].as_array().expect("games array");
    assert_eq!(games.len(), 2);
    let emerald = games
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .expect("GBA game");
    assert_eq!(emerald["platform"], "GBA");
    assert_eq!(emerald["file"], "宝可梦.gba");
    assert_eq!(emerald["size"], 11);
    assert_eq!(emerald["has_cover"], true);
    assert_eq!(emerald["cover_width"], u64::from(246u32) * 2);
    assert_eq!(emerald["cover_height"], u64::from(129u32) * 2);
    assert!(emerald["cover"]
        .as_str()
        .unwrap()
        .starts_with("/api/rom/cover?rom="));
    assert!(!body_text(&response).contains(root.to_string_lossy().as_ref()));
}

#[test]
fn setting_a_cart_colour_writes_the_per_game_metadata() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");

    let response = put_json(
        &shared,
        "/api/rom/color",
        &query,
        serde_json::json!({"color": "#12ab34"}),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["color"], "#12ab34");
    let saved = slot_store::cart_meta::read(
        root,
        slot_store::Platform::Gba,
        &root.join("Games/GBA/宝可梦.gba"),
        "宝可梦",
    )
    .unwrap();
    assert_eq!(saved.color.as_deref(), Some("#12ab34"));

    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["color"], "#12ab34");

    let bad = put_json(
        &shared,
        "/api/rom/color",
        &query,
        serde_json::json!({"color": "red"}),
    );
    assert_eq!(bad.status, 400);
    let missing = put_json(&shared, "/api/rom/color", &query, serde_json::json!({}));
    assert_eq!(missing.status, 400);
    let guarded = {
        let mut builder = request(Method::Put, "/api/rom/color", &query);
        builder.body = serde_json::to_vec(&serde_json::json!({"color": "#ffffff"})).unwrap();
        route(&shared, &builder)
    };
    assert_eq!(guarded.status, 403);
}

#[test]
fn the_mod_migration_endpoint_imports_legacy_sidecars() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    std::fs::create_dir_all(root.join("linkSlot/Metadata/GBA")).unwrap();
    std::fs::write(
        root.join("linkSlot/Metadata/GBA/宝可梦.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema": 1,
            "platform": "GBA",
            "rom": "Games/GBA/宝可梦.gba",
            "color": "#12ab34",
            "title": "宝可梦"
        }))
        .unwrap(),
    )
    .unwrap();

    let response = post(&shared, "/api/library/migrate", serde_json::json!({}), true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["imported"], 1);
    let info = body_json(&get(&shared, "/api/roms", ""));
    let game = info["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["color"], "#12ab34");
}

#[test]
fn setting_a_cheat_path_writes_the_per_game_metadata() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");
    let cheat = root.join("Cheats/GBA/mgba/宝可梦.cht");
    std::fs::create_dir_all(cheat.parent().unwrap()).unwrap();
    std::fs::write(&cheat, b"cheat0_code=00").unwrap();

    let conventional_value = body_json(&get(&shared, "/api/roms", ""));
    let conventional_game = conventional_value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(conventional_game["cheat"], "Cheats/GBA/mgba/宝可梦.cht");
    assert_eq!(conventional_game["has_cheat"], true);

    let response = put_json(
        &shared,
        "/api/rom/cheat",
        &query,
        serde_json::json!({"cheat": "Cheats/GBA/mgba/宝可梦.cht"}),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        response_json(&response)["cheat"],
        "Cheats/GBA/mgba/宝可梦.cht"
    );
    let saved = slot_store::cart_meta::read(
        root,
        slot_store::Platform::Gba,
        &root.join("Games/GBA/宝可梦.gba"),
        "宝可梦",
    )
    .unwrap();
    assert_eq!(saved.cheat.as_deref(), Some("Cheats/GBA/mgba/宝可梦.cht"));

    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["cheat"], "Cheats/GBA/mgba/宝可梦.cht");
    assert_eq!(game["has_cheat"], true);

    let bad = put_json(
        &shared,
        "/api/rom/cheat",
        &query,
        serde_json::json!({"cheat": "Cheats/GBA/mgba/宝可梦.txt"}),
    );
    assert_eq!(bad.status, 400);
    let missing = put_json(
        &shared,
        "/api/rom/cheat",
        &query,
        serde_json::json!({"cheat": "Cheats/GBA/mgba/nope.cht"}),
    );
    assert_eq!(missing.status, 404);

    let cleared = put_json(
        &shared,
        "/api/rom/cheat",
        &query,
        serde_json::json!({"cheat": ""}),
    );
    assert_eq!(cleared.status, 200, "{}", body_text(&cleared));
    assert!(response_json(&cleared)["cheat"].is_null());
}

#[test]
fn uploading_a_cheat_writes_the_file_and_metadata() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");

    let default = put(
        &shared,
        "/api/rom/cheat/upload",
        &query,
        b"cheat0_code=AA",
        true,
    );
    assert_eq!(default.status, 200, "{}", body_text(&default));
    let default_body = response_json(&default);
    assert_eq!(default_body["cheat"], "Cheats/GBA/mgba/宝可梦.cht");
    assert_eq!(default_body["size"], 14);
    assert_eq!(
        std::fs::read_to_string(root.join("Cheats/GBA/mgba/宝可梦.cht")).unwrap(),
        "cheat0_code=AA"
    );

    let custom = put(
        &shared,
        "/api/rom/cheat/upload",
        &format!("{query}&path=Cheats%2FGBA%2Fcustom.cht"),
        b"cheat1_code=BB",
        true,
    );
    assert_eq!(custom.status, 200, "{}", body_text(&custom));
    assert_eq!(response_json(&custom)["cheat"], "Cheats/GBA/custom.cht");
    assert_eq!(
        std::fs::read_to_string(root.join("Cheats/GBA/custom.cht")).unwrap(),
        "cheat1_code=BB"
    );
    let saved = slot_store::cart_meta::read(
        root,
        slot_store::Platform::Gba,
        &root.join("Games/GBA/宝可梦.gba"),
        "宝可梦",
    )
    .unwrap();
    assert_eq!(saved.cheat.as_deref(), Some("Cheats/GBA/custom.cht"));

    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["has_cheat"], true);
    assert_eq!(game["cheat"], "Cheats/GBA/custom.cht");

    let wrong_extension = put(
        &shared,
        "/api/rom/cheat/upload",
        &format!("{query}&path=Cheats%2FGBA%2Fbad.txt"),
        b"cheat0_code=AA",
        true,
    );
    assert_eq!(wrong_extension.status, 400);
    let binary = put(
        &shared,
        "/api/rom/cheat/upload",
        &query,
        &[0xff, 0xfe],
        true,
    );
    assert_eq!(binary.status, 400);
    let empty = put(&shared, "/api/rom/cheat/upload", &query, b"", true);
    assert_eq!(empty.status, 400);
    let readonly = put(
        &shared,
        "/api/rom/cheat/upload",
        &query,
        b"cheat0_code=AA",
        false,
    );
    assert_eq!(readonly.status, 403);
}

#[test]
fn the_content_hash_is_available_for_the_game_detail() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");
    let expected = crate::rom_id::sha256_file(&root.join("Games/GBA/宝可梦.gba")).unwrap();

    let response = get(&shared, "/api/rom/sha256", &query);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["sha256"], expected);

    // Most rows come back with the cached hash in the list; either way the
    // detail can fall back to the endpoint above.
    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    if let Some(cached) = game["sha256"].as_str() {
        assert_eq!(cached, expected);
    }

    let again = get(&shared, "/api/rom/sha256", &query);
    assert_eq!(response_json(&again)["sha256"], expected);
}

#[test]
fn conventional_guides_and_cheats_are_found_regardless_of_case() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    write_file(root, "Cheats/GBA/gpsp/宝可梦.CHT", b"cheat0_code=00");
    write_file(root, "Guides/GBA/攻略/宝可梦.TXT", b"guide text");
    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["cheat"], "Cheats/GBA/gpsp/宝可梦.CHT");
    assert_eq!(game["has_cheat"], true);
    assert_eq!(game["guide"], "Guides/GBA/攻略/宝可梦.TXT");
    assert_eq!(game["has_guide"], true);
}

#[test]
fn an_epub_guide_uploads_with_its_own_extension() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let query = format!("{}&ext=epub", rom_query("Games/GBA/宝可梦.gba"));
    let response = put(&shared, "/api/rom/guide", &query, b"PK\x03\x04epub", true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["guide"], "Guides/GBA/宝可梦.epub");
    assert!(root.join("Guides/GBA/宝可梦.epub").is_file());
    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["guide"], "Guides/GBA/宝可梦.epub");
    assert_eq!(game["has_guide"], true);
}

#[test]
fn a_txt_guide_uploads_to_the_conventional_path_and_is_searchable() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");

    let response = put(
        &shared,
        "/api/rom/guide",
        &query,
        "攻略正文".as_bytes(),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        std::fs::read_to_string(root.join("Guides/GBA/宝可梦.txt")).unwrap(),
        "攻略正文"
    );
    assert_eq!(response_json(&response)["guide"], "Guides/GBA/宝可梦.txt");

    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["guide"], "Guides/GBA/宝可梦.txt");
    assert_eq!(game["has_guide"], true);

    let custom = root.join("Guides/GBA/custom.txt");
    std::fs::write(&custom, "自定义".as_bytes()).unwrap();
    let mut guide_request = request(Method::Post, "/api/rom/guide", &query);
    guide_request.body = serde_json::to_vec(&serde_json::json!({
        "guide": "Guides/GBA/custom.txt"
    }))
    .unwrap();
    guide_request
        .headers
        .insert("content-type".to_string(), "application/json".to_string());
    let response = route(&shared, &with_slot_header(guide_request));
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let saved = slot_store::cart_meta::read(
        root,
        slot_store::Platform::Gba,
        &root.join("Games/GBA/宝可梦.gba"),
        "宝可梦",
    )
    .unwrap();
    assert_eq!(saved.guide.as_deref(), Some("Guides/GBA/custom.txt"));
}

#[test]
fn uploading_intro_and_video_uses_the_rom_stem() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");

    let response = put(
        &shared,
        "/api/rom/intro",
        &query,
        "一段介绍".as_bytes(),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Info/GBA/宝可梦.txt")).unwrap(),
        "一段介绍"
    );

    let mp4 = include_bytes!("../../../slot/tests/fixtures/carousel-small.mp4").to_vec();
    let response = put(&shared, "/api/rom/video", &query, &mp4, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        std::fs::read(dir.path().join("Info/GBA/宝可梦.mp4")).unwrap(),
        mp4
    );

    let value = body_json(&get(&shared, "/api/roms", ""));
    let game = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(game["has_intro"], true);
    assert_eq!(game["has_video"], true);

    let response = put(&shared, "/api/rom/video", &query, b"not an mp4", true);
    assert_eq!(response.status, 400);
    let response = put(&shared, "/api/rom/intro", &query, &[0xff, 0xfe], true);
    assert_eq!(response.status, 400);

    let meta = slot_store::cart_meta::read(
        dir.path(),
        slot_store::Platform::Gba,
        &dir.path().join("Games/GBA/宝可梦.gba"),
        "宝可梦",
    )
    .unwrap();
    assert_eq!(meta.intro.as_deref(), Some("Info/GBA/宝可梦.txt"));
    assert_eq!(meta.video.as_deref(), Some("Info/GBA/宝可梦.mp4"));
}

/// The upload form is also the device compatibility gate: a file that the
/// handheld cannot decode must be rejected before it reaches the card.
#[test]
fn a_video_the_handheld_cannot_play_is_rejected() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");
    let target = dir.path().join("Info/GBA/宝可梦.mp4");
    let small = include_bytes!("../../../slot/tests/fixtures/carousel-small.mp4");

    let mut high10 = small.to_vec();
    let avcc = high10
        .windows(4)
        .position(|window| window == b"avcC")
        .expect("the fixture has an avcC box");
    high10[avcc + 5] = 110;
    let response = put(&shared, "/api/rom/video", &query, &high10, true);
    assert_eq!(response.status, 400, "{}", body_text(&response));
    assert!(
        body_text(&response).contains("H.264 配置"),
        "{}",
        body_text(&response)
    );

    let mut hevc = small.to_vec();
    let stsd = hevc
        .windows(4)
        .position(|window| window == b"stsd")
        .expect("the fixture has an stsd box");
    let avc1 = stsd
        + hevc[stsd..]
            .windows(4)
            .position(|window| window == b"avc1")
            .expect("the fixture has an avc1 sample entry");
    hevc[avc1..avc1 + 4].copy_from_slice(b"hev1");
    let response = put(&shared, "/api/rom/video", &query, &hevc, true);
    assert_eq!(response.status, 400, "{}", body_text(&response));
    assert!(
        body_text(&response).contains("H.265"),
        "{}",
        body_text(&response)
    );

    let mut too_big = small.to_vec();
    let stsd = too_big
        .windows(4)
        .position(|window| window == b"stsd")
        .expect("the fixture has an stsd box");
    let avc1 = stsd
        + too_big[stsd..]
            .windows(4)
            .position(|window| window == b"avc1")
            .expect("the fixture has an avc1 sample entry");
    too_big[avc1 + 28..avc1 + 30].copy_from_slice(&1280u16.to_be_bytes());
    too_big[avc1 + 30..avc1 + 32].copy_from_slice(&720u16.to_be_bytes());
    let response = put(&shared, "/api/rom/video", &query, &too_big, true);
    assert_eq!(response.status, 400, "{}", body_text(&response));
    assert!(
        body_text(&response).contains("640×480"),
        "{}",
        body_text(&response)
    );

    assert!(!target.exists(), "a refused video was written to the card");
}

#[test]
fn a_rom_cover_reads_as_png_and_missing_covers_are_404() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = get(
        &shared,
        "/api/rom/cover",
        &format!("{}&t=1", rom_query("Games/GBA/宝可梦.gba")),
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "image/png");
    assert_eq!(
        response.body,
        std::fs::read(dir.path().join("Labels/GBA/宝可梦.png")).unwrap()
    );
    let response = get(&shared, "/api/rom/cover", &rom_query("Games/GB/Tetris.gb"));
    assert_eq!(response.status, 404);
}

#[test]
fn replacing_a_cover_writes_a_normalized_png_and_drops_the_cache() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let cache = root.join("System/Cache/Labels/GBA/宝可梦.rgba");
    write_file(root, "System/Cache/Labels/GBA/宝可梦.rgba", b"old-cache");

    let query = rom_query("Games/GBA/宝可梦.gba");
    let response = put(
        &shared,
        "/api/rom/cover",
        &query,
        &png_bytes(8, 8, [10, 20, 30, 255]),
        false,
    );
    assert_eq!(response.status, 403);
    let response = put(
        &shared,
        "/api/rom/cover",
        &query,
        &png_bytes(8, 8, [10, 20, 30, 255]),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(
        !cache.exists(),
        "the old label cache survived a replacement"
    );
    let stored = std::fs::read(root.join("Labels/GBA/宝可梦.png")).unwrap();
    assert_eq!(
        png_dimensions(&stored),
        (246u32 * 2, 129u32 * 2)
    );
    assert!(shared.library_changed.load(Ordering::Acquire));

    let before = stored;
    let response = put(&shared, "/api/rom/cover", &query, b"not a png", true);
    assert_eq!(response.status, 400);
    assert_eq!(
        std::fs::read(root.join("Labels/GBA/宝可梦.png")).unwrap(),
        before
    );
}

#[test]
fn adding_a_cover_to_a_game_without_one_creates_the_label_file() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GB/Tetris.gb");
    let response = put(
        &shared,
        "/api/rom/cover",
        &query,
        &png_bytes(6, 6, [40, 50, 60, 255]),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let label = root.join("Labels/GB/Tetris.png");
    assert!(label.is_file(), "the first cover was not created");
    let stored = std::fs::read(label).unwrap();
    assert_eq!(
        png_dimensions(&stored),
        (186u32 * 2, 166u32 * 2)
    );
    let value = body_json(&get(&shared, "/api/roms", ""));
    let tetris = value["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GB/Tetris.gb")
        .unwrap();
    assert_eq!(tetris["has_cover"], true);
}

#[test]
fn a_box_front_is_separate_from_the_cartridge_cover_and_served_in_its_own_format() {
    let dir = rom_fixture();
    let root = dir.path();
    let art = b"hand-copied-square-jpeg".to_vec();
    write_file(root, "BoxFronts/GBA/宝可梦.jpg", &art);
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");

    let response = get(&shared, "/api/rom/box-front", &query);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response.content_type, "image/jpeg");
    assert_eq!(response.body, art);
    let missing = get(
        &shared,
        "/api/rom/box-front",
        &rom_query("Games/GB/Tetris.gb"),
    );
    assert_eq!(missing.status, 404);

    let games = response_json(&get(&shared, "/api/roms", ""));
    let list = games["games"].as_array().unwrap();
    let pokemon = list
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(pokemon["has_box_front"], true);
    assert_eq!(pokemon["has_cover"], true, "the cartridge label is still present");
    assert!(pokemon["box_front"]
        .as_str()
        .unwrap()
        .starts_with("/api/rom/box-front?rom="));
    assert!(pokemon["box_front_mtime"].as_u64().unwrap() > 0);
    assert!(pokemon["cover"]
        .as_str()
        .unwrap()
        .starts_with("/api/rom/cover?rom="));
    let tetris = list
        .iter()
        .find(|game| game["rom"] == "Games/GB/Tetris.gb")
        .unwrap();
    assert_eq!(tetris["has_box_front"], false);
    assert_eq!(tetris["box_front_mtime"], 0);

    // The picture is revalidated with its ETag like the cartridge cover.
    let etag = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
        .map(|(_, value)| value.clone())
        .expect("the box front reply carries no ETag");
    let mut conditional = request(Method::Get, "/api/rom/box-front", &query);
    conditional.headers.insert("if-none-match".into(), etag);
    let not_modified = route(&shared, &conditional);
    assert_eq!(not_modified.status, 304, "{}", body_text(&not_modified));
    assert!(not_modified.body.is_empty());
}

#[test]
fn uploading_a_box_front_stores_a_square_png_and_removal_keeps_the_label() {
    let dir = rom_fixture();
    let root = dir.path();
    // A hand-copied JPEG is replaced by the canonical PNG after an upload.
    write_file(root, "BoxFronts/GBA/宝可梦.jpg", b"old hand-copied jpeg");
    let shared = test_support::test_shared(root.to_path_buf());
    let query = rom_query("Games/GBA/宝可梦.gba");
    let label = std::fs::read(root.join("Labels/GBA/宝可梦.png")).unwrap();

    // 8x4 is deliberately not square: the server centre-crops it to 1:1.
    let upload = png_bytes(8, 4, [10, 20, 30, 255]);
    let response = put(&shared, "/api/rom/box-front", &query, &upload, false);
    assert_eq!(response.status, 403);
    let response = put(&shared, "/api/rom/box-front", &query, b"not a png", true);
    assert_eq!(response.status, 400);
    assert!(root.join("BoxFronts/GBA/宝可梦.jpg").is_file());
    shared.writable.store(false, Ordering::Relaxed);
    let response = put(&shared, "/api/rom/box-front", &query, &upload, true);
    assert_eq!(response.status, 409);
    shared.writable.store(true, Ordering::Relaxed);

    let response = put(&shared, "/api/rom/box-front", &query, &upload, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = response_json(&response);
    assert_eq!(value["width"], 512);
    assert_eq!(value["height"], 512);
    let stored = root.join("BoxFronts/GBA/宝可梦.png");
    let bytes = std::fs::read(&stored).unwrap();
    assert_eq!(png_dimensions(&bytes), (512, 512));
    assert!(!root.join("BoxFronts/GBA/宝可梦.jpg").exists());
    assert!(shared.library_changed.load(Ordering::Acquire));
    assert_eq!(
        std::fs::read(root.join("Labels/GBA/宝可梦.png")).unwrap(),
        label,
        "uploading a box front changed the cartridge label"
    );
    let served = get(&shared, "/api/rom/box-front", &query);
    assert_eq!(served.status, 200);
    assert_eq!(served.content_type, "image/png");
    assert_eq!(served.body, bytes);
    let games = response_json(&get(&shared, "/api/roms", ""));
    let pokemon = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(pokemon["has_box_front"], true);

    // Removal is guarded and leaves the cartridge label alone.
    let response = post_query(&shared, "/api/rom/box-front/delete", &query, false);
    assert_eq!(response.status, 403);
    assert!(stored.is_file());
    let response = post_query(&shared, "/api/rom/box-front/delete", &query, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response_json(&response)["removed"], true);
    assert!(!stored.exists());
    assert_eq!(
        std::fs::read(root.join("Labels/GBA/宝可梦.png")).unwrap(),
        label
    );
    assert_eq!(get(&shared, "/api/rom/box-front", &query).status, 404);
    let games = response_json(&get(&shared, "/api/roms", ""));
    let pokemon = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["rom"] == "Games/GBA/宝可梦.gba")
        .unwrap();
    assert_eq!(pokemon["has_box_front"], false);
}

#[test]
fn replacing_a_rom_keeps_the_same_path_and_rejects_bad_requests() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let rom = root.join("Games/GBA/宝可梦.gba");
    let query = rom_query("Games/GBA/宝可梦.gba");

    let response = put(&shared, "/api/rom", &query, b"new-rom", false);
    assert_eq!(response.status, 403);
    let response = put(&shared, "/api/rom", &query, b"", true);
    assert_eq!(response.status, 400);
    let response = put(
        &shared,
        "/api/rom",
        &rom_query("Games/GBA/does-not-exist.gba"),
        b"new-rom",
        true,
    );
    assert_eq!(response.status, 404);
    let response = put(
        &shared,
        "/api/rom",
        &rom_query("Games/../Games/GBA/宝可梦.gba"),
        b"new-rom",
        true,
    );
    assert_eq!(response.status, 404);

    let response = put(&shared, "/api/rom", &query, b"new-rom", true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(std::fs::read(&rom).unwrap(), b"new-rom");
    assert!(rom.exists(), "the ROM path changed");
    assert!(shared.library_changed.load(Ordering::Acquire));
    let meta = slot_store::cart_meta::read(root, slot_store::Platform::Gba, &rom, "宝可梦")
        .expect("replacement metadata");
    assert_eq!(
        meta.sha256.as_deref(),
        Some(crate::rom_id::sha256_hex(b"new-rom").as_str())
    );
}

#[test]
fn replacing_a_rom_with_another_cards_content_is_refused() {
    let dir = rom_fixture();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let source = root.join("Games/GBA/宝可梦.gba");
    let other = root.join("Games/GBA/Other.gba");
    std::fs::write(&other, b"other-rom").unwrap();
    let carts = slot_store::scan_quiet(root).unwrap();
    let cart = carts
        .iter()
        .find(|cart| cart.rom == other)
        .expect("other cart");
    slot_store::cart_meta::ensure(root, cart).unwrap();
    let digest = crate::rom_id::sha256_file(&other).unwrap();
    let metadata = std::fs::metadata(&other).unwrap();
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap();
    slot_store::cart_meta::set_sha256(root, &other, &digest, metadata.len(), mtime).unwrap();

    let response = put(
        &shared,
        "/api/rom",
        &rom_query("Games/GBA/宝可梦.gba"),
        b"other-rom",
        true,
    );
    assert_eq!(response.status, 409, "{}", body_text(&response));
    assert_eq!(std::fs::read(&source).unwrap(), b"old-gba-rom");
}

#[test]
fn rom_writes_are_refused_while_the_card_is_read_only() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    shared.writable.store(false, Ordering::Relaxed);
    let response = put(
        &shared,
        "/api/rom/cover",
        &rom_query("Games/GBA/宝可梦.gba"),
        &png_bytes(2, 2, [1, 2, 3, 255]),
        true,
    );
    assert_eq!(response.status, 409);
    let response = put(
        &shared,
        "/api/rom",
        &rom_query("Games/GBA/宝可梦.gba"),
        b"new-rom",
        true,
    );
    assert_eq!(response.status, 409);
}

#[cfg(unix)]
#[test]
fn a_cover_cannot_escape_the_card_through_a_labels_symlink() {
    let dir = rom_fixture();
    let root = dir.path();
    let outside = temp_root();
    std::fs::remove_dir_all(root.join("Labels")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("Labels")).unwrap();
    let shared = test_support::test_shared(root.to_path_buf());
    let response = put(
        &shared,
        "/api/rom/cover",
        &rom_query("Games/GBA/宝可梦.gba"),
        &png_bytes(4, 4, [1, 2, 3, 255]),
        true,
    );
    assert_eq!(response.status, 403);
    assert!(
        !outside.path().join("GBA/宝可梦.png").exists(),
        "a cover escaped through the Labels symlink"
    );
}

// ------------------------------------------------------- Lua 脚本（mods v2）

fn mod_payload(name: &str, enabled: bool) -> Value {
    serde_json::json!({ "name": name, "version": "1.2.3", "enabled": enabled })
}

fn action_payload(name: &str, timing: &str, content: &str) -> Value {
    serde_json::json!({
        "name": name,
        "timing": timing,
        "enabled": true,
        "order": 100,
        "boot_delay_minutes": 0,
        "content": content,
    })
}

fn create_mod(shared: &Arc<Shared>, name: &str, enabled: bool) -> Response {
    post(shared, "/api/mods/item", mod_payload(name, enabled), true)
}

#[test]
fn a_mod_import_can_create_and_upgrade_a_stable_id() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let payload = serde_json::json!({
        "id": "gbastation-battery-sync",
        "allow_create": true,
        "name": "GBAStation",
        "version": "1.0.0",
        "author": "linkSlot",
        "enabled": false,
    });
    let response = post(&shared, "/api/mods/item", payload.clone(), true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["id"], "gbastation-battery-sync");

    let state = root.join("linkSlot/mods/gbastation-battery-sync/state/playtime/GBA/key.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(&state, br#"{"merged":42}"#).unwrap();
    let response = post(&shared, "/api/mods/item", payload, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(std::fs::read(&state).unwrap(), br#"{"merged":42}"#);
}

#[test]
fn mods_expose_author_with_default() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());

    let response = post(
        &shared,
        "/api/mods/item",
        serde_json::json!({
            "name": "有作者",
            "version": "1.0.0",
            "author": "作者 A",
            "enabled": false,
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let created = body_json(&response);
    assert_eq!(created["author"], "作者 A");
    let id = created["id"].as_str().unwrap().to_string();
    let meta: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join(format!("linkSlot/mods/{id}/mod.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(meta["author"], "作者 A");

    let response = create_mod(&shared, "无作者", false);
    assert_eq!(response.status, 200);
    assert_eq!(body_json(&response)["author"], "无作者信息");
    let list = body_json(&get(&shared, "/api/mods", ""));
    let mods = list["mods"].as_array().unwrap();
    assert!(mods.iter().any(|entry| entry["author"] == "作者 A"));
    assert!(mods.iter().any(|entry| entry["author"] == "无作者信息"));
}

#[test]
fn mods_list_exposes_only_public_profile_fields() {
    let dir = temp_root();
    let root = dir.path();
    // A real sidecar with credentials: the script page must never echo them.
    write_file(
        root,
        "linkSlot/Config/storages.toml",
        br#"active = "home"

[[storage]]
id = "home"
name = "nas"
kind = "webdav"
url = "https://nas.example/dav"
remote_root = "/linkSlot"
username = "saver"
password = "storage-secret"
ca_cert = ""
insecure = false
"#,
    );
    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(&shared, "/api/mods", "");
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    let text = body_text(&response);
    assert!(!text.contains("storage-secret"), "password leaked: {text}");

    let storages = value["storages"].as_array().expect("storages");
    assert_eq!(storages.len(), 1);
    let storage = &storages[0];
    assert_eq!(storage["id"], "home");
    assert_eq!(storage["name"], "nas");
    assert_eq!(storage["kind"], "webdav");
    assert_eq!(storage["url"], "https://nas.example/dav");
    assert_eq!(storage["remote_root"], "/linkSlot");
    assert_eq!(storage["active"], true);
    assert_eq!(storage["password_set"], true);
    assert!(storage.get("username").is_none(), "{storage}");
    assert!(storage.get("password").is_none(), "{storage}");
    assert!(storage.get("ca_cert").is_none(), "{storage}");

    assert_eq!(value["mods"].as_array().unwrap().len(), 0);
    let timings = value["timings"].as_array().unwrap();
    assert_eq!(timings.len(), 7);
    assert!(timings
        .iter()
        .any(|timing| timing["value"].as_str() == Some("after_sync")));
    assert!(timings
        .iter()
        .any(|timing| timing["value"].as_str() == Some("after_boot")));
    assert!(timings
        .iter()
        .any(|timing| timing["value"].as_str() == Some("manual")));
    assert_eq!(value["runtime_supported"], false);
    assert!(value["runtime_hint"].is_string());
    assert!(value.get("compat_roots").is_none());
    assert!(value.get("compat_error").is_none());
    assert_eq!(value["max_script_bytes"], 262144);
    assert_eq!(value["max_mods"], 64);
}

#[test]
fn mods_mod_action_crud_toggle_delete_and_uninstall() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());

    // Mod create is guarded like every other write endpoint.
    let response = post(
        &shared,
        "/api/mods/item",
        mod_payload("演示 mod", true),
        false,
    );
    assert_eq!(response.status, 403);
    assert!(body_text(&response).contains("X-Slot-Web"));
    shared.writable.store(false, Ordering::Relaxed);
    let response = post(
        &shared,
        "/api/mods/item",
        mod_payload("演示 mod", true),
        true,
    );
    assert_eq!(response.status, 409);
    shared.writable.store(true, Ordering::Relaxed);

    let response = create_mod(&shared, "演示 mod", true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let created = body_json(&response);
    let mod_id = created["id"].as_str().expect("id").to_string();
    assert_eq!(created["name"], "演示 mod");
    assert_eq!(created["version"], "1.2.3");
    assert_eq!(created["enabled"], true);
    assert_eq!(created["action_count"], 0);
    assert_eq!(created["actions"].as_array().unwrap().len(), 0);
    assert_eq!(created["revision"].as_str().unwrap().len(), 64);
    assert!(created.get("timing").is_none(), "{created}");

    let response = get(&shared, "/api/mods/item", &format!("id={mod_id}"));
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let detail = body_json(&response);
    assert_eq!(detail["name"], "演示 mod");
    assert_eq!(detail["actions"].as_array().unwrap().len(), 0);
    assert_eq!(detail["meta_present"], true);

    // Stale mod revision -> 409 and no write.
    let mut stale = mod_payload("改名", false);
    stale["id"] = serde_json::json!(mod_id);
    stale["revision"] = serde_json::json!("deadbeef");
    let response = post(&shared, "/api/mods/item", stale, true);
    assert_eq!(response.status, 409, "{}", body_text(&response));

    // Matching revision -> 200.
    let mut update = mod_payload("演示 mod v2", false);
    update["id"] = serde_json::json!(mod_id);
    update["revision"] = created["revision"].clone();
    let response = post(&shared, "/api/mods/item", update, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let updated = body_json(&response);
    assert_eq!(updated["name"], "演示 mod v2");
    assert_eq!(updated["version"], "1.2.3");
    assert_eq!(updated["enabled"], false);
    let mod_revision = updated["revision"].clone();

    // Action create.
    let payload = action_payload("下载后动作", "after_download", "log.info('hi')");
    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": mod_id,
            "name": payload["name"],
            "timing": payload["timing"],
            "enabled": payload["enabled"],
            "order": payload["order"],
            "content": payload["content"],
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let action = body_json(&response);
    let action_id = action["id"].as_str().expect("action id").to_string();
    assert_eq!(action["name"], "下载后动作");
    assert_eq!(action["timing"], "after_download");
    assert_eq!(action["timing_label"], "下载后");
    assert_eq!(action["content"], "log.info('hi')");
    assert_eq!(action["revision"].as_str().unwrap().len(), 64);

    let response = get(
        &shared,
        "/api/mods/action",
        &format!("id={mod_id}&action={action_id}"),
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let action_detail = body_json(&response);
    assert_eq!(action_detail["content"], "log.info('hi')");
    assert_eq!(action_detail["meta_present"], true);
    assert_eq!(action_detail["script_present"], true);

    // Stale action revision and bad fields.
    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": mod_id,
            "action_id": action_id,
            "name": "改",
            "timing": "after_sync",
            "enabled": true,
            "order": 100,
            "content": "return",
            "revision": "deadbeef",
        }),
        true,
    );
    assert_eq!(response.status, 409, "{}", body_text(&response));
    for bad in [
        serde_json::json!({
            "id": mod_id, "action_id": action_id, "name": "x",
            "timing": "sometimes", "enabled": true, "order": 100, "content": "return",
        }),
        serde_json::json!({
            "id": mod_id, "action_id": action_id, "name": "x",
            "timing": "after_sync", "enabled": true, "order": 10000, "content": "return",
        }),
        serde_json::json!({
            "id": mod_id, "action_id": action_id, "name": "x".repeat(65),
            "timing": "after_sync", "enabled": true, "order": 100, "content": "return",
        }),
        serde_json::json!({
            "id": mod_id, "action_id": action_id, "name": "x",
            "timing": "after_sync", "enabled": true, "order": 100,
            "content": "x".repeat(slot_mods::MAX_SCRIPT_BYTES + 1),
        }),
    ] {
        let response = post(&shared, "/api/mods/action", bad, true);
        assert_eq!(response.status, 400, "{}", body_text(&response));
    }

    // Matching revision -> action update.
    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": mod_id,
            "action_id": action_id,
            "name": "同步后动作",
            "timing": "after_sync",
            "enabled": false,
            "order": -5,
            "content": "log.info('v2')",
            "revision": action["revision"],
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let updated_action = body_json(&response);
    assert_eq!(updated_action["name"], "同步后动作");
    assert_eq!(updated_action["timing"], "after_sync");
    assert_eq!(updated_action["enabled"], false);
    assert_eq!(updated_action["order"], -5);
    assert_eq!(updated_action["content"], "log.info('v2')");

    // Action and mod toggles are independent.
    let response = post(
        &shared,
        "/api/mods/action/toggle",
        serde_json::json!({ "id": mod_id, "action": action_id, "enabled": true }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["enabled"], true);
    let response = post(
        &shared,
        "/api/mods/toggle",
        serde_json::json!({ "id": mod_id, "enabled": true }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["enabled"], true);

    // Invalid/empty routes.
    assert_eq!(get(&shared, "/api/mods/item", "").status, 400);
    assert_eq!(get(&shared, "/api/mods/item", "id=missing").status, 404);
    assert_eq!(get(&shared, "/api/mods/item", "id=..%2Fescape").status, 400);
    let response = post(
        &shared,
        "/api/mods/item",
        serde_json::json!({
            "id": mod_id,
            "name": "坏版本",
            "version": "../escape",
            "enabled": true,
        }),
        true,
    );
    assert_eq!(response.status, 400, "{}", body_text(&response));
    assert!(body_text(&response).contains("版本"));
    assert_eq!(get(&shared, "/api/mods/toggle", "").status, 405);
    assert_eq!(get(&shared, "/api/mods/action", "").status, 400);
    assert_eq!(
        get(
            &shared,
            "/api/mods/action",
            &format!("id={mod_id}&action=missing"),
        )
        .status,
        404
    );
    assert_eq!(get(&shared, "/api/mods/uninstall", "").status, 405);
    assert_eq!(get(&shared, "/api/mods/nope", "").status, 404);

    // Action delete goes to the mod's trash.
    let response = post(
        &shared,
        "/api/mods/action/delete",
        serde_json::json!({ "id": mod_id, "action": action_id }),
        false,
    );
    assert_eq!(response.status, 403);
    let response = post(
        &shared,
        "/api/mods/action/delete",
        serde_json::json!({ "id": mod_id, "action": action_id }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let deleted = body_json(&response);
    assert_eq!(deleted["ok"], true);
    assert!(
        deleted["trash"]
            .as_str()
            .unwrap()
            .starts_with(&format!("linkSlot/mods/{mod_id}/.trash/actions/")),
        "{deleted}"
    );
    assert_eq!(
        get(
            &shared,
            "/api/mods/action",
            &format!("id={mod_id}&action={action_id}"),
        )
        .status,
        404
    );

    // Recreate an action and uninstall the whole mod permanently.
    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": mod_id,
            "name": "再次创建",
            "timing": "after_sync",
            "enabled": true,
            "order": 100,
            "content": "return",
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let response = post(
        &shared,
        "/api/mods/uninstall",
        serde_json::json!({ "id": mod_id }),
        false,
    );
    assert_eq!(response.status, 403);
    let response = post(
        &shared,
        "/api/mods/uninstall",
        serde_json::json!({ "id": mod_id }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let removed = body_json(&response);
    assert_eq!(removed["ok"], true);
    assert_eq!(
        get(&shared, "/api/mods/item", &format!("id={mod_id}")).status,
        404
    );
    assert!(!root.join("linkSlot/mods").join(&mod_id).exists());
    assert!(!root.join("linkSlot/mods/.trash").exists());
    assert_eq!(mod_revision.as_str().unwrap().len(), 64);
}

#[test]
fn tianma_status_advances_after_start() {
    let dir = temp_root();
    let root = dir.path();
    std::fs::create_dir_all(root.join("Imports/TianmaG")).unwrap();
    std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
    let shared = test_support::test_shared(root.to_path_buf());
    let response = post(
        &shared,
        "/api/tianma/start",
        serde_json::json!({ "path": "Imports/TianmaG" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let mut finished = false;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(20));
        let value = body_json(&get(&shared, "/api/tianma/status", ""));
        if value["finished"] == true {
            finished = true;
            break;
        }
    }
    assert!(
        finished,
        "the importer status never left running: {:?}",
        body_json(&get(&shared, "/api/tianma/status", ""))
    );
}

#[test]
fn a_mod_sticker_can_be_uploaded_as_a_raw_file() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    std::fs::create_dir_all(root.join("linkSlot/mods/demo")).unwrap();
    let png = png_bytes(4, 4, [10, 20, 30, 255]);
    let path = util::encode_query("linkSlot/mods/demo/sticker.png");
    let mut request = request(Method::Post, "/api/files/upload", &format!("path={path}"));
    request.body = png.clone();
    let response = route(&shared, &with_slot_header(request));
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        std::fs::read(root.join("linkSlot/mods/demo/sticker.png")).unwrap(),
        png
    );
}

#[test]
fn a_mod_sticker_can_be_written_through_the_raw_mod_endpoint() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let created = body_json(&create_mod(&shared, "贴纸测试", true));
    let id = created["id"].as_str().unwrap().to_string();
    let png = png_bytes(4, 4, [11, 22, 33, 255]);
    let mut request = request(
        Method::Post,
        "/api/mods/file",
        &format!("id={id}&path=sticker.png"),
    );
    request.body = png.clone();
    request
        .headers
        .insert("content-type".to_string(), "image/png".to_string());
    let response = route(&shared, &with_slot_header(request));
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        std::fs::read(root.join("linkSlot/mods").join(&id).join("sticker.png")).unwrap(),
        png
    );
}

#[test]
fn mods_file_api_is_scoped_and_serves_mod_ui() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let created = body_json(&create_mod(&shared, "文件测试", true));
    let id = created["id"].as_str().unwrap().to_string();

    let response = get(&shared, "/api/mods/files", &format!("id={id}"));
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["has_ui"], false);
    assert_eq!(value["files"].as_array().unwrap().len(), 1);
    assert_eq!(value["files"][0]["path"], "mod.json");
    assert_eq!(value["files"][0]["editable"], false);

    // Every write endpoint uses the same guard.
    let file_body = serde_json::json!({
        "id": id,
        "path": "web/index.html",
        "content": "<!doctype html><title>ui</title>",
    });
    let response = post(&shared, "/api/mods/file", file_body.clone(), false);
    assert_eq!(response.status, 403);
    shared.writable.store(false, Ordering::Relaxed);
    let response = post(&shared, "/api/mods/file", file_body.clone(), true);
    assert_eq!(response.status, 409);
    shared.writable.store(true, Ordering::Relaxed);

    let response = post(&shared, "/api/mods/file", file_body, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let saved = body_json(&response);
    let revision = saved["revision"].as_str().unwrap().to_string();
    assert_eq!(saved["path"], "web/index.html");

    let response = get(&shared, "/api/mods/files", &format!("id={id}"));
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["has_ui"], true);
    assert!(value["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["path"] == "web/index.html" && file["editable"] == true));

    let path = crate::web::util::encode_query("web/index.html");
    let response = get(&shared, "/api/mods/file", &format!("id={id}&path={path}"));
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(
        body_json(&response)["content"],
        "<!doctype html><title>ui</title>"
    );

    // Stale revision and invalid JSON never overwrite.
    let stale = serde_json::json!({
        "id": id,
        "path": "web/index.html",
        "content": "new",
        "revision": "deadbeef",
    });
    assert_eq!(post(&shared, "/api/mods/file", stale, true).status, 409);
    let invalid_json = serde_json::json!({
        "id": id,
        "path": "config.json",
        "content": "{",
    });
    assert_eq!(
        post(&shared, "/api/mods/file", invalid_json, true).status,
        400
    );

    // mod.json and paths outside this mod are not writable through the API.
    let response = post(
        &shared,
        "/api/mods/file",
        serde_json::json!({
            "id": id,
            "path": "mod.json",
            "content": "{}",
        }),
        true,
    );
    assert_eq!(response.status, 400);
    let traversal = crate::web::util::encode_query("../mod.json");
    assert_eq!(
        get(
            &shared,
            "/api/mods/file",
            &format!("id={id}&path={traversal}")
        )
        .status,
        400
    );

    // Mod UI assets are outside /api, sandboxed by the parent, and cannot
    // escape the current mod's web/ directory.
    let response = get(&shared, &format!("/mod-ui/{id}/web/index.html"), "");
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(response.content_type, "text/html; charset=utf-8");
    assert!(response
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("Content-Security-Policy")));
    let response = get(&shared, "/mod-ui/sdk.js", "");
    assert_eq!(response.status, 200);
    assert!(body_text(&response).contains("LinkSlotMod"));
    assert_eq!(
        get(&shared, &format!("/mod-ui/{id}/web/../mod.json"), "").status,
        400
    );
    assert_eq!(get(&shared, "/mod-ui/nope/web/index.html", "").status, 404);

    assert_eq!(get(&shared, "/api/mods/file", "").status, 400);
    assert_eq!(
        get(
            &shared,
            "/api/mods/file",
            &format!("id={id}&path=missing.md")
        )
        .status,
        404
    );
    let response = post(
        &shared,
        "/api/mods/check",
        serde_json::json!({ "id": id }),
        true,
    );
    assert_eq!(response.status, 200);
    assert!(revision.len() == 64);
}

#[test]
fn mods_write_endpoints_are_guarded() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    for path in [
        "/api/mods/item",
        "/api/mods/file",
        "/api/mods/toggle",
        "/api/mods/delete",
        "/api/mods/uninstall",
        "/api/mods/action",
        "/api/mods/action/toggle",
        "/api/mods/action/delete",
        "/api/mods/test",
        "/api/mods/check",
    ] {
        let response = post(&shared, path, serde_json::json!({}), false);
        assert_eq!(response.status, 403, "{path}");
        assert!(body_text(&response).contains("X-Slot-Web"), "{path}");
    }
    shared.writable.store(false, Ordering::Relaxed);
    for path in [
        "/api/mods/item",
        "/api/mods/file",
        "/api/mods/toggle",
        "/api/mods/delete",
        "/api/mods/uninstall",
        "/api/mods/action",
        "/api/mods/action/toggle",
        "/api/mods/action/delete",
        "/api/mods/test",
        "/api/mods/check",
    ] {
        let response = post(&shared, path, serde_json::json!({}), true);
        assert_eq!(response.status, 409, "{path}");
    }
    shared.writable.store(true, Ordering::Relaxed);
    assert_eq!(get(&shared, "/api/mods/delete", "").status, 405);
    assert_eq!(get(&shared, "/api/mods/nope", "").status, 404);
}

#[test]
fn old_single_script_mod_is_rejected() {
    let dir = temp_root();
    let root = dir.path();
    write_file(
        root,
        "linkSlot/mods/legacy/mod.json",
        r#"{"schema":1,"name":"旧 mod","timing":"after_download","enabled":true,"order":100}"#
            .as_bytes(),
    );
    write_file(root, "linkSlot/mods/legacy/main.lua", b"return");
    let shared = test_support::test_shared(root.to_path_buf());
    let response = get(&shared, "/api/mods", "");
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    let mods = value["mods"].as_array().unwrap();
    assert_eq!(mods.len(), 1);
    assert!(mods[0]["error"].as_str().unwrap().contains("旧版"));
    assert_eq!(mods[0]["action_count"], 0);

    let response = get(&shared, "/api/mods/item", "id=legacy");
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let detail = body_json(&response);
    assert_eq!(detail["actions"].as_array().unwrap().len(), 0);
    assert!(detail["error"].as_str().unwrap().contains("旧版"));

    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": "legacy",
            "name": "x",
            "timing": "after_sync",
            "enabled": true,
            "order": 100,
            "content": "return",
        }),
        true,
    );
    assert_eq!(response.status, 400, "{}", body_text(&response));
}

#[cfg(unix)]
#[test]
fn mods_runtime_flag_is_read_from_the_version_and_cached() {
    let dir = temp_root();
    let root = dir.path();
    write_file(
        root,
        "System/linkSlot/bin/linksave_ext",
        b"#!/bin/sh\nprintf 'linksave-ext 0.1.0 mods=1\\n'\n",
    );
    let shared = test_support::test_shared(root.to_path_buf());
    let value = body_json(&get(&shared, "/api/mods", ""));
    assert_eq!(value["runtime_supported"], true);
    assert!(value["runtime_hint"].is_null());
    // Cached: deleting the CLI leaves the flag stable for this session.
    std::fs::remove_file(root.join("System/linkSlot/bin/linksave_ext")).unwrap();
    let value = body_json(&get(&shared, "/api/mods", ""));
    assert_eq!(value["runtime_supported"], true);
}

#[cfg(unix)]
fn install_fake_mods_cli(root: &Path, script: &str) {
    write_file(root, "System/linkSlot/shell/linkslot.sh", script.as_bytes());
}

#[cfg(unix)]
#[test]
fn mods_check_and_test_call_the_cli_with_slot_root() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let created = body_json(&create_mod(&shared, "检查 mod", true));
    let id = created["id"].as_str().expect("id").to_string();
    let action = body_json(&post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": id,
            "name": "检查动作",
            "timing": "before_upload",
            "enabled": true,
            "order": 100,
            "content": "return 1",
        }),
        true,
    ));
    let action_id = action["id"].as_str().expect("action id").to_string();
    install_fake_mods_cli(
        root,
        r#"#!/bin/sh
dir=$(dirname "$0")
{
  printf '%s\n' "$@"
  printf 'SLOT_ROOT=%s\n' "$SLOT_ROOT"
} > "$dir/args.log"
printf 'LINKSLOT_ACTION=mods\nLINKSLOT_RESULT=ok\nLINKSLOT_DETAIL=命令成功\n'
exit 0
"#,
    );

    let response = post(
        &shared,
        "/api/mods/check",
        serde_json::json!({ "id": id, "action": action_id }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["ok"], true);
    assert_eq!(value["code"], 0);
    assert!(value["detail"].as_str().unwrap().contains("命令成功"));
    let args = std::fs::read_to_string(root.join("System/linkSlot/shell/args.log")).unwrap();
    let lines: Vec<&str> = args.lines().collect();
    assert_eq!(
        &lines[0..6],
        &[
            "mods",
            "check",
            "--id",
            id.as_str(),
            "--action",
            action_id.as_str()
        ]
    );
    assert_eq!(lines[6], format!("SLOT_ROOT={}", root.display()));

    // Without --action the CLI checks every action of the mod.
    let response = post(
        &shared,
        "/api/mods/check",
        serde_json::json!({ "id": id }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let args = std::fs::read_to_string(root.join("System/linkSlot/shell/args.log")).unwrap();
    let lines: Vec<&str> = args.lines().collect();
    assert_eq!(&lines[0..4], &["mods", "check", "--id", id.as_str()]);
    assert_eq!(lines[4], format!("SLOT_ROOT={}", root.display()));

    let response = post(
        &shared,
        "/api/mods/test",
        serde_json::json!({ "profile": "default" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["ok"], true);
    assert_eq!(value["code"], 0);
    let args = std::fs::read_to_string(root.join("System/linkSlot/shell/args.log")).unwrap();
    let lines: Vec<&str> = args.lines().collect();
    assert_eq!(&lines[0..4], &["mods", "test", "--profile", "default"]);
    assert_eq!(lines[4], format!("SLOT_ROOT={}", root.display()));

    // An old CLI that has no `mods` subcommand is a readable 200 result, never
    // a Web 500, and the hint points at the upgrade.
    install_fake_mods_cli(
        root,
        "#!/bin/sh\nprintf 'linkSlot: 未知命令 mods\\n' >&2\nexit 2\n",
    );
    let response = post(
        &shared,
        "/api/mods/check",
        serde_json::json!({ "id": id }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["ok"], false);
    assert_eq!(value["code"], 2);
    assert!(
        value["hint"].as_str().unwrap().contains("不支持"),
        "{value}"
    );
}

#[cfg(not(unix))]
#[test]
fn mods_cli_spawn_failure_is_reported_without_500() {
    let dir = temp_root();
    let root = dir.path();
    let shared = test_support::test_shared(root.to_path_buf());
    let created = body_json(&create_mod(&shared, "检查 mod", true));
    let id = created["id"].as_str().expect("id").to_string();
    let response = post(
        &shared,
        "/api/mods/check",
        serde_json::json!({ "id": id }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["ok"], false);
    assert!(value["hint"].as_str().unwrap().contains("linkSlot CLI"));
}

#[test]
fn action_api_roundtrips_after_boot_delay_and_rejects_out_of_range() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let created = body_json(&create_mod(&shared, "开机 mod", true));
    let id = created["id"].as_str().expect("id").to_string();
    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": id,
            "name": "开机动作",
            "timing": "after_boot",
            "enabled": true,
            "order": 100,
            "boot_delay_minutes": 15,
            "content": "log.info('boot')",
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let action = body_json(&response);
    assert_eq!(action["boot_delay_minutes"], 15);
    let action_id = action["id"].as_str().expect("action id").to_string();
    let detail = body_json(&get(
        &shared,
        "/api/mods/action",
        &format!("id={id}&action={action_id}"),
    ));
    assert_eq!(detail["boot_delay_minutes"], 15);

    // Older mod pages do not send the new field while editing an action; the
    // existing delay must be preserved, not reset to 0.
    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": id,
            "action_id": action_id,
            "name": "开机动作改名",
            "timing": "after_boot",
            "enabled": true,
            "order": 100,
            "content": "return",
            "revision": detail["revision"],
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert_eq!(body_json(&response)["boot_delay_minutes"], 15);

    let response = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": id,
            "name": "开机动作",
            "timing": "after_boot",
            "enabled": true,
            "order": 100,
            "boot_delay_minutes": 1441,
            "content": "return",
        }),
        true,
    );
    assert_eq!(response.status, 400, "{}", body_text(&response));
}

#[test]
fn upgrade_upload_is_stage_only_and_requires_a_valid_zip() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let status = body_json(&get(&shared, "/api/upgrade/status", ""));
    assert_eq!(status["state"], "idle");

    let mut missing = request(Method::Post, "/api/upgrade", "");
    missing.body = b"not a zip".to_vec();
    assert_eq!(route(&shared, &missing).status, 403);

    let mut invalid = with_slot_header(request(Method::Post, "/api/upgrade", ""));
    invalid.body = b"not a zip".to_vec();
    let response = route(&shared, &invalid);
    assert_eq!(response.status, 400, "{}", body_text(&response));

    let mut apply = with_slot_header(request(Method::Post, "/api/upgrade/apply", ""));
    apply.body = b"{}".to_vec();
    assert_eq!(route(&shared, &apply).status, 404);
}

#[test]
fn upgrade_upload_over_tcp_is_spooled_staged_and_cleans_temporary_files() {
    let dir = temp_root();
    let mut server = start_server(dir.path());
    let port = server.port();
    let package = slot_card_ops::test_support::valid_package("99.0.0");
    let mut raw = format!(
        "POST /api/upgrade HTTP/1.1\r\nHost: slot\r\nX-Slot-Web: 1\r\nContent-Type: application/zip\r\nContent-Length: {}\r\n\r\n",
        package.len()
    )
    .into_bytes();
    raw.extend_from_slice(&package);

    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    stream.write_all(&raw).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let (header, body) = split_response(&response);
    assert!(header.starts_with("HTTP/1.1 200 OK"), "{header}");
    let value: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["target"], "99.0.0");
    assert!(dir
        .path()
        .join("linkSlot/Config/upgrade/stage/System/linkSlot/bin/linkslot")
        .is_file());
    assert_eq!(
        body_json(&get(&test_support::test_shared(dir.path().to_path_buf()), "/api/upgrade/status", ""))["state"],
        "staged"
    );
    let leftovers: Vec<String> = std::fs::read_dir(dir.path().join("linkSlot/Config/upgrade"))
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| name.starts_with(".upgrade-upload") || name.starts_with(".stage-build"))
        .collect();
    assert!(leftovers.is_empty(), "temporary upload files left: {leftovers:?}");
    server.stop();
}

#[test]
fn os_upgrade_upload_stages_kind_os_checks_compat_and_blocks_during_apply() {
    static PPUPDATE_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _env_guard = PPUPDATE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let previous = std::env::var_os("PPUPDATE_ROOT");
    let rootfs_dir = tempfile::tempdir().unwrap();
    slot_card_ops::test_support::write_test_rootfs(rootfs_dir.path(), "1.5.2");
    unsafe {
        std::env::set_var("PPUPDATE_ROOT", rootfs_dir.path());
    }
    struct EnvRestore(Option<std::ffi::OsString>);
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            unsafe {
                match &self.0 {
                    Some(value) => std::env::set_var("PPUPDATE_ROOT", value),
                    None => std::env::remove_var("PPUPDATE_ROOT"),
                }
            }
        }
    }
    let _restore = EnvRestore(previous);

    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    // 1. Valid OS package: staged as kind="os", compatible against OS 1.5.2.
    let pkg_ok = slot_card_ops::test_support::valid_os_zip("1.5.3", "1.5.2", "1.5.2", "rg34xx", "h700");
    let response = post_bytes(&shared, "/api/upgrade", "", &pkg_ok, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["ok"], true);
    assert_eq!(value["kind"], "os");
    assert_eq!(value["state"], "staged");
    assert_eq!(value["target"], "1.5.3");
    assert_eq!(value["compatible"], true);
    assert_eq!(value["current_os_version"], "1.5.2");
    assert!(dir.path().join("linkSlot/Config/upgrade/os-stage").is_dir());

    let status = body_json(&get(&shared, "/api/upgrade/status", ""));
    assert_eq!(status["kind"], "os");
    assert_eq!(status["state"], "staged");
    assert_eq!(status["compatible"], true);
    assert_eq!(status["current_os_version"], "1.5.2");

    // 2. app.os_min above current OS: allowed to stage, marked incompatible with reason.
    let pkg_incompat =
        slot_card_ops::test_support::valid_os_zip("1.5.4", "1.5.2", "1.5.3", "rg34xx", "h700");
    let response = post_bytes(&shared, "/api/upgrade", "", &pkg_incompat, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["kind"], "os");
    assert_eq!(value["target"], "1.5.4");
    assert_eq!(value["compatible"], false);
    assert!(value["compat_error"].as_str().unwrap().contains("1.5.3"));

    // 3. min_baseline above current OS: hard rejected with 400 and previous stage kept.
    let pkg_too_low_base =
        slot_card_ops::test_support::valid_os_zip("1.5.5", "1.6.0", "1.5.2", "rg34xx", "h700");
    let response = post_bytes(&shared, "/api/upgrade", "", &pkg_too_low_base, true);
    assert_eq!(response.status, 400, "{}", body_text(&response));
    let status = body_json(&get(&shared, "/api/upgrade/status", ""));
    assert_eq!(status["target"], "1.5.4", "failed upload must not clobber staged package");
    assert_eq!(status["state"], "staged");

    // 4. Old/same OS version and wrong device are rejected with 400.
    let pkg_same = slot_card_ops::test_support::valid_os_zip("1.5.2", "1.5.2", "1.5.2", "rg34xx", "h700");
    assert_eq!(post_bytes(&shared, "/api/upgrade", "", &pkg_same, true).status, 400);
    let pkg_device = slot_card_ops::test_support::valid_os_zip("1.5.6", "1.5.2", "1.5.2", "rg40xx", "h700");
    assert_eq!(post_bytes(&shared, "/api/upgrade", "", &pkg_device, true).status, 400);

    // 5. While state is applying/rebooting: POST /api/upgrade -> 409 Conflict (not 400).
    let status_path = dir.path().join("linkSlot/Config/upgrade/status.json");
    for busy in ["applying", "rebooting"] {
        let busy_json = serde_json::json!({
            "state": busy,
            "target": "1.5.4",
            "kind": "os",
            "message": "busy",
        });
        std::fs::write(&status_path, serde_json::to_vec(&busy_json).unwrap()).unwrap();
        let response = post_bytes(&shared, "/api/upgrade", "", &pkg_ok, true);
        assert_eq!(response.status, 409, "state={busy}: {}", body_text(&response));
    }

    // L2 package upload is still unaffected by kind=os fields (when not applying).
    let l2_pkg = slot_card_ops::test_support::valid_package("99.0.1");
    let response = post_bytes(&shared, "/api/upgrade", "", &l2_pkg, true);
    // state is still 'rebooting' from the loop above -> must be rejected 409 too.
    assert_eq!(response.status, 409, "{}", body_text(&response));
    let clean_status = serde_json::json!({"state": "staged", "target": "1.5.4", "kind": "os"});
    std::fs::write(&status_path, serde_json::to_vec(&clean_status).unwrap()).unwrap();
    let response = post_bytes(&shared, "/api/upgrade", "", &l2_pkg, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = body_json(&response);
    assert_eq!(value["kind"], "app");
    assert_eq!(value["target"], "99.0.1");
}

#[test]
fn gbastation_endpoints_validate_the_origin_and_guard_writes() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let status = body_json(&get(&shared, "/api/gbastation/status", ""));
    assert_eq!(status["running"], false);

    let missing = post_bytes(&shared, "/api/gbastation/games", "", b"{}", true);
    assert_eq!(missing.status, 400, "{}", body_text(&missing));

    let https = post_bytes(
        &shared,
        "/api/gbastation/games",
        "",
        br#"{"base_url":"https://192.168.1.23:8080"}"#,
        true,
    );
    assert_eq!(https.status, 502, "{}", body_text(&https));

    let unguarded = post_bytes(
        &shared,
        "/api/gbastation/start",
        "",
        br#"{"base_url":"https://192.168.1.23:8080","keys":["x"]}"#,
        false,
    );
    assert_eq!(unguarded.status, 403, "{}", body_text(&unguarded));

    let bad_origin = post_bytes(
        &shared,
        "/api/gbastation/start",
        "",
        br#"{"base_url":"https://192.168.1.23:8080","keys":["x"]}"#,
        true,
    );
    assert_eq!(bad_origin.status, 400, "{}", body_text(&bad_origin));
}

#[test]
fn achievements_api_lists_installed_games_and_one_game() {
    let dir = temp_root();
    let root = dir.path();
    let sha = "d".repeat(64);
    write_file(
        root,
        "linkSlot/Achievements/defs/FC/Contra.json",
        r#"{"schema":1,"game":{"platform":"FC","sha256":"SHA256","title":"魂斗罗"},"achievements":[{"id":"ra:4266","title":"初入丛林","description":"通过第 1 关：丛林。","points":5,"engine":"rcheevos","condition":"0xH00bc=1"}]}"#.replace("SHA256", &sha).as_bytes(),
    );
    write_file(
        root,
        &format!("linkSlot/Achievements/games/FC/{sha}.json"),
        r#"{"schema":1,"platform":"FC","sha256":"SHA256","unlocks":{"ra:4266":100},"updated_at":100}"#.replace("SHA256", &sha).as_bytes(),
    );
    write_file(
        root,
        &format!("linkSlot/Achievements/badges/FC/{sha}/4266.png"),
        b"test-badge-png",
    );
    let shared = test_support::test_shared(root.to_path_buf());

    let list = response_json(&get(&shared, "/api/achievements", ""));
    let games = list["games"].as_array().expect("installed games");
    assert_eq!(games.len(), 1);
    assert_eq!(games[0]["platform"], "FC");
    assert_eq!(games[0]["stem"], "Contra");
    assert_eq!(games[0]["total"], 1);
    assert_eq!(games[0]["unlocked"], 1);

    let value = response_json(&get(
        &shared,
        "/api/achievements/game",
        &format!("platform=FC&sha256={sha}"),
    ));
    assert_eq!(value["game"]["title"], "魂斗罗");
    assert_eq!(value["game"]["sha256"], sha);
    assert_eq!(value["summary"]["unlocked"], 1);
    assert_eq!(value["summary"]["total"], 1);
    assert_eq!(value["achievements"][0]["id"], "ra:4266");
    assert_eq!(value["achievements"][0]["unlocked"], true);
    let expected = format!("/api/achievements/badge?platform=FC&sha256={sha}&id=4266");
    assert_eq!(value["achievements"][0]["badge"], expected);

    let badge = get(
        &shared,
        "/api/achievements/badge",
        &format!("platform=FC&sha256={sha}&id=4266"),
    );
    assert_eq!(badge.status, 200);
    assert_eq!(badge.content_type, "image/png");
    assert_eq!(badge.body, b"test-badge-png");
}

#[test]
fn only_one_long_task_can_claim_busy() {
    let root = tempfile::tempdir().unwrap();
    let shared = test_support::test_shared(root.path().to_path_buf());
    let lease = shared
        .try_begin_busy()
        .expect("the first long task should claim the slot");
    assert!(
        shared.try_begin_busy().is_none(),
        "a second long task overwrote the owner's busy flag"
    );
    drop(lease);
    assert!(!shared.is_busy(), "dropping the lease did not release busy");
    let lease = shared
        .try_begin_busy()
        .expect("the slot stayed stuck after release");
    drop(lease);
    assert!(!shared.is_busy());
}

#[test]
fn a_script_only_save_keeps_the_action_ui_and_capabilities() {
    let root = tempfile::tempdir().unwrap();
    let shared = test_support::test_shared(root.path().to_path_buf());
    let created = create_mod(&shared, "芯片测试", true);
    assert_eq!(created.status, 200, "{}", body_text(&created));
    let mod_id = body_json(&created)["id"]
        .as_str()
        .expect("mod id")
        .to_string();

    let created = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": mod_id,
            "name": "同步",
            "timing": "manual",
            "enabled": true,
            "order": 100,
            "content": "return",
            "ui": {
                "animation": "cloud_sync",
                "title": "同步测试",
                "units": ["sav"],
                "show_cloud": true
            },
            "capabilities": ["fs:saves"]
        }),
        true,
    );
    assert_eq!(created.status, 200, "{}", body_text(&created));
    let created = body_json(&created);
    let action_id = created["id"].as_str().expect("action id").to_string();
    assert_eq!(created["ui"]["animation"], "cloud_sync");
    assert_eq!(created["capabilities"][0], "fs:saves");

    // The action editor and the Web bridge update scripts without echoing the
    // optional declarations.  They must survive, or the chip disappears.
    let updated = post(
        &shared,
        "/api/mods/action",
        serde_json::json!({
            "id": mod_id,
            "action_id": action_id,
            "name": "同步 v2",
            "timing": "manual",
            "enabled": true,
            "order": 100,
            "content": "return 1",
            "revision": created["revision"]
        }),
        true,
    );
    assert_eq!(updated.status, 200, "{}", body_text(&updated));
    let updated = body_json(&updated);
    assert_eq!(updated["ui"]["animation"], "cloud_sync");
    assert_eq!(updated["ui"]["title"], "同步测试");
    assert_eq!(updated["capabilities"][0], "fs:saves");

    let detail = body_json(&get(
        &shared,
        "/api/mods/action",
        &format!("id={mod_id}&action={action_id}"),
    ));
    assert_eq!(detail["ui"]["animation"], "cloud_sync");
}

// ---------------------------------------------------------- extension packs

/// 平台包安装/卸载后，书架必须马上重扫。
///
/// 激活门读的是 `installed.json`：装完包不置位 `library_changed`，用户就得
/// 重启才看得见街机；卸载后不置位，货架上会留着点开报错的条目。
#[test]
fn installing_and_removing_a_platform_pack_marks_the_library_changed() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    assert!(
        !shared.library_changed.load(Ordering::Acquire),
        "启动时不该有待刷新的库"
    );

    let mut install = with_slot_header(request(Method::Post, "/api/packs/install", ""));
    install.body = slot_card_ops::test_support::platform_pack(b"\x7fELF fbneo");
    let response = route(&shared, &install);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(
        shared.library_changed.swap(false, Ordering::AcqRel),
        "安装平台包后没有标记库变更，街机要重启才出现"
    );
    assert!(
        slot_store::platform_packs::active(dir.path(), slot_store::Platform::Arcade),
        "包装好了但激活门没认到"
    );

    // 失败路径不得置位：一个坏包不该让整台机器重扫游戏库。
    let mut broken = with_slot_header(request(Method::Post, "/api/packs/install", ""));
    broken.body = b"not a zip".to_vec();
    assert_eq!(route(&shared, &broken).status, 400);
    assert!(
        !shared.library_changed.load(Ordering::Acquire),
        "安装失败却标了库变更"
    );

    let response = post(
        &shared,
        "/api/packs/remove",
        serde_json::json!({ "id": "arcade-neogeo" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    assert!(
        shared.library_changed.swap(false, Ordering::AcqRel),
        "卸载平台包后没有标记库变更，货架会留着点不开的条目"
    );
    assert!(
        !slot_store::platform_packs::active(dir.path(), slot_store::Platform::Arcade),
        "卸载后平台还亮着"
    );
}

#[test]
fn clearing_logs_requires_the_header_and_a_writable_device() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("linkSlot/Logs/crash")).unwrap();
    std::fs::write(root.join("linkSlot/Logs/linkSlot.log"), b"line\n").unwrap();
    std::fs::write(root.join("linkSlot/Logs/crash/cores.log"), b"signal\n").unwrap();
    std::fs::create_dir_all(root.join("linkSlot/Config")).unwrap();
    std::fs::write(root.join("linkSlot/Config/config.toml"), b"keep\n").unwrap();
    let shared = test_support::test_shared(root.to_path_buf());

    let response = post_query(&shared, "/api/logs/clear", "", false);
    assert_eq!(response.status, 403);
    assert_eq!(
        std::fs::read_to_string(root.join("linkSlot/Logs/linkSlot.log")).unwrap(),
        "line\n"
    );

    shared.writable.store(false, Ordering::Relaxed);
    let response = post_query(&shared, "/api/logs/clear", "", true);
    assert_eq!(response.status, 409);
    shared.writable.store(true, Ordering::Relaxed);

    let response = post_query(&shared, "/api/logs/clear", "", true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let value = response_json(&response);
    assert_eq!(value["cleared"].as_u64(), Some(2));
    assert_eq!(value["failed"].as_u64(), Some(0));
    for path in [
        "linkSlot/Logs/linkSlot.log",
        "linkSlot/Logs/crash/cores.log",
    ] {
        assert!(root.join(path).is_file(), "{path} was removed");
        assert_eq!(
            std::fs::metadata(root.join(path)).unwrap().len(),
            0,
            "{path} was not truncated"
        );
    }
    assert_eq!(
        std::fs::read_to_string(root.join("linkSlot/Config/config.toml")).unwrap(),
        "keep\n",
        "a file outside Logs/ was touched"
    );
}

// ------------------------------------------------------------ 截图

/// 一张截图 + 它的缩略图缓存，路径对齐设备侧 `crate::shot` 的布局。
fn shot_fixture(root: &Path, platform: &str, game: &str, stamp: &str, bytes: &[u8]) -> String {
    let rel = format!("Screenshots/{platform}/{game}/{stamp}.png");
    write_file(root, &rel, bytes);
    write_file(
        root,
        &format!("linkSlot/Metadata/shots/{platform}/{game}/{stamp}.png"),
        bytes,
    );
    rel
}

fn shot_query(rel: &str) -> String {
    format!("path={}", util::encode_query(rel))
}

#[test]
fn the_shot_list_groups_by_game_and_carries_urls() {
    let dir = temp_root();
    let root = dir.path();
    shot_fixture(root, "GBA", "Emerald", "2026-12-13_22-31-05", b"one");
    shot_fixture(root, "GBA", "Emerald", "2026-12-13_22-35-05", b"two");
    shot_fixture(root, "FC", "Contra", "2026-12-12_10-00-00", b"three");
    let shared = test_support::test_shared(root.to_path_buf());

    let response = get(&shared, "/api/shots", "");
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["total"], 3);
    assert_eq!(body["truncated"], false);
    let groups = body["groups"].as_array().expect("groups");
    assert_eq!(groups.len(), 2);
    // 最新的游戏在最前面。
    assert_eq!(groups[0]["platform"], "GBA");
    assert_eq!(groups[0]["game"], "Emerald");
    assert_eq!(groups[0]["count"], 2);
    assert_eq!(groups[0]["latest"], "2026-12-13_22-35-05");
    let first = &groups[0]["shots"][0];
    assert_eq!(first["stamp"], "2026-12-13_22-35-05");
    assert_eq!(
        first["path"],
        "Screenshots/GBA/Emerald/2026-12-13_22-35-05.png"
    );
    assert!(first["url"]
        .as_str()
        .unwrap()
        .starts_with("/api/shots/file?path=Screenshots%2FGBA%2FEmerald%2F"));
    assert!(first["thumb"]
        .as_str()
        .unwrap()
        .starts_with("/api/shots/thumb?path=Screenshots%2FGBA%2F"));
}

#[test]
fn an_empty_card_lists_no_shots() {
    let dir = temp_root();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let response = get(&shared, "/api/shots", "");
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["total"], 0);
    assert_eq!(body["bytes"], 0);
    assert!(body["groups"].as_array().unwrap().is_empty());
}

#[test]
fn a_shot_is_served_as_png_and_revalidates_with_an_etag() {
    let dir = temp_root();
    let rel = shot_fixture(dir.path(), "GBA", "Emerald", "2026-12-13_22-31-05", b"png-bytes");
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let response = get(&shared, "/api/shots/file", &shot_query(&rel));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "image/png");
    assert_eq!(response.body, b"png-bytes");
    let etag = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
        .map(|(_, value)| value.clone())
        .expect("a shot reply carries no ETag");

    let mut conditional = request(Method::Get, "/api/shots/file", &shot_query(&rel));
    conditional.headers.insert("if-none-match".to_string(), etag);
    let revalidated = route(&shared, &conditional);
    assert_eq!(revalidated.status, 304, "the ETag did not revalidate");
    assert!(revalidated.body.is_empty());
}

#[test]
fn the_shot_thumbnail_comes_from_the_private_cache() {
    let dir = temp_root();
    let rel = shot_fixture(dir.path(), "GBA", "Emerald", "2026-12-13_22-31-05", b"big");
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let response = get(&shared, "/api/shots/thumb", &shot_query(&rel));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "image/png");

    // 缓存删掉就是 404：页面会回退加载原图，截图本身不动。
    std::fs::remove_file(
        dir.path()
            .join("linkSlot/Metadata/shots/GBA/Emerald/2026-12-13_22-31-05.png"),
    )
    .unwrap();
    let missing = get(&shared, "/api/shots/thumb", &shot_query(&rel));
    assert_eq!(missing.status, 404);
    let original = get(&shared, "/api/shots/file", &shot_query(&rel));
    assert_eq!(original.status, 200, "缩略图缺失不该影响原图");
}

#[test]
fn a_shot_path_outside_the_screenshots_root_is_refused() {
    let dir = temp_root();
    write_file(dir.path(), "States/GBA/mgba/Emerald/resume.png", b"png");
    let shared = test_support::test_shared(dir.path().to_path_buf());

    for raw in [
        "States/GBA/mgba/Emerald/resume.png",
        "Screenshots/../States/GBA/x.png",
        "/etc/passwd",
        "Screenshots/GBA/Emerald/note.txt",
    ] {
        let response = get(&shared, "/api/shots/file", &shot_query(raw));
        assert!(
            response.status == 400 || response.status == 403,
            "{raw} was not refused: {}",
            response.status
        );
    }
}

#[test]
fn deleting_a_shot_needs_the_header_the_writable_card_and_cleans_up() {
    let dir = temp_root();
    let rel = shot_fixture(dir.path(), "GBA", "Emerald", "2026-12-13_22-31-05", b"big");
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let no_header = post(
        &shared,
        "/api/shots/delete",
        serde_json::json!({ "paths": [rel] }),
        false,
    );
    assert_eq!(no_header.status, 403, "the write guard was skipped");

    shared
        .writable
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let readonly = post(
        &shared,
        "/api/shots/delete",
        serde_json::json!({ "paths": [rel] }),
        true,
    );
    assert_eq!(readonly.status, 409, "a read-only card accepted a delete");
    shared
        .writable
        .store(true, std::sync::atomic::Ordering::Relaxed);

    let response = post(
        &shared,
        "/api/shots/delete",
        serde_json::json!({ "paths": [rel] }),
        true,
    );
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["deleted"], 1);
    assert!(body["failed"].as_array().unwrap().is_empty());
    assert!(!dir.path().join(&rel).exists(), "截图没被删掉");
    assert!(
        !dir.path().join("Screenshots/GBA/Emerald").exists(),
        "删空的游戏目录没有收走"
    );
    assert!(
        !dir.path()
            .join("linkSlot/Metadata/shots/GBA/Emerald")
            .exists(),
        "缩略图缓存没有跟着清"
    );
}

#[test]
fn one_bad_path_does_not_stop_the_other_deletes() {
    let dir = temp_root();
    let rel = shot_fixture(dir.path(), "GBA", "Emerald", "2026-12-13_22-31-05", b"big");
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let response = post(
        &shared,
        "/api/shots/delete",
        serde_json::json!({
            "paths": ["Screenshots/GBA/Emerald/nope.png", rel],
        }),
        true,
    );
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["deleted"], 1);
    let failed = body["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["path"], "Screenshots/GBA/Emerald/nope.png");
    assert!(!dir.path().join(&rel).exists());
}

fn bgm_test_wav(sample: i16) -> Vec<u8> {
    let samples = vec![sample; 2_400];
    crate::switch_sfx::encode_wav_mono_48k(&samples)
}

#[test]
fn bgm_upload_lists_previews_replaces_and_deletes_real_audio() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let wav = bgm_test_wav(1_000);

    let initial = body_json(&get(&shared, "/api/bgm", ""));
    assert_eq!(initial["tracks"].as_array().unwrap().len(), 0);
    assert_eq!(initial["max_mb"], 32);
    assert_eq!(initial["state"]["enabled"], false);
    assert_eq!(initial["state"]["mode"], "folder");
    assert!(initial["state"]["volume"].is_null());

    let uploaded = put(
        &shared,
        "/api/bgm/upload",
        "name=Theme%20One.WAV",
        &wav,
        true,
    );
    assert_eq!(uploaded.status, 200, "{}", body_text(&uploaded));
    let saved = body_json(&uploaded);
    assert_eq!(saved["replaced"], false);
    assert_eq!(saved["track"]["path"], "Theme One.wav");
    assert_eq!(saved["track"]["format"], "wav");
    assert_eq!(saved["track"]["size"], wav.len());
    assert!(dir.path().join("BGM/Theme One.wav").is_file());

    // Re-uploading the same name replaces in place rather than duplicating.
    let replaced = put(
        &shared,
        "/api/bgm/upload",
        "name=Theme%20One.WAV",
        &bgm_test_wav(-1_000),
        true,
    );
    assert_eq!(replaced.status, 200, "{}", body_text(&replaced));
    assert_eq!(body_json(&replaced)["replaced"], true);
    assert_eq!(
        std::fs::read(dir.path().join("BGM/Theme One.wav")).unwrap(),
        bgm_test_wav(-1_000)
    );

    // Existing per-platform tracks are listed with their relative path too.
    std::fs::create_dir_all(dir.path().join("BGM/GBA")).unwrap();
    std::fs::write(dir.path().join("BGM/GBA/theme.ogg"), b"existing").unwrap();
    let listed = body_json(&get(&shared, "/api/bgm", ""));
    let tracks = listed["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2, "{listed}");
    assert!(tracks.iter().any(|row| row["path"] == "Theme One.wav"));
    let nested = tracks
        .iter()
        .find(|row| row["path"] == "GBA/theme.ogg")
        .unwrap();
    assert_eq!(nested["folder"], "GBA");
    assert_eq!(nested["format"], "ogg");

    let preview = get(&shared, "/api/bgm/file", "path=Theme%20One.wav");
    assert_eq!(preview.status, 200, "{}", body_text(&preview));
    assert_eq!(preview.content_type, "audio/wav");
    assert_eq!(preview.body, bgm_test_wav(-1_000));
    assert!(preview
        .headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("Cache-Control") && value == "no-store"));

    let removed = post(
        &shared,
        "/api/bgm/delete",
        serde_json::json!({"path": "Theme One.wav"}),
        true,
    );
    assert_eq!(removed.status, 200, "{}", body_text(&removed));
    assert!(!dir.path().join("BGM/Theme One.wav").exists());
    assert!(dir.path().join("BGM/GBA/theme.ogg").is_file());
    assert_eq!(body_json(&removed)["tracks"].as_array().unwrap().len(), 1);

    let traversal = post(
        &shared,
        "/api/bgm/delete",
        serde_json::json!({"path": "../Games/GB/Tetris.gb"}),
        true,
    );
    assert_eq!(traversal.status, 404);
    assert!(dir.path().join("Games/GB/Tetris.gb").is_file());
}

#[test]
fn bgm_upload_rejects_guards_bad_audio_foreign_types_and_limits() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    let wav = bgm_test_wav(500);

    let guarded = put(&shared, "/api/bgm/upload", "name=guarded.wav", &wav, false);
    assert_ne!(guarded.status, 200, "write guard must apply");
    assert!(!dir.path().join("BGM/guarded.wav").exists());

    let empty = put(&shared, "/api/bgm/upload", "name=empty.wav", b"", true);
    assert_eq!(empty.status, 400);
    let junk = put(
        &shared,
        "/api/bgm/upload",
        "name=junk.mp3",
        b"not really an audio file",
        true,
    );
    assert_eq!(junk.status, 400, "{}", body_text(&junk));
    let foreign = put(&shared, "/api/bgm/upload", "name=song.flac", &wav, true);
    assert_eq!(foreign.status, 400);
    assert_eq!(
        body_json(&foreign)["error"],
        "背景音乐仅支持 WAV、OGG、MP3"
    );

    // Browser paths are reduced to a safe basename inside BGM/.
    let traversal_name = put(
        &shared,
        "/api/bgm/upload",
        "name=..%2F..%2Fescape.wav",
        &wav,
        true,
    );
    assert_eq!(traversal_name.status, 200, "{}", body_text(&traversal_name));
    assert_eq!(body_json(&traversal_name)["track"]["path"], "escape.wav");
    assert!(dir.path().join("BGM/escape.wav").is_file());
    assert!(!dir.path().join("escape.wav").exists());

    // The effective ceiling is min(32 MB, configured general upload limit).
    shared.set_upload_limit(1024 * 1024);
    let oversized = vec![0u8; 1024 * 1024 + 1];
    let too_big = put(
        &shared,
        "/api/bgm/upload",
        "name=too-big.wav",
        &oversized,
        true,
    );
    assert_eq!(too_big.status, 413, "{}", body_text(&too_big));
    assert!(!dir.path().join("BGM/too-big.wav").exists());
    let info = body_json(&get(&shared, "/api/bgm", ""));
    assert_eq!(info["max_mb"], 1);
    assert_eq!(info["tracks"].as_array().unwrap().len(), 1);

    // No temporary uploads survive rejected/failed writes.
    let leftovers: Vec<String> = std::fs::read_dir(dir.path().join("BGM"))
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| name.starts_with(".bgm-upload"))
        .collect();
    assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");
}

#[test]
fn bgm_upload_requires_an_authenticated_write_and_preview_checks_paths() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());
    assert_eq!(
        get(&shared, "/api/bgm/file", "path=../secret.mp3").status,
        404
    );
    let missing_delete = post(
        &shared,
        "/api/bgm/delete",
        serde_json::json!({"path": "nope.wav"}),
        false,
    );
    assert_ne!(missing_delete.status, 200);
}

#[test]
fn bgm_settings_validate_and_queue_a_merged_live_request() {
    let dir = rom_fixture();
    let shared = test_support::test_shared(dir.path().to_path_buf());

    let saved = post(
        &shared,
        "/api/bgm/settings",
        serde_json::json!({"enabled": true, "mode": "shuffle", "volume": 7}),
        true,
    );
    assert_eq!(saved.status, 200, "{}", body_text(&saved));
    let body = body_json(&saved);
    assert_eq!(body["state"]["enabled"], true);
    assert_eq!(body["state"]["mode"], "shuffle");
    assert_eq!(body["state"]["volume"], 7);
    let request = shared.take_bgm_request().expect("queued for App");
    assert_eq!(request.enabled, Some(true));
    assert_eq!(request.mode, Some(slot_store::BgmPlayMode::Shuffle));
    assert_eq!(request.volume, Some(Some(7)));
    assert!(shared.take_bgm_request().is_none(), "take consumes it");

    // Multiple updates before the App consumes them are merged, including an
    // explicit null meaning "follow system volume".
    assert_eq!(
        post(
            &shared,
            "/api/bgm/settings",
            serde_json::json!({"mode": "single"}),
            true,
        )
        .status,
        200
    );
    assert_eq!(
        post(
            &shared,
            "/api/bgm/settings",
            serde_json::json!({"volume": null}),
            true,
        )
        .status,
        200
    );
    let merged = shared.take_bgm_request().unwrap();
    assert_eq!(merged.enabled, None);
    assert_eq!(merged.mode, Some(slot_store::BgmPlayMode::SingleLoop));
    assert_eq!(merged.volume, Some(None));

    for bad in [
        serde_json::json!({}),
        serde_json::json!({"enabled": "yes"}),
        serde_json::json!({"mode": "backwards"}),
        serde_json::json!({"volume": 0}),
        serde_json::json!({"volume": 11}),
        serde_json::json!({"volume": "default"}),
    ] {
        let response = post(&shared, "/api/bgm/settings", bad.clone(), true);
        assert_eq!(response.status, 400, "{bad} -> {}", body_text(&response));
    }
    assert!(shared.take_bgm_request().is_none());

    let guarded = post(
        &shared,
        "/api/bgm/settings",
        serde_json::json!({"enabled": false}),
        false,
    );
    assert_ne!(guarded.status, 200);
    assert!(shared.take_bgm_request().is_none());
}

fn collection_zip(platform: &str, entry: &str, bytes: &[u8]) -> Vec<u8> {
    let manifest = serde_json::json!({
        "format": "linkslot-collection",
        "version": 2,
        "platform": platform,
        "created": 0,
        "games": [entry],
        "hashes": {},
    });
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    zip_bytes(&[
        ("linkSlot-collection.json", manifest_bytes.as_slice()),
        (entry, bytes),
    ])
}

fn upload_collection_zip(shared: &Arc<Shared>, zip: &[u8]) {
    let response = post(shared, "/api/collection/upload/start", serde_json::json!({}), true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
    let response = put(shared, "/api/collection/upload", "offset=0", zip, true);
    assert_eq!(response.status, 200, "{}", body_text(&response));
}

fn wait_collection_import(shared: &Arc<Shared>) {
    for _ in 0..200 {
        let done = shared
            .collection_status
            .lock()
            .map(|status| status.finished && !status.running)
            .unwrap_or(false);
        if done {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("collection import did not finish in time");
}

#[test]
fn collection_upload_finish_preserves_platform_subfolders() {
    let dir = temp_root();
    let root = dir.path();
    write_file(root, "Games/GBA/Existing.gba", b"existing");
    let shared = test_support::test_shared(root.to_path_buf());

    // Explicit base: the pack lands under Games/GBA/<base>/.
    let gba = collection_zip("GBA", "Games/GBA/Test.gba", b"rom");
    upload_collection_zip(&shared, &gba);
    let response = post(
        &shared,
        "/api/collection/upload/finish",
        serde_json::json!({ "overwrite": true, "base": "动作游戏/横版" }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    wait_collection_import(&shared);
    assert_eq!(
        std::fs::read(root.join("Games/GBA/动作游戏/横版/Test.gba")).unwrap(),
        b"rom"
    );

    // Browser relative_path: the platform segment is the root, the rest is base.
    let gba2 = collection_zip("GBA", "Games/GBA/Test2.gba", b"rom2");
    upload_collection_zip(&shared, &gba2);
    let response = post(
        &shared,
        "/api/collection/upload/finish",
        serde_json::json!({
            "overwrite": true,
            "relative_path": "整合包/GBA/动作游戏/横版/Test2.zip"
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    wait_collection_import(&shared);
    assert_eq!(
        std::fs::read(root.join("Games/GBA/动作游戏/横版/Test2.gba")).unwrap(),
        b"rom2"
    );

    // Unsupported platform refuses an explicit folder.
    let ons = collection_zip("ONS", "Games/ONS/Demo.zip", b"ons-zip");
    upload_collection_zip(&shared, &ons);
    let response = post(
        &shared,
        "/api/collection/upload/finish",
        serde_json::json!({ "overwrite": true, "base": "视觉小说" }),
        true,
    );
    assert_eq!(response.status, 400, "{}", body_text(&response));
    assert!(body_text(&response).contains("不支持子文件夹导入"));
    assert!(!root.join("Games/ONS/视觉小说").exists());
    assert!(!root.join(crate::collection::UPLOAD_TEMP).exists());

    // Relative path for ONS is ignored so the game still lands at Games/ONS/.
    upload_collection_zip(&shared, &ons);
    let response = post(
        &shared,
        "/api/collection/upload/finish",
        serde_json::json!({
            "overwrite": true,
            "relative_path": "整合包/ONS/视觉小说/Demo.zip"
        }),
        true,
    );
    assert_eq!(response.status, 200, "{}", body_text(&response));
    wait_collection_import(&shared);
    assert!(root.join("Games/ONS/Demo.zip").is_file());
    assert!(!root.join("Games/ONS/视觉小说").exists());
}
