//! HTTP body-size limits shared with the Web HTTP layer and `upgrade` tests.

/// Absolute in-memory request-body ceiling, regardless of the user setting.
pub const MAX_BODY_BYTES: usize = 256 * 1024 * 1024;
/// Largest upgrade package accepted by the dedicated spool-to-disk route.
/// 1024 MiB accommodates combined L1+L2 OS update zips; still bounded by the
/// user's configured general upload limit (512 MiB by default).
pub const MAX_SPOOL_BYTES: usize = 1024 * 1024 * 1024;
/// Largest `.lsa` app package accepted by its dedicated spool-to-disk route.
pub const MAX_APP_SPOOL_BYTES: usize = 2 * 1024 * 1024 * 1024;
/// Minimum request-body cap for `/api/packs/install`.
pub const PACK_BODY_BYTES: usize = 128 * 1024 * 1024;
