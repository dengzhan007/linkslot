//! Lightweight client for the optional `linkslot-media` helper process.
//!
//! This module only owns spawning, framed protocol decoding, bounded buffering
//! (pipe + small sync channel for natural backpressure), idle timeout and
//! kill/wait cleanup.  It deliberately has no codec dependencies.

use std::ffi::OsString;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use linkslot_media::proto::{
    Header, HEADER_LEN, KIND_DONE, KIND_ERROR, KIND_FRAME, KIND_PCM, KIND_PROBE_INFO,
    KIND_SFX_PCM, MAX_PAYLOAD,
};

pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(10);
pub const CANCEL_GRACE: Duration = Duration::from_millis(150);

#[derive(Debug)]
pub enum HelperMessage {
    Frame(Header, Vec<u8>),
    ProbeInfo(String),
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperEnd {
    Done,
    Cancelled,
}

/// Default helper location: `$SLOT_MEDIA_HELPER`, else a sibling of the
/// current executable (`System/linkSlot/bin/linkslot-media` on device).
pub fn helper_path() -> PathBuf {
    if let Some(path) = std::env::var_os("SLOT_MEDIA_HELPER") {
        return PathBuf::from(path);
    }
    // launch.sh starts the device frontend through ld-linux explicitly, so
    // `current_exe()` alone points at the system loader instead of the
    // frontend beside this helper. Share the loader-aware resolver with the
    // Web supervisor.
    let Some(exe) = crate::program_paths::frontend_exe() else {
        return PathBuf::from("linkslot-media");
    };
    let Some(dir) = exe.parent() else {
        return PathBuf::from("linkslot-media");
    };
    let name = format!("linkslot-media{}", std::env::consts::EXE_SUFFIX);
    let sibling = dir.join(&name);
    if sibling.is_file() {
        return sibling;
    }
    // Cargo unit tests live in `target/debug/deps`; allow the sibling binary
    // built in the parent profile directory to satisfy helper-mode tests.
    if dir.file_name().and_then(|n| n.to_str()) == Some("deps") {
        if let Some(parent) = dir.parent() {
            let candidate = parent.join(&name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    sibling
}

pub fn idle_timeout() -> Duration {
    std::env::var("SLOT_MEDIA_IDLE_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_millis)
        .filter(|timeout| !timeout.is_zero())
        .unwrap_or(DEFAULT_IDLE_TIMEOUT)
}

pub fn helper_missing_error(path: &Path) -> String {
    format!("media helper missing at {}", path.display())
}

struct HelperStream {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Option<Receiver<Result<HelperMessage, String>>>,
    reader: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
}

impl HelperStream {
    fn finish(&mut self, grace: Duration) {
        if let Some(stdin) = self.stdin.take() {
            drop(stdin);
        }
        let deadline = Instant::now() + grace;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = self.child.kill();
                        let _ = self.child.wait();
                        break;
                    }
                    thread::sleep(Duration::from_millis(3));
                }
                Err(_) => break,
            }
        }
        // Unblock a reader waiting to push into the bounded channel, then join.
        self.rx.take();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

impl Drop for HelperStream {
    fn drop(&mut self) {
        self.finish(CANCEL_GRACE);
    }
}

fn read_messages(
    stdout: std::process::ChildStdout,
    tx: SyncSender<Result<HelperMessage, String>>,
) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut header_bytes = [0u8; HEADER_LEN];
        if let Err(err) = reader.read_exact(&mut header_bytes) {
            if err.kind() == std::io::ErrorKind::UnexpectedEof {
                return;
            }
            let _ = tx.send(Err(format!("media helper read header: {err}")));
            return;
        }
        let header = match Header::parse(&header_bytes) {
            Ok(header) => header,
            Err(err) => {
                let _ = tx.send(Err(err));
                return;
            }
        };
        let len = header.payload_len as usize;
        if len > MAX_PAYLOAD as usize {
            let _ = tx.send(Err(format!("media helper payload {len} exceeds protocol limit")));
            return;
        }
        let mut payload = vec![0u8; len];
        if let Err(err) = reader.read_exact(&mut payload) {
            let _ = tx.send(Err(format!("media helper read payload: {err}")));
            return;
        }
        let message = match header.kind {
            KIND_FRAME | KIND_PCM | KIND_SFX_PCM => match header.frame_bytes() {
                Ok(_) => Ok(HelperMessage::Frame(header, payload)),
                Err(err) => Err(err),
            },
            KIND_DONE => {
                if !payload.is_empty() {
                    let _ = tx.send(Err("media helper done message carried payload".into()));
                    return;
                }
                let _ = tx.send(Ok(HelperMessage::Done));
                return;
            }
            KIND_ERROR => Err(String::from_utf8_lossy(&payload).into_owned()),
            KIND_PROBE_INFO => Ok(HelperMessage::ProbeInfo(
                String::from_utf8_lossy(&payload).into_owned(),
            )),
            other => Err(format!("media helper unknown message kind {other}")),
        };
        if tx.send(message).is_err() {
            return;
        }
    }
}

/// Run one helper process to completion/cancel with framed messages delivered
/// to `on_message` (bounded sync channel of 2 messages provides backpressure).
/// `on_message` returns `Ok(true)` to continue or `Ok(false)` to cancel.
pub fn run_helper_with(
    path: &Path,
    args: &[OsString],
    idle: Duration,
    on_message: impl FnMut(HelperMessage) -> Result<bool, String>,
) -> Result<HelperEnd, String> {
    run_helper_with_io(path, args, None, idle, on_message)
}

pub fn run_helper_with_io(
    path: &Path,
    args: &[OsString],
    input: Option<&[u8]>,
    idle: Duration,
    on_message: impl FnMut(HelperMessage) -> Result<bool, String>,
) -> Result<HelperEnd, String> {
    run_helper_with_io_cancel(path, args, input, idle, None, on_message)
}

/// Like [`run_helper_with_io`], with an external cooperative cancel flag
/// checked at ≤50 ms granularity so a streaming child can be stopped even
/// while it is blocked waiting for its next decoded packet.
pub fn run_helper_with_io_cancel(
    path: &Path,
    args: &[OsString],
    input: Option<&[u8]>,
    idle: Duration,
    cancel: Option<&Arc<AtomicBool>>,
    mut on_message: impl FnMut(HelperMessage) -> Result<bool, String>,
) -> Result<HelperEnd, String> {
    if !path.is_file() {
        return Err(helper_missing_error(path));
    }
    let mut child = Command::new(path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|err| format!("media helper failed to start at {}: {err}", path.display()))?;
    let mut stdin = child.stdin.take();
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("media helper stdout unavailable".into());
        }
    };
    let (tx, rx) = sync_channel::<Result<HelperMessage, String>>(2);
    let reader = match thread::Builder::new()
        .name("slot-media-reader".into())
        .spawn(move || read_messages(stdout, tx))
    {
        Ok(handle) => handle,
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("media helper reader thread failed: {err}"));
        }
    };
    let writer = match input {
        Some(bytes) => {
            let Some(mut pipe) = stdin.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("media helper stdin unavailable".into());
            };
            let data = bytes.to_vec();
            match thread::Builder::new()
                .name("slot-media-writer".into())
                .spawn(move || {
                    let _ = pipe.write_all(&data);
                    let _ = pipe.flush();
                }) {
                Ok(handle) => Some(handle),
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("media helper writer thread failed: {err}"));
                }
            }
        }
        None => None,
    };
    let mut stream = HelperStream {
        child,
        stdin,
        rx: Some(rx),
        reader: Some(reader),
        writer,
    };

    let mut end = Ok(HelperEnd::Done);
    let mut last_progress = Instant::now();
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            end = Ok(HelperEnd::Cancelled);
            break;
        }
        let Some(rx) = stream.rx.as_ref() else {
            break;
        };
        let wait = if cancel.is_some() {
            idle.min(Duration::from_millis(50))
        } else {
            idle
        };
        let message = match rx.recv_timeout(wait) {
            Ok(Ok(message)) => message,
            Ok(Err(err)) => {
                end = Err(err);
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if cancel.is_some() {
                    if last_progress.elapsed() >= idle {
                        end = Err(format!(
                            "media helper idle timeout after {} ms",
                            idle.as_millis()
                        ));
                        break;
                    }
                    continue;
                }
                end = Err(format!(
                    "media helper idle timeout after {} ms",
                    idle.as_millis()
                ));
                break;
            }
            Err(RecvTimeoutError::Disconnected) => {
                end = Err("media helper exited without a done/error message".into());
                break;
            }
        };
        last_progress = Instant::now();
        match message {
            HelperMessage::Done => {
                end = Ok(HelperEnd::Done);
                break;
            }
            HelperMessage::Frame(..) | HelperMessage::ProbeInfo(_) => {
                match on_message(message) {
                    Ok(true) => {}
                    Ok(false) => {
                        end = Ok(HelperEnd::Cancelled);
                        break;
                    }
                    Err(err) => {
                        end = Err(err);
                        break;
                    }
                }
            }
        }
    }
    let grace = if matches!(end, Ok(HelperEnd::Done)) {
        Duration::from_millis(100)
    } else {
        CANCEL_GRACE
    };
    stream.finish(grace);
    end
}

pub fn run_helper(
    args: &[OsString],
    idle: Duration,
    on_message: impl FnMut(HelperMessage) -> Result<bool, String>,
) -> Result<HelperEnd, String> {
    run_helper_with(&helper_path(), args, idle, on_message)
}

pub fn run_helper_input(
    args: &[OsString],
    input: &[u8],
    idle: Duration,
    on_message: impl FnMut(HelperMessage) -> Result<bool, String>,
) -> Result<HelperEnd, String> {
    run_helper_with_io(&helper_path(), args, Some(input), idle, on_message)
}

pub fn run_helper_cancellable(
    args: &[OsString],
    idle: Duration,
    cancel: &Arc<AtomicBool>,
    on_message: impl FnMut(HelperMessage) -> Result<bool, String>,
) -> Result<HelperEnd, String> {
    run_helper_with_io_cancel(
        &helper_path(),
        args,
        None,
        idle,
        Some(cancel),
        on_message,
    )
}

/// Resolve `SLOT_MEDIA_HELPER` and check the configured path exists; callers
/// use this for one clear missing-helper diagnostic.
pub fn helper_exists() -> Result<PathBuf, String> {
    let path = helper_path();
    if path.is_file() {
        Ok(path)
    } else {
        Err(helper_missing_error(&path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linkslot_media::proto::{self, VERSION};

    #[test]
    fn missing_helper_is_reported_with_path() {
        let missing = std::env::temp_dir().join("linkslot-media-does-not-exist-xyz");
        let err = run_helper_with(&missing, &[], Duration::from_millis(50), |_| Ok(true))
            .unwrap_err();
        assert!(err.contains("does-not-exist-xyz"), "error lost path: {err}");
        let err = helper_missing_error(&missing);
        assert!(err.contains("media helper missing"));
    }

    #[test]
    fn malformed_header_length_is_rejected_by_protocol() {
        let header = proto::Header::new(proto::KIND_FRAME, 0, 0, 0, 10, 10, 1);
        let mut bytes = header.encode();
        assert_eq!(bytes[4..6], VERSION.to_le_bytes());
        bytes[24..28].copy_from_slice(&(proto::MAX_PAYLOAD + 1).to_le_bytes());
        assert!(proto::Header::parse(&bytes).is_err());
    }
}
