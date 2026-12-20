use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// The frame-channel contract lives in LinkPlay's transport layer; slot-retro
/// keeps the historical name as a re-export so cores and tests are unchanged.
pub use linkplay::transport::Channel as LinkChannel;

/// In-memory loopback channel; implementation lives in `linkplay::transport`.
pub use linkplay::transport::loopback::LoopbackLink;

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
    in_packets: AtomicU64,
    out_packets: AtomicU64,
}

/// Cumulative netpacket traffic on one [`Link`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkStats {
    pub rx_packets: u64,
    pub tx_packets: u64,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub active: bool,
}

fn lock(queue: &Mutex<VecDeque<Vec<u8>>>) -> MutexGuard<'_, VecDeque<Vec<u8>>> {
    queue.lock().unwrap_or_else(|e| e.into_inner())
}

impl Link {
    pub fn push_inbound(&self, packet: Vec<u8>) {
        self.0
            .in_bytes
            .fetch_add(packet.len() as u64, Ordering::Relaxed);
        self.0.in_packets.fetch_add(1, Ordering::Relaxed);
        lock(&self.0.inbound).push_back(packet);
    }

    pub fn take_inbound(&self) -> Option<Vec<u8>> {
        lock(&self.0.inbound).pop_front()
    }

    pub fn push_outbound(&self, packet: Vec<u8>) {
        self.0
            .out_bytes
            .fetch_add(packet.len() as u64, Ordering::Relaxed);
        self.0.out_packets.fetch_add(1, Ordering::Relaxed);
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

    /// Packet and byte totals plus whether the core still holds this link open.
    pub fn stats(&self) -> LinkStats {
        LinkStats {
            rx_packets: self.0.in_packets.load(Ordering::Relaxed),
            tx_packets: self.0.out_packets.load(Ordering::Relaxed),
            rx_bytes: self.0.in_bytes.load(Ordering::Relaxed),
            tx_bytes: self.0.out_bytes.load(Ordering::Relaxed),
            active: self.is_active(),
        }
    }

    pub fn reset_bytes(&self) {
        self.0.in_bytes.store(0, Ordering::Relaxed);
        self.0.out_bytes.store(0, Ordering::Relaxed);
        self.0.in_packets.store(0, Ordering::Relaxed);
        self.0.out_packets.store(0, Ordering::Relaxed);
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
        let stats = link.stats();
        assert_eq!(
            (stats.rx_packets, stats.tx_packets),
            (1, 1),
            "packet counts must follow the packets pushed"
        );
        assert_eq!(
            (stats.rx_bytes, stats.tx_bytes, stats.active),
            (3, 2, true)
        );

        let _ = link.take_inbound();
        let _ = link.take_outbound();
        assert_eq!(
            link.bytes(),
            (3, 2),
            "draining the queues is not the same as the games never talking"
        );
        assert_eq!(
            (link.stats().rx_packets, link.stats().tx_packets),
            (1, 1)
        );

        link.clear();
        assert_eq!(link.bytes(), (0, 0), "a new session starts from zero");
        let cleared = link.stats();
        assert_eq!(
            (cleared.rx_packets, cleared.tx_packets),
            (0, 0),
            "packet counters must clear with the byte counters"
        );
    }
}
