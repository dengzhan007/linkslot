//! linkSlot 应用卡带（纯逻辑域）。
//!
//! 应用卡带是独立于「机种 / ROM / libretro 核心」的一条货架轴：一张卡带 =
//! `linkSlot/apps/<id>/` 里的一个可执行应用。本 crate 只承载数据模型与状态
//! 逻辑，不碰窗口、设备、进程或 HTTP，保证在 host 上可完整单测：
//!
//! - [`manifest`]：`app.json`（schema 1）字段校验与版本门限；
//! - [`catalog`]：扫描 `linkSlot/apps/*/app.json` → 应用条目；
//! - [`package`]：`.lsa`（ZIP）安装 / 更新 / 卸载，路径与大小校验、ELF 探测；
//! - [`protocol`]：监督进程 ↔ 应用的 Unix socket 消息（JSON Lines，v1）；
//! - [`session`]：会话状态机（纯事件 → 动作）；
//! - [`result`]：一次会话的退出结果（回架弹卡文案来源）；
//! - [`handoff`]：`slot` → `launch.sh` → `--supervise-app` 的请求/结果文件约定。

pub mod catalog;
pub mod handoff;
pub mod manifest;
pub mod package;
pub mod protocol;
pub mod result;
pub mod session;

pub use catalog::{AppEntry, BrokenApp, Catalog};
pub use manifest::{AppManifest, Entry, Permission};
pub use package::{ElfKind, InstallOutcome, UninstallOutcome};
pub use protocol::{AppToSupervisor, Parsed, SupervisorToApp};
pub use result::{ExitReason, SessionResult};
pub use session::{Phase, SessionAction, SessionEvent, SessionFsm};