//! The link-session core-reload wait.
//!
//! When a link needs a different core/serial the frontend drops the core,
//! spawns it again and marks the wait with [`Session::begin_reload`]. Each
//! session pass reports the core's current state as a [`ReloadProbe`] and gets
//! back what the wait wants done: keep waiting (`Loading`), finish (`Done`,
//! call the app's reload-done hook) or fail (`Failed`: drop the core, tell the
//! app, and retry if the app queued another reload).

use crate::session::state::Session;

/// The core's current state as seen by the frontend.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ReloadProbe {
    /// The new core is still loading.
    Loading,
    /// The new core is ready.
    Ready,
    /// Loading failed, or there is no core at all.
    Failed,
}

/// What the reload wait wants done this pass.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ReloadStep {
    /// No reload is pending.
    Idle,
    /// A reload is pending and the core is still loading.
    Loading,
    /// The pending reload finished (wait cleared).
    Done,
    /// The pending reload failed or the core is missing (wait cleared).
    Failed,
}

impl Session {
    /// Start waiting for a core reload requested for a link.
    pub fn begin_reload(&mut self) {
        self.reloading = true;
    }

    /// Advance the reload wait with the core's current state. `Done` and
    /// `Failed` clear the wait; `Loading` keeps it; `Idle` when no reload is
    /// pending regardless of the probe.
    pub fn poll_reload(&mut self, core: ReloadProbe) -> ReloadStep {
        if !self.reloading {
            return ReloadStep::Idle;
        }
        match core {
            ReloadProbe::Loading => ReloadStep::Loading,
            ReloadProbe::Ready => {
                self.reloading = false;
                ReloadStep::Done
            }
            ReloadProbe::Failed => {
                self.reloading = false;
                ReloadStep::Failed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn no_reload_wait_ignores_the_core_probe_and_starting_one_marks_the_wait() {
        let now = Instant::now();
        let mut session = Session::new(now);
        for probe in [
            ReloadProbe::Loading,
            ReloadProbe::Ready,
            ReloadProbe::Failed,
        ] {
            assert_eq!(session.poll_reload(probe), ReloadStep::Idle);
            assert!(!session.reloading);
        }
        session.begin_reload();
        assert!(session.reloading);
    }

    #[test]
    fn a_loading_core_keeps_waiting_and_ready_finishes_and_clears_the_wait() {
        let now = Instant::now();
        let mut session = Session::new(now);
        session.begin_reload();
        assert_eq!(
            session.poll_reload(ReloadProbe::Loading),
            ReloadStep::Loading
        );
        assert_eq!(
            session.poll_reload(ReloadProbe::Loading),
            ReloadStep::Loading
        );
        assert!(session.reloading, "still waiting for the new core");
        assert_eq!(session.poll_reload(ReloadProbe::Ready), ReloadStep::Done);
        assert!(!session.reloading);
        assert_eq!(session.poll_reload(ReloadProbe::Ready), ReloadStep::Idle);
        assert_eq!(session.poll_reload(ReloadProbe::Failed), ReloadStep::Idle);
    }

    #[test]
    fn a_failed_or_missing_core_fails_the_wait_once_and_clears_it() {
        let now = Instant::now();
        let mut session = Session::new(now);
        session.begin_reload();
        assert_eq!(
            session.poll_reload(ReloadProbe::Loading),
            ReloadStep::Loading
        );
        assert_eq!(session.poll_reload(ReloadProbe::Failed), ReloadStep::Failed);
        assert!(!session.reloading);
        assert_eq!(session.poll_reload(ReloadProbe::Failed), ReloadStep::Idle);
        // A retry (frontend calls begin_reload again) starts a fresh wait.
        session.begin_reload();
        assert_eq!(session.poll_reload(ReloadProbe::Ready), ReloadStep::Done);
    }
}
