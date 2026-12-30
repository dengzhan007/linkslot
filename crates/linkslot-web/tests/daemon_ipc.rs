//! End-to-end tests for the standalone `linkslot-web` daemon + supervisor.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use slot_store::{BgmPlayMode, SlotState};
use slot_web_client::{HostEvent, Supervisor};
use slot_web_proto::{Init, Reply, StateRequest, WallpaperEffects, BUILD_ID, PROTO_VERSION};

fn temp_root() -> PathBuf {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::mem::forget(dir);
    root
}

fn init(root: &PathBuf, writable: bool) -> Init {
    Init {
        root: root.to_string_lossy().into_owned(),
        canvas: (720, 480),
        proto: PROTO_VERSION,
        build_id: BUILD_ID.to_string(),
        developer_mode: false,
        writable,
        media_helper: None,
    }
}

fn start_at(
    root: &PathBuf,
    writable: bool,
    port_start: u16,
    port_end: u16,
) -> Result<(Supervisor, slot_web_proto::Ready), String> {
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_linkslot-web"));
    let args: Vec<std::ffi::OsString> = vec![
        "--ipc-stdio".into(),
        "--root".into(),
        root.as_os_str().to_owned(),
        "--canvas".into(),
        "720x480".into(),
        "--port-start".into(),
        port_start.to_string().into(),
        "--port-end".into(),
        port_end.to_string().into(),
    ];
    Supervisor::start(&helper, &args, init(root, writable), Duration::from_secs(8))
}

fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP response header terminator");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .expect("HTTP status line");
    (status, head, raw[split + 4..].to_vec())
}

fn http_json(port: u16, method: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
    let (status, _head, body) = http(
        port,
        method,
        path,
        &[
            ("Content-Type", "application/json"),
            ("X-Slot-Web", "1"),
        ],
        body.as_bytes(),
    );
    (
        status,
        serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
    )
}

fn spawn_request(
    port: u16,
    method: &'static str,
    path: &'static str,
    body: String,
) -> std::thread::JoinHandle<(u16, serde_json::Value)> {
    std::thread::spawn(move || http_json(port, method, path, &body))
}

fn wait_event(
    sup: &Supervisor,
    timeout: Duration,
    mut pick: impl FnMut(&HostEvent) -> bool,
) -> HostEvent {
    let deadline = Instant::now() + timeout;
    loop {
        for event in sup.drain_host_events() {
            if pick(&event) {
                return event;
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for host event"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("condition not reached in {timeout:?}");
}

#[test]
fn daemon_serves_static_and_stops_without_leaking_the_port() {
    let root = temp_root();
    let (mut sup, ready) = start_at(&root, true, 18100, 18109).expect("daemon should start");
    assert_eq!(ready.proto, PROTO_VERSION);
    assert_eq!(ready.build_id, BUILD_ID);
    assert!(ready.pid > 0);
    assert!(ready.url.contains(&ready.port.to_string()));
    assert!(sup.running());

    let (status, head, body) = http(ready.port, "GET", "/app.js", &[], &[]);
    assert_eq!(status, 200, "{head}");
    assert!(!body.is_empty());
    let (status, _head, _body) = http(ready.port, "GET", "/api/i18n", &[], &[]);
    assert_eq!(status, 200);

    let stopped = Instant::now();
    sup.stop();
    assert!(
        stopped.elapsed() < Duration::from_secs(1),
        "daemon shutdown took {:?} (should exit on IPC shutdown, not STOP_GRACE)",
        stopped.elapsed()
    );
    assert!(!sup.running());
    let rebound = TcpListener::bind(("0.0.0.0", ready.port));
    assert!(rebound.is_ok(), "daemon port was not released: {rebound:?}");
}

#[test]
fn missing_helper_and_port_exhaustion_fail_cleanly() {
    let root = temp_root();
    let missing = Supervisor::start(
        &PathBuf::from("definitely-not-a-real-linkslot-web-helper"),
        &[],
        init(&root, true),
        Duration::from_secs(2),
    );
    let error = missing.err().expect("missing helper must fail");
    assert!(error.contains("无法启动 Web 组件"), "{error}");

    let listener = TcpListener::bind(("0.0.0.0", 18200)).unwrap();
    let error = start_at(&root, true, 18200, 18200)
        .err()
        .expect("port exhaustion must fail");
    assert!(
        error.contains("端口") || error.contains("不可用"),
        "unexpected error: {error}"
    );
    drop(listener);
}

#[test]
fn realtime_state_wallpaper_sfx_and_writable_policy_roundtrip() {
    let root = temp_root();
    let (mut sup, ready) = start_at(&root, true, 18300, 18309).expect("daemon should start");

    let clock = spawn_request(
        ready.port,
        "POST",
        "/api/clock",
        r#"{"utc":1800000000,"offset_min":480}"#.to_string(),
    );
    let event = wait_event(&sup, Duration::from_secs(3), |event| {
        matches!(
            event,
            HostEvent::Request {
                request: StateRequest::ClockSet { .. },
                ..
            }
        )
    });
    let HostEvent::Request { id, request } = event else {
        unreachable!()
    };
    assert_eq!(
        request,
        StateRequest::ClockSet {
            utc: 1_800_000_000,
            offset_min: 480
        }
    );
    sup.respond_reply(id, Reply::ok()).unwrap();
    let (status, value) = clock.join().unwrap();
    assert_eq!(status, 200, "{value}");

    let bgm = spawn_request(
        ready.port,
        "POST",
        "/api/bgm/settings",
        r#"{"enabled":true,"mode":"shuffle","volume":null}"#.to_string(),
    );
    let event = wait_event(&sup, Duration::from_secs(3), |event| {
        matches!(
            event,
            HostEvent::Request {
                request: StateRequest::BgmSettings { .. },
                ..
            }
        )
    });
    let HostEvent::Request { id, request } = event else {
        unreachable!()
    };
    let StateRequest::BgmSettings { request } = request else {
        unreachable!()
    };
    assert_eq!(request.enabled, Some(true));
    assert_eq!(request.mode, Some(BgmPlayMode::Shuffle));
    assert_eq!(request.volume, Some(None));
    let mut state: SlotState = slot_store::read_slot_state(&root);
    assert!(request.apply(&mut state));
    slot_store::write_slot_state(&root, &state).unwrap();
    sup.respond_reply(id, Reply::ok()).unwrap();
    let (status, value) = bgm.join().unwrap();
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["state"]["mode"], "shuffle");
    assert_eq!(value["state"]["enabled"], true);

    let wallpaper = spawn_request(
        ready.port,
        "POST",
        "/api/settings",
        r#"{"wallpaper_parallax":false}"#.to_string(),
    );
    let event = wait_event(&sup, Duration::from_secs(3), |event| {
        matches!(
            event,
            HostEvent::Request {
                request: StateRequest::WallpaperEffects { .. },
                ..
            }
        )
    });
    let HostEvent::Request { id, request } = event else {
        unreachable!()
    };
    assert_eq!(
        request,
        StateRequest::WallpaperEffects {
            parallax: false,
            vignette: true
        }
    );
    sup.respond_reply(id, Reply::ok()).unwrap();
    sup.set_wallpaper_effects(WallpaperEffects {
        parallax: false,
        vignette: true,
    });
    let (status, value) = wallpaper.join().unwrap();
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["wallpaper_parallax"], false);
    assert_eq!(
        sup.wallpaper_effects(),
        WallpaperEffects {
            parallax: false,
            vignette: true
        }
    );

    let (_status, value) = http_json(ready.port, "POST", "/api/sfx", r#"{"enabled":false}"#);
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        let (status, value) =
            http_json(ready.port, "POST", "/api/sfx/mode", r#"{"enabled":false}"#);
        assert_eq!(status, 200, "{value}");
    }
    wait_until(Duration::from_secs(2), || sup.sfx_generation() > 0);

    // Policy: writable=false rejects mutating routes without an IPC request.
    sup.set_writable(false);
    std::thread::sleep(Duration::from_millis(50));
    let (status, value) = http_json(
        ready.port,
        "POST",
        "/api/clock",
        r#"{"utc":1800000000,"offset_min":480}"#,
    );
    assert_eq!(status, 409, "{value}");
    assert!(sup.drain_host_events().is_empty());
    let (status, _head, body) = http(
        ready.port,
        "PUT",
        "/api/file?path=linkSlot/Config/probe.txt",
        &[("X-Slot-Web", "1"), ("Content-Type", "text/plain")],
        b"blocked",
    );
    assert_eq!(status, 409, "{}", String::from_utf8_lossy(&body));
    assert!(!root.join("linkSlot/Config/probe.txt").exists());

    sup.set_developer_mode(true);
    std::thread::sleep(Duration::from_millis(50));
    let (status, _head, body) = http(ready.port, "GET", "/api/status", &[], &[]);
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["developer_mode"], true);

    sup.stop();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn job_lease_is_granted_by_main_and_released_by_daemon() {
    let root = temp_root();
    let (mut sup, ready) = start_at(&root, true, 18400, 18409).expect("daemon should start");
    let call = spawn_request(ready.port, "POST", "/api/sync/run", "{}".to_string());
    let event = wait_event(&sup, Duration::from_secs(3), |event| {
        matches!(event, HostEvent::JobAcquire { .. })
    });
    let HostEvent::JobAcquire { id, .. } = event else {
        unreachable!()
    };
    sup.respond_job(id, false, Some("设备正在同步".into()))
        .unwrap();
    let (status, _value) = call.join().unwrap();
    assert_eq!(status, 409);
    assert!(!sup.busy());

    let call = spawn_request(ready.port, "POST", "/api/sync/run", "{}".to_string());
    let event = wait_event(&sup, Duration::from_secs(3), |event| {
        matches!(event, HostEvent::JobAcquire { .. })
    });
    let HostEvent::JobAcquire {
        id,
        job_id: second,
        ..
    } = event
    else {
        unreachable!()
    };
    sup.mark_busy(second);
    sup.respond_job(id, true, None).unwrap();
    let (status, value) = call.join().unwrap();
    assert_eq!(status, 400, "{value}");
    wait_until(Duration::from_secs(2), || !sup.busy());
    sup.stop();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn killing_the_daemon_reports_disconnected_and_releases_the_port() {
    let root = temp_root();
    let (mut sup, ready) = start_at(&root, true, 18500, 18509).expect("daemon should start");
    sup.kill_process();
    let event = wait_event(&sup, Duration::from_secs(3), |event| {
        matches!(event, HostEvent::Disconnected)
    });
    assert_eq!(event, HostEvent::Disconnected);
    assert!(!sup.running());
    let rebound = TcpListener::bind(("0.0.0.0", ready.port));
    assert!(
        rebound.is_ok(),
        "killed daemon left its port bound: {rebound:?}"
    );
    sup.stop();
    let _ = std::fs::remove_dir_all(&root);
}
#[test]
fn helper_handshake_timeout_is_killed_and_reported() {
    let root = temp_root();
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_linkslot-web"));
    let args: Vec<std::ffi::OsString> = vec![
        "--ipc-stdio".into(),
        "--root".into(),
        root.as_os_str().to_owned(),
        "--canvas".into(),
        "720x480".into(),
        "--port-start".into(),
        "18600".into(),
        "--port-end".into(),
        "18600".into(),
        "--test-stall-ms".into(),
        "5000".into(),
    ];
    let started = Instant::now();
    let error = Supervisor::start(&helper, &args, init(&root, true), Duration::from_millis(250))
        .err()
        .expect("stalled helper must time out");
    assert!(error.contains("启动超时"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "timeout did not kill promptly: {:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn daemon_exits_when_parent_closes_ipc_stdin() {
    use slot_web_proto::{envelope_for, read_frame, write_frame, Message};
    let root = temp_root();
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_linkslot-web"));
    let mut child = std::process::Command::new(&helper)
        .args([
            "--ipc-stdio",
            "--root",
            root.to_string_lossy().as_ref(),
            "--canvas",
            "720x480",
            "--port-start",
            "18700",
            "--port-end",
            "18700",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let env = envelope_for(1, &Message::Init(init(&root, true))).unwrap();
    write_frame(&mut stdin, &env).unwrap();
    let ready = loop {
        match read_frame(&mut stdout).unwrap().expect("ready frame") {
            frame => match slot_web_proto::parse_envelope(&frame).unwrap() {
                Message::Ready(ready) => break ready,
                _ => continue,
            },
        }
    };
    // Closing stdin must make the daemon exit on its own and free its port.
    drop(stdin);
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        match child.try_wait().unwrap() {
            Some(status) => break status,
            None => {
                assert!(Instant::now() < deadline, "daemon did not exit on parent EOF");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    assert!(status.success(), "daemon exit status: {status:?}");
    let rebound = TcpListener::bind(("0.0.0.0", ready.port));
    assert!(rebound.is_ok(), "port not released after EOF: {rebound:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn helper_backend_serves_file_media_and_bgm_upload_routes() {
    let root = temp_root();
    std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
    std::fs::write(root.join("Games/GBA/Test.gba"), b"rom-bytes").unwrap();
    let (mut sup, ready) = start_at(&root, true, 18800, 18809).expect("daemon should start");
    let port = ready.port;

    // Save-state file API roundtrip.
    let path = "States/GBA/mgba/Test/resume.state";
    let (status, _head, body) = http(
        port,
        "PUT",
        &format!("/api/file?path={path}"),
        &[("X-Slot-Web", "1")],
        b"save-state-bytes",
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_eq!(
        std::fs::read(root.join(path)).unwrap(),
        b"save-state-bytes"
    );
    let (status, _head, body) = http(port, "GET", &format!("/api/file?path={path}"), &[], &[]);
    assert_eq!(status, 200);
    assert_eq!(body, b"save-state-bytes");
    // Path traversal stays rejected.
    let (status, _head, _body) = http(port, "GET", "/api/file?path=../secret.state", &[], &[]);
    assert_eq!(status, 400);

    // Video upload probe runs in the daemon and accepts the valid sample.
    let mp4 = include_bytes!("../../slot/tests/fixtures/carousel-small.mp4");
    let query = "rom=Games%2FGBA%2FTest.gba";
    let (status, _head, body) = http(
        port,
        "PUT",
        &format!("/api/rom/video?{query}"),
        &[("X-Slot-Web", "1"), ("Content-Type", "application/octet-stream")],
        mp4,
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_eq!(
        std::fs::read(root.join("Info/GBA/Test.mp4")).unwrap(),
        mp4
    );
    let (status, _head, body) = http(
        port,
        "PUT",
        &format!("/api/rom/video?{query}"),
        &[("X-Slot-Web", "1")],
        b"not-an-mp4",
    );
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));

    // BGM upload probe + rejection of junk audio.
    let wav = slot_card_ops::switch_sfx::encode_wav_mono_48k(&vec![500i16; 4800]);
    let (status, _head, body) = http(
        port,
        "PUT",
        "/api/bgm/upload?name=helper.wav",
        &[("X-Slot-Web", "1")],
        &wav,
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert!(root.join("BGM/helper.wav").is_file());
    let (status, _head, body) = http(
        port,
        "PUT",
        "/api/bgm/upload?name=junk.mp3",
        &[("X-Slot-Web", "1")],
        b"not-audio",
    );
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));
    assert!(!root.join("BGM/junk.mp3").exists());

    // Library change events were forwarded to main by the daemon.
    wait_until(Duration::from_secs(2), || sup.take_library_changed());
    sup.stop();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn helper_backend_enforces_upload_limit_developer_mode_and_read_routes() {
    let root = temp_root();
    std::fs::create_dir_all(root.join("Config")).unwrap();
    std::fs::create_dir_all(root.join("States")).unwrap();
    let (mut sup, ready) = start_at(&root, true, 18900, 18909).expect("daemon should start");
    let port = ready.port;

    // Read-only compatibility routes stay reachable.
    let (status, _head, _body) = http(port, "GET", "/api/mods", &[], &[]);
    assert_eq!(status, 200);
    let (status, _head, _body) = http(port, "GET", "/api/collection/status", &[], &[]);
    assert_eq!(status, 200);

    // Protected Config path is refused until developer_mode policy allows it.
    let (status, _head, body) = http(
        port,
        "POST",
        "/api/files/upload?path=Config/probe.txt",
        &[("X-Slot-Web", "1")],
        b"probe",
    );
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&body));
    assert!(!root.join("Config/probe.txt").exists());
    sup.set_developer_mode(true);
    std::thread::sleep(Duration::from_millis(50));
    let (status, _head, body) = http(
        port,
        "POST",
        "/api/files/upload?path=Config/probe.txt",
        &[("X-Slot-Web", "1")],
        b"probe-ok",
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_eq!(std::fs::read(root.join("Config/probe.txt")).unwrap(), b"probe-ok");

    // Lowering the upload ceiling via settings affects subsequent uploads.
    let (status, value) = http_json(port, "POST", "/api/settings", r#"{"max_upload_mb":1}"#);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["upload_limit_bytes"], 1024 * 1024);
    let big = vec![b'x'; 1024 * 1024 + 8];
    let (status, _head, body) = http(
        port,
        "POST",
        "/api/files/upload?path=States/big.bin",
        &[("X-Slot-Web", "1")],
        &big,
    );
    assert_eq!(status, 413, "{}", String::from_utf8_lossy(&body));
    assert!(!root.join("States/big.bin").exists());

    sup.stop();
    let _ = std::fs::remove_dir_all(&root);
}
