//! In-memory loopback channel for tests and headless harnesses.
//!
//! A loopback never fails and never reports closure: whatever is sent comes
//! back from `try_recv` in FIFO order. Moved from the frontend's emulator
//! wrapper so every transport type lives in LinkPlay.

use std::collections::VecDeque;

use super::channel::Channel;

/// A simple in-memory wire: `send` pushes, `try_recv` pops.
#[derive(Default)]
pub struct LoopbackLink {
    queue: VecDeque<Vec<u8>>,
}

impl Channel for LoopbackLink {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        self.queue.push_back(buf.to_vec());
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.queue.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loopback_returns_what_was_sent_in_order() {
        let mut wire = LoopbackLink::default();
        assert!(wire.try_recv().is_none());
        wire.send(1, b"first");
        wire.send(0, b"second");
        assert_eq!(wire.try_recv().as_deref(), Some(&b"first"[..]));
        assert_eq!(wire.try_recv().as_deref(), Some(&b"second"[..]));
        assert!(wire.try_recv().is_none());
        assert!(!wire.is_closed());
        assert!(!wire.peer_ended());
        assert_eq!(wire.peer_tag(), None);
        assert_eq!(wire.state_bytes_out(), 0);
    }
}
