//! Bluetooth status / pairing jobs for the on-device settings screens.
//!
//! All device work happens out of process in `<root>/System/linkSlot/shell/slot-bt.sh`
//! (invoked through `/bin/sh` because FAT32 cards cannot hold an executable bit,
//! exactly like `wifi_job` calls `slot-wifi.sh`). The script prints a small
//! machine-readable contract on stdout; progress and errors go to stderr in
//! Chinese. This module parses that contract and never blocks the render
//! thread: the blocking variants are used from worker threads that report
//! through [`BtJob`].
//!
//! ```text
//! probe:   supported=yes|no / reason=... / audio=ready|missing / vendor=... / adapter=...
//! status:  state=on|off / adapter=present|absent / audio=ready|missing
//!          dev=<MAC>|<name>|<kind:audio|pad|other>|<paired:0|1>|<connected:0|1>|<a2dp:0|1>
//! scan:    <MAC><TAB><name><TAB><kind>
//! start:   state=on / audio=ready|missing
//! stop:    state=off
//! pair:    paired=1
//! connect: connected=1
//! route:   route=bluealsa
//! unroute: route=default
//! ```
//!
//! Every child process is bounded: status/probe get 15 s, scan 45 s, pairing 30 s,
//! connect 25 s, start/stop 30 s. A timeout or [`BtJob::cancel`] kills the child
//! process group and reports a Chinese error summary instead of hanging the UI.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCRIPT_NAME: &str = "slot-bt.sh";
const STATUS_TIMEOUT: Duration = Duration::from_secs(15);
const SCAN_TIMEOUT: Duration = Duration::from_secs(45);
const POWER_TIMEOUT: Duration = Duration::from_secs(30);
const PAIR_TIMEOUT: Duration = Duration::from_secs(45);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(25);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const READER_GRACE: Duration = Duration::from_secs(1);
const STDERR_SUMMARY_MAX: usize = 400;

/// What a scanned/paired Bluetooth device is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtKind {
    Audio,
    Pad,
    Other,
}

impl BtKind {
    fn parse(text: &str) -> Self {
        match text.trim() {
            "audio" => BtKind::Audio,
            "pad" => BtKind::Pad,
            _ => BtKind::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            BtKind::Audio => "audio",
            BtKind::Pad => "pad",
            BtKind::Other => "other",
        }
    }
}

/// One Bluetooth device as reported by the script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtDevice {
    pub addr: String,
    pub name: String,
    pub kind: BtKind,
    pub paired: bool,
    pub connected: bool,
    /// The remote advertises an A2DP sink/source UUID and is connected.
    pub a2dp: bool,
}

/// Current adapter state and its paired devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtStatus {
    pub on: bool,
    pub adapter: bool,
    /// BlueALSA is running, so A2DP audio can be routed.
    pub audio: bool,
    pub devices: Vec<BtDevice>,
}

/// What the host system can do, before the user turns anything on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtProbe {
    pub supported: bool,
    pub reason: String,
    pub audio: bool,
    pub vendor: bool,
    pub adapter: bool,
}

/// A finished background Bluetooth operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BtMsg {
    Status(Result<BtStatus, String>),
    Scan(Result<Vec<BtDevice>, String>),
    Probe(Result<BtProbe, String>),
    /// `Ok(true)` = adapter on, `Ok(false)` = off.
    Power(Result<bool, String>),
    Pair(Result<(), String>),
    Connect(Result<(), String>),
    Disconnect(Result<(), String>),
    Forget(Result<(), String>),
    Route(Result<(), String>),
    Unroute(Result<(), String>),
}

/// A background Bluetooth operation, polled from the frame loop.
pub struct BtJob {
    rx: Receiver<BtMsg>,
    cancelled: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    finished: bool,
}

impl BtJob {
    /// Non-blocking: `None` means the job is still running (or was cancelled).
    pub fn try_recv(&mut self) -> Option<BtMsg> {
        if self.finished {
            return None;
        }
        match self.rx.try_recv() {
            Ok(message) => {
                self.finished = true;
                Some(message)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.finished = true;
                None
            }
        }
    }

    /// Ask the worker to kill its child process and stop. Returns immediately;
    /// the child is signalled within one poll interval.
    pub fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

impl Drop for BtJob {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            // Never block the UI on a stuck script: a finished worker is
            // reaped, a running one is detached and exits after the kill.
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

/// Blocking device Bluetooth access through `System/linkSlot/shell/slot-bt.sh`.
pub struct SystemBt {
    root: PathBuf,
}

impl SystemBt {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        SystemBt { root: root.into() }
    }

    pub fn probe(&mut self) -> Result<BtProbe, String> {
        self.probe_with(None)
    }

    pub fn status(&mut self) -> Result<BtStatus, String> {
        self.status_with(None)
    }

    pub fn scan(&mut self, seconds: u32) -> Result<Vec<BtDevice>, String> {
        self.scan_with(seconds, None)
    }

    /// Turn the adapter on (`true`) or off (`false`); returns the new state.
    pub fn set_power(&mut self, on: bool) -> Result<bool, String> {
        self.set_power_with(on, None)
    }

    pub fn pair(&mut self, addr: &str) -> Result<(), String> {
        self.pair_with(addr, None)
    }

    pub fn connect(&mut self, addr: &str) -> Result<(), String> {
        self.connect_with(addr, None)
    }

    pub fn disconnect(&mut self, addr: &str) -> Result<(), String> {
        self.disconnect_with(addr, None)
    }

    pub fn forget(&mut self, addr: &str) -> Result<(), String> {
        self.forget_with(addr, None)
    }

    /// Point ALSA's default PCM at this device (writes `.asoundrc`).
    pub fn route(&mut self, addr: &str) -> Result<(), String> {
        self.route_with(addr, None)
    }

    /// Remove the Bluetooth ALSA override, returning to the built-in output.
    pub fn unroute(&mut self) -> Result<(), String> {
        self.unroute_with(None)
    }

    fn unroute_with(&mut self, cancel: Option<&AtomicBool>) -> Result<(), String> {
        let stdout = run_script(&self.root, &["unroute"], STATUS_TIMEOUT, cancel)?;
        if parse_route(&stdout) == Some(false) {
            Ok(())
        } else {
            Err("蓝牙脚本没有报告 route=default".to_string())
        }
    }

    fn probe_with(&mut self, cancel: Option<&AtomicBool>) -> Result<BtProbe, String> {
        let stdout = run_script(&self.root, &["probe"], STATUS_TIMEOUT, cancel)?;
        parse_probe(&stdout)
    }

    fn status_with(&mut self, cancel: Option<&AtomicBool>) -> Result<BtStatus, String> {
        let stdout = run_script(&self.root, &["status"], STATUS_TIMEOUT, cancel)?;
        parse_status(&stdout)
    }

    fn scan_with(
        &mut self,
        seconds: u32,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<BtDevice>, String> {
        let seconds = seconds.to_string();
        let stdout = run_script(
            &self.root,
            &["scan", seconds.as_str()],
            SCAN_TIMEOUT,
            cancel,
        )?;
        let devices = parse_scan(&stdout);
        crate::diag::write(
            &self.root,
            crate::linkcfg::LogLevel::Debug,
            "bluetooth",
            format!("scan result: {} devices", devices.len()),
        );
        Ok(devices)
    }

    fn set_power_with(&mut self, on: bool, cancel: Option<&AtomicBool>) -> Result<bool, String> {
        let argument = if on { "start" } else { "stop" };
        let stdout = run_script(&self.root, &[argument], POWER_TIMEOUT, cancel)?;
        parse_power(&stdout)
    }

    fn pair_with(&mut self, addr: &str, cancel: Option<&AtomicBool>) -> Result<(), String> {
        ensure_mac(addr)?;
        let stdout = run_script(&self.root, &["pair", addr], PAIR_TIMEOUT, cancel)
            .map_err(friendly_pair_error)?;
        if stdout.lines().any(|line| line.trim() == "paired=1") {
            Ok(())
        } else {
            Err("蓝牙脚本没有确认配对成功".to_string())
        }
    }

    fn connect_with(&mut self, addr: &str, cancel: Option<&AtomicBool>) -> Result<(), String> {
        ensure_mac(addr)?;
        let stdout = run_script(&self.root, &["connect", addr], CONNECT_TIMEOUT, cancel)
            .map_err(friendly_connect_error)?;
        if stdout.lines().any(|line| line.trim() == "connected=1") {
            Ok(())
        } else {
            Err("蓝牙脚本没有确认连接成功".to_string())
        }
    }

    fn disconnect_with(&mut self, addr: &str, cancel: Option<&AtomicBool>) -> Result<(), String> {
        ensure_mac(addr)?;
        run_script(&self.root, &["disconnect", addr], CONNECT_TIMEOUT, cancel)?;
        Ok(())
    }

    fn forget_with(&mut self, addr: &str, cancel: Option<&AtomicBool>) -> Result<(), String> {
        ensure_mac(addr)?;
        run_script(&self.root, &["forget", addr], CONNECT_TIMEOUT, cancel)?;
        Ok(())
    }

    fn route_with(&mut self, addr: &str, cancel: Option<&AtomicBool>) -> Result<(), String> {
        ensure_mac(addr)?;
        let stdout = run_script(&self.root, &["route", addr], POWER_TIMEOUT, cancel)?;
        if parse_route(&stdout) == Some(true) {
            Ok(())
        } else {
            Err("蓝牙脚本没有报告 route=bluealsa".to_string())
        }
    }
}

/// Validate the address before it becomes a script argument. The script
/// validates again; this only keeps obviously bad values out of the process
/// table and makes the error a UI-friendly Chinese sentence.
pub fn is_mac(addr: &str) -> bool {
    let bytes = addr.as_bytes();
    if bytes.len() != 17 {
        return false;
    }
    bytes.iter().enumerate().all(|(i, byte)| {
        if i % 3 == 2 {
            *byte == b':'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

fn ensure_mac(addr: &str) -> Result<(), String> {
    if is_mac(addr) {
        Ok(())
    } else {
        Err(format!("蓝牙地址格式无效：{addr}"))
    }
}

/// Parse the `probe` contract.
fn parse_probe(text: &str) -> Result<BtProbe, String> {
    let mut supported = None;
    let mut reason = String::new();
    let mut audio = false;
    let mut vendor = false;
    let mut adapter = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("supported=") {
            supported = Some(value == "yes");
        } else if let Some(value) = line.strip_prefix("reason=") {
            reason = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("audio=") {
            audio = value == "ready";
        } else if let Some(value) = line.strip_prefix("vendor=") {
            vendor = value == "present";
        } else if let Some(value) = line.strip_prefix("adapter=") {
            adapter = value == "present";
        }
    }
    let supported = supported.ok_or("蓝牙探测结果缺少 supported")?;
    Ok(BtProbe {
        supported,
        reason,
        audio,
        vendor,
        adapter,
    })
}

/// Parse the `status` contract.
fn parse_status(text: &str) -> Result<BtStatus, String> {
    let mut on = None;
    let mut adapter = false;
    let mut audio = false;
    let mut devices = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("state=") {
            on = Some(value == "on");
        } else if let Some(value) = line.strip_prefix("adapter=") {
            adapter = value == "present";
        } else if let Some(value) = line.strip_prefix("audio=") {
            audio = value == "ready";
        } else if let Some(value) = line.strip_prefix("dev=") {
            if let Some(device) = parse_device(value) {
                devices.push(device);
            }
        }
    }
    let on = on.ok_or("蓝牙状态缺少 state")?;
    Ok(BtStatus {
        on,
        adapter,
        audio,
        devices,
    })
}

fn parse_device(text: &str) -> Option<BtDevice> {
    let fields: Vec<&str> = text.splitn(6, '|').collect();
    if fields.len() != 6 {
        return None;
    }
    let addr = fields[0].trim();
    if !is_mac(addr) {
        return None;
    }
    let name = fields[1].trim();
    Some(BtDevice {
        addr: addr.to_string(),
        name: if name.is_empty() {
            addr.to_string()
        } else {
            name.to_string()
        },
        kind: BtKind::parse(fields[2]),
        paired: fields[3].trim() == "1",
        connected: fields[4].trim() == "1",
        a2dp: fields[5].trim() == "1",
    })
}

fn parse_scan(text: &str) -> Vec<BtDevice> {
    let mut devices = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.splitn(3, '\t').collect();
        if fields.len() < 2 {
            continue;
        }
        let addr = fields[0].trim();
        if !is_mac(addr) {
            continue;
        }
        let name = fields[1].trim();
        devices.push(BtDevice {
            addr: addr.to_string(),
            name: if name.is_empty() {
                addr.to_string()
            } else {
                name.to_string()
            },
            kind: fields
                .get(2)
                .map_or(BtKind::Other, |kind| BtKind::parse(kind)),
            paired: false,
            connected: false,
            a2dp: false,
        });
    }
    devices
}

fn parse_power(text: &str) -> Result<bool, String> {
    let value = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("state="))
        .next()
        .ok_or("蓝牙脚本没有报告 state")?;
    Ok(value == "on")
}

/// `Some(true)` = `route=bluealsa`, `Some(false)` = `route=default`.
fn parse_route(text: &str) -> Option<bool> {
    text.lines().find_map(|line| match line.trim() {
        "route=bluealsa" => Some(true),
        "route=default" => Some(false),
        _ => None,
    })
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::SeqCst))
}

/// Synchronous status probe, for callers that are not on the render thread.
pub fn status_sync(root: &Path) -> Result<BtStatus, String> {
    SystemBt::new(root).status()
}

/// If Bluetooth is off, turn it on once; returns whether this call powered it on.
///
/// Used by host mode startup. An already-on adapter is left untouched, and a
/// failed power-on is returned to the caller without retrying.
pub fn ensure_on_once(root: &Path) -> Result<bool, String> {
    let mut bt = SystemBt::new(root);
    if bt.status()?.on {
        return Ok(false);
    }
    if bt.set_power(true)? {
        Ok(true)
    } else {
        Err("蓝牙脚本没有确认开启成功".to_string())
    }
}

pub fn probe_sync(root: &Path) -> Result<BtProbe, String> {
    SystemBt::new(root).probe()
}

pub fn spawn_probe(root: PathBuf) -> BtJob {
    spawn_job(root, |bt, cancel| BtMsg::Probe(bt.probe_with(cancel)))
}

pub fn spawn_status(root: PathBuf) -> BtJob {
    spawn_job(root, |bt, cancel| BtMsg::Status(bt.status_with(cancel)))
}

pub fn spawn_scan(root: PathBuf, seconds: u32) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Scan(bt.scan_with(seconds, cancel))
    })
}

pub fn spawn_power(root: PathBuf, on: bool) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Power(bt.set_power_with(on, cancel))
    })
}

pub fn spawn_pair(root: PathBuf, addr: String) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Pair(bt.pair_with(&addr, cancel))
    })
}

pub fn spawn_connect(root: PathBuf, addr: String) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Connect(bt.connect_with(&addr, cancel))
    })
}

pub fn spawn_disconnect(root: PathBuf, addr: String) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Disconnect(bt.disconnect_with(&addr, cancel))
    })
}

pub fn spawn_forget(root: PathBuf, addr: String) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Forget(bt.forget_with(&addr, cancel))
    })
}

pub fn spawn_route(root: PathBuf, addr: String) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Route(bt.route_with(&addr, cancel))
    })
}

pub fn spawn_unroute(root: PathBuf) -> BtJob {
    spawn_job(root, move |bt, cancel| {
        BtMsg::Unroute(bt.unroute_with(cancel))
    })
}

fn spawn_job<F>(root: PathBuf, run: F) -> BtJob
where
    F: FnOnce(&mut SystemBt, Option<&AtomicBool>) -> BtMsg + Send + 'static,
{
    let (sender, receiver) = channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let worker = std::thread::Builder::new()
        .name("slot-bt".to_string())
        .spawn(move || {
            let mut bt = SystemBt::new(root);
            let message = run(&mut bt, Some(flag.as_ref()));
            let _ = sender.send(message);
        })
        .ok();
    BtJob {
        rx: receiver,
        cancelled,
        worker,
        finished: false,
    }
}

/// Run `<root>/System/linkSlot/shell/slot-bt.sh <args...>` with a bounded wait.
fn run_script(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    let script = root.join(crate::root::SYSTEM_SHELL).join(SCRIPT_NAME);
    let mut command = Command::new("/bin/sh");
    command
        .arg(&script)
        .args(args)
        .env(
            "LINKSLOT_LOG_LEVEL",
            crate::linkcfg::read_log_level(root).as_str(),
        )
        .env("SLOT_ROOT", root)
        .env("SLOT_ALSA_HOME", root.join("linkSlot"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let quiet = matches!(args.first().copied(), Some("status") | Some("probe"));
    if !quiet {
        crate::diag::write(
            root,
            crate::linkcfg::LogLevel::Debug,
            "bluetooth",
            format!(
                "script start: {} args={:?} timeout={}s",
                args.first().copied().unwrap_or("?"),
                args.len().saturating_sub(1),
                timeout.as_secs()
            ),
        );
    }
    let mut child = spawn_script(&mut command)
        .map_err(|error| format!("无法启动蓝牙脚本 {}：{error}", script.display()))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || read_stream(stdout));
    let stderr_reader = std::thread::spawn(move || read_stream(stderr));

    let deadline = Instant::now() + timeout;
    let mut cancelled = false;
    let mut timed_out = false;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => {
                terminate(&mut child);
                break None;
            }
        }
        if is_cancelled(cancel) {
            cancelled = true;
            terminate(&mut child);
            break None;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            terminate(&mut child);
            break None;
        }
        std::thread::sleep(POLL_INTERVAL);
    };

    let (stdout, stderr) = collect_output(stdout_reader, stderr_reader);

    if !quiet {
        for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
            let line = line.trim();
            if line.starts_with("[debug]") {
                crate::diag::write(
                    root,
                    crate::linkcfg::LogLevel::Debug,
                    "bluetooth",
                    line.trim_start_matches("[debug]").trim(),
                );
            }
        }
        crate::diag::write(
            root,
            crate::linkcfg::LogLevel::Debug,
            "bluetooth",
            format!(
                "script exit: {:?} timed_out={} cancelled={} stdout_lines={} stderr_lines={}",
                exit.as_ref().and_then(|status| status.code()),
                timed_out,
                cancelled,
                stdout.lines().count(),
                stderr.lines().count()
            ),
        );
    }
    if cancelled {
        return Err("蓝牙操作已取消".to_string());
    }
    if timed_out {
        return Err(format!("蓝牙操作超时（{} 秒）", timeout.as_secs()));
    }
    let Some(status) = exit else {
        return Err("蓝牙脚本被异常终止".to_string());
    };
    if !status.success() {
        return Err(failure_message(status.code(), &stderr));
    }
    Ok(stdout)
}

/// Spawn the script as the leader of its own process group.
///
/// Killing the group (timeout/cancel) reaches shell grandchildren such as
/// `sleep`, `bluetoothctl` or `bluealsa`, so they release our pipes immediately.
fn spawn_script(command: &mut Command) -> std::io::Result<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn()
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    {
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn collect_output(
    stdout_reader: std::thread::JoinHandle<String>,
    stderr_reader: std::thread::JoinHandle<String>,
) -> (String, String) {
    let deadline = Instant::now() + READER_GRACE;
    loop {
        let stdout_done = stdout_reader.is_finished();
        let stderr_done = stderr_reader.is_finished();
        if stdout_done && stderr_done {
            return (
                stdout_reader.join().unwrap_or_default(),
                stderr_reader.join().unwrap_or_default(),
            );
        }
        if Instant::now() >= deadline {
            drop(stdout_reader);
            drop(stderr_reader);
            return (String::new(), String::new());
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn read_stream<P: Read>(pipe: Option<P>) -> String {
    let Some(mut pipe) = pipe else {
        return String::new();
    };
    let mut text = String::new();
    let _ = pipe.read_to_string(&mut text);
    text
}

/// Turn BlueZ's terse agent failure into the step the player has to do next.
/// The raw script log is still kept; this only makes the banner actionable.
fn friendly_pair_error(error: String) -> String {
    // The script logs the kernel's SMP warning alongside the BlueZ failure.
    // AuthenticationCanceled is the actionable root cause: a BLE HID re-pair
    // fails when the pad is not in pairing mode, and that can leave SMP
    // un-negotiated. Check it first instead of blaming the kernel outright.
    let smp_warning = error.contains("SMP security requested but not available");
    if error.contains("AuthenticationCanceled") || error.contains("AuthenticationFailed") {
        let mut message = format!(
            "{error}；配对被手柄取消：请让手柄进入配对模式（Xbox 手柄开机后长按顶部配对键约 3 秒，直到 Xbox 灯快速闪烁），并先在手机/电脑上移除它的旧配对"
        );
        if smp_warning {
            message.push_str("；同时检测到 BLE SMP 尚未就绪，若重试仍失败请先关闭再开启蓝牙或重启设备");
        }
        message
    } else if smp_warning {
        format!(
            "{error}；BLE SMP 安全协商未完成：请先关闭再开启蓝牙（或重启设备）后重试，并确认手柄已进入配对模式；若仍复现再检查内核蓝牙支持"
        )
    } else if error.contains("Pairing successful") {
        format!(
            "{error}；配对一度成功但手柄随后掉线：请保持手柄在配对模式，重新扫描后再试；若仍掉线，请先移除其它主机上的旧配对"
        )
    } else if error.contains("AuthenticationRejected") {
        format!("{error}；手柄拒绝了配对，请重新进入配对模式后再试")
    } else if error.contains("ConnectionTimeout") {
        format!("{error}；手柄没有响应，请确认已进入配对模式且电量充足")
    } else {
        error
    }
}

fn friendly_connect_error(error: String) -> String {
    if error.contains("Authentication") {
        format!("{error}；配对信息可能已失效，请在蓝牙页重新配对")
    } else {
        error
    }
}

fn failure_message(code: Option<i32>, stderr: &str) -> String {
    let summary = parse_stderr_summary(stderr);
    match (code, summary.is_empty()) {
        (Some(code), false) => format!("蓝牙脚本失败（退出码 {code}）：{summary}"),
        (Some(code), true) => format!("蓝牙脚本失败（退出码 {code}）"),
        (None, false) => format!("蓝牙脚本被信号终止：{summary}"),
        (None, true) => "蓝牙脚本被信号终止".to_string(),
    }
}

/// Collapse stderr into one Chinese error summary, capped at ~400 chars.
pub(crate) fn parse_stderr_summary(stderr: &str) -> String {
    let mut summary = String::new();
    for line in stderr.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !summary.is_empty() {
            summary.push('；');
        }
        summary.push_str(line);
        if summary.chars().count() >= STDERR_SUMMARY_MAX {
            break;
        }
    }
    if summary.chars().count() > STDERR_SUMMARY_MAX {
        let truncated: String = summary.chars().take(STDERR_SUMMARY_MAX - 1).collect();
        return format!("{truncated}…");
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADSET: &str = "AA:BB:CC:DD:EE:01";
    const PAD: &str = "AA:BB:CC:DD:EE:02";

    #[test]
    fn a_cancelled_pairing_tells_the_player_to_use_pairing_mode() {
        let error = friendly_pair_error(
            "蓝牙脚本失败（退出码 1）：Failed to pair: org.bluez.Error.AuthenticationCanceled"
                .to_string(),
        );
        assert!(error.contains("配对模式"), "{error}");
        assert!(error.contains("Xbox"), "{error}");
        let other = friendly_pair_error("蓝牙脚本失败（退出码 1）：boom".to_string());
        assert_eq!(other, "蓝牙脚本失败（退出码 1）：boom");
    }

    #[test]
    fn a_kernel_without_smp_gets_a_restart_and_pairing_mode_hint() {
        let error = friendly_pair_error(
            "蓝牙脚本失败（退出码 1）：Bluetooth: SMP security requested but not available"
                .to_string(),
        );
        assert!(error.contains("关闭再开启蓝牙"), "{error}");
        assert!(error.contains("配对模式"), "{error}");
        assert!(error.contains("SMP"), "{error}");
    }

    #[test]
    fn canceled_pairing_with_an_smp_warning_keeps_the_pairing_mode_hint_first() {
        let error = friendly_pair_error(
            "蓝牙脚本失败（退出码 1）：Bluetooth: SMP security requested but not available\nFailed to pair: org.bluez.Error.AuthenticationCanceled"
                .to_string(),
        );
        assert!(error.contains("配对被手柄取消"), "{error}");
        assert!(error.contains("Xbox"), "{error}");
        assert!(error.contains("关闭再开启蓝牙"), "{error}");
        assert!(!error.contains("不是手柄问题"), "{error}");
    }

    #[test]
    fn a_address_is_validated_before_it_reaches_the_script() {
        assert!(is_mac(HEADSET));
        assert!(is_mac("aa:bb:cc:dd:ee:ff"));
        assert!(!is_mac(""));
        assert!(!is_mac("AA:BB:CC:DD:EE"));
        assert!(!is_mac("AA:BB:CC:DD:EE:0G"));
        assert!(!is_mac("AA:BB:CC:DD:EE:01;reboot"));
        assert!(!is_mac("not-a-mac"));
    }

    #[test]
    fn status_parses_audio_and_pad_devices() {
        let text = format!(
            "state=on\nadapter=present\naudio=ready\n\
             dev={HEADSET}|Test Headset|audio|1|1|1\n\
             dev={PAD}|Test Pad|pad|1|0|0\n"
        );
        let status = parse_status(&text).expect("status");
        assert!(status.on);
        assert!(status.adapter);
        assert!(status.audio);
        assert_eq!(status.devices.len(), 2);
        assert_eq!(status.devices[0].name, "Test Headset");
        assert_eq!(status.devices[0].kind, BtKind::Audio);
        assert!(status.devices[0].paired);
        assert!(status.devices[0].connected);
        assert!(status.devices[0].a2dp);
        assert_eq!(status.devices[1].kind, BtKind::Pad);
        assert!(!status.devices[1].connected);
    }

    #[test]
    fn a_status_without_state_is_an_error() {
        assert!(parse_status("adapter=present\n").is_err());
    }

    #[test]
    fn a_malformed_device_line_is_skipped_rather_than_breaking_status() {
        let text = format!(
            "state=off\nadapter=absent\naudio=missing\n\
             dev=not-a-mac|X|audio|1|0|0\n\
             dev={HEADSET}||audio|0|0|0\n"
        );
        let status = parse_status(&text).expect("status");
        assert_eq!(status.devices.len(), 1);
        assert_eq!(status.devices[0].addr, HEADSET);
        assert_eq!(
            status.devices[0].name, HEADSET,
            "an empty name falls back to the address"
        );
    }

    #[test]
    fn scan_parses_tabs_and_keeps_the_kind() {
        let text = format!("{HEADSET}\tTest Headset\taudio\n{PAD}\tTest Pad\tpad\n");
        let devices = parse_scan(&text);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].kind, BtKind::Audio);
        assert_eq!(devices[1].kind, BtKind::Pad);
    }

    #[test]
    fn a_scan_line_without_an_address_is_ignored() {
        assert!(parse_scan("not-a-mac\tName\tother\n\n").is_empty());
    }

    #[test]
    fn probe_parses_capabilities() {
        let probe = parse_probe("supported=yes\naudio=ready\nvendor=present\nadapter=absent\n")
            .expect("probe");
        assert!(probe.supported);
        assert!(probe.audio);
        assert!(probe.vendor);
        assert!(!probe.adapter);

        let unsupported = parse_probe("supported=no\nreason=缺少 bluetoothctl\n").expect("probe");
        assert!(!unsupported.supported);
        assert_eq!(unsupported.reason, "缺少 bluetoothctl");
    }

    #[test]
    fn power_reports_the_resulting_state() {
        assert!(parse_power("state=on\n").unwrap());
        assert!(!parse_power("state=off\n").unwrap());
        assert!(parse_power("audio=ready\n").is_err());
    }

    #[test]
    fn route_parses_both_directions() {
        assert_eq!(parse_route("route=bluealsa\n"), Some(true));
        assert_eq!(parse_route("route=default\n"), Some(false));
        assert_eq!(parse_route(""), None);
    }

    #[cfg(unix)]
    mod script {
        use super::*;
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        fn fake_root(script: &str) -> tempfile::TempDir {
            let root = tempfile::tempdir().expect("temp dir");
            let dir = root.path().join(crate::root::SYSTEM_SHELL);
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join(SCRIPT_NAME);
            fs::write(&path, script).unwrap();
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&path, permissions).unwrap();
            root
        }

        #[test]
        fn status_runs_the_script_and_parses_its_output() {
            let root = fake_root(&format!(
                "#!/bin/sh\ncase \"$1\" in\nstatus)\nprintf 'state=on\\nadapter=present\\naudio=ready\\ndev=%s|Headset|audio|1|1|1\\n' {HEADSET}\n;;\nesac\n"
            ));
            let status = SystemBt::new(root.path()).status().expect("status");
            assert!(status.on);
            assert_eq!(status.devices.len(), 1);
            assert_eq!(status.devices[0].kind, BtKind::Audio);
        }

        #[test]
        fn ensure_on_once_skips_start_when_bluetooth_is_already_on() {
            let root = tempfile::tempdir().expect("temp dir");
            let calls = root.path().join("calls.log");
            let root = fake_root(&format!(
                "#!/bin/sh\ncase \"$1\" in\nstatus) printf 'state=on\\nadapter=present\\naudio=ready\\n' ;;\nstart) echo start >> '{}' ;;\nesac\n",
                calls.display()
            ));
            assert!(!ensure_on_once(root.path()).expect("ensure on"));
            assert!(
                !calls.exists() || fs::read_to_string(&calls).unwrap().is_empty(),
                "an already-on adapter must not be started again"
            );
        }

        #[test]
        fn ensure_on_once_powers_off_adapter_on_exactly_once() {
            let root = tempfile::tempdir().expect("temp dir");
            let calls = root.path().join("calls.log");
            let root = fake_root(&format!(
                "#!/bin/sh\ncase \"$1\" in\nstatus) printf 'state=off\\nadapter=present\\naudio=missing\\n' ;;\nstart) echo start >> '{}'; printf 'state=on\\nadapter=present\\naudio=ready\\n' ;;\nesac\n",
                calls.display()
            ));
            assert!(ensure_on_once(root.path()).expect("ensure on"));
            assert_eq!(fs::read_to_string(&calls).unwrap(), "start\n");
        }

        #[test]
        fn ensure_on_once_reports_failure_without_retrying() {
            let root = tempfile::tempdir().expect("temp dir");
            let calls = root.path().join("calls.log");
            let root = fake_root(&format!(
                "#!/bin/sh\ncase \"$1\" in\nstatus) printf 'state=off\\nadapter=absent\\naudio=missing\\n' ;;\nstart) echo start >> '{}'; echo '蓝牙开启失败' >&2; exit 1 ;;\nesac\n",
                calls.display()
            ));
            let error = ensure_on_once(root.path()).expect_err("start failure");
            assert!(error.contains("蓝牙开启失败"), "{error}");
            assert_eq!(fs::read_to_string(&calls).unwrap(), "start\n");
        }

        #[test]
        fn pair_and_connect_require_an_explicit_confirmation() {
            let root = fake_root(&format!(
                "#!/bin/sh\ncase \"$1\" in\npair) printf 'paired=1\\n' ;;\nconnect) printf 'connected=1\\n' ;;\nesac\n"
            ));
            let mut bt = SystemBt::new(root.path());
            bt.pair(HEADSET).expect("pair");
            bt.connect(HEADSET).expect("connect");
        }

        #[test]
        fn route_and_unroute_require_the_script_confirmation() {
            let root = fake_root(&format!(
                "#!/bin/sh\ncase \"$1\" in\nroute) printf 'route=bluealsa\\n' ;;\nunroute) printf 'route=default\\n' ;;\nesac\n"
            ));
            let mut bt = SystemBt::new(root.path());
            bt.route(HEADSET).expect("route");
            bt.unroute().expect("unroute");
        }

        #[test]
        fn a_bad_address_never_launches_the_script() {
            let root = fake_root("#!/bin/sh\nexit 42\n");
            let mut bt = SystemBt::new(root.path());
            let error = bt.pair("not-a-mac").expect_err("bad address");
            assert!(error.contains("蓝牙地址"), "{error}");
        }

        #[test]
        fn a_failing_script_reports_its_stderr() {
            let root = fake_root("#!/bin/sh\necho '找不到蓝牙适配器' >&2\nexit 3\n");
            let error = SystemBt::new(root.path())
                .status()
                .expect_err("script failure");
            assert!(error.contains("退出码 3"), "{error}");
            assert!(error.contains("找不到蓝牙适配器"), "{error}");
        }

        #[test]
        fn a_status_job_reports_through_the_channel() {
            let root = fake_root(
                "#!/bin/sh\nsleep 0.1\nprintf 'state=off\\nadapter=absent\\naudio=missing\\n'\n",
            );
            let mut job = spawn_status(root.path().to_path_buf());
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Some(BtMsg::Status(result)) = job.try_recv() {
                    let status = result.expect("status");
                    assert!(!status.on);
                    return;
                }
                assert!(Instant::now() < deadline, "status job never finished");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}
