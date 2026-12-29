//! PaperPlane host-mode session lifecycle on DRM/KMS.
//!
//! On PaperPlane there is no vendor `disp0`/`fb0` switch to perform: the DRM
//! surface on the HDMI connector is opened and closed by the caller
//! (`host_dock`).  This module owns the `/run/linkdock` lock, `state.json` and
//! the `active` marker so stale sessions never block a fresh handoff, and
//! `restore` clears those files when the host loop exits.

use crate::cli::{Reporter, EXIT_BUSY, EXIT_PRECONDITION};
use crate::hw::Device;
use crate::profile;
use crate::state::{self, Paths, Phase, Size, State};

pub const DEBOUNCE_MS: u64 = 250;

/// Time-based debounce: an assertion must stay continuously true for
/// `window_ms` before it is confirmed.  A single false sample resets it.
#[derive(Debug, Clone)]
pub struct Debounce {
    window_ms: u64,
    asserted_since_ms: Option<u64>,
}

impl Debounce {
    pub fn new(window_ms: u64) -> Self {
        Debounce {
            window_ms,
            asserted_since_ms: None,
        }
    }

    pub fn reset(&mut self) {
        self.asserted_since_ms = None;
    }

    /// Feed one sample; returns true once the assertion has been confirmed.
    pub fn sample(&mut self, asserted: bool, now_ms: u64) -> bool {
        if !asserted {
            self.asserted_since_ms = None;
            return false;
        }
        let since = *self.asserted_since_ms.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= self.window_ms
    }
}

/// Active PaperPlane DRM host session.  Dropping it does not close the DRM
/// surface (owned by the caller); call [`ActiveHostSession::restore`] after
/// dropping the EGL surface to release the lock and session files.
pub struct ActiveHostSession {
    lock: Option<state::LockFile>,
    state: State,
    pub target: &'static str,
    pub panel: (u32, u32),
    pub host_output: (u32, u32),
}

impl ActiveHostSession {
    pub fn restore(&mut self, paths: &Paths, reporter: &mut dyn Reporter) -> Result<(), String> {
        if self.lock.is_none() {
            return Ok(());
        }
        reporter.log("host: restoring handheld display (DRM)");
        self.state.phase = Phase::Done;
        let removed = state::remove_state(&paths.state)
            .map_err(|err| format!("cannot remove state file: {err}"));
        state::remove_active(&paths.active);
        state::remove_leave_marker(&paths.leave_request);
        self.lock.take();
        match &removed {
            Ok(()) => reporter.log(&format!(
                "host: restored handheld mode (panel {}x{})",
                self.panel.0, self.panel.1
            )),
            Err(message) => reporter.log(&format!("host: restore failed: {message}")),
        }
        removed
    }
}

/// Begin HDMI host mode on PaperPlane DRM/KMS after checking the session lock,
/// target profile, HDMI cable and external power preconditions.
pub fn begin_host_drm(
    dev: &mut dyn Device,
    paths: &Paths,
    reporter: &mut dyn Reporter,
    target: &str,
) -> Result<ActiveHostSession, i32> {
    reporter.log("host: starting DRM host mode (PaperPlane)");
    if let Err(err) = paths.ensure_run_dir() {
        reporter.log(&format!(
            "host: error: cannot create run directory {}: {err}",
            paths.run_dir.display()
        ));
        return Err(EXIT_BUSY);
    }
    let lock = match state::LockFile::acquire(&paths.lock) {
        Ok(lock) => lock,
        Err(state::LockError::Busy) => {
            reporter.log("host: another host-mode session is active");
            return Err(EXIT_BUSY);
        }
        Err(state::LockError::Io(err)) => {
            reporter.log(&format!("host: cannot acquire session lock: {err}"));
            return Err(EXIT_BUSY);
        }
    };
    crate::ui::remove_action(&paths.action);
    // A crashed DRM host session leaves no vendor display state behind:
    // drop stale files before starting fresh.
    let _ = state::remove_state(&paths.state);
    state::remove_active(&paths.active);
    state::remove_leave_marker(&paths.leave_request);

    let Some(profile) = profile::lookup(target) else {
        reporter.log(&format!("host: target profile {target:?} not found"));
        drop(lock);
        return Err(EXIT_PRECONDITION);
    };
    match crate::hw::drm::hdmi_connected_entry() {
        Some(true) => {}
        last @ (Some(false) | None) => {
            let detail = match last {
                Some(false) => "status=disconnected after entry debounce",
                _ => "status=unknown after entry debounce",
            };
            reporter.log(&format!("host: no HDMI output connected (DRM, {detail})"));
            drop(lock);
            return Err(EXIT_PRECONDITION);
        }
    }
    if !dev.external_power() {
        reporter.log("host: external power is required for host mode");
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    if let Some(mode) = crate::hw::drm::hdmi_host_mode() {
        reporter.log(&format!("host: HDMI mode {}x{}", mode.0, mode.1));
    }
    // PaperPlane boots only the analog codec; load the sunxi_v2 HDMI audio
    // modules so host-mode sound can leave through the TV instead of the
    // handheld speaker.
    let mut audio_log = |line: &str| reporter.log(line);
    crate::hw::hdmi_audio::ensure_hdmi_audio(&mut audio_log);
    let state = State {
        schema: crate::PROTOCOL_SCHEMA,
        phase: Phase::Host,
        target: profile.target.to_string(),
        owner_pid: dev.pid(),
        started_at: dev.now_ms() / 1000,
        panel: Size::new(profile.panel.0, profile.panel.1),
        host_fb: Size::new(profile.host_fb.0, profile.host_fb.1),
        host_output: Size::new(profile.host_output.0, profile.host_output.1),
        backlight: None,
        last_error: None,
    };
    if let Err(err) = state::save_state_atomic(&paths.state, &state) {
        reporter.log(&format!("host: cannot write initial state: {err}"));
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    if let Err(err) = state::touch_active(&paths.active) {
        reporter.log(&format!("host: cannot write active marker: {err}"));
        let _ = state::remove_state(&paths.state);
        drop(lock);
        return Err(EXIT_PRECONDITION);
    }
    reporter.log(&format!(
        "host: ready ({}, DRM fb {}x{} -> output {}x{})",
        profile.target,
        profile.host_fb.0,
        profile.host_fb.1,
        profile.host_output.0,
        profile.host_output.1
    ));
    Ok(ActiveHostSession {
        lock: Some(lock),
        state,
        target: profile.target,
        panel: profile.panel,
        host_output: profile.host_output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_needs_the_full_time_window() {
        let mut debounce = Debounce::new(DEBOUNCE_MS);
        assert!(!debounce.sample(true, 1_000));
        assert!(debounce.sample(true, 1_000 + DEBOUNCE_MS));
        assert!(debounce.sample(true, 1_500));
        assert!(!debounce.sample(false, 1_600));
        assert!(!debounce.sample(true, 1_700));
        assert!(!debounce.sample(true, 1_700 + DEBOUNCE_MS - 1));
        assert!(debounce.sample(true, 1_700 + DEBOUNCE_MS));
    }

    #[test]
    fn zero_debounce_window_confirms_immediately() {
        let mut debounce = Debounce::new(0);
        assert!(debounce.sample(true, 5));
        assert!(!debounce.sample(false, 6));
    }
}
