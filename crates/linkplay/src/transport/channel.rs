//! The frame-level channel a transport exposes to the link runtime.
//!
//! This is the same contract the frontend used to call `LinkChannel`; it is
//! defined here so the transport layer does not depend on the emulator
//! wrapper. The frontend re-exports it under its old name.

/// libretro netpacket flag: the packet must arrive reliably and in order.
/// (Same numeric value as the emulator wrapper's constant.)
pub const NETPACKET_RELIABLE: i32 = 1 << 0;

/// A bidirectional frame channel (one wire to one peer).
pub trait Channel: Send {
    /// Queue one frame (fire and forget).
    fn send(&mut self, flags: i32, buf: &[u8]);

    /// Take the next received frame, if any.
    fn try_recv(&mut self) -> Option<Vec<u8>>;

    /// Send one frame and report whether the transport had written it when this
    /// returns. The default keeps the fire-and-forget behaviour of [`send`];
    /// real sockets override it so a room can say goodbye *before* the radio
    /// under it is taken down. Dropping a wire only shuts its socket down, and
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
    /// socket. A 1 MB GBA pair state can take far longer than a fixed arm
    /// wait; the session keeps the pair paused while this keeps moving, and a
    /// repeat of the state is only worth sending when it stops. In-memory test
    /// wires have no socket and answer 0.
    fn state_bytes_out(&self) -> u64 {
        0
    }

    /// Whether the peer closed the wire.
    fn is_closed(&self) -> bool {
        false
    }

    /// Ask the transport to send its end-of-session marker.
    fn send_end(&mut self) {}

    /// Whether the peer sent its end-of-session marker.
    fn peer_ended(&self) -> bool {
        false
    }
}
