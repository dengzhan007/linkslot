//! 应用卡带会话状态机（纯逻辑：事件 → 动作）。
//!
//! 覆盖 `slot`（货架 / 插卡 / 回架）与 `--supervise-app`（监督进程）两侧共用
//! 的生命周期。状态机不做系统调用、不读时钟：超时（[`SessionEvent::BudgetExpired`]）
//! 与进程回收（[`SessionEvent::GroupReaped`]）由调用方作为事件注入，因此可以在
//! host 上表驱动单测。

use crate::result::ExitReason;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Inserting,
    Launching,
    Running,
    /// 正在回收应用进程组（含失败原因）；回收确认后写结果并回架。
    Stopping(ExitReason),
    /// 回架 `slot` 正在播放弹卡归位（或监督进程已写完 result）。
    Returning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// 货架上按 A 选中了应用卡。
    PressLaunch,
    /// 入槽动画期间放弃启动。
    InsertAborted,
    /// 交接就绪：写请求文件并以 74 退出。
    HandoffReady { app_id: String },
    /// 监督进程已 spawn 应用。
    Spawned,
    /// 应用 `ready`：监督进程停止绘制、释放设备并发出 `grant`。
    Ready,
    /// 应用 `first_frame`（首帧已上屏）。
    FirstFrame,
    /// 启动预算耗尽（尚未收到 `first_frame`）。
    BudgetExpired,
    /// 长按 M 强制弹出。
    ForceEject,
    /// 应用子进程退出；被信号杀死时 `code = None`。
    AppExited { code: Option<i32>, signal: Option<i32> },
    /// 整个应用进程组确认消失。
    GroupReaped,
    /// 回架后的 `slot` 读到 result 文件。
    ShelfResumed { app_id: String, reason: ExitReason },
    /// 弹卡归位动画结束。
    ReturnFinished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAction {
    /// 播放插卡入槽动画。
    PlayInsert,
    /// 写 `/run/linkslot-app.request`。
    WriteRequest { app_id: String },
    /// `slot` 以退出码 74 让出前台。
    ExitFrontend,
    /// 监督进程开始绘制启动过渡画面。
    StartTransition,
    /// 设备已释放，允许应用接管（`grant` 消息）。
    Grant,
    /// 向应用进程组发终止（含强杀升级由调用方执行）。
    KillGroup,
    /// 写 `/run/linkslot-app.result.json`。
    WriteResult(ExitReason),
    /// 回架 `slot` 播弹卡归位 + 轻提示。
    ShowReturn { app_id: String, reason: ExitReason },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFsm {
    phase: Phase,
    resumed: Option<(String, ExitReason)>,
}

impl Default for SessionFsm {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionFsm {
    pub fn new() -> Self {
        SessionFsm {
            phase: Phase::Idle,
            resumed: None,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 回架时读到的 `(app_id, reason)`，供界面选择提示文案。
    pub fn resumed(&self) -> Option<(&str, ExitReason)> {
        self.resumed
            .as_ref()
            .map(|(app, reason)| (app.as_str(), *reason))
    }

    pub fn on_event(&mut self, event: SessionEvent) -> Vec<SessionAction> {
        use Phase::*;
        use SessionAction as A;
        use SessionEvent as E;
        let mut actions = Vec::new();

        match (self.phase, event) {
            (Idle, E::PressLaunch) => {
                self.phase = Inserting;
                actions.push(A::PlayInsert);
            }
            (Inserting, E::InsertAborted) => {
                self.phase = Idle;
            }
            (Inserting, E::HandoffReady { app_id }) => {
                self.phase = Launching;
                actions.push(A::WriteRequest { app_id });
                actions.push(A::ExitFrontend);
            }
            (Launching, E::Spawned) => {
                actions.push(A::StartTransition);
            }
            (Launching, E::Ready) => {
                actions.push(A::Grant);
            }
            (Launching, E::FirstFrame) => {
                self.phase = Running;
            }
            (Launching, E::BudgetExpired) => {
                self.phase = Stopping(ExitReason::LaunchTimeout);
                actions.push(A::KillGroup);
            }
            (Launching, E::AppExited { .. }) => {
                self.phase = Stopping(ExitReason::LaunchFailed);
                actions.push(A::KillGroup);
            }
            (Launching, E::ForceEject) => {
                self.phase = Stopping(ExitReason::Forced);
                actions.push(A::KillGroup);
            }
            (Running, E::AppExited { code, signal }) => {
                let reason = crate::result::classify_exit(code, signal);
                self.phase = Stopping(reason);
                actions.push(A::KillGroup);
            }
            (Running, E::ForceEject) => {
                self.phase = Stopping(ExitReason::Forced);
                actions.push(A::KillGroup);
            }
            (Stopping(_), E::GroupReaped) => {
                if let Stopping(reason) = self.phase {
                    self.phase = Returning;
                    actions.push(A::WriteResult(reason));
                }
            }
            (Idle | Returning, E::ShelfResumed { app_id, reason }) => {
                self.phase = Returning;
                self.resumed = Some((app_id.clone(), reason));
                actions.push(A::ShowReturn { app_id, reason });
            }
            (Returning, E::ReturnFinished) => {
                self.phase = Idle;
                self.resumed = None;
            }
            // 迟到 / 非法事件一律忽略（例如进入 Stopping 后的首帧、重复的 A）。
            _ => {}
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: &[SessionEvent]) -> (SessionFsm, Vec<Vec<SessionAction>>) {
        let mut fsm = SessionFsm::new();
        let outputs = events.iter().map(|ev| fsm.on_event(ev.clone())).collect();
        (fsm, outputs)
    }

    #[test]
    fn happy_path_from_idle_to_running_to_idle() {
        let (fsm, out) = run(&[
            SessionEvent::PressLaunch,
            SessionEvent::HandoffReady { app_id: "demo".into() },
            SessionEvent::Spawned,
            SessionEvent::Ready,
            SessionEvent::FirstFrame,
            SessionEvent::AppExited { code: Some(0), signal: None },
            SessionEvent::GroupReaped,
            SessionEvent::ShelfResumed { app_id: "demo".into(), reason: ExitReason::Normal },
            SessionEvent::ReturnFinished,
        ]);
        assert_eq!(
            out[0],
            vec![SessionAction::PlayInsert]
        );
        assert_eq!(
            out[1],
            vec![
                SessionAction::WriteRequest { app_id: "demo".into() },
                SessionAction::ExitFrontend
            ]
        );
        assert_eq!(out[2], vec![SessionAction::StartTransition]);
        assert_eq!(out[3], vec![SessionAction::Grant]);
        assert_eq!(out[4], vec![]);
        assert_eq!(out[5], vec![SessionAction::KillGroup]);
        assert_eq!(out[6], vec![SessionAction::WriteResult(ExitReason::Normal)]);
        assert_eq!(
            out[7],
            vec![SessionAction::ShowReturn { app_id: "demo".into(), reason: ExitReason::Normal }]
        );
        assert_eq!(out[8], vec![]);
        assert_eq!(fsm.phase(), Phase::Idle);
        assert!(fsm.resumed().is_none());
    }

    #[test]
    fn launch_timeout_kills_and_reports_timeout() {
        let (fsm, out) = run(&[
            SessionEvent::PressLaunch,
            SessionEvent::HandoffReady { app_id: "demo".into() },
            SessionEvent::Spawned,
            SessionEvent::BudgetExpired,
            SessionEvent::GroupReaped,
        ]);
        assert_eq!(out[3], vec![SessionAction::KillGroup]);
        assert_eq!(out[4], vec![SessionAction::WriteResult(ExitReason::LaunchTimeout)]);
        assert_eq!(fsm.phase(), Phase::Returning);
    }

    #[test]
    fn early_exit_before_first_frame_is_launch_failed() {
        let (fsm, out) = run(&[
            SessionEvent::PressLaunch,
            SessionEvent::HandoffReady { app_id: "demo".into() },
            SessionEvent::Spawned,
            SessionEvent::AppExited { code: None, signal: Some(11) },
            SessionEvent::GroupReaped,
        ]);
        assert_eq!(out[4], vec![SessionAction::WriteResult(ExitReason::LaunchFailed)]);
        assert_eq!(fsm.phase(), Phase::Returning);
    }

    #[test]
    fn run_crash_and_nonzero_exit_are_crashed() {
        for (code, signal) in [(Some(1), None), (None, Some(9)), (Some(0), Some(9))] {
            let (fsm, out) = run(&[
                SessionEvent::PressLaunch,
                SessionEvent::HandoffReady { app_id: "demo".into() },
                SessionEvent::Spawned,
                SessionEvent::FirstFrame,
                SessionEvent::AppExited { code, signal },
                SessionEvent::GroupReaped,
            ]);
            assert_eq!(out[5], vec![SessionAction::WriteResult(ExitReason::Crashed)]);
            assert_eq!(fsm.phase(), Phase::Returning);
        }
    }

    #[test]
    fn force_eject_wins_over_later_exit_status() {
        let (fsm, out) = run(&[
            SessionEvent::PressLaunch,
            SessionEvent::HandoffReady { app_id: "demo".into() },
            SessionEvent::Spawned,
            SessionEvent::FirstFrame,
            SessionEvent::ForceEject,
            SessionEvent::AppExited { code: None, signal: Some(9) },
            SessionEvent::GroupReaped,
        ]);
        assert_eq!(out[4], vec![SessionAction::KillGroup]);
        assert_eq!(out[5], vec![]);
        assert_eq!(out[6], vec![SessionAction::WriteResult(ExitReason::Forced)]);
        assert_eq!(fsm.phase(), Phase::Returning);
    }

    #[test]
    fn late_and_duplicate_events_are_ignored() {
        let mut fsm = SessionFsm::new();
        // 未启动时收到 FirstFrame / Spawned / Ready 都被忽略。
        assert!(fsm.on_event(SessionEvent::FirstFrame).is_empty());
        assert!(fsm.on_event(SessionEvent::AppExited { code: Some(0), signal: None }).is_empty());
        assert_eq!(fsm.phase(), Phase::Idle);

        // 进入 Stopping 后的迟到首帧不再改变状态。
        run(&[
            SessionEvent::PressLaunch,
            SessionEvent::HandoffReady { app_id: "demo".into() },
            SessionEvent::Spawned,
        ]);
        fsm = SessionFsm::new();
        fsm.on_event(SessionEvent::PressLaunch);
        fsm.on_event(SessionEvent::HandoffReady { app_id: "demo".into() });
        fsm.on_event(SessionEvent::Spawned);
        fsm.on_event(SessionEvent::BudgetExpired);
        assert!(fsm.on_event(SessionEvent::FirstFrame).is_empty());
        assert_eq!(fsm.phase(), Phase::Stopping(ExitReason::LaunchTimeout));
        // 重复 A 不触发第二次启动。
        assert!(fsm.on_event(SessionEvent::PressLaunch).is_empty());
    }

    #[test]
    fn insert_abort_returns_to_idle() {
        let (fsm, out) = run(&[SessionEvent::PressLaunch, SessionEvent::InsertAborted]);
        assert_eq!(out[1], vec![]);
        assert_eq!(fsm.phase(), Phase::Idle);
    }

    #[test]
    fn resumed_shelf_enters_returning_with_reason() {
        let mut fsm = SessionFsm::new();
        let out = fsm.on_event(SessionEvent::ShelfResumed {
            app_id: "demo".into(),
            reason: ExitReason::Forced,
        });
        assert_eq!(
            out,
            vec![SessionAction::ShowReturn { app_id: "demo".into(), reason: ExitReason::Forced }]
        );
        assert_eq!(fsm.phase(), Phase::Returning);
        assert_eq!(fsm.resumed(), Some(("demo", ExitReason::Forced)));
        fsm.on_event(SessionEvent::ReturnFinished);
        assert_eq!(fsm.phase(), Phase::Idle);
    }
}