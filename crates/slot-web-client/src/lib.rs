//! Lightweight supervisor + IPC client for the optional `linkslot-web` daemon.
//!
//! Only depends on std + `slot-web-proto`; the main handheld binary links this
//! small crate, never the HTTP server or its routes.

use std::io::BufReader;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use slot_web_proto::{
    envelope_for, parse_envelope, read_frame, write_frame, Envelope, Init, JobGrant, Message,
    Policy, Ready, Reply, StateRequest, WallpaperEffects,
};

/// Default handshake timeout.
pub const START_TIMEOUT: Duration = Duration::from_secs(8);
/// Grace period for shutdown before the supervisor kills the helper.
pub const STOP_GRACE: Duration = Duration::from_secs(3);
/// Upper bound for a state_request / job_acquire reply wait.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum HostEvent {
    /// Daemon asks main to apply realtime state / render a host-only image.
    Request { id: u64, request: StateRequest },
    /// Daemon asks main to grant the global long-task lease.
    JobAcquire { id: u64, job_id: u64, kind: String },
    /// Daemon reported an unrecoverable error.
    Fatal { message: String },
    /// Daemon stdout closed / process exited unexpectedly.
    Disconnected,
}

struct SharedState {
    exited: AtomicBool,
    library_changed: AtomicBool,
    sfx_generation: AtomicU64,
    busy: AtomicBool,
    active_job: Mutex<Option<u64>>,
    last_activity: Mutex<Option<Instant>>,
}

pub struct Supervisor {
    child: Option<Child>,
    stdin: Arc<Mutex<ChildStdin>>,
    events: Receiver<HostEvent>,
    reader: Option<JoinHandle<()>>,
    logger: Option<JoinHandle<()>>,
    shared: Arc<SharedState>,
    next_id: AtomicU64,
    policy_seq: AtomicU64,
    writable: AtomicBool,
    developer_mode: AtomicBool,
    wallpaper: Mutex<WallpaperEffects>,
    led_runtime: Mutex<serde_json::Value>,
    led_generation: AtomicU64,
    port: u16,
    url: String,
    pid: u32,
}

fn next_id(id: &AtomicU64) -> u64 {
    loop {
        let current = id.fetch_add(1, Ordering::Relaxed);
        if current != 0 {
            return current;
        }
    }
}

impl Supervisor {
    /// Spawn the helper, send `init` and wait for its `ready` handshake.
    pub fn start(
        program: &Path,
        args: &[std::ffi::OsString],
        init: Init,
        timeout: Duration,
    ) -> Result<(Supervisor, Ready), String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动 Web 组件（{}）：{error}", program.display()))?;
        let stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Web 组件缺少 IPC 输入管道".to_string());
            }
        };
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Web 组件缺少 IPC 输出管道".to_string());
            }
        };
        let stderr = child.stderr.take();
        let last_stderr = Arc::new(Mutex::new(String::new()));
        let logger = stderr.and_then(|stderr| {
            let last = last_stderr.clone();
            std::thread::Builder::new()
                .name("slot-web-log".into())
                .spawn(move || {
                    use std::io::BufRead;
                    let reader = BufReader::new(stderr);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim_end();
                        if !trimmed.is_empty() {
                            if let Ok(mut last) = last.lock() {
                                *last = trimmed.chars().take(240).collect();
                            }
                            eprintln!("slot: web: {trimmed}");
                        }
                    }
                })
                .ok()
        });

        let stdin = Arc::new(Mutex::new(stdin));
        let (event_tx, event_rx) = mpsc::channel::<HostEvent>();
        let (start_tx, start_rx) = mpsc::sync_channel::<Result<Ready, String>>(1);
        let shared = Arc::new(SharedState {
            exited: AtomicBool::new(false),
            library_changed: AtomicBool::new(false),
            sfx_generation: AtomicU64::new(0),
            busy: AtomicBool::new(false),
            active_job: Mutex::new(None),
            last_activity: Mutex::new(None),
        });

        let expected_proto = init.proto;
        let expected_build = init.build_id.clone();
        let reader_shared = shared.clone();
        let reader = std::thread::Builder::new()
            .name("slot-web-ipc".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut startup_done = false;
                let mut fatal_reported = false;
                loop {
                    let frame = read_frame(&mut reader);
                    match frame {
                        Ok(None) => {
                            if !startup_done {
                                let _ = start_tx.send(Err("Web 组件在启动完成前退出".to_string()));
                            }
                            reader_shared.exited.store(true, Ordering::Release);
                            reader_shared.busy.store(false, Ordering::Release);
                            if !fatal_reported {
                                let _ = event_tx.send(HostEvent::Disconnected);
                            }
                            break;
                        }
                        Err(error) => {
                            if !startup_done {
                                let _ = start_tx
                                    .send(Err(format!("Web 组件 IPC 读取失败：{error}")));
                            }
                            reader_shared.exited.store(true, Ordering::Release);
                            reader_shared.busy.store(false, Ordering::Release);
                            if !fatal_reported {
                                let _ = event_tx.send(HostEvent::Disconnected);
                            }
                            break;
                        }
                        Ok(Some(env)) => match parse_envelope(&env) {
                            Ok(Message::Ready(ready)) => {
                                if ready.proto != expected_proto || ready.build_id != expected_build
                                {
                                    let message = format!(
                                        "Web 组件版本不匹配（协议 {}/{}，版本 {}/{}）",
                                        ready.proto,
                                        expected_proto,
                                        ready.build_id,
                                        expected_build
                                    );
                                    if !startup_done {
                                        let _ = start_tx.send(Err(message));
                                        startup_done = true;
                                    }
                                } else if !startup_done {
                                    let _ = start_tx.send(Ok(ready));
                                    startup_done = true;
                                }
                            }
                            Ok(Message::Fatal(fatal)) => {
                                if !startup_done {
                                    let _ = start_tx.send(Err(fatal.message.clone()));
                                    startup_done = true;
                                }
                                fatal_reported = true;
                                let _ = event_tx.send(HostEvent::Fatal {
                                    message: fatal.message,
                                });
                            }
                            Ok(Message::StateRequest(request)) => {
                                let _ = event_tx.send(HostEvent::Request {
                                    id: env.id,
                                    request,
                                });
                            }
                            Ok(Message::JobAcquire(job)) => {
                                let _ = event_tx.send(HostEvent::JobAcquire {
                                    id: env.id,
                                    job_id: job.job_id,
                                    kind: job.kind,
                                });
                            }
                            Ok(Message::JobRelease(release)) => {
                                let mut active = reader_shared
                                    .active_job
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if *active == Some(release.job_id) {
                                    *active = None;
                                    reader_shared.busy.store(false, Ordering::Release);
                                }
                            }
                            Ok(Message::LibraryChanged(_)) => {
                                reader_shared.library_changed.store(true, Ordering::Release);
                            }
                            Ok(Message::SfxChanged(sfx)) => {
                                reader_shared
                                    .sfx_generation
                                    .store(sfx.generation, Ordering::Release);
                            }
                            Ok(Message::WebActivity(activity)) => {
                                let when = Instant::now().checked_sub(Duration::from_millis(
                                    activity.request_age_ms,
                                ))
                                .unwrap_or_else(Instant::now);
                                *reader_shared
                                    .last_activity
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner()) = Some(when);
                            }
                            Ok(Message::JobProgress(_)) | Ok(Message::LibraryAck(_)) => {}
                            Ok(Message::Reply(_))
                            | Ok(Message::Policy(_))
                            | Ok(Message::Init(_))
                            | Ok(Message::JobDecision(_))
                            | Ok(Message::JobCancel(_))
                            | Ok(Message::Shutdown)
                            | Ok(Message::JobGrant(_)) => {}
                            Err(error) => {
                                eprintln!("slot: web: IPC protocol rejected a message: {error}");
                            }
                        },
                    }
                }
            })
            .map_err(|error| {
                let _ = child.kill();
                let _ = child.wait();
                format!("无法启动 Web IPC 读线程：{error}")
            })?;

        let init_env = envelope_for(1, &Message::Init(init.clone())).map_err(|e| e.to_string())?;
        if let Err(error) =
            write_frame(&mut *stdin.lock().unwrap_or_else(|e| e.into_inner()), &init_env)
        {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return Err(format!("发送 Web 初始化消息失败：{error}"));
        }

        match start_rx.recv_timeout(timeout) {
            Ok(Ok(ready)) => {
                let supervisor = Supervisor {
                    child: Some(child),
                    stdin,
                    events: event_rx,
                    reader: Some(reader),
                    logger,
                    shared,
                    next_id: AtomicU64::new(2),
                    policy_seq: AtomicU64::new(0),
                    writable: AtomicBool::new(init.writable),
                    developer_mode: AtomicBool::new(init.developer_mode),
                    wallpaper: Mutex::new(WallpaperEffects::default()),
                    led_runtime: Mutex::new(serde_json::Value::Null),
                    led_generation: AtomicU64::new(0),
                    port: ready.port,
                    url: ready.url.clone(),
                    pid: ready.pid,
                };
                Ok((supervisor, ready))
            }
            Ok(Err(message)) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                if let Some(logger) = logger {
                    let _ = logger.join();
                }
                let tail = last_stderr.lock().map(|s| s.clone()).unwrap_or_default();
                if message.contains("版本不匹配") {
                    Err(message)
                } else if !tail.is_empty() {
                    Err(format!("{message}（{tail}）"))
                } else {
                    Err(message)
                }
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                if let Some(logger) = logger {
                    let _ = logger.join();
                }
                Err(format!("Web 组件启动超时（{} ms）", timeout.as_millis()))
            }
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn running(&self) -> bool {
        !self.shared.exited.load(Ordering::Acquire)
    }

    pub fn busy(&self) -> bool {
        self.shared.busy.load(Ordering::Acquire)
    }

    /// True if a Web job is busy or the helper served an HTTP request within
    /// `within`.  Mirrors the in-process `WebServer::recently_active` contract
    /// so the device idle-WiFi and LED policy behaves the same in helper mode.
    pub fn recently_active(&self, within: Duration) -> bool {
        if self.busy() {
            return true;
        }
        let last = *self
            .shared
            .last_activity
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        last.is_some_and(|at| at.elapsed() <= within)
    }

    pub fn led_generation(&self) -> u64 {
        self.led_generation.load(Ordering::Acquire)
    }

    pub fn sfx_generation(&self) -> u64 {
        self.shared.sfx_generation.load(Ordering::Acquire)
    }

    pub fn take_library_changed(&self) -> bool {
        self.shared.library_changed.swap(false, Ordering::AcqRel)
    }

    pub fn bump_led_generation(&self) -> u64 {
        self.led_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn mark_busy(&self, job_id: u64) {
        *self
            .shared
            .active_job
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(job_id);
        self.shared.busy.store(true, Ordering::Release);
    }

    pub fn wallpaper_effects(&self) -> WallpaperEffects {
        *self.wallpaper.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_wallpaper_effects(&self, effects: WallpaperEffects) {
        let mut current = self.wallpaper.lock().unwrap_or_else(|e| e.into_inner());
        if *current != effects {
            *current = effects;
            drop(current);
            self.send_policy();
        }
    }

    pub fn drain_host_events(&self) -> Vec<HostEvent> {
        let mut out = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => out.push(event),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        out
    }

    fn send_raw(&self, env: &Envelope) -> Result<(), String> {
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        write_frame(&mut *stdin, env).map_err(|e| e.to_string())
    }

    pub fn send_message(&self, message: &Message) -> Result<(), String> {
        let id = next_id(&self.next_id);
        let env = envelope_for(id, message).map_err(|e| e.to_string())?;
        self.send_raw(&env)
    }

    pub fn respond_reply(&self, request_id: u64, reply: Reply) -> Result<(), String> {
        let id = next_id(&self.next_id);
        let env = envelope_for(id, &Message::Reply(reply)).map_err(|e| e.to_string())?;
        let env = Envelope {
            reply_to: Some(request_id),
            ..env
        };
        self.send_raw(&env)
    }

    pub fn respond_job(
        &self,
        request_id: u64,
        granted: bool,
        error: Option<String>,
    ) -> Result<(), String> {
        let id = next_id(&self.next_id);
        let env = envelope_for(id, &Message::JobGrant(JobGrant { granted, error }))
            .map_err(|e| e.to_string())?;
        let env = Envelope {
            reply_to: Some(request_id),
            ..env
        };
        self.send_raw(&env)
    }

    fn send_policy(&self) {
        let seq = self.policy_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let led_runtime = self
            .led_runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let policy = Policy {
            seq,
            writable: self.writable.load(Ordering::Acquire),
            writable_reason: None,
            developer_mode: self.developer_mode.load(Ordering::Acquire),
            wallpaper: self.wallpaper_effects(),
            led_generation: self.led_generation.load(Ordering::Acquire),
            sfx_generation: self.sfx_generation(),
            led_runtime,
        };
        let _ = self.send_message(&Message::Policy(policy));
    }

    pub fn set_writable(&self, writable: bool) {
        if self.writable.swap(writable, Ordering::AcqRel) != writable {
            self.send_policy();
        }
    }

    pub fn set_developer_mode(&self, enabled: bool) {
        if self.developer_mode.swap(enabled, Ordering::AcqRel) != enabled {
            self.send_policy();
        }
    }

    pub fn set_led_runtime(&self, snapshot: serde_json::Value) {
        let mut current = self.led_runtime.lock().unwrap_or_else(|e| e.into_inner());
        if *current != snapshot {
            *current = snapshot;
            drop(current);
            self.send_policy();
        }
    }

    /// Abruptly terminate the helper (test/crash-recovery helper); the reader
    /// thread reports `HostEvent::Disconnected` when the pipe closes.
    pub fn kill_process(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Send a write-deny policy first, then ask the daemon to shut down and
    /// wait for its exit (kill after the grace period).
    pub fn stop(&mut self) {
        if self.writable.swap(false, Ordering::AcqRel) {
            self.send_policy();
        }
        if let Some(mut child) = self.child.take() {
            let _ = self.send_message(&Message::Shutdown);
            let deadline = Instant::now() + STOP_GRACE;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        if let Some(logger) = self.logger.take() {
            let _ = logger.join();
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop();
    }
}
