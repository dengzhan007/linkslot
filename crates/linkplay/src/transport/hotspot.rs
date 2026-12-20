#[cfg(feature = "device")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(feature = "device")]
use std::sync::mpsc::{channel, Sender};
#[cfg(feature = "device")]
use std::sync::OnceLock;
#[cfg(feature = "device")]
use std::sync::{Mutex, MutexGuard};

#[cfg(any(feature = "device", test))]
use std::{path::Path, process::Command};

use super::tcp::Cancel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRole {
    Host,
    Join,
}

impl LinkRole {
    pub fn arg(self) -> &'static str {
        match self {
            LinkRole::Host => "host",
            LinkRole::Join => "join",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RadioFail {
    NoHost,
    Cancelled,
    Radio(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioJob {
    Warm,
    Cool,
    Down,
}

pub trait RadioJobs: Send {
    fn ask(&mut self, job: RadioJob);

    fn warmed(&self) -> bool;
}

pub struct RadioQueue;

pub fn radio_jobs() -> Box<dyn RadioJobs> {
    Box::new(RadioQueue)
}

#[cfg(feature = "device")]
impl RadioJobs for RadioQueue {
    fn ask(&mut self, job: RadioJob) {
        let _ = queue().send(job);
    }

    fn warmed(&self) -> bool {
        WARM.load(Ordering::SeqCst)
    }
}

#[cfg(feature = "device")]
static WARM: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "device")]
fn queue() -> &'static Sender<RadioJob> {
    static Q: OnceLock<Sender<RadioJob>> = OnceLock::new();
    Q.get_or_init(|| {
        let (tx, rx) = channel::<RadioJob>();
        std::thread::spawn(move || {
            for job in rx {
                crate::diag::debug(format!("radio queue: {job:?}"));
                match job {
                    RadioJob::Warm => WARM.store(run("warm"), Ordering::SeqCst),
                    RadioJob::Cool => {
                        WARM.store(false, Ordering::SeqCst);
                        run("cool");
                    }
                    RadioJob::Down => {
                        WARM.store(false, Ordering::SeqCst);
                        down();
                    }
                }
            }
        });
        tx
    })
}

static HOTSPOT_FREQ: AtomicU32 = AtomicU32::new(5745);

/// Every link/AP script run shares one radio: the queue thread runs warm,
/// cool and down while the LinkStarter thread runs host/join.  Without this
/// gate, an old `down` can still be tearing the AP down when the next `host`
/// starts, and the fresh supplicant/socket is removed under it (the FC
/// 2026-11-29 log shows exactly that).  One gate for every script keeps the
/// radio state transitions in order.
#[cfg(feature = "device")]
static RADIO_LOCK: Mutex<()> = Mutex::new(());

#[cfg(feature = "device")]
fn radio_guard() -> MutexGuard<'static, ()> {
    RADIO_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

/// Select the AP/scan frequency used by the hotspot script.  Wi-Fi mode does
/// not use it, but the value is kept for the next hotspot session.
pub fn set_hotspot_freq(freq: u32) {
    HOTSPOT_FREQ.store(freq, Ordering::Relaxed);
}

#[cfg(any(feature = "device", test))]
fn link_command(root: &Path, verb: &str) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg(root.join("System/linkSlot/shell/linkslot-link.sh"))
        .arg("link")
        .arg(verb)
        .env(
            "AGS_LINK_FREQ",
            HOTSPOT_FREQ.load(Ordering::Relaxed).to_string(),
        );
    if let Some(trace) = crate::diag::trace_file(root) {
        cmd.env("AGS_LINK_TRACE", trace);
    }
    cmd
}

#[cfg(feature = "device")]
fn link(verb: &str) -> Command {
    let root = std::env::var_os("SLOT_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/mnt/sdcard"));
    link_command(&root, verb)
}

#[cfg(feature = "device")]
fn run(sub: &str) -> bool {
    let _radio = radio_guard();
    let started = std::time::Instant::now();
    let mut command = link(sub);
    crate::diag::debug(format!("radio command {command:?}"));
    crate::diag::debug(format!("radio script link {sub}: start"));
    let result = command.status().is_ok_and(|status| status.success());
    crate::diag::debug(format!(
        "radio script link {sub}: success={result} elapsed_ms={}",
        started.elapsed().as_millis()
    ));
    result
}

#[cfg(feature = "device")]
pub fn up(role: LinkRole, cancel: &Cancel) -> Result<(), RadioFail> {
    let _radio = radio_guard();
    let started = std::time::Instant::now();
    if cancel.is_cancelled() {
        return Err(RadioFail::Cancelled);
    }
    let mut command = link(role.arg());
    crate::diag::debug(format!("radio command {command:?}"));
    crate::diag::debug(format!("radio up role={:?}: start", role));
    let mut child = command.spawn().map_err(|e| {
        let message = format!("link {} would not start: {e}", role.arg());
        crate::diag::warn(format!("radio up role={role:?}: {message}"));
        RadioFail::Radio(message)
    })?;
    let pid = child.id();
    crate::diag::debug(format!("radio up role={:?}: spawned pid={pid}", role));
    loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            crate::diag::debug(format!(
                "radio up role={:?}: cancelled after {} ms",
                role,
                started.elapsed().as_millis()
            ));
            return Err(RadioFail::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                crate::diag::debug(format!(
                    "radio up role={:?}: ready after {} ms",
                    role,
                    started.elapsed().as_millis()
                ));
                return Ok(());
            }
            Ok(Some(status)) if status.code() == Some(3) => {
                crate::diag::debug(format!(
                    "radio up role={:?}: no host after {} ms (exit 3)",
                    role,
                    started.elapsed().as_millis()
                ));
                return Err(RadioFail::NoHost);
            }
            Ok(Some(status)) => {
                let message = format!("link {} failed: {status}", role.arg());
                crate::diag::warn(format!(
                    "radio up role={:?}: {message} after {} ms",
                    role,
                    started.elapsed().as_millis()
                ));
                return Err(RadioFail::Radio(message));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(e) => {
                let message = format!("link {}: {e}", role.arg());
                crate::diag::warn(format!("radio up role={role:?}: {message}"));
                return Err(RadioFail::Radio(message));
            }
        }
    }
}

#[cfg(feature = "device")]
pub fn down() {
    let _radio = radio_guard();
    crate::diag::debug("radio down: start");
    let mut command = link("down");
    crate::diag::debug(format!("radio command {command:?}"));
    let result = command.status();
    crate::diag::debug(format!("radio down: finished {result:?}"));
}

#[cfg(not(feature = "device"))]
pub fn up(_role: LinkRole, _cancel: &Cancel) -> Result<(), RadioFail> {
    Ok(())
}

#[cfg(not(feature = "device"))]
pub fn down() {}

#[cfg(not(feature = "device"))]
impl RadioJobs for RadioQueue {
    fn ask(&mut self, _job: RadioJob) {}

    fn warmed(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_role_asks_for_its_own_subcommand() {
        assert_eq!(LinkRole::Host.arg(), "host");
        assert_eq!(LinkRole::Join.arg(), "join");
    }

    #[test]
    fn asking_for_a_job_is_never_an_error() {
        let mut jobs = radio_jobs();
        jobs.ask(RadioJob::Warm);
        jobs.ask(RadioJob::Cool);
        jobs.ask(RadioJob::Down);
    }

    fn argv(cmd: &Command) -> Vec<String> {
        std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_link_runs_the_cards_script_through_sh() {
        let d = tempfile::tempdir().unwrap();
        let script = d.path().join("System/linkSlot/shell/linkslot-link.sh");
        assert_eq!(
            argv(&link_command(d.path(), "host")),
            ["/bin/sh", script.to_str().unwrap(), "link", "host"]
        );
    }

    #[cfg(not(feature = "device"))]
    #[test]
    fn a_host_build_has_no_driver_left_to_load() {
        assert!(radio_jobs().warmed());
    }
}
