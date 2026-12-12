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
use std::process::{Child, Command, Stdio};
use std::time::Duration;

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

// ---------------------------------------------------------------------------
// linksave-server (LinkSave ≥ 0.0.4 HTTP backend)
// ---------------------------------------------------------------------------

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind free port");
    listener.local_addr().expect("local addr").port()
}

/// A real `linksave-server` child process, killed on drop.
struct Server {
    child: Child,
    root: tempfile::TempDir,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start the Go server from `LINKSAVE_SERVER_BIN`; `None` means "not set".
fn start_server() -> Option<Server> {
    let bin = PathBuf::from(std::env::var_os("LINKSAVE_SERVER_BIN")?);
    if !bin.is_file() {
        return None;
    }
    let root = tempfile::tempdir().expect("server root");
    let port = free_port();
    let child = Command::new(&bin)
        .arg("-listen")
        .arg(format!("127.0.0.1:{port}"))
        .arg("-root")
        .arg(root.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let server = Server { child, root, port };
    // The health endpoint is not needed for the readiness wait: an accepted TCP
    // connection means the listener is up.
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(server);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn walk_files(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, out);
        } else {
            out.push(path.display().to_string());
        }
    }
}

/// `ends_with` that ignores the Windows path separator.
fn path_ends_with(path: &str, suffix: &str) -> bool {
    path.replace('\\', "/").ends_with(suffix)
}

/// A card that syncs through `http://127.0.0.1:<port>/v1`: one ROM, and on the
/// "upload" card one save state plus one battery save.  `with_core` installs a
/// dummy emulator core so the frontend uses the shared state lane.
fn sync_card(port: u16, with_saves: bool, with_core: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp card");
    let root = dir.path();
    std::fs::create_dir_all(root.join("Games/GBA")).expect("games dir");
    std::fs::write(root.join("Games/GBA/demo.gba"), b"rom-for-http-sync").expect("rom");
    std::fs::create_dir_all(root.join("linkSlot/Config")).expect("config dir");
    std::fs::write(
        root.join("linkSlot/Config/config.toml"),
        format!(
            "[webdav]\nkind = \"http\"\nurl = \"http://127.0.0.1:{port}/v1\"\nremote_root = \"/linkSlot\"\napp = \"linkSlot\"\n"
        ),
    )
    .expect("config");
    if with_core {
        std::fs::create_dir_all(root.join("System/linkSlot/cores/mgba")).expect("cores dir");
        std::fs::write(
            root.join("System/linkSlot/cores/mgba/mgba_libretro.so"),
            b"core-build-a",
        )
        .expect("core");
    }
    if with_saves {
        std::fs::create_dir_all(root.join("States/GBA/mgba/demo")).expect("state dir");
        std::fs::create_dir_all(root.join("Saves/GBA")).expect("sav dir");
        std::fs::write(root.join("States/GBA/mgba/demo/resume.state"), b"STATE-ONE")
            .expect("state");
        std::fs::write(root.join("Saves/GBA/demo.sav"), b"SAV-ONE").expect("sav");
    }
    dir
}

/// True when the engine advertises the v0.0.6 save-state lane contract.
fn engine_has_state_format(engine: &Path) -> bool {
    let Ok(output) = std::process::Command::new(engine)
        .args(["version", "--json"])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&output.stdout).contains("\"state-format\"")
}

#[test]
fn the_http_backend_is_saved_switched_and_probed() {
    let _engine = require_engine!();
    let Some(server) = start_server() else {
        eprintln!("skip: 设置 LINKSAVE_SERVER_BIN 指向 linksave-server 才能跑 HTTP 后端测试");
        return;
    };
    let dir = card();
    let root = dir.path();
    let web = listen(root);
    let url = format!("http://127.0.0.1:{}/v1", server.port);

    let (status, body) = request(web.port(), "GET", "/api/sync", false, None);
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["webdav"]["kind"], "webdav", "{value}");

    // Save a WebDAV and an HTTP profile, with the HTTP one active.
    let payload = serde_json::json!({
        "active": "srv",
        "keep_remote": false,
        "profiles": [
            {"id": "nas", "name": "NAS", "kind": "webdav",
             "url": "http://127.0.0.1:9/dav", "remote_root": "/linkSlot", "username": "me"},
            {"id": "srv", "name": "服务器", "kind": "http",
             "url": url, "remote_root": "/linkSlot", "username": ""}
        ]
    })
    .to_string();
    let (status, body) = request(
        web.port(),
        "POST",
        "/api/sync/config",
        true,
        Some(&payload),
    );
    assert_eq!(status, 200, "{body}");

    let (status, body) = request(web.port(), "GET", "/api/sync", false, None);
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["active_storage"], "srv", "{value}");
    assert_eq!(value["webdav"]["kind"], "http", "{value}");
    assert_eq!(value["webdav"]["url"], url.as_str(), "{value}");
    let kinds: Vec<&str> = value["storages"]
        .as_array()
        .expect("storages")
        .iter()
        .map(|profile| profile["kind"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(kinds, ["webdav", "http"], "{value}");
    assert!(value["storages_warning"].is_null(), "{value}");

    // The legacy `[webdav]` mirror must carry the kind, otherwise an engine
    // that ignores the sidecar would silently talk WebDAV to an HTTP server.
    let config = std::fs::read_to_string(root.join("linkSlot/Config/config.toml"))
        .expect("read config");
    assert!(config.contains("kind = \"http\""), "{config}");

    // The connection test uses the form payload, not the saved file, and must
    // work on a brand-new server (the probe mkdirs the namespace first).
    let probe = serde_json::json!({
        "id": "srv", "kind": "http", "url": url,
        "remote_root": "/linkSlot", "username": "", "password": ""
    })
    .to_string();
    let (status, body) = request(
        web.port(),
        "POST",
        "/api/sync/test",
        true,
        Some(&probe),
    );
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["code"], 0, "{value}");

    // Switching back to the WebDAV profile restores the WebDAV mirror.
    let back = serde_json::json!({
        "active": "nas",
        "keep_remote": false,
        "profiles": [
            {"id": "nas", "name": "NAS", "kind": "webdav",
             "url": "http://127.0.0.1:9/dav", "remote_root": "/linkSlot", "username": "me"},
            {"id": "srv", "name": "服务器", "kind": "http",
             "url": url, "remote_root": "/linkSlot", "username": ""}
        ]
    })
    .to_string();
    let (status, body) = request(
        web.port(),
        "POST",
        "/api/sync/config",
        true,
        Some(&back),
    );
    assert_eq!(status, 200, "{body}");
    let (status, body) = request(web.port(), "GET", "/api/sync", false, None);
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["active_storage"], "nas", "{value}");
    assert_eq!(value["webdav"]["kind"], "webdav", "{value}");
}

#[test]
fn a_card_syncs_through_a_linksave_server() {
    let _engine = require_engine!();
    let Some(server) = start_server() else {
        eprintln!("skip: 设置 LINKSAVE_SERVER_BIN 指向 linksave-server 才能跑 HTTP 后端测试");
        return;
    };

    // Card A uploads its state and battery save.
    let a = sync_card(server.port, true, false);
    let web_a = listen(a.path());
    let (status, body) = request(
        web_a.port(),
        "POST",
        "/api/sync/run",
        true,
        Some(r#"{"platform":"GBA","emulator":"mgba","game":"demo"}"#),
    );
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["ok"], true, "{value}");

    let mut upload = Vec::new();
    walk_files(server.root.path(), &mut upload);
    // LinkSave 0.0.5 writes `state/mgba/…`; 0.0.6 writes a lane
    // (`state/mgba@private-…` or `state/mgba@<build>-…`), so only the core
    // directory prefix is stable across engines.
    assert!(
        upload
            .iter()
            .any(|path| path_ends_with(path, "/resume.state")
                && path.replace('\\', "/").contains("/state/mgba")),
        "the server did not receive the state: {upload:?}"
    );
    assert!(
        upload
            .iter()
            .any(|path| path_ends_with(path, "sav/demo.sav")),
        "the server did not receive the battery save: {upload:?}"
    );

    // Card B has only the ROM and the same config: sync must download both.
    let b = sync_card(server.port, false, false);
    let web_b = listen(b.path());
    let (status, body) = request(
        web_b.port(),
        "POST",
        "/api/sync/run",
        true,
        Some(r#"{"platform":"GBA","emulator":"mgba","game":"demo"}"#),
    );
    assert_eq!(status, 200, "{body}");
    let value = json(&body);
    assert_eq!(value["ok"], true, "{value}");

    let state = std::fs::read(b.path().join("States/GBA/mgba/demo/resume.state"))
        .expect("the state was not downloaded");
    let sav = std::fs::read(b.path().join("Saves/GBA/demo.sav"))
        .expect("the battery save was not downloaded");
    assert_eq!(state, b"STATE-ONE");
    assert_eq!(sav, b"SAV-ONE");
}

#[test]
fn a_shared_state_lane_is_keyed_by_the_core_build() {
    let engine = require_engine!();
    if !engine_has_state_format(&engine) {
        eprintln!("skip: 需要 LinkSave ≥ 0.0.6（state-format）才能跑共享 lane 测试");
        return;
    }
    let Some(server) = start_server() else {
        eprintln!("skip: 设置 LINKSAVE_SERVER_BIN 指向 linksave-server 才能跑共享 lane 测试");
        return;
    };

    // Card A has a core binary, so the frontend passes `--core-build`.
    let a = sync_card(server.port, true, true);
    let web_a = listen(a.path());
    let (status, body) = request(
        web_a.port(),
        "POST",
        "/api/sync/run",
        true,
        Some(r#"{"platform":"GBA","emulator":"mgba","game":"demo"}"#),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(json(&body)["ok"], true, "{body}");

    let mut upload = Vec::new();
    walk_files(server.root.path(), &mut upload);
    let state_path = upload
        .iter()
        .find(|path| path_ends_with(path, "/resume.state"))
        .unwrap_or_else(|| panic!("the shared lane received no state: {upload:?}"))
        .replace('\\', "/");
    assert!(
        state_path.contains("/state/mgba@"),
        "not a shared lane: {state_path}"
    );
    let scope = state_path
        .split("/state/")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .expect("lane scope");
    assert!(
        !scope.starts_with("mgba@private-"),
        "the frontend fell back to the private lane: {scope}"
    );

    // A second card with the same core build joins the same lane and downloads.
    let b = sync_card(server.port, false, true);
    let web_b = listen(b.path());
    let (status, body) = request(
        web_b.port(),
        "POST",
        "/api/sync/run",
        true,
        Some(r#"{"platform":"GBA","emulator":"mgba","game":"demo"}"#),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(json(&body)["ok"], true, "{body}");
    let state = std::fs::read(b.path().join("States/GBA/mgba/demo/resume.state"))
        .expect("the shared-lane state was not downloaded");
    assert_eq!(state, b"STATE-ONE");
}
