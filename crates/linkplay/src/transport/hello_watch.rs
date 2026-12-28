//! HELLO observation for a single-machine pair.
//!
//! The engine sends its own HELLO on the first tick. A raw wire wrapper watches
//! HELLOs as they arrive *before* the engine can hand the matching save state
//! to the core: a peer announcing a different machine, core or game must not
//! overwrite the local console's state. `HelloWatch` is the shared observation
//! (local identity, peer identity, mismatch flag) and `HelloWatchWire` wraps
//! the pair transport for it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::channel::Channel;
use crate::proto::v1::{decode_hello, Hello, KIND_HELLO};

struct Inner {
    local: Mutex<Option<Hello>>,
    peer: Mutex<Option<Hello>>,
    mismatch: AtomicBool,
}

/// Shared HELLO observation handle (cloneable; cheap).
#[derive(Clone)]
pub struct HelloWatch {
    inner: Arc<Inner>,
}

impl Default for HelloWatch {
    fn default() -> Self {
        HelloWatch::new()
    }
}

impl HelloWatch {
    pub fn new() -> Self {
        HelloWatch {
            inner: Arc::new(Inner {
                local: Mutex::new(None),
                peer: Mutex::new(None),
                mismatch: AtomicBool::new(false),
            }),
        }
    }

    /// The local identity of the active pair (`Some` for a SingleMachine pair,
    /// `None` for mGBA's PairedGba, whose HELLOs are not compared here).
    pub fn set_local(&self, hello: Option<Hello>) {
        *self
            .inner
            .local
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = hello;
    }

    /// What the other end said it was, once its HELLO has landed.
    pub fn peer_hello(&self) -> Option<Hello> {
        *self
            .inner
            .peer
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// The two ends say they are different machines, cores or games.
    pub fn mismatch(&self) -> bool {
        self.inner.mismatch.load(Ordering::Relaxed)
    }

    /// A fresh link starts: forget a previous mismatch.
    pub fn clear_mismatch(&self) {
        self.inner.mismatch.store(false, Ordering::Relaxed);
    }

    /// Observe one raw incoming frame (called by the wire wrapper before the
    /// engine sees the frame). A valid peer HELLO is recorded and compared
    /// with the local identity, setting the mismatch flag when they disagree.
    pub fn observe_frame(&self, buf: &[u8]) {
        if buf.first() != Some(&KIND_HELLO) {
            return;
        }
        let Some(peer) = decode_hello(buf) else {
            return;
        };
        let mine = *self
            .inner
            .local
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(mine) = mine else {
            return;
        };
        let mut known = self
            .inner
            .peer
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if *known != Some(peer) {
            *known = Some(peer);
        }
        drop(known);
        if !mine.agrees(&peer) {
            self.inner.mismatch.store(true, Ordering::Relaxed);
        }
    }

    /// Compare an already-decoded peer HELLO (from the engine) against `mine`:
    /// records the peer identity and returns `true` when it disagrees (and the
    /// mismatch flag is set).
    pub fn observe_peer(&self, mine: &Hello, peer: &Hello) -> bool {
        let different = !mine.agrees(peer);
        let mut known = self
            .inner
            .peer
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if *known != Some(*peer) {
            *known = Some(*peer);
        }
        drop(known);
        if different {
            self.inner.mismatch.store(true, Ordering::Relaxed);
        }
        different
    }

    /// Wrap `inner` so incoming HELLOs are observed before the engine reads them.
    pub fn wrap(&self, inner: Box<dyn Channel>) -> HelloWatchWire {
        HelloWatchWire {
            inner,
            watch: self.clone(),
        }
    }
}

/// A channel wrapper that feeds observed HELLOs into a [`HelloWatch`].
pub struct HelloWatchWire {
    inner: Box<dyn Channel>,
    watch: HelloWatch,
}

impl Channel for HelloWatchWire {
    fn send(&mut self, flags: i32, buf: &[u8]) {
        self.inner.send(flags, buf);
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        let buf = self.inner.try_recv()?;
        self.watch.observe_frame(&buf);
        Some(buf)
    }

    fn send_sync(&mut self, flags: i32, buf: &[u8]) -> bool {
        self.inner.send_sync(flags, buf)
    }

    fn peer_tag(&self) -> Option<u32> {
        self.inner.peer_tag()
    }

    fn state_bytes_out(&self) -> u64 {
        self.inner.state_bytes_out()
    }

    fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    fn send_end(&mut self) {
        self.inner.send_end();
    }

    fn peer_ended(&self) -> bool {
        self.inner.peer_ended()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::v1::{hello_packet, HELLO_VERSION};
    use crate::transport::channel::NETPACKET_RELIABLE;
    use crate::transport::loopback::LoopbackLink;

    fn hello(rom: [u8; 32]) -> Hello {
        Hello {
            version: HELLO_VERSION,
            platform: 3,
            core: 2,
            rom,
            device: [0; crate::proto::v1::HELLO_DEVICE],
        }
        .named("Peer")
    }

    #[test]
    fn a_peer_hello_on_the_wrapped_wire_is_recorded_and_compared() {
        let watch = HelloWatch::new();
        let mine = hello([7; 32]);
        watch.set_local(Some(mine));
        let mut wire = watch.wrap(Box::new(LoopbackLink::default()));
        // Non-HELLO traffic is ignored.
        wire.send_sync(0, b"\x01not-a-hello");
        let _ = wire.inner.try_recv();
        assert!(watch.peer_hello().is_none());
        assert!(!watch.mismatch());

        // A different cart's HELLO is recorded and sets the mismatch flag.
        let other = hello([8; 32]);
        wire.send_sync(0, &hello_packet(other));
        let frame = wire
            .try_recv()
            .expect("frame still delivered to the engine");
        assert_eq!(decode_hello(&frame), Some(other));
        assert_eq!(watch.peer_hello(), Some(other));
        assert!(watch.mismatch());

        // A fresh link clears the flag; a matching HELLO sets no mismatch.
        watch.clear_mismatch();
        assert!(!watch.mismatch());
        wire.send_sync(0, &hello_packet(mine));
        assert!(wire.try_recv().is_some());
        assert_eq!(watch.peer_hello(), Some(mine));
        assert!(!watch.mismatch());
    }

    #[test]
    fn a_paired_gba_watch_ignores_raw_hellos_but_engine_observations_are_compared() {
        let watch = HelloWatch::new();
        // PairedGba leaves the local identity unset: raw HELLOs are not compared.
        let mut wire = watch.wrap(Box::new(LoopbackLink::default()));
        wire.send_sync(0, &hello_packet(hello([8; 32])));
        assert!(wire.try_recv().is_some());
        assert!(watch.peer_hello().is_none());
        assert!(!watch.mismatch());

        // The engine-decoded comparison path records the peer and reports a
        // disagreement.
        let mine = hello([7; 32]);
        let mut other = hello([8; 32]);
        other.platform = 4;
        assert!(watch.observe_peer(&mine, &other));
        assert_eq!(watch.peer_hello(), Some(other));
        assert!(watch.mismatch());
        assert!(!watch.observe_peer(&mine, &mine));
        assert_eq!(watch.peer_hello(), Some(mine));
    }

    #[test]
    fn the_wrapper_forwards_the_other_channel_operations() {
        let watch = HelloWatch::new();
        let mut wire = watch.wrap(Box::new(LoopbackLink::default()));
        assert!(!wire.is_closed());
        assert!(!wire.peer_ended());
        assert_eq!(wire.peer_tag(), None);
        assert_eq!(wire.state_bytes_out(), 0);
        wire.send(NETPACKET_RELIABLE, b"out");
        assert_eq!(wire.try_recv().as_deref(), Some(&b"out"[..]));
        assert!(wire.send_sync(NETPACKET_RELIABLE, b"sync"));
        assert_eq!(wire.try_recv().as_deref(), Some(&b"sync"[..]));
        wire.send_end();
        assert!(wire.try_recv().is_none());
    }
}
