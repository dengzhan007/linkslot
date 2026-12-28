//! Runtime state under `/run/linkdock/` (tmpfs): state.json, lock and the
//! `/run/linkdock.active` marker.
//!
//! State is always written atomically (temp file -> fsync -> rename -> dir
//! fsync).  Nothing here persists across a reboot by design.

use crate::hw::CpuPerfSnapshot;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Production run directory (tmpfs).
pub const DEFAULT_RUN_DIR: &str = "/run/linkdock";
/// Production active marker checked by linkSlot's `lid.sh`.
pub const DEFAULT_ACTIVE_FILE: &str = "/run/linkdock.active";
/// Environment override for the run directory (tests / development).
pub const RUN_DIR_ENV: &str = "LINKDOCK_RUN_DIR";

/// All runtime paths, derived from the run directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub run_dir: PathBuf,
    pub state: PathBuf,
    pub lock: PathBuf,
    pub active: PathBuf,
    pub leave_request: PathBuf,
    /// Handoff request written by the GBA menu (`launch` / `options`).
    pub action: PathBuf,
}

impl Paths {
    pub fn new(run_dir: impl Into<PathBuf>) -> Self {
        let run_dir = run_dir.into();
        // `/run/linkdock` keeps its marker beside it as `/run/linkdock.active`.
        // A test/override run dir gets its marker beside it too so several
        // temp dirs never share one marker.
        let active = if run_dir == Path::new(DEFAULT_RUN_DIR) {
            PathBuf::from(DEFAULT_ACTIVE_FILE)
        } else {
            match run_dir.parent() {
                Some(parent) => parent.join("linkdock.active"),
                None => run_dir.join("linkdock.active"),
            }
        };
        Paths {
            state: run_dir.join("state.json"),
            lock: run_dir.join("lock"),
            leave_request: run_dir.join("leave.request"),
            action: run_dir.join("action.json"),
            active,
            run_dir,
        }
    }

    pub fn from_env() -> Self {
        match std::env::var_os(RUN_DIR_ENV) {
            Some(dir) if !dir.is_empty() => Paths::new(PathBuf::from(dir)),
            _ => Paths::new(DEFAULT_RUN_DIR),
        }
    }

    pub fn ensure_run_dir(&self) -> io::Result<()> {
        fs::create_dir_all(&self.run_dir)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    SwitchingOutput,
    ResizingFb,
    CommittingLayer,
    Unblanking,
    Drawing,
    BlankingLcd,
    Host,
    LeavingBlank,
    LeavingOutput,
    LeavingFb,
    LeavingLayer,
    RestoringBacklight,
    Done,
    RestoreFailed,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Preparing => "preparing",
            Phase::SwitchingOutput => "switching_output",
            Phase::ResizingFb => "resizing_fb",
            Phase::CommittingLayer => "committing_layer",
            Phase::Unblanking => "unblanking",
            Phase::Drawing => "drawing",
            Phase::BlankingLcd => "blanking_lcd",
            Phase::Host => "host",
            Phase::LeavingBlank => "leaving_blank",
            Phase::LeavingOutput => "leaving_output",
            Phase::LeavingFb => "leaving_fb",
            Phase::LeavingLayer => "leaving_layer",
            Phase::RestoringBacklight => "restoring_backlight",
            Phase::Done => "done",
            Phase::RestoreFailed => "restore_failed",
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub w: u32,
    pub h: u32,
}

impl Size {
    pub fn new(w: u32, h: u32) -> Self {
        Size { w, h }
    }
}

/// Saved backlight control + original raw value.  `kind` is `"class"` (with
/// the brightness file path) or `"dispdbg"` (no readable path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacklightSnapshot {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub schema: u32,
    pub phase: Phase,
    pub target: String,
    pub owner_pid: u32,
    pub started_at: u64,
    pub panel: Size,
    pub host_fb: Size,
    pub host_output: Size,
    pub backlight: Option<BacklightSnapshot>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    Io(String),
    Corrupt(String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::Io(msg) => write!(f, "state read error: {msg}"),
            StateError::Corrupt(msg) => write!(f, "state file is corrupt: {msg}"),
        }
    }
}

impl std::error::Error for StateError {}

/// Load `state.json`.  Missing file -> `Ok(None)`; unreadable or malformed
/// JSON, missing fields or an unknown schema -> `Err(StateError::Corrupt)`.
pub fn load_state(path: &Path) -> Result<Option<State>, StateError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(StateError::Io(err.to_string())),
    };
    let state: State =
        serde_json::from_str(&text).map_err(|err| StateError::Corrupt(err.to_string()))?;
    if state.schema != crate::PROTOCOL_SCHEMA {
        return Err(StateError::Corrupt(format!(
            "unsupported schema {}",
            state.schema
        )));
    }
    Ok(Some(state))
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(handle) = File::open(dir) {
            let _ = handle.sync_all();
        }
    }
    let _ = dir;
}

/// Atomic write: same-directory temp file -> fsync -> rename -> dir fsync.
pub fn save_state_atomic(path: &Path, state: &State) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "state.json".into());
    let tmp = parent.join(format!("{name}.tmp"));
    let mut body = serde_json::to_vec_pretty(state).map_err(io::Error::other)?;
    body.push(b'\n');
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&body)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    sync_dir(parent);
    Ok(())
}

pub fn remove_state(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => {
            if let Some(parent) = path.parent() {
                sync_dir(parent);
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

pub fn state_exists(path: &Path) -> bool {
    path.exists()
}

/// Sidecar snapshot of the CPU policy saved before linkdock boosts to max.
/// Kept beside state.json so a later `linkdock leave` can restore it even
/// after the original process was killed.
pub fn cpu_snapshot_path(paths: &Paths) -> PathBuf {
    paths.run_dir.join("cpu.json")
}

pub fn save_cpu_snapshot(path: &Path, snapshot: &CpuPerfSnapshot) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join("cpu.json.tmp");
    let mut body = serde_json::to_vec_pretty(snapshot).map_err(io::Error::other)?;
    body.push(b'\n');
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&body)?;
        file.sync_all()?;
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    sync_dir(parent);
    Ok(())
}

pub fn load_cpu_snapshot(path: &Path) -> Option<CpuPerfSnapshot> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn remove_cpu_snapshot(path: &Path) {
    let _ = fs::remove_file(path);
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
}

/// `/run/linkdock.active`: present only while a host session owns the display.
pub fn touch_active(path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(format!("{}\n", std::process::id()).as_bytes())?;
    file.sync_all()?;
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
    Ok(())
}

pub fn remove_active(path: &Path) {
    if fs::remove_file(path).is_ok() {
        if let Some(parent) = path.parent() {
            sync_dir(parent);
        }
    }
}

pub fn active_exists(path: &Path) -> bool {
    path.exists()
}

/// Marker written by `linkdock leave` just before it sends SIGTERM, so the
/// owner can report `external_leave` instead of plain `signal`.
pub fn write_leave_marker(path: &Path) -> io::Result<()> {
    fs::write(path, format!("{}\n", std::process::id()))
}

pub fn remove_leave_marker(path: &Path) {
    let _ = fs::remove_file(path);
}

pub fn leave_marker_exists(path: &Path) -> bool {
    path.exists()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    Busy,
    Io(String),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::Busy => write!(f, "another linkdock session holds the lock"),
            LockError::Io(msg) => write!(f, "lock error: {msg}"),
        }
    }
}

/// Exclusive non-blocking session lock.  On Unix this is `flock(LOCK_EX |
/// LOCK_NB)` on the lock file; the file itself may stay behind once released.
/// On non-Unix hosts (unit tests only) an exclusively-created sentinel file
/// stands in and is removed on drop.
pub struct LockFile {
    _file: File,
    #[cfg(not(unix))]
    path: PathBuf,
}

impl LockFile {
    #[cfg(unix)]
    pub fn acquire(path: &Path) -> Result<LockFile, LockError> {
        use std::os::fd::AsRawFd;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|err| LockError::Io(err.to_string()))?;
        // SAFETY: valid fd; LOCK_EX | LOCK_NB never blocks.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock
                || err.raw_os_error() == Some(libc::EWOULDBLOCK)
            {
                return Err(LockError::Busy);
            }
            return Err(LockError::Io(err.to_string()));
        }
        Ok(LockFile { _file: file })
    }

    #[cfg(not(unix))]
    pub fn acquire(path: &Path) -> Result<LockFile, LockError> {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => Ok(LockFile {
                _file: file,
                path: path.to_path_buf(),
            }),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(LockError::Busy),
            Err(err) => Err(LockError::Io(err.to_string())),
        }
    }
}

#[cfg(not(unix))]
impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Read-only check whether another process holds the lock.  Never creates or
/// modifies the lock file.
pub fn probe_lock_busy(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let file = match OpenOptions::new().read(true).write(true).open(path) {
            Ok(file) => file,
            Err(_) => return false,
        };
        // SAFETY: valid fd; non-blocking probe, unlocked again on success.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            // SAFETY: we just acquired it on this fd.
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
            false
        } else {
            let err = io::Error::last_os_error();
            err.kind() == io::ErrorKind::WouldBlock || err.raw_os_error() == Some(libc::EWOULDBLOCK)
        }
    }
    #[cfg(not(unix))]
    {
        path.exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("linkdock-state-{}-{}-{n}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_state() -> State {
        State {
            schema: crate::PROTOCOL_SCHEMA,
            phase: Phase::Host,
            target: "rgsp".into(),
            owner_pid: 1234,
            started_at: 1_790_000_000,
            panel: Size::new(720, 480),
            host_fb: Size::new(1280, 720),
            host_output: Size::new(1920, 1080),
            backlight: Some(BacklightSnapshot {
                kind: "class".into(),
                path: Some("/sys/class/backlight/backlight-lcd0/brightness".into()),
                raw: "180".into(),
            }),
            last_error: None,
        }
    }

    #[test]
    fn paths_keep_the_production_layout() {
        let p = Paths::new("/run/linkdock");
        assert_eq!(p.state, PathBuf::from("/run/linkdock/state.json"));
        assert_eq!(p.lock, PathBuf::from("/run/linkdock/lock"));
        assert_eq!(p.active, PathBuf::from("/run/linkdock.active"));
        assert_eq!(
            p.leave_request,
            PathBuf::from("/run/linkdock/leave.request")
        );
    }

    #[test]
    fn paths_for_an_override_dir_keep_marker_beside_it() {
        let dir = temp_dir("paths");
        let p = Paths::new(dir.join("run"));
        assert_eq!(p.active, dir.join("linkdock.active"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn state_round_trips_through_atomic_save() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("state.json");
        let state = sample_state();
        save_state_atomic(&path, &state).unwrap();
        assert_eq!(load_state(&path).unwrap(), Some(state));
        assert!(!dir.join("state.json.tmp").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn state_json_uses_the_documented_names_and_ignores_unknown_fields() {
        let dir = temp_dir("names");
        let path = dir.join("state.json");
        save_state_atomic(&path, &sample_state()).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"phase\": \"host\""), "{raw}");
        assert!(raw.contains("\"owner_pid\": 1234"));
        assert!(raw.contains("\"panel\""));
        assert!(raw.contains("\"backlight\""));
        assert!(raw.contains("\"raw\": \"180\""));
        assert!(raw.contains("\"last_error\": null"));
        // Unknown fields are ignored.
        let extended = raw.replacen("{", "{\n  \"future_field\": 42,", 1);
        fs::write(&path, extended).unwrap();
        assert_eq!(load_state(&path).unwrap(), Some(sample_state()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_state_file_is_clean_not_an_error() {
        let dir = temp_dir("missing");
        assert_eq!(load_state(&dir.join("state.json")).unwrap(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_or_wrong_schema_state_is_reported_as_corrupt() {
        let dir = temp_dir("corrupt");
        let path = dir.join("state.json");
        fs::write(&path, "{ not json").unwrap();
        assert!(matches!(load_state(&path), Err(StateError::Corrupt(_))));

        fs::write(&path, "{\"schema\": 1, \"phase\": \"host\"}").unwrap();
        assert!(matches!(load_state(&path), Err(StateError::Corrupt(_))));

        let mut wrong = sample_state();
        wrong.schema = 2;
        fs::write(&path, serde_json::to_string(&wrong).unwrap()).unwrap();
        match load_state(&path) {
            Err(StateError::Corrupt(msg)) => assert!(msg.contains("schema"), "{msg}"),
            other => panic!("expected corrupt, got {other:?}"),
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_phase_serializes_in_snake_case() {
        let cases = [
            (Phase::Preparing, "preparing"),
            (Phase::SwitchingOutput, "switching_output"),
            (Phase::ResizingFb, "resizing_fb"),
            (Phase::CommittingLayer, "committing_layer"),
            (Phase::Unblanking, "unblanking"),
            (Phase::Drawing, "drawing"),
            (Phase::BlankingLcd, "blanking_lcd"),
            (Phase::Host, "host"),
            (Phase::LeavingBlank, "leaving_blank"),
            (Phase::LeavingOutput, "leaving_output"),
            (Phase::LeavingFb, "leaving_fb"),
            (Phase::LeavingLayer, "leaving_layer"),
            (Phase::RestoringBacklight, "restoring_backlight"),
            (Phase::Done, "done"),
            (Phase::RestoreFailed, "restore_failed"),
        ];
        for (phase, name) in cases {
            assert_eq!(phase.as_str(), name);
            let json = serde_json::to_string(&phase).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            let back: Phase = serde_json::from_str(&json).unwrap();
            assert_eq!(back, phase);
        }
    }

    #[test]
    fn remove_state_is_idempotent() {
        let dir = temp_dir("remove");
        let path = dir.join("state.json");
        save_state_atomic(&path, &sample_state()).unwrap();
        remove_state(&path).unwrap();
        assert!(!path.exists());
        remove_state(&path).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_lock_is_exclusive_and_reusable_after_drop() {
        let dir = temp_dir("lock");
        let path = dir.join("lock");
        let first = LockFile::acquire(&path).unwrap();
        assert!(matches!(LockFile::acquire(&path), Err(LockError::Busy)));
        assert!(probe_lock_busy(&path));
        drop(first);
        assert!(!probe_lock_busy(&path));
        let second = LockFile::acquire(&path).unwrap();
        drop(second);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn probe_does_not_create_the_lock_file() {
        let dir = temp_dir("probe-lock");
        let path = dir.join("lock");
        assert!(!probe_lock_busy(&path));
        assert!(!path.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn active_and_leave_markers() {
        let dir = temp_dir("markers");
        let active = dir.join("linkdock.active");
        assert!(!active_exists(&active));
        touch_active(&active).unwrap();
        assert!(active_exists(&active));
        remove_active(&active);
        assert!(!active_exists(&active));
        remove_active(&active); // idempotent

        let leave = dir.join("leave.request");
        assert!(!leave_marker_exists(&leave));
        write_leave_marker(&leave).unwrap();
        assert!(leave_marker_exists(&leave));
        remove_leave_marker(&leave);
        assert!(!leave_marker_exists(&leave));
        fs::remove_dir_all(dir).unwrap();
    }
}
