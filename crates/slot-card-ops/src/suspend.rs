//! Suspend-to-RAM with PaperPlane's Wi-Fi/Bluetooth hooks (design §4.4).
//!
//! PaperPlane's contract for a frontend that suspends: call `ppwifi suspend`
//! before writing `mem` to `/sys/power/state` and `ppwifi resume` after the
//! wake (and the same pair for `ppbt` when Bluetooth is used); with that in
//! place `frontend.json` can declare `"wifi_sleep_hook": true`.  This module
//! implements the sequence; the caller flushes saves first and re-acquires the
//! display after `enter` returns.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const POWER_STATE: &str = "/sys/power/state";
pub const REQUEST_REL: &str = "suspend.request";
pub const PPWIFI: &str = "/lib/paperplane/ppwifi";
pub const PPBT: &str = "/lib/paperplane/ppbt";

pub struct SuspendEnv {
    pub paperplane: bool,
    pub power_state: PathBuf,
    pub ppwifi: PathBuf,
    pub ppbt: PathBuf,
}

impl SuspendEnv {
    pub fn current() -> Self {
        SuspendEnv {
            paperplane: slot_device::paperplane::is_paperplane(),
            power_state: PathBuf::from(POWER_STATE),
            ppwifi: std::env::var_os("SLOT_PPWIFI")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(PPWIFI)),
            ppbt: std::env::var_os("SLOT_PPBT")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(PPBT)),
        }
    }
}

/// `/sys/power/state` lists the suspend states the kernel supports.
pub fn state_supports_mem(text: &str) -> bool {
    text.split_whitespace().any(|word| word == "mem")
}

pub fn supported(env: &SuspendEnv) -> bool {
    std::fs::read_to_string(&env.power_state).is_ok_and(|text| state_supports_mem(&text))
}

/// Run one hook (`ppwifi suspend` / `ppbt resume` ...).  A missing program is
/// not an error (BaseOS has no ppwifi/ppbt); a program that runs and fails is.
fn run_hook(program: &Path, arg: &str) -> Result<(), String> {
    if !program.is_file() {
        return Ok(());
    }
    let status = Command::new(program)
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("{} {arg}: {e}", program.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} {arg} failed ({status})", program.display()))
    }
}

/// Suspend through the injectable hooks (unit-testable on the host).
fn enter_with(
    env: &SuspendEnv,
    state_text: &str,
    hook: &mut dyn FnMut(&Path, &str) -> Result<(), String>,
    write_state: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<(), String> {
    if !state_supports_mem(state_text) {
        return Err("内核不支持 suspend-to-RAM（/sys/power/state 没有 mem）".into());
    }
    if env.paperplane {
        // PaperPlane contract: Wi-Fi (and Bluetooth) fully off before `mem`.
        hook(&env.ppwifi, "suspend")?;
        if let Err(e) = hook(&env.ppbt, "suspend") {
            let _ = hook(&env.ppwifi, "resume");
            return Err(e);
        }
    }
    let result = write_state(&env.power_state);
    // After the wake (or a failed write) always undo the suspend hooks.
    if env.paperplane {
        let _ = hook(&env.ppbt, "resume");
        let _ = hook(&env.ppwifi, "resume");
    }
    result.map_err(|e| format!("写入 {} 失败：{e}", env.power_state.display()))
}

/// Suspend now: pre-hooks, write `mem` (blocks until wake), resume hooks.
pub fn enter(env: &SuspendEnv) -> Result<(), String> {
    let text = std::fs::read_to_string(&env.power_state).unwrap_or_default();
    enter_with(
        env,
        &text,
        &mut run_hook,
        &mut |path| std::fs::write(path, "mem\n").map_err(|e| e.to_string()),
    )
}

/// Runtime directory where the Web/CLI drops `suspend.request` for the main
/// loop (`AGS_RUN`, e.g. `/run/linkslot`, or `/run`).
pub fn run_dir() -> PathBuf {
    std::env::var_os("AGS_RUN")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("/run"))
}

/// Ask the running frontend to suspend at the next main-loop tick.
pub fn request(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(REQUEST_REL), b"1\n")
}

/// Consume a pending request; true when the main loop should suspend now.
pub fn take_request(dir: &Path) -> bool {
    let path = dir.join(REQUEST_REL);
    if path.is_file() {
        let _ = std::fs::remove_file(&path);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(paperplane: bool) -> SuspendEnv {
        SuspendEnv {
            paperplane,
            power_state: PathBuf::from("/sys/power/state"),
            ppwifi: PathBuf::from("/lib/paperplane/ppwifi"),
            ppbt: PathBuf::from("/lib/paperplane/ppbt"),
        }
    }

    #[test]
    fn power_state_must_list_mem() {
        assert!(state_supports_mem("freeze mem disk\n"));
        assert!(!state_supports_mem("freeze disk\n"));
        assert!(!state_supports_mem(""));
    }

    #[test]
    fn paperplane_runs_wifi_and_bt_hooks_around_the_mem_write() {
        let mut calls: Vec<String> = Vec::new();
        let mut writes = 0;
        let res = enter_with(
            &env(true),
            "freeze mem disk\n",
            &mut |p, a| {
                calls.push(format!("{} {a}", p.file_name().unwrap().to_string_lossy()));
                Ok(())
            },
            &mut |_| {
                writes += 1;
                Ok(())
            },
        );
        assert!(res.is_ok());
        assert_eq!(writes, 1);
        assert_eq!(
            calls,
            vec![
                "ppwifi suspend",
                "ppbt suspend",
                "ppbt resume",
                "ppwifi resume"
            ]
        );
    }

    #[test]
    fn baseos_suspend_skips_the_hooks() {
        let mut calls = 0;
        let mut writes = 0;
        let res = enter_with(
            &env(false),
            "mem\n",
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
            &mut |_| {
                writes += 1;
                Ok(())
            },
        );
        assert!(res.is_ok());
        assert_eq!(calls, 0);
        assert_eq!(writes, 1);
    }

    #[test]
    fn a_failed_wifi_suspend_aborts_before_mem_and_failed_bt_rolls_back_wifi() {
        let mut wrote = false;
        let err = enter_with(
            &env(true),
            "mem\n",
            &mut |p, a| {
                if p.ends_with("ppwifi") && a == "suspend" {
                    Err("wifi stuck".into())
                } else {
                    Ok(())
                }
            },
            &mut |_| {
                wrote = true;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.contains("wifi stuck"));
        assert!(!wrote, "must not write mem after a failed pre-hook");

        let mut calls = Vec::new();
        let err = enter_with(
            &env(true),
            "mem\n",
            &mut |p, a| {
                calls.push(format!("{} {a}", p.file_name().unwrap().to_string_lossy()));
                if p.ends_with("ppbt") && a == "suspend" {
                    Err("bt busy".into())
                } else {
                    Ok(())
                }
            },
            &mut |_| panic!("must not write mem when ppbt suspend fails"),
        )
        .unwrap_err();
        assert!(err.contains("bt busy"));
        assert_eq!(
            calls,
            vec!["ppwifi suspend", "ppbt suspend", "ppwifi resume"],
            "wifi resume must undo the first hook"
        );

        let err = enter_with(
            &env(false),
            "freeze disk\n",
            &mut |_, _| Ok(()),
            &mut |_| panic!("must not write when mem is unsupported"),
        )
        .unwrap_err();
        assert!(err.contains("mem"));
    }

    #[test]
    fn resume_hooks_run_even_when_the_mem_write_fails() {
        let mut calls = Vec::new();
        let err = enter_with(
            &env(true),
            "mem\n",
            &mut |p, a| {
                calls.push(format!("{} {a}", p.file_name().unwrap().to_string_lossy()));
                Ok(())
            },
            &mut |_| Err("EBUSY".into()),
        )
        .unwrap_err();
        assert!(err.contains("EBUSY"));
        assert_eq!(
            calls,
            vec![
                "ppwifi suspend",
                "ppbt suspend",
                "ppbt resume",
                "ppwifi resume"
            ]
        );
    }

    #[test]
    fn request_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!take_request(dir.path()));
        request(dir.path()).unwrap();
        assert!(take_request(dir.path()));
        assert!(!take_request(dir.path()));
    }
}
