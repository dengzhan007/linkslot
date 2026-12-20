use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::channel::Channel;

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

const POLL_MS: u64 = 50;

pub const HOST_BOUND: Duration = Duration::from_secs(60);

const CONTROL_ENDED: u8 = 0x00;

const BYE_MS: u64 = 100;

enum Out {
    Packet(Vec<u8>),
    /// Like [`Out::Packet`], but the sender waits for the writer to hand the
    /// bytes to the socket.  A room's farewell goes through this: dropping the
    /// link right after a plain `send` shuts the socket down before the queued
    /// frame is written.
    PacketSync(Vec<u8>, Sender<bool>),
    Control(u8, Sender<()>),
}

pub struct TcpLink {
    outbox: Sender<Out>,
    inbox: Receiver<Vec<u8>>,
    stream: TcpStream,
    closed: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    /// Bytes of state frames the writer thread has actually written.  The
    /// session uses it to keep a slow hand-over alive (and to avoid restarting
    /// one that is still moving).
    state_out: Arc<AtomicU64>,
}

/// Enable TCP keepalive so a half-open Wi-Fi peer is detected even when the
/// application is not sending game packets (for example while both room pages
/// are idle).  The app-level ping still covers peers older than the socket
/// timeout; this is the lower-level safety net.
#[cfg(target_os = "linux")]
fn tune_keepalive(stream: &TcpStream) {
    use std::os::fd::AsRawFd;

    unsafe fn set_int(fd: libc::c_int, level: libc::c_int, name: libc::c_int, value: libc::c_int) {
        let _ = libc::setsockopt(
            fd,
            level,
            name,
            &value as *const libc::c_int as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }

    let fd = stream.as_raw_fd();
    let enable: libc::c_int = 1;
    unsafe {
        // ~10 s idle, then 5 s probes, 3 probes: a dead peer is reported to
        // the reader thread in roughly 25 s instead of waiting for a game frame
        // to fail or the app-level keepalive timeout.
        set_int(fd, libc::SOL_SOCKET, libc::SO_KEEPALIVE, enable);
        set_int(fd, libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, 10);
        set_int(fd, libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, 5);
        set_int(fd, libc::IPPROTO_TCP, libc::TCP_KEEPCNT, 3);
    }
}

#[cfg(not(target_os = "linux"))]
fn tune_keepalive(_stream: &TcpStream) {}

impl TcpLink {
    pub fn host_until(
        addr: &str,
        port: u16,
        bound: Duration,
        cancel: &Cancel,
    ) -> std::io::Result<TcpLink> {
        let listener = TcpListener::bind((addr, port)).map_err(|error| {
            crate::diag::warn(format!("host bind failed addr={addr}:{port}: {error}"));
            error
        })?;
        listener.set_nonblocking(true)?;
        let local = listener.local_addr().ok();
        crate::diag::debug(format!(
            "host listening addr={addr}:{port} local={local:?} bound={}s",
            bound.as_secs()
        ));
        let deadline = Instant::now() + bound;
        loop {
            if cancel.is_cancelled() {
                crate::diag::debug("host cancelled while waiting for a peer");
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "cancelled while waiting for a peer",
                ));
            }
            match listener.accept() {
                Ok((stream, peer)) => {
                    crate::diag::debug(format!("host accepted peer={peer}"));
                    stream.set_nonblocking(false)?;
                    return TcpLink::wrap(stream);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => {
                    crate::diag::warn(format!("host accept failed addr={addr}:{port}: {e}"));
                    return Err(e);
                }
            }
            if Instant::now() >= deadline {
                crate::diag::debug(format!(
                    "host timed out after {} ms with no peer",
                    bound.as_millis()
                ));
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "no peer arrived",
                ));
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
    }

    pub fn host(addr: &str, port: u16) -> std::io::Result<TcpLink> {
        TcpLink::host_until(addr, port, HOST_BOUND, &Cancel::new())
    }

    pub fn join_until(
        addr: &str,
        port: u16,
        bound: Duration,
        cancel: &Cancel,
    ) -> std::io::Result<TcpLink> {
        let deadline = Instant::now() + bound;
        crate::diag::debug(format!(
            "join connecting addr={addr}:{port} bound={}s",
            bound.as_secs()
        ));
        let mut attempts = 0u32;
        loop {
            if cancel.is_cancelled() {
                crate::diag::debug(format!(
                    "join cancelled after {attempts} attempts while reaching for the host"
                ));
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "cancelled while reaching for the host",
                ));
            }
            attempts = attempts.saturating_add(1);
            match TcpStream::connect((addr, port)) {
                Ok(stream) => {
                    crate::diag::debug(format!(
                        "join connected addr={addr}:{port} attempts={attempts}"
                    ));
                    return TcpLink::wrap(stream);
                }
                Err(error) => {
                    if attempts == 1 || attempts.is_multiple_of(20) {
                        crate::diag::debug(format!(
                            "join attempt {attempts} addr={addr}:{port} failed: {error} ({:?})",
                            error.kind()
                        ));
                    }
                }
            }
            if Instant::now() >= deadline {
                crate::diag::debug(format!(
                    "join timed out after {} ms attempts={attempts}",
                    bound.as_millis()
                ));
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "never reached the host",
                ));
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
    }

    pub fn join(addr: &str, port: u16) -> std::io::Result<TcpLink> {
        TcpLink::wrap(TcpStream::connect((addr, port))?)
    }

    fn wrap(stream: TcpStream) -> std::io::Result<TcpLink> {
        let local = stream.local_addr().ok();
        let peer = stream.peer_addr().ok();
        stream.set_nodelay(true)?;
        tune_keepalive(&stream);
        crate::diag::debug(format!(
            "tcp connected local={local:?} peer={peer:?} nodelay=true"
        ));
        let mut reader = stream.try_clone()?;
        let mut writer = stream.try_clone()?;
        let (rtx, inbox) = channel();
        let (wtx, wrx) = channel::<Out>();
        let closed = Arc::new(AtomicBool::new(false));
        let reader_closed = closed.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let reader_ended = ended.clone();
        let state_out = Arc::new(AtomicU64::new(0));
        let writer_state = state_out.clone();

        std::thread::spawn(move || {
            let mut header = [0u8; 2];
            let mut control = false;
            let (mut packets, mut bytes) = (0usize, 0usize);
            loop {
                if let Err(error) = reader.read_exact(&mut header) {
                    reader_closed.store(true, Ordering::Release);
                    if error.kind() == std::io::ErrorKind::UnexpectedEof {
                        crate::diag::debug(format!(
                            "tcp reader EOF packets={packets} bytes={bytes}"
                        ));
                    } else {
                        crate::diag::warn(format!(
                            "tcp reader failed packets={packets} bytes={bytes}: {error}"
                        ));
                    }
                    return;
                }
                let len = u16::from_be_bytes(header) as usize;
                if len == 0 && !control {
                    control = true;
                    continue;
                }
                let mut buf = vec![0u8; len];
                if len > 0 {
                    if let Err(error) = reader.read_exact(&mut buf) {
                        reader_closed.store(true, Ordering::Release);
                        crate::diag::warn(format!(
                            "tcp reader body failed len={len} packets={packets}: {error}"
                        ));
                        return;
                    }
                }
                if std::mem::take(&mut control) {
                    let op = buf.first().copied().unwrap_or(0xff);
                    if op == CONTROL_ENDED {
                        reader_ended.store(true, Ordering::Release);
                    }
                    crate::diag::debug(format!(
                        "tcp rx control op=0x{op:02x} ended={}",
                        op == CONTROL_ENDED
                    ));
                    continue;
                }
                packets = packets.saturating_add(1);
                bytes = bytes.saturating_add(len);
                if packets == 1 || packets.is_multiple_of(256) {
                    crate::diag::debug(format!(
                        "tcp rx packets={packets} bytes={bytes} last_len={len}"
                    ));
                }
                if rtx.send(buf).is_err() {
                    crate::diag::debug(format!(
                        "tcp reader receiver dropped packets={packets} bytes={bytes}"
                    ));
                    return;
                }
            }
        });

        std::thread::spawn(move || {
            let (mut packets, mut bytes) = (0usize, 0usize);
            for out in wrx.iter() {
                match out {
                    Out::Packet(buf) => {
                        let Ok(len) = u16::try_from(buf.len()) else {
                            crate::diag::warn(format!("tcp tx packet too large len={}", buf.len()));
                            continue;
                        };
                        if let Err(error) = writer.write_all(&len.to_be_bytes()) {
                            crate::diag::warn(format!(
                                "tcp writer header failed len={len} packets={packets}: {error}"
                            ));
                            return;
                        }
                        if let Err(error) = writer.write_all(&buf) {
                            crate::diag::warn(format!(
                                "tcp writer body failed len={len} packets={packets}: {error}"
                            ));
                            return;
                        }
                        packets = packets.saturating_add(1);
                        bytes = bytes.saturating_add(len as usize);
                        if crate::proto::v1::is_state_frame(&buf) {
                            // Only real socket writes count: a queued chunk the
                            // writer has not reached yet is not progress.
                            writer_state.fetch_add(len as u64, Ordering::Relaxed);
                        }
                        if packets == 1 || packets.is_multiple_of(256) {
                            crate::diag::debug(format!(
                                "tcp tx packets={packets} bytes={bytes} last_len={len}"
                            ));
                        }
                    }
                    Out::PacketSync(buf, ack) => {
                        let Ok(len) = u16::try_from(buf.len()) else {
                            crate::diag::warn(format!(
                                "tcp tx sync packet too large len={}",
                                buf.len()
                            ));
                            let _ = ack.send(false);
                            continue;
                        };
                        if let Err(error) = writer.write_all(&len.to_be_bytes()) {
                            crate::diag::warn(format!(
                                "tcp writer sync header failed len={len} packets={packets}: {error}"
                            ));
                            let _ = ack.send(false);
                            return;
                        }
                        if let Err(error) = writer.write_all(&buf) {
                            crate::diag::warn(format!(
                                "tcp writer sync body failed len={len} packets={packets}: {error}"
                            ));
                            let _ = ack.send(false);
                            return;
                        }
                        packets = packets.saturating_add(1);
                        bytes = bytes.saturating_add(len as usize);
                        let _ = ack.send(true);
                    }
                    Out::Control(op, ack) => {
                        crate::diag::debug(format!("tcp tx control op=0x{op:02x}"));
                        if let Err(error) = writer.write_all(&[0, 0, 0, 1, op]) {
                            crate::diag::warn(format!(
                                "tcp writer control failed op=0x{op:02x} packets={packets}: {error}"
                            ));
                            return;
                        }
                        let _ = ack.send(());
                    }
                }
            }
            crate::diag::debug(format!("tcp writer ended packets={packets} bytes={bytes}"));
        });

        Ok(TcpLink {
            outbox: wtx,
            inbox,
            stream,
            closed,
            ended,
            state_out,
        })
    }

    pub fn send_end(&mut self) {
        crate::diag::debug("tcp send_end requested");
        let (ack, wrote) = channel();
        if self.outbox.send(Out::Control(CONTROL_ENDED, ack)).is_err() {
            crate::diag::warn("tcp send_end: writer already gone");
            return;
        }
        match wrote.recv_timeout(Duration::from_millis(BYE_MS)) {
            Ok(()) => crate::diag::debug("tcp send_end acknowledged"),
            Err(error) => crate::diag::warn(format!("tcp send_end not acknowledged: {error}")),
        }
    }

    pub fn nodelay(&self) -> std::io::Result<bool> {
        self.stream.nodelay()
    }

    /// Write one frame and wait for the writer thread to finish it.
    ///
    /// A room's `ROOM_END`/`ROOM_LEAVE` has to leave the socket *before* the
    /// wire is dropped: `Drop` only shuts the socket down, so a frame still
    /// sitting in the writer's queue would be lost and the peer would fall
    /// back to its 25 s keepalive before it noticed the seat was gone.
    pub fn send_sync(&mut self, _flags: i32, buf: &[u8]) -> bool {
        if buf.is_empty() {
            return true;
        }
        let (ack, wrote) = channel();
        if self
            .outbox
            .send(Out::PacketSync(buf.to_vec(), ack))
            .is_err()
        {
            crate::diag::debug("tcp send_sync: writer already gone");
            return false;
        }
        match wrote.recv_timeout(Duration::from_millis(BYE_MS)) {
            Ok(written) => written,
            Err(_) => {
                crate::diag::debug("tcp send_sync not acknowledged");
                false
            }
        }
    }

    /// The peer's address, used to recognise the same device when it reconnects
    /// after a drop (the hotspot hands a device the address derived from its
    /// MAC, so a rejoin keeps it).
    pub fn peer_tag(&self) -> Option<u32> {
        match self.stream.peer_addr().ok()?.ip() {
            std::net::IpAddr::V4(ip) => Some(u32::from(ip)),
            std::net::IpAddr::V6(_) => None,
        }
    }

    /// State bytes the writer thread has actually handed to the socket.
    pub fn state_bytes_out(&self) -> u64 {
        self.state_out.load(Ordering::Relaxed)
    }
}

/// Seats a Famicom room can hand out: P2, P3 and P4.
pub const ROOM_JOINERS: usize = 3;
const ROOM_SEATS: usize = ROOM_JOINERS + 1;

/// A listener that keeps accepting joiners instead of handing over one socket.
///
/// The single-peer [`TcpLink::host_until`] stops listening once a peer
/// arrives.  A four-pad room needs the host to keep the same listener open
/// for up to three joiners, and to reuse a seat when one drops.
pub struct RoomListener {
    listener: TcpListener,
    addr: SocketAddr,
    /// Index 0 is the host and stays occupied; 1..=3 are joiner seats.
    free: [bool; ROOM_SEATS],
}

impl RoomListener {
    pub fn bind(addr: &str, port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind((addr, port)).map_err(|error| {
            crate::diag::warn(format!("room bind failed addr={addr}:{port}: {error}"));
            error
        })?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        Ok(RoomListener {
            listener,
            addr,
            free: [false, true, true, true],
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn free_seats(&self) -> usize {
        self.free[1..].iter().filter(|free| **free).count()
    }

    /// Send one framed rejection before closing a socket the listener cannot
    /// seat.  The joiner reads it while waiting for `LINK_MODE`, so a full room
    /// says "room is full" instead of looking like an old protocol.
    fn reject_unseated(mut stream: TcpStream, reason: u8) {
        let packet = crate::proto::v1::room_reject_packet(reason);
        let len = (packet.len() as u16).to_be_bytes();
        if let Err(error) = stream.set_nonblocking(false) {
            crate::diag::debug(format!("room reject set_nonblocking failed: {error}"));
        }
        if let Err(error) = stream
            .write_all(&len)
            .and_then(|_| stream.write_all(&packet))
            .and_then(|_| stream.flush())
        {
            crate::diag::debug(format!(
                "room reject reason={reason} could not be written: {error}"
            ));
        }
        let _ = stream.shutdown(Shutdown::Write);
    }

    /// Accept one joiner.  `Ok(None)` means nobody was waiting; a full room
    /// accepts the socket only to send `ROOM_REJECT_FULL` and close it, so a
    /// late client is not left hanging in the backlog.
    pub fn accept(&mut self) -> std::io::Result<Option<(u8, TcpLink)>> {
        let seat = (1..ROOM_SEATS).find(|seat| self.free[*seat]);
        match self.listener.accept() {
            Ok((stream, peer)) => {
                let Some(seat) = seat else {
                    crate::diag::warn(format!("room is full; closing late joiner peer={peer}"));
                    Self::reject_unseated(stream, crate::proto::v1::ROOM_REJECT_FULL);
                    return Ok(None);
                };
                stream.set_nonblocking(false)?;
                self.free[seat] = false;
                crate::diag::debug(format!("room accepted peer={peer} seat={seat}"));
                match TcpLink::wrap(stream) {
                    Ok(link) => Ok(Some((seat as u8, link))),
                    Err(error) => {
                        self.free[seat] = true;
                        Err(error)
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Mark a seat free after its socket closed, so the next joiner can take it.
    pub fn release(&mut self, seat: u8) {
        if (1..ROOM_SEATS as u8).contains(&seat) {
            self.free[seat as usize] = true;
            crate::diag::debug(format!("room released seat={seat}"));
        }
    }
}

impl Drop for TcpLink {
    fn drop(&mut self) {
        crate::diag::debug(format!(
            "tcp close local={:?} peer={:?}",
            self.stream.local_addr().ok(),
            self.stream.peer_addr().ok()
        ));
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

impl Channel for TcpLink {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        if buf.is_empty() {
            return;
        }
        let _ = self.outbox.send(Out::Packet(buf.to_vec()));
    }

    fn send_sync(&mut self, flags: i32, buf: &[u8]) -> bool {
        TcpLink::send_sync(self, flags, buf)
    }

    fn peer_tag(&self) -> Option<u32> {
        TcpLink::peer_tag(self)
    }

    fn state_bytes_out(&self) -> u64 {
        TcpLink::state_bytes_out(self)
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        match self.inbox.try_recv() {
            Ok(p) => Some(p),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn send_end(&mut self) {
        TcpLink::send_end(self);
    }

    fn peer_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn accept_one(listener: &mut RoomListener) -> (u8, TcpLink) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(accepted) = listener.accept().expect("accept") {
                return accepted;
            }
            assert!(
                Instant::now() < deadline,
                "the room never accepted a joiner"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_room_hands_out_three_seats_and_refuses_a_fourth() {
        let mut listener = RoomListener::bind("127.0.0.1", 0).expect("bind");
        let port = listener.local_addr().port();
        assert_eq!(listener.free_seats(), 3);

        let mut clients = Vec::new();
        let mut seats = Vec::new();
        for _ in 0..3 {
            clients.push(TcpStream::connect(("127.0.0.1", port)).expect("client"));
            let (seat, link) = accept_one(&mut listener);
            seats.push(seat);
            drop(link);
        }
        assert_eq!(seats, vec![1, 2, 3]);
        assert_eq!(listener.free_seats(), 0);

        // A fourth connection is accepted only to be told the room is full
        // and closed, so it cannot occupy the accept queue forever and the
        // joiner sees a real rejection instead of an old-protocol timeout.
        let mut late = TcpStream::connect(("127.0.0.1", port)).expect("late client");
        late.set_read_timeout(Some(Duration::from_secs(2)))
            .expect("read timeout");
        std::thread::sleep(Duration::from_millis(20));
        assert!(listener.accept().expect("accept late").is_none());
        assert_eq!(listener.free_seats(), 0, "a full room handed out a seat");
        let mut header = [0u8; 2];
        late.read_exact(&mut header).expect("reject header");
        assert_eq!(u16::from_be_bytes(header), 2);
        let mut body = [0u8; 2];
        late.read_exact(&mut body).expect("reject body");
        assert_eq!(
            crate::proto::v1::decode_room_reject(&body),
            Some(crate::proto::v1::ROOM_REJECT_FULL),
            "the full room did not tell the late joiner why it was refused"
        );
    }

    #[test]
    fn a_released_seat_is_handed_to_the_next_joiner() {
        let mut listener = RoomListener::bind("127.0.0.1", 0).expect("bind");
        let port = listener.local_addr().port();

        let _one = TcpStream::connect(("127.0.0.1", port)).expect("client 1");
        let (first, first_link) = accept_one(&mut listener);
        assert_eq!(first, 1);
        let _two = TcpStream::connect(("127.0.0.1", port)).expect("client 2");
        let (second, second_link) = accept_one(&mut listener);
        assert_eq!(second, 2);

        drop(first_link);
        listener.release(first);
        assert_eq!(listener.free_seats(), 2);

        let _three = TcpStream::connect(("127.0.0.1", port)).expect("client 3");
        let (reused, third_link) = accept_one(&mut listener);
        assert_eq!(reused, 1, "the released seat was not reused");
        drop(third_link);
        drop(second_link);
    }
}
