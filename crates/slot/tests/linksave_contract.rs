//! Contract tests against a real `linksave` binary.
//!
//! These run only when `LINKSAVE_BIN` points at a LinkSave **≥ 0.0.3**
//! executable (CI builds the engine and sets it; locally the release binary
//! works too).  They lock in the three neutral defaults the 0.0.3 refactor
//! introduced — profile-driven layout, `<root>/linksave` private directory and
//! cloud `layout.json` app `linksave` — which the frontend must always override
//! with `--profile linkslot --data-dir linkSlot` and `app = "linkSlot"`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

fn engine() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LINKSAVE_BIN")?);
    path.is_file().then_some(path)
}

macro_rules! require_engine {
    () => {
        match engine() {
            Some(engine) => engine,
            None => {
                eprintln!("skip: 设置 LINKSAVE_BIN 指向 LinkSave ≥ 0.0.3 的 linksave 才能跑契约测试");
                return;
            }
        }
    };
}

/// A temporary card with one GBA ROM and a legacy (pre-0.0.3) config body.
fn card() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp card");
    let root = dir.path();
    std::fs::create_dir_all(root.join("Games/GBA")).expect("games dir");
    std::fs::create_dir_all(root.join("linkSlot/Config")).expect("config dir");
    std::fs::write(root.join("Games/GBA/demo.gba"), b"not really a rom").expect("rom");
    std::fs::write(
        root.join("linkSlot/Config/config.toml"),
        "[webdav]\nurl = \"http://127.0.0.1:9/dav\"\nremote_root = \"/linkSlot\"\nusername = \"me\"\npassword = \"\"\n",
    )
    .expect("config");
    dir
}

fn run(engine: &Path, root: &Path, args: &[&str]) -> std::process::Output {
    let mut command = Command::new(engine);
    command.args(args).arg("--root").arg(root);
    command.output().expect("run linksave")
}

fn run_batch(engine: &Path, root: &Path, ops: &str) -> Vec<Value> {
    let mut child = Command::new(engine)
        .args(["remote", "batch", "--root"])
        .arg(root)
        // The card's engine flags are part of the contract: without the data
        // directory the engine looks in `<root>/linksave` and finds no config.
        .args(["--profile", "linkslot", "--data-dir", "linkSlot"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn remote batch");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(ops.as_bytes())
        .expect("write ops");
    let output = child.wait_with_output().expect("batch output");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn last_json(stdout: &[u8]) -> Value {
    String::from_utf8_lossy(stdout)
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .next()
        .expect("a NDJSON result line")
}

#[test]
fn version_reports_the_modern_contract() {
    let engine = require_engine!();
    let output = Command::new(&engine)
        .args(["version", "--json"])
        .output()
        .expect("version");
    let value = last_json(&output.stdout);
    assert_eq!(value["protocol"], 1, "{value}");
    let features: Vec<&str> = value["features"]
        .as_array()
        .expect("features")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(features.contains(&"profile"), "{features:?}");
    assert!(features.contains(&"data-dir"), "{features:?}");
}

#[test]
fn the_card_must_name_its_profile_and_private_directory() {
    let engine = require_engine!();
    let dir = card();
    let root = dir.path();

    // Without the flags the engine uses its neutral defaults: `roms/` instead
    // of `Games/`, so the ROM is not found and the run ends as a config error.
    let bare = run(
        &engine,
        root,
        &["sync", "--platform", "GBA", "--emulator", "mgba", "--game", "demo"],
    );
    assert_eq!(
        bare.status.code(),
        Some(3),
        "a bare sync must not find the card layout: {}",
        String::from_utf8_lossy(&bare.stdout)
    );

    // With them the card is found and the run reaches the network (no server
    // listens on 127.0.0.1:9), which is the failure this test expects.
    let tagged = run(
        &engine,
        root,
        &[
            "sync",
            "--platform",
            "GBA",
            "--emulator",
            "mgba",
            "--game",
            "demo",
            "--profile",
            "linkslot",
            "--data-dir",
            "linkSlot",
        ],
    );
    assert_ne!(
        tagged.status.code(),
        Some(3),
        "the card config must be found: {}",
        String::from_utf8_lossy(&tagged.stdout)
    );
    assert_eq!(tagged.status.code(), Some(1), "expected a network failure");
}

#[test]
fn resolve_uses_the_linkslot_layout() {
    let engine = require_engine!();
    let dir = card();
    let output = run(
        &engine,
        dir.path(),
        &[
            "resolve",
            "--platform",
            "GBA",
            "--emulator",
            "mgba",
            "--game",
            "demo",
            "--profile",
            "linkslot",
            "--data-dir",
            "linkSlot",
            "--json",
        ],
    );
    let value = last_json(&output.stdout);
    assert_eq!(
        value["ok"],
        true,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(value["data"]["profile"], "linkslot");
    let state = value["data"]["local"]["state_dir"]
        .as_str()
        .expect("state dir")
        .replace('\\', "/");
    assert!(state.ends_with("States/GBA/mgba/demo"), "{state}");
    let sav = value["data"]["local"]["sav_path"]
        .as_str()
        .expect("sav path")
        .replace('\\', "/");
    assert!(sav.ends_with("Saves/GBA/demo.sav"), "{sav}");
}

#[test]
fn the_migrated_config_keeps_the_link_slot_cloud_app() {
    let engine = require_engine!();
    let dir = card();
    let note = slot::linkcfg::ensure_engine_defaults(dir.path()).expect("migration writes app");
    assert!(note.contains("config.toml"), "{note}");

    let output = run(
        &engine,
        dir.path(),
        &["config", "show", "--data-dir", "linkSlot", "--json"],
    );
    let value = last_json(&output.stdout);
    assert_eq!(
        value["ok"],
        true,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(value["data"]["app"], "linkSlot", "{value}");
    assert_eq!(value["data"]["webdav"]["remote_root"], "/linkSlot");
}

#[test]
fn remote_batch_reports_the_webdav_operations() {
    let engine = require_engine!();
    let dir = card();
    let replies = run_batch(&engine, dir.path(), "{\"op\":\"caps\"}\n");
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["ok"], true);
    assert_eq!(replies[0]["caps"]["get"], true, "{:?}", replies[0]);
    assert_eq!(replies[0]["caps"]["rename"], true, "{:?}", replies[0]);
}

#[test]
fn probe_is_available_or_absent_by_design() {
    let engine = require_engine!();
    let dir = card();
    let output = run(
        &engine,
        dir.path(),
        &["probe", "--data-dir", "linkSlot", "--json"],
    );
    let text = String::from_utf8_lossy(&output.stdout);
    if text.contains("未知命令") {
        // No shipped 0.0.x engine has `probe` (checked 0.0.3/0.0.4): the
        // frontend always falls back to the `remote batch` write probe.
        return;
    }
    let value = last_json(&output.stdout);
    assert_eq!(value["ok"], false, "{value}");
    assert_eq!(value["error"], "net", "{value}");
}

#[test]
fn the_config_reports_the_configured_backend_kind() {
    let engine = require_engine!();
    let dir = card();
    std::fs::write(
        dir.path().join("linkSlot/Config/config.toml"),
        "[webdav]\nkind = \"http\"\nurl = \"http://127.0.0.1:9/v1\"\nremote_root = \"/linkSlot\"\nusername = \"me\"\n",
    )
    .expect("config");
    let output = run(
        &engine,
        dir.path(),
        &[
            "config",
            "show",
            "--json",
            "--profile",
            "linkslot",
            "--data-dir",
            "linkSlot",
        ],
    );
    let value = last_json(&output.stdout);
    assert_eq!(value["ok"], true, "{value}");
    let kind = value["data"]["webdav"]["kind"].as_str().unwrap_or("");
    if kind.is_empty() {
        // 0.0.3 has no `kind` key: the HTTP backend is a 0.0.4 feature.
        return;
    }
    assert_eq!(kind, "http", "{value}");
    assert_eq!(value["data"]["webdav"]["url"], "http://127.0.0.1:9/v1");
}
