//! Same-Wi-Fi link discovery.
//!
//! In `Hotspot` mode the host creates the `slotlink` AP and the peer joins it,
//! so the host address is always `10.42.0.1`.  In `Wifi` mode both handhelds
//! stay on the user's router; the host listens on all interfaces and answers a
//! small UDP broadcast so the joiner can find its LAN address.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use crate::cable::{LinkMode, LINK_PROTOCOL_VERSION};
use crate::link_net::Cancel;

const MAGIC: &[u8] = b"SLOTLINK?";
const REPLY: &[u8] = b"SLOTLINK!";
const POLL_MS: u64 = 120;
const BROADCAST_EVERY: Duration = Duration::from_millis(500);
// Three machines can join one room; the third one may start its search while
// the host is still wiring the first two, so the window has to be generous.
const DISCOVERY_BOUND: Duration = Duration::from_secs(20);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HostAdvert {
    pub mode: LinkMode,
    pub capacity: u8,
}

fn mode_byte(mode: LinkMode) -> u8 {
    match mode {
        LinkMode::Pair => 0,
        LinkMode::Room => 1,
    }
}

fn mode_from_byte(byte: u8) -> Option<LinkMode> {
    match byte {
        0 => Some(LinkMode::Pair),
        1 => Some(LinkMode::Room),
        _ => None,
    }
}

/// The host address and its mode/capacity. The source address of the UDP
/// reply is used, not anything in the packet, so a multi-homed host still
/// answers with the interface the joiner can reach.
pub fn discover(port: u16, cancel: &Cancel) -> Option<(Ipv4Addr, HostAdvert)> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.set_broadcast(true).ok()?;
    socket
        .set_read_timeout(Some(Duration::from_millis(POLL_MS)))
        .ok()?;
    let target = SocketAddr::from((Ipv4Addr::BROADCAST, port));
    let started = Instant::now();
    let mut next_send = Instant::now();
    let mut buf = [0u8; 64];
    loop {
        if cancel.is_cancelled() || started.elapsed() >= DISCOVERY_BOUND {
            return None;
        }
        if Instant::now() >= next_send {
            let _ = socket.send_to(MAGIC, target);
            next_send = Instant::now() + BROADCAST_EVERY;
        }
        match socket.recv_from(&mut buf) {
            Ok((len, from)) if len == REPLY.len() + 3 && buf.starts_with(REPLY) => {
                if buf[REPLY.len()] != LINK_PROTOCOL_VERSION {
                    continue;
                }
                let Some(mode) = mode_from_byte(buf[REPLY.len() + 1]) else {
                    continue;
                };
                if let std::net::IpAddr::V4(ip) = from.ip() {
                    return Some((
                        ip,
                        HostAdvert {
                            mode,
                            capacity: buf[REPLY.len() + 2],
                        },
                    ));
                }
            }
            _ => {}
        }
    }
}

/// Spawn a tiny UDP responder. It stops when `cancel` is set; the TCP host
/// listener owns the same cancel flag, so the advertiser dies with the link.
pub fn advertise(port: u16, cancel: Cancel, mode: LinkMode, capacity: u8) {
    let reply = [
        REPLY,
        &[LINK_PROTOCOL_VERSION, mode_byte(mode), capacity],
    ]
    .concat();
    std::thread::spawn(move || {
        // A host that is being re-armed can briefly overlap the previous
        // advertiser thread; its UDP socket may not have noticed the cancel
        // yet.  Retry the bind for a moment instead of giving up and leaving
        // the joiner without discovery.
        let deadline = Instant::now() + Duration::from_secs(2);
        let socket = loop {
            match UdpSocket::bind(("0.0.0.0", port)) {
                Ok(socket) => break socket,
                Err(_) if !cancel.is_cancelled() && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => {
                    crate::link_log::warn(format!(
                        "link wifi: discovery port {port} unavailable"
                    ));
                    return;
                }
            }
        };
        let _ = socket.set_read_timeout(Some(Duration::from_millis(POLL_MS)));
        crate::link_log::debug(format!("link wifi: advertising on udp {port}"));
        let mut replies = 0u32;
        let mut buf = [0u8; 64];
        while !cancel.is_cancelled() {
            let Ok((len, from)) = socket.recv_from(&mut buf) else {
                continue;
            };
            if len == MAGIC.len() && &buf[..len] == MAGIC {
                replies += 1;
                crate::link_log::debug(format!(
                    "link wifi: discovery reply {replies} to {from}"
                ));
                let _ = socket.send_to(&reply, from);
            }
        }
        crate::link_log::debug(format!(
            "link wifi: advertiser on udp {port} stopped after {replies} replies"
        ));
    });
}
