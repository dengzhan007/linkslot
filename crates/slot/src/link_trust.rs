//! Cross-version link trust: policy and per-pair verdicts.
//!
//! The implementation lives in `linkplay::sync::trust`; this module keeps the
//! historical path for the device UI, the Web manager and the tests.
//!
//! The running frontend's version is injected at startup
//! (`linkplay::sync::trust::set_app_version`), so verdicts are still trusted
//! only for the build that wrote them even though LinkPlay has its own crate
//! version.

pub use linkplay::sync::trust::*;