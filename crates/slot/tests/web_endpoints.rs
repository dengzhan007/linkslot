//! Host-side smoke test for the Web settings API.
//!
//! Runs only when `LINKSAVE_BIN` points at a real LinkSave ≥ 0.0.3 binary:
//! the endpoints shell out to the engine, so a stub would test nothing.  It is
//! the Windows counterpart of the Linux-only device smoke test — start it with
//!
//! ```text
//! LINKSAVE_BIN=/path/to/linksave cargo test -p slot --test web_endpoints
//! ```
//!
//! Every test starts its own [`WebServer`] on a free port (8080–8089) and uses a
//! raw HTTP/1.1 request so the page's exact framing is exercised too.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn engine() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LINKSAVE_BIN")?);
    if !path.is_file() {
        return None;
    }
    // `host_cli()` resolves the desktop engine from this variable.
    std::env::set_var("LINKSAVE_CLI", &path);
    Some(path)
}

macro_rules! require_engine {
    () => {
        match engine() {
            Some(engine) => engine,
            None => {
                eprintln!("skip: 设置 LINKSAVE_BIN 指向 LinkSave ≥ 0.0.3 的 linksave 才能跑 Web 冒烟测试");
                return;
            }
        }
    };
}

/// A card with a legacy config, one cache entry and one ROM.
///
/// The cache entry carries both the engine's shape (`core`) and the old
/// frontend-side field (`unit.emulator` = `gpsp`) on purpose: the API must map
/// `core` → `emulator`, which proves the engine query was used and the local
/// file parser was not.
fn card() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp card");
    let root = dir.path();
    std::fs::create_dir_all(root.join("linkSlot/Config/cache")).expect("config dir");
    std::fs::create_dir_all(root.join("Games/GBA")).expect("games dir");
    std::fs::write(root.join("Games/GBA/demo.gba"), b"rom").expect("rom");
    std::fs::write(
        root.join("linkSlot/Config/config.toml"),
        "[webdav]\nurl = \"http://127.0.0.1:9/dav\"\nremote_root = \"/linkSlot\"\nusername = \"me\"\npassword = \"\"\n",
    )
    .expect("config");
    std::fs::write(
        root.join("linkSlot/Config/cache/demo.json"),
        r#"{
  "kind": "state",
  "core": "mgba",
  "unit": {"platform": "GBA", "rom_sha256": "aa", "game": "demo", "emulator": "gpsp"},
  "version": 7,
  "aggregate_hash": "bb",
  "files": {},
  "remote": {"url": "http://127.0.0.1:9/dav", "remote_root": "/linkSlot"},
  "synced_at": "2026-12-09T10:00:00Z"
}"#,
    )
    .expect("cache");
    dir
}

fn listen(root: &Path) -> slot::web::WebServer {
    let server = slot::web::WebServer::start(root.to_path_buf()).expect("start web server");
    server.set_writable(true);
    server
}

/// One request; returns `(status, body)`.
fn request(
    port: u16,
    method: &str,
    path: &str,
    page_header: bool,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect web server");
    let body = body.unwrap_or("");
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if page_header {
        head.push_str("X-Slot-Web: 1\r\n");
    }
    if !body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    head.push_str(body);
    stream.write_all(head.as_bytes()).expect("write request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read response");
    let status = raw
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let payload = raw
        .find("\r\n\r\n")
        .map(|at| raw[at + 4..].to_string())
        .unwrap_or_default();
    (status, payload)
}

fn json(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|err| panic!("not JSON ({err}): {body}"))
}

#[test]
fn status_and_index_html_expose_the_engine_and_the_maintenance_card() {
    let _engine = require_engine!();
    let dir = card();
    let server = listen(dir.path());
    let (status, body) = request(server.port(), "GET", "/api/status", false, None);
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["engine"]["modern"], true, "{value}");
    let version = value["engine"]["version"].as_str().unwrap_or_default();
    assert!(
        !version.is_empty() && version != "未知版本",
        "engine version {version}"
    );

    let (status, html) = request(server.port(), "GET", "/", false, None);
    assert_eq!(status, 200);
    assert!(
        html.contains("web.sync.maint"),
        "index.html is stale ({} bytes): {:?}",
        html.len(),
        html.chars().take(300).collect::<String>()
    );
    assert!(
        html.contains("migratePreview"),
        "maintenance buttons missing"
    );
}

#[test]
fn sync_lists_the_cache_through_the_engine_query() {
    let _engine = require_engine!();
    let dir = card();
    let server = listen(dir.path());
    let (status, body) = request(server.port(), "GET", "/api/sync", false, None);
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    let caches = value["caches"].as_array().expect("caches");
    assert_eq!(caches.len(), 1, "{value}");
    assert_eq!(caches[0]["version"], 7, "{value}");
    assert_eq!(caches[0]["platform"], "GBA", "{value}");
    // `core` (engine) must win over the decoy `unit.emulator` (old parser).
    assert_eq!(caches[0]["emulator"], "mgba", "{value}");
    assert_eq!(caches[0]["remote_match"], true, "{value}");
}

#[test]
fn profile_endpoint_reports_the_linkslot_profile() {
    let _engine = require_engine!();
    let dir = card();
    let server = listen(dir.path());
    let (status, body) = request(server.port(), "GET", "/api/sync/profile", false, None);
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["data"]["id"], "linkslot", "{value}");
    assert_eq!(value["data"]["roots"]["states"], "States", "{value}");
}

#[test]
fn migrate_needs_the_page_header_and_dry_run_reaches_the_engine() {
    let _engine = require_engine!();
    let dir = card();
    let server = listen(dir.path());

    let (status, _) = request(
        server.port(),
        "POST",
        "/api/sync/migrate",
        false,
        Some("{}"),
    );
    assert_eq!(
        status, 403,
        "writes without the page header must be refused"
    );

    let (status, body) = request(
        server.port(),
        "POST",
        "/api/sync/migrate",
        true,
        Some(r#"{"dry_run": true}"#),
    );
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["dry_run"], true, "{value}");
    // Nothing listens on 127.0.0.1:9, so the engine must report a network error
    // instead of pretending the migration ran.
    assert_eq!(value["ok"], false, "{value}");
    assert!(
        !value["output"].as_str().unwrap_or_default().is_empty(),
        "{value}"
    );
}

#[test]
fn sync_test_probes_the_form_target_and_fails_on_a_closed_port() {
    let _engine = require_engine!();
    let dir = card();
    let server = listen(dir.path());
    let payload = serde_json::json!({
        "url": "http://127.0.0.1:9/dav",
        "remote_root": "/linkSlot",
        "username": "me",
        "password": "",
        "ca_cert": "",
        "insecure": false
    })
    .to_string();
    let (status, body) = request(
        server.port(),
        "POST",
        "/api/sync/test",
        true,
        Some(&payload),
    );
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["ok"], false, "{value}");
    let detail = value["detail"].as_str().unwrap_or_default();
    assert!(!detail.is_empty(), "no failure detail: {value}");
}
