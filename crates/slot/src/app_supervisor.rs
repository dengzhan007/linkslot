//! 应用卡带的一次性监督进程（`linkslot --supervise-app --root <卡根>`）。
//!
//! 由 `launch.sh` 在 `slot` 以 74 退出后拉起，生命周期严格限定为一次应用会话：
//!
//! 1. 读 `/run/linkslot-app.request`（[`LaunchRequest`]），复核应用清单与入口；
//! 2. 建好 `apps-data/<id>/{saves,logs,home}` 与 `logs/app.log`，绑定
//!    `/run/linkslot-app/ctl.sock`，以新会话（`setsid`，pgid = pid）启动应用；
//! 3. 走 `hello → grant → first_frame` 协议；启动预算内没拿到 `first_frame`
//!    按 `launch_timeout` 回收；应用拒绝协议按 `launch_failed` 回收；
//! 4. 之后等待应用退出（正常 0 → `normal`，其余 → `crashed`），或收到
//!    `SIGUSR1` / `SIGTERM`（强弹 → `forced`）：先向进程组发 `SIGTERM`，
//!    宽限后 `SIGKILL`，确认整个进程组消失；
//! 5. 写 `/run/linkslot-app.result.json`（[`SessionResult`]）并清理会话状态，
//!    `launch.sh` 随即重新拉起 `slot` 读结果、弹卡回架。
//!
//! v1 的监督进程不抢显示/输入：`slot` 退出后 DRM/KMS 保留最后一帧，应用拿到
//! `grant` 后自行初始化显示；长按 M 强弹由 `slot` 在运行期间监听（见设计稿），
//! 这里保留 `SIGUSR1` 作为统一的"强弹"入口。

#![cfg(unix)]

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slot_apps::catalog;
use slot_apps::handoff::{self, LaunchRequest, SessionFile, SessionPhase, SOCKET_FILE_NAME};
use slot_apps::manifest::AppManifest;
use slot_apps::package::{probe_aarch64_elf, ElfKind};
use slot_apps::protocol::{encode_line, parse_app_line, AppToSupervisor, Parsed, SupervisorToApp};
use slot_apps::result::{classify_exit, ExitReason, SessionResult};

/// 强弹请求：`kill -USR1 <supervisor pid>`，也用于内部测试。
const FORCE_SIGNAL: i32 = libc::SIGUSR1;
/// 强制回收时 `SIGTERM` 的宽限。
const TERM_GRACE: Duration = Duration::from_millis(500);
/// 强弹时给应用发 `exit` 消息后的宽限（设计稿：2 秒）。
const FORCE_GRACE: Duration = Duration::from_millis(2000);
/// 轮询间隔。
const POLL: Duration = Duration::from_millis(20);
/// 面板尺寸探测（设计稿 §4.5，PaperPlane / linkSlot OS）：只读 DRM/KMS 面板信息，
/// 不打开显示/EGL；仅接受横屏且至少 640×480 的结果，否则回退 720×480。
fn probed_canvas() -> (u32, u32) {
    let p = slot_gfx::KmsSurface::probe_panel_size();
    if p.0 > p.1 && p.0 >= 640 && p.1 >= 480 {
        p
    } else {
        (720, 480)
    }
}

/// 动态链接应用的 ELF 解释器（aarch64）。
const LOADERS: [&str; 2] = ["/lib/ld-linux-aarch64.so.1", "/lib64/ld-linux-aarch64.so.1"];

static PENDING_FORCE: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_force_signal(_signal: libc::c_int) {
    PENDING_FORCE.store(1, Ordering::SeqCst);
}

fn install_signals() {
    PENDING_FORCE.store(0, Ordering::SeqCst);
    unsafe {
        for sig in [FORCE_SIGNAL, libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_force_signal as usize;
            // 不设 SA_RESTART：阻塞在 read/accept 时也能被唤醒处理强弹。
            action.sa_flags = 0;
            libc::sigaction(sig, &action, std::ptr::null_mut());
        }
    }
}

fn force_pending() -> bool {
    PENDING_FORCE.load(Ordering::SeqCst) != 0
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn log_line(message: &str) {
    eprintln!("slot: supervise-app: {message}");
}

// ---------------------------------------------------------------------------
// Entry
// ---------------------------------------------------------------------------

/// `linkslot --supervise-app [--root DIR]`。返回给 `launch.sh` 的进程退出码
/// 只表示监督进程自身是否正常收尾（结果文件才是会话结论）。
pub fn run(args: &[String]) -> i32 {
    install_signals();
    run_in(args, &handoff::run_root())
}

fn run_in(args: &[String], run_root: &Path) -> i32 {
    let mut root_arg: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                match args.get(index) {
                    Some(value) if !value.trim().is_empty() => root_arg = Some(PathBuf::from(value)),
                    _ => log_line("--root requires a directory"),
                }
            }
            other => log_line(&format!("ignoring unknown argument '{other}'")),
        }
        index += 1;
    }

    let request_path = handoff::request_path_in(run_root);
    let result_path = handoff::result_path_in(run_root);
    let state_dir = handoff::state_dir_in(run_root);

    // 新会话开始：清掉上次残留的 socket 与会话文件。
    let _ = fs::create_dir_all(&state_dir);
    let _ = fs::remove_file(state_dir.join(SOCKET_FILE_NAME));
    let session_path = state_dir.join(handoff::SESSION_FILE_NAME);
    SessionFile::remove(&session_path);

    let request = match LaunchRequest::read(&request_path) {
        Ok(request) => request,
        Err(error) => {
            log_line(&format!("bad request: {error}"));
            return fail_bad_request(&request_path, &result_path, &state_dir);
        }
    };
    // 请求只消费一次；即使后面失败也不会被下一轮误读。
    let _ = fs::remove_file(&request_path);

    let root = root_arg.unwrap_or_else(|| PathBuf::from(&request.root));
    let app_id = request.app_id.clone();
    let outcome = run_session(&root, &app_id, &state_dir, &session_path);
    let session = match outcome {
        Ok(session) => session,
        Err((reason, detail, exit_code, signal)) => {
            log_line(&format!("{app_id}: {detail}"));
            let mut result = SessionResult::new(&app_id, reason);
            result.detail = detail;
            result.exit_code = exit_code;
            result.signal = signal;
            result.finished_at = unix_now();
            finish(&result_path, &state_dir, &result);
            return 1;
        }
    };

    log_line(&format!(
        "{app_id}: finished reason={} code={:?} signal={:?} first_frame_ms={:?}",
        session.reason.as_str(),
        session.exit_code,
        session.signal,
        session.first_frame_ms
    ));
    finish(&result_path, &state_dir, &session);
    0
}

/// 请求文件缺失或内容损坏时不存在可归属的应用 id；写一个 `app_id=""` 的结果文件
/// 只会让下一次书架启动报 `result 缺少 app_id`。这里只清理坏请求和旧会话状态并
/// 返回非零码，由 `launch.sh` 正常拉回书架（结果文件保持不存在）。
fn fail_bad_request(request_path: &Path, result_path: &Path, state_dir: &Path) -> i32 {
    let _ = fs::remove_file(request_path);
    let _ = fs::remove_file(result_path);
    let _ = fs::remove_file(state_dir.join(SOCKET_FILE_NAME));
    SessionFile::remove(&state_dir.join(handoff::SESSION_FILE_NAME));
    2
}

fn finish(result_path: &Path, state_dir: &Path, result: &SessionResult) {
    if let Err(error) = result.write_atomic(result_path) {
        log_line(&format!("write result failed: {error}"));
    }
    let _ = fs::remove_file(state_dir.join(SOCKET_FILE_NAME));
    SessionFile::remove(&state_dir.join(handoff::SESSION_FILE_NAME));
}

type SessionFailure = (ExitReason, String, Option<i32>, Option<i32>);

fn run_session(
    root: &Path,
    app_id: &str,
    state_dir: &Path,
    session_path: &Path,
) -> Result<SessionResult, SessionFailure> {
    let started = Instant::now();
    let canvas = probed_canvas();

    // 1. 清单与入口复核（与安装端同一套规则）。
    let entry = match catalog::load(root, app_id, env!("CARGO_PKG_VERSION")) {
        Ok(entry) => entry,
        Err(error) => return Err((ExitReason::LaunchFailed, error, None, None)),
    };
    if !entry.compatible {
        return Err((
            ExitReason::LaunchFailed,
            format!(
                "应用需要 linkSlot {} 或更高版本",
                entry.manifest.min_app_version.as_deref().unwrap_or("")
            ),
            None,
            None,
        ));
    }
    let program = catalog::resolve_program(&entry)
        .map_err(|error| (ExitReason::LaunchFailed, error, None, None))?;
    let elf_kind = probe_aarch64_elf(&program)
        .map_err(|error| (ExitReason::LaunchFailed, error, None, None))?;

    // 2. 用户数据目录（首次启动时建好）与日志文件。
    let data_dir = catalog::app_data_dir(root, app_id);
    let saves_dir = catalog::saves_dir(root, app_id);
    let home_dir = catalog::home_dir(root, app_id);
    let log_path = catalog::log_file(root, app_id);
    for dir in [&saves_dir, &home_dir] {
        fs::create_dir_all(dir)
            .map_err(|error| (ExitReason::LaunchFailed, format!("创建目录失败：{error}"), None, None))?;
    }
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| (ExitReason::LaunchFailed, format!("创建日志目录失败：{error}"), None, None))?;
    }
    append_log(
        &log_path,
        &format!(
            "--- linkSlot app session: {} v{} at {} ---\n",
            entry.manifest.name,
            entry.manifest.version,
            unix_now()
        ),
    );

    // 3. 控制 socket 必须先于应用就绪。
    let socket_path = state_dir.join(SOCKET_FILE_NAME);
    let listener = UnixListener::bind(&socket_path)
        .map_err(|error| (ExitReason::LaunchFailed, format!("绑定控制 socket 失败：{error}"), None, None))?;
    let _ = listener.set_nonblocking(true);

    // 4. 启动应用进程（新会话：pgid = pid，方便整组回收）。
    let mut child = match spawn_app(root, &data_dir, &saves_dir, &home_dir, &log_path, &socket_path, &entry.manifest, &program, elf_kind) {
        Ok(child) => child,
        Err(error) => {
            let _ = fs::remove_file(&socket_path);
            return Err((ExitReason::LaunchFailed, error, None, None));
        }
    };
    let pid = child.id();
    let pgid = pid as i32;
    let mut session_file = SessionFile::new(app_id, SessionPhase::Launching);
    session_file.pid = Some(pid);
    session_file.pgid = Some(pgid);
    let _ = session_file.write(session_path);

    // 5. 启动阶段：等 ready/first_frame，超时或协议不符立即回收。
    let budget = Duration::from_millis(entry.manifest.launch_budget_ms() as u64);
    let deadline = started + budget;
    let mut connector: Option<UnixStream> = None;
    let mut pending: Vec<u8> = Vec::new();
    let mut granted = false;
    let mut first_frame_ms: Option<u64> = None;

    enum PhaseEnd {
        FirstFrame,
        Force,
        Timeout,
        ProtocolRejected(String),
        Exited(std::process::ExitStatus),
    }

    let phase_end = loop {
        if force_pending() {
            break PhaseEnd::Force;
        }
        if connector.is_none() {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(true);
                    connector = Some(stream);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => log_line(&format!("accept failed: {error}")),
            }
        }
        let mut rejected: Option<String> = None;
        if connector.is_some() {
            let mut chunk = [0u8; 2048];
            loop {
                let stream = connector.as_mut().expect("connector checked");
                match stream.read(&mut chunk) {
                    Ok(0) => {
                        // 应用关了控制连接：继续等它退出/超时。
                        connector = None;
                        break;
                    }
                    Ok(n) => {
                        pending.extend_from_slice(&chunk[..n]);
                        let mut stop_line = false;
                        while let Some(pos) = pending.iter().position(|b| *b == b'\n') {
                            let line: Vec<u8> = pending.drain(..=pos).collect();
                            let text = String::from_utf8_lossy(&line);
                            let stream = connector.as_mut().expect("connector still open");
                            match handle_app_line(&text, stream, app_id, &data_dir, canvas, &mut granted) {
                                LineAction::Continue => {}
                                LineAction::FirstFrame => {
                                    first_frame_ms = Some(started.elapsed().as_millis() as u64);
                                    stop_line = true;
                                }
                                LineAction::Reject(reason) => {
                                    rejected = Some(reason);
                                    stop_line = true;
                                }
                            }
                            if stop_line {
                                break;
                            }
                        }
                        if stop_line {
                            break;
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) => {
                        log_line(&format!("{app_id}: ctl read error: {error}"));
                        connector = None;
                        break;
                    }
                }
            }
            // 防止应用不换行刷爆内存。
            if pending.len() > slot_apps::protocol::MAX_LINE_BYTES * 2 {
                pending.clear();
            }
        }
        if let Some(reason) = rejected {
            break PhaseEnd::ProtocolRejected(reason);
        }
        if first_frame_ms.is_some() {
            break PhaseEnd::FirstFrame;
        }
        match child.try_wait() {
            Ok(Some(status)) => break PhaseEnd::Exited(status),
            Ok(None) => {}
            Err(error) => log_line(&format!("{app_id}: try_wait failed: {error}")),
        }
        if Instant::now() >= deadline {
            break PhaseEnd::Timeout;
        }
        std::thread::sleep(POLL);
    };

    let mut failure: Option<SessionFailure> = None;
    let mut forced = false;
    let mut exit_status: Option<std::process::ExitStatus> = None;

    match phase_end {
        PhaseEnd::FirstFrame => {
            session_file.phase = SessionPhase::Running;
            let _ = session_file.write(session_path);
            log_line(&format!("{app_id}: first frame after {first_frame_ms:?} ms"));
            // 6. 运行阶段：等应用退出或强弹。
            loop {
                if force_pending() {
                    forced = true;
                    break;
                }
                match child.try_wait() {
                    Ok(Some(status)) => {
                        exit_status = Some(status);
                        break;
                    }
                    Ok(None) => {}
                    Err(error) => log_line(&format!("{app_id}: try_wait failed: {error}")),
                }
                if let Some(stream) = connector.as_mut() {
                    let mut sink = [0u8; 512];
                    let mut closed = false;
                    loop {
                        match stream.read(&mut sink) {
                            Ok(0) => {
                                closed = true;
                                break;
                            }
                            Ok(_) => {}
                            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                            Err(_) => {
                                closed = true;
                                break;
                            }
                        }
                    }
                    if closed {
                        connector = None;
                    }
                }
                if connector.is_none() {
                    // 应用重连：接受但不重发 grant（应用自己保存了）。
                    match listener.accept() {
                        Ok((_stream, _)) => {}
                        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                        Err(error) => log_line(&format!("{app_id}: accept failed: {error}")),
                    }
                }
                std::thread::sleep(POLL);
            }
            if forced {
                // 强弹：先发协议 exit，再 SIGTERM → 宽限 → SIGKILL。
                if let Some(stream) = connector.as_mut() {
                    let message = encode_line(&SupervisorToApp::Exit {
                        v: slot_apps::protocol::MESSAGE_VERSION,
                        grace_ms: FORCE_GRACE.as_millis() as u64,
                    });
                    let _ = write_nonblocking(stream, message.as_bytes(), Duration::from_millis(100));
                }
                terminate_group(pgid, &mut child, FORCE_GRACE);
                let mut result = SessionResult::new(app_id, ExitReason::Forced);
                fill_times(&mut result, started, first_frame_ms);
                cleanup_socket(&socket_path);
                return Ok(result);
            }
            // 正常/崩溃退出：残余的进程组成员一起回收。
            terminate_group(pgid, &mut child, TERM_GRACE);
            let Some(status) = exit_status else {
                cleanup_socket(&socket_path);
                return Ok(SessionResult::new(app_id, ExitReason::Crashed));
            };
            let code = status.code();
            let signal = status.signal();
            let reason = classify_exit(code, signal);
            let mut result = SessionResult::new(app_id, reason);
            result.exit_code = code;
            result.signal = signal;
            fill_times(&mut result, started, first_frame_ms);
            cleanup_socket(&socket_path);
            return Ok(result);
        }
        PhaseEnd::Force => {
            terminate_group(pgid, &mut child, FORCE_GRACE);
            failure = Some((ExitReason::Forced, "启动阶段被强制弹出".into(), None, None));
        }
        PhaseEnd::Timeout => {
            terminate_group(pgid, &mut child, TERM_GRACE);
            failure = Some((
                ExitReason::LaunchTimeout,
                format!("{} ms 内未收到 first_frame", budget.as_millis()),
                None,
                None,
            ));
        }
        PhaseEnd::ProtocolRejected(reason) => {
            if let Some(stream) = connector.as_mut() {
                let message = encode_line(&SupervisorToApp::Reject {
                    v: slot_apps::protocol::MESSAGE_VERSION,
                    reason: reason.clone(),
                });
                let _ = write_nonblocking(stream, message.as_bytes(), Duration::from_millis(100));
            }
            terminate_group(pgid, &mut child, TERM_GRACE);
            failure = Some((ExitReason::LaunchFailed, reason, None, None));
        }
        PhaseEnd::Exited(status) => {
            terminate_group(pgid, &mut child, TERM_GRACE);
            failure = Some((
                ExitReason::LaunchFailed,
                "应用在首帧前退出".into(),
                status.code(),
                status.signal(),
            ));
        }
    }

    cleanup_socket(&socket_path);
    Err(failure.unwrap_or_else(|| (ExitReason::LaunchFailed, "会话异常结束".into(), None, None)))
}

fn cleanup_socket(socket_path: &Path) {
    let _ = fs::remove_file(socket_path);
}

fn fill_times(result: &mut SessionResult, started: Instant, first_frame_ms: Option<u64>) {
    let elapsed = started.elapsed().as_millis() as u64;
    result.first_frame_ms = first_frame_ms;
    result.duration_ms = elapsed;
    result.finished_at = unix_now();
}

fn append_log(path: &Path, text: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

fn send_grant(
    stream: &mut UnixStream,
    app_id: &str,
    data_dir: &Path,
    canvas: (u32, u32),
) -> std::io::Result<()> {
    let message = encode_line(&SupervisorToApp::Grant {
        v: slot_apps::protocol::MESSAGE_VERSION,
        app_id: app_id.to_string(),
        data_dir: data_dir.display().to_string(),
        canvas_w: canvas.0,
        canvas_h: canvas.1,
    });
    write_nonblocking(stream, message.as_bytes(), Duration::from_millis(300))
}

fn write_nonblocking(stream: &mut UnixStream, mut bytes: &[u8], timeout: Duration) -> std::io::Result<()> {
    let deadline = Instant::now() + timeout;
    while !bytes.is_empty() {
        match stream.write(bytes) {
            Ok(n) => bytes = &bytes[n..],
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(error);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn loader_path() -> &'static str {
    LOADERS
        .iter()
        .copied()
        .find(|path| Path::new(path).exists())
        .unwrap_or(LOADERS[0])
}

#[allow(clippy::too_many_arguments)]
fn spawn_app(
    root: &Path,
    data_dir: &Path,
    saves_dir: &Path,
    home_dir: &Path,
    log_path: &Path,
    socket_path: &Path,
    manifest: &AppManifest,
    program: &Path,
    elf_kind: ElfKind,
) -> Result<Child, String> {
    let (executable, pass_program): (PathBuf, bool) = match elf_kind {
        ElfKind::Dynamic => (PathBuf::from(loader_path()), true),
        ElfKind::Static => (program.to_path_buf(), false),
    };
    let mut command = Command::new(&executable);
    if pass_program {
        command.arg(program);
    }
    command.args(&manifest.entry.args);
    command.current_dir(home_dir);
    command.env("SLOT_APP_HANDOFF", "1");
    command.env("SLOT_APP_ID", &manifest.id);
    command.env("SLOT_APP_ROOT", root);
    command.env("SLOT_APP_DATA", data_dir);
    command.env("SLOT_APP_SAVES", saves_dir);
    command.env("SLOT_APP_HOME", home_dir);
    command.env("SLOT_APP_LOG", log_path);
    command.env("SLOT_APP_CTL", socket_path);
    command.env("SLOT_APP_DATA_DIR", data_dir);
    command.stdin(Stdio::null());
    let log_out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|error| format!("打开应用日志失败：{error}"))?;
    let log_err = log_out
        .try_clone()
        .map_err(|error| format!("复制应用日志句柄失败：{error}"))?;
    command.stdout(Stdio::from(log_out));
    command.stderr(Stdio::from(log_err));
    // 新会话 + 新进程组：pgid 在 setsid 后等于 pid，强弹/超时可 kill(-pgid)。
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command
        .spawn()
        .map_err(|error| format!("启动应用失败：{error}"))
}

fn signal_group(pgid: i32, signal: i32) {
    if pgid > 1 {
        unsafe {
            libc::kill(-pgid, signal);
        }
    }
}

fn group_alive(pgid: i32) -> bool {
    if pgid <= 1 {
        return false;
    }
    let rc = unsafe { libc::kill(-pgid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// 向应用进程组发 `SIGTERM`，宽限后 `SIGKILL`，并等待整个进程组消失
/// （孤儿孙进程也算）。子进程本身顺带 `try_wait` 回收，避免僵尸留在组里。
fn terminate_group(pgid: i32, child: &mut Child, grace: Duration) {
    let _ = child.try_wait();
    if !group_alive(pgid) {
        return;
    }
    signal_group(pgid, libc::SIGTERM);
    let deadline = Instant::now() + grace;
    while group_alive(pgid) && Instant::now() < deadline {
        let _ = child.try_wait();
        std::thread::sleep(POLL);
    }
    if group_alive(pgid) {
        signal_group(pgid, libc::SIGKILL);
        let kill_deadline = Instant::now() + Duration::from_millis(500);
        while group_alive(pgid) && Instant::now() < kill_deadline {
            let _ = child.try_wait();
            std::thread::sleep(POLL);
        }
    }
    let _ = child.try_wait();
}

enum LineAction {
    Continue,
    FirstFrame,
    Reject(String),
}

fn handle_app_line(
    text: &str,
    stream: &mut UnixStream,
    app_id: &str,
    data_dir: &Path,
    canvas: (u32, u32),
    granted: &mut bool,
) -> LineAction {
    let message = match parse_app_line(&text) {
        Ok(Parsed::UnknownType(kind)) => {
            log_line(&format!("{app_id}: ignore unknown message '{kind}'"));
            return LineAction::Continue;
        }
        Ok(Parsed::VersionMismatch(version)) => {
            return LineAction::Reject(format!("应用协议版本 {version} 不受支持"));
        }
        Ok(Parsed::Message(message)) => message,
        Err(error) => {
            log_line(&format!("{app_id}: bad protocol line: {error}"));
            return LineAction::Continue;
        }
    };
    if !message.protocol_supported() {
        return LineAction::Reject("应用协议版本不受支持".into());
    }
    match message {
        AppToSupervisor::Hello { .. } => {
            // 监督进程不占用显示/输入，校验通过即可 grant。
            if !*granted {
                match send_grant(stream, app_id, data_dir, canvas) {
                    Ok(()) => *granted = true,
                    Err(error) => return LineAction::Reject(format!("发送 grant 失败：{error}")),
                }
            }
            LineAction::Continue
        }
        AppToSupervisor::Progress { stage, done, total, .. } => {
            log_line(&format!(
                "{app_id}: progress {stage} {}/{}",
                done.unwrap_or(0),
                total.unwrap_or(0)
            ));
            LineAction::Continue
        }
        AppToSupervisor::Ready { .. } => {
            // 本实现不占用显示设备，hello 时已 grant；ready 仅确保已授权。
            if !*granted {
                match send_grant(stream, app_id, data_dir, canvas) {
                    Ok(()) => *granted = true,
                    Err(error) => return LineAction::Reject(format!("发送 grant 失败：{error}")),
                }
            }
            LineAction::Continue
        }
        AppToSupervisor::FirstFrame { .. } => LineAction::FirstFrame,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "slot-supervisor-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_request_writes_no_result_file() {
        let dir = temp_dir("missing");
        let code = run_in(&[], &dir);
        assert_ne!(code, 0);
        let result_path = handoff::result_path_in(&dir);
        assert!(!result_path.exists(), "must not write an app_id-less result file");
        assert!(SessionResult::take(&result_path).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_request_is_consumed_without_result_file() {
        let dir = temp_dir("malformed");
        let request_path = handoff::request_path_in(&dir);
        fs::write(&request_path, b"not a valid request\n").unwrap();
        let code = run_in(&[], &dir);
        assert_ne!(code, 0);
        assert!(!request_path.exists(), "poisoned request must be consumed");
        let result_path = handoff::result_path_in(&dir);
        assert!(!result_path.exists());
        assert!(SessionResult::take(&result_path).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_app_still_records_its_own_app_id_in_result() {
        let dir = temp_dir("unknown-app");
        let request_path = handoff::request_path_in(&dir);
        let req = LaunchRequest::new("does-not-exist", &dir.display().to_string());
        fs::write(&request_path, req.render()).unwrap();
        let code = run_in(&[], &dir);
        assert_ne!(code, 0);
        let result_path = handoff::result_path_in(&dir);
        let result = SessionResult::take(&result_path).expect("session failure writes result");
        assert_eq!(result.app_id, "does-not-exist");
        assert_eq!(result.reason, ExitReason::LaunchFailed);
        let _ = fs::remove_dir_all(&dir);
    }
}
