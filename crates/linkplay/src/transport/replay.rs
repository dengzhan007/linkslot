//! A socket whose first frames come from a queue.
//!
//! Used when the peer sent cable traffic before this side attached to the
//! game: the buffered frames are replayed in order in front of the live wire,
//! then everything passes straight through.

use std::collections::VecDeque;

use super::channel::Channel;

/// Wraps a live channel with frames to deliver first.
pub struct ReplayLink {
    first: VecDeque<Vec<u8>>,
    inner: Box<dyn Channel>,
}

impl ReplayLink {
    /// `first` frames are returned (in order) before anything read from `inner`.
    pub fn new(first: Vec<Vec<u8>>, inner: Box<dyn Channel>) -> Self {
        ReplayLink {
            first: first.into(),
            inner,
        }
    }
}

impl Channel for ReplayLink {
    fn send(&mut self, flags: i32, buf: &[u8]) {
        self.inner.send(flags, buf);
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

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.first.pop_front().or_else(|| self.inner.try_recv())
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
    use crate::transport::channel::NETPACKET_RELIABLE;
    use crate::transport::loopback::LoopbackLink;

    #[test]
    fn buffered_frames_are_replayed_before_the_live_wire() {
        let mut inner = LoopbackLink::default();
        inner.send(NETPACKET_RELIABLE, b"live-1");
        inner.send(NETPACKET_RELIABLE, b"live-2");
        let mut link = ReplayLink::new(vec![b"hello".to_vec(), b"ready".to_vec()], Box::new(inner));
        assert_eq!(link.try_recv().as_deref(), Some(&b"hello"[..]));
        assert_eq!(link.try_recv().as_deref(), Some(&b"ready"[..]));
        assert_eq!(link.try_recv().as_deref(), Some(&b"live-1"[..]));
        assert_eq!(link.try_recv().as_deref(), Some(&b"live-2"[..]));
        assert_eq!(link.try_recv(), None);
        // Sending still reaches the live peer (the loopback queues it).
        link.send(NETPACKET_RELIABLE, b"out");
        assert_eq!(link.try_recv().as_deref(), Some(&b"out"[..]));
        assert!(!link.is_closed());
    }

    #[test]
    fn an_empty_replay_queue_is_a_pass_through() {
        let mut inner = LoopbackLink::default();
        inner.send(0, b"only-live");
        let mut link = ReplayLink::new(Vec::new(), Box::new(inner));
        assert_eq!(link.try_recv().as_deref(), Some(&b"only-live"[..]));
        assert_eq!(link.try_recv(), None);
    }
}
