//! Wire protocols, one module per LinkPlay protocol revision.
//!
//! Each `vN` module is pure encode/decode: no I/O, no global state, no
//! dependency on a frontend. The frozen constants (packet kinds, versions,
//! platform/core ids, sizes) live alongside the codec so a change to the wire
//! format is always a protocol-version event.

pub mod v1;
