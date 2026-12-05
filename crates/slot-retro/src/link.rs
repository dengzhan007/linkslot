use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub trait LinkChannel: Send {
    fn send(&mut self, flags: i32, buf: &[u8]);

    fn try_recv(&mut self) -> Option<Vec<u8>>;

    /// Send one frame and report whether the transport had written it when this
    /// returns.  The default keeps the fire-and-forget behaviour of [`send`];
    /// real sockets override it so a room can say goodbye *before* the radio
    /// under it is taken down.  Dropping a wire only shuts its socket down, and
    /// a frame that is still queued is lost with it.
    fn send_sync(&mut self, flags: i32, buf: &[u8]) -> bool {
        self.send(flags, buf);
        true
    }

    /// A stable hint for "this is the same device as before" across reconnects.
    /// `None` when the transport cannot tell (tests, loopback wires).
    fn peer_tag(&self) -> Option<u32> {
        None
    }

    /// Bytes of a save-state hand-over this channel has actually written to its
    /// socket.  A 1 MB GBA pair state can take far longer than the old fixed arm
    /// wait; the session keeps the pair paused while this keeps moving, and a
    /// repeat of the state is only worth sending when it stops.  In-memory test
    /// wires have no socket and answer 0.
    fn state_bytes_out(&self) -> u64 {
        0
    }

    fn is_closed(&self) -> bool {
        false
    }

    fn send_end(&mut self) {}

    fn peer_ended(&self) -> bool {
        false
    }
}

#[derive(Default)]
pub struct LoopbackLink {
    queue: VecDeque<Vec<u8>>,
}

impl LinkChannel for LoopbackLink {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        self.queue.push_back(buf.to_vec());
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.queue.pop_front()
    }
}

#[derive(Clone, Default)]
pub struct Link(Arc<LinkState>);

#[derive(Default)]
struct LinkState {
    inbound: Mutex<VecDeque<Vec<u8>>>,
    outbound: Mutex<VecDeque<Vec<u8>>>,
    active: AtomicBool,
    /// Game bytes exchanged over the netpacket link since it opened.  The
    /// session uses these to tell "the two games are talking" from "both sides
    /// are still sitting in their own menus" (a cross-version link has no
    /// other evidence), so they are cumulative rather than queue lengths.
    in_bytes: AtomicU64,
    out_bytes: AtomicU64,
}

fn lock(queue: &Mutex<VecDeque<Vec<u8>>>) -> MutexGuard<'_, VecDeque<Vec<u8>>> {
    queue.lock().unwrap_or_else(|e| e.into_inner())
}

impl Link {
    pub fn push_inbound(&self, packet: Vec<u8>) {
        self.0
            .in_bytes
            .fetch_add(packet.len() as u64, Ordering::Relaxed);
        lock(&self.0.inbound).push_back(packet);
    }

    pub fn take_inbound(&self) -> Option<Vec<u8>> {
        lock(&self.0.inbound).pop_front()
    }

    pub fn push_outbound(&self, packet: Vec<u8>) {
        self.0
            .out_bytes
            .fetch_add(packet.len() as u64, Ordering::Relaxed);
        lock(&self.0.outbound).push_back(packet);
    }

    pub fn take_outbound(&self) -> Option<Vec<u8>> {
        lock(&self.0.outbound).pop_front()
    }

    /// `(received, sent)`: game bytes that crossed this link since it opened.
    pub fn bytes(&self) -> (u64, u64) {
        (
            self.0.in_bytes.load(Ordering::Relaxed),
            self.0.out_bytes.load(Ordering::Relaxed),
        )
    }

    pub fn reset_bytes(&self) {
        self.0.in_bytes.store(0, Ordering::Relaxed);
        self.0.out_bytes.store(0, Ordering::Relaxed);
    }

    pub fn is_active(&self) -> bool {
        self.0.active.load(Ordering::Acquire)
    }

    pub fn set_active(&self, active: bool) {
        self.0.active.store(active, Ordering::Release);
    }

    pub fn clear(&self) {
        lock(&self.0.inbound).clear();
        lock(&self.0.outbound).clear();
        self.reset_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poison(link: &Link, queue: fn(&LinkState) -> &Mutex<VecDeque<Vec<u8>>>) {
        let state = link.0.clone();
        std::thread::spawn(move || {
            let _held = queue(&state)
                .lock()
                .expect("the queue was poisoned already");
            panic!("a thread driving the transport died mid packet");
        })
        .join()
        .expect_err("the poisoning thread was supposed to panic");
        assert!(
            queue(&link.0).lock().is_err(),
            "the queue was not left poisoned, so this proves nothing"
        );
    }

    #[test]
    fn a_dead_transport_does_not_take_the_emulator_thread_with_it() {
        let link = Link::default();
        link.set_active(true);
        link.push_inbound(b"arrived before the fault".to_vec());
        poison(&link, |s| &s.inbound);
        poison(&link, |s| &s.outbound);

        let worker = link.clone();
        let frame = std::thread::spawn(move || {
            let got = worker.take_inbound();
            worker.push_outbound(b"this frame's traffic".to_vec());
            (got, worker.take_outbound())
        })
        .join();

        let (got, sent) = frame.expect("the emulator thread died with the transport");
        assert_eq!(
            got.as_deref(),
            Some(&b"arrived before the fault"[..]),
            "a packet queued before the fault is still the core's to read"
        );
        assert_eq!(
            sent.as_deref(),
            Some(&b"this frame's traffic"[..]),
            "the core must still be able to send after the fault"
        );
    }

    #[test]
    fn a_poisoned_inbound_queue_keeps_carrying_packets_to_the_core() {
        let link = Link::default();
        poison(&link, |s| &s.inbound);

        link.push_inbound(b"first".to_vec());
        link.push_inbound(b"second".to_vec());

        assert_eq!(link.take_inbound().as_deref(), Some(&b"first"[..]));
        assert_eq!(
            link.take_inbound().as_deref(),
            Some(&b"second"[..]),
            "order is not something a poisoned lock can disturb"
        );
        assert_eq!(link.take_inbound(), None);
    }

    #[test]
    fn a_poisoned_outbound_queue_keeps_carrying_packets_to_the_wire() {
        let link = Link::default();
        poison(&link, |s| &s.outbound);

        link.push_outbound(b"first".to_vec());
        link.push_outbound(b"second".to_vec());

        assert_eq!(link.take_outbound().as_deref(), Some(&b"first"[..]));
        assert_eq!(link.take_outbound().as_deref(), Some(&b"second"[..]));
        assert_eq!(link.take_outbound(), None);
    }

    #[test]
    fn ending_a_session_still_empties_both_poisoned_queues() {
        let link = Link::default();
        link.push_inbound(b"stale".to_vec());
        link.push_outbound(b"stale".to_vec());
        poison(&link, |s| &s.inbound);
        poison(&link, |s| &s.outbound);

        link.clear();

        assert_eq!(link.take_inbound(), None, "session one's inbound survived");
        assert_eq!(
            link.take_outbound(),
            None,
            "session one's outbound survived"
        );
    }

    #[test]
    fn the_link_counts_the_game_bytes_it_carried() {
        let link = Link::default();
        link.set_active(true);
        link.push_inbound(b"abc".to_vec());
        link.push_outbound(b"de".to_vec());
        assert_eq!(link.bytes(), (3, 2));

        let _ = link.take_inbound();
        let _ = link.take_outbound();
        assert_eq!(
            link.bytes(),
            (3, 2),
            "draining the queues is not the same as the games never talking"
        );

        link.clear();
        assert_eq!(link.bytes(), (0, 0), "a new session starts from zero");
    }
}
