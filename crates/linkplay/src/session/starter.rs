//! Link session starters: the background threads that radio-up, listen for or
//! dial a peer, and report progress to the UI.
//!
//! Moved from the frontend's `link_start.rs`; only `LinkPlay` transport/diag
//! modules are used here. The device feature selects the hotspot host address
//! and the real radio driver.
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Instant;

use crate::proto::v1::LinkMode;
use crate::transport::discovery::HostAdvert;
use crate::transport::hotspot::{self as link_radio, LinkRole, RadioFail};
use crate::transport::tcp::{Cancel, TcpLink, HOST_BOUND};

#[cfg(feature = "device")]
pub const HOST_ADDR: &str = "10.42.0.1";

#[cfg(not(feature = "device"))]
pub const HOST_ADDR: &str = "127.0.0.1";

pub const DEFAULT_LINK_PORT: u16 = 7211;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkTransport {
    /// The dedicated `slotlink` AP used by GBA and the existing FC path.
    Hotspot,
    /// Both handhelds stay on the user's router and meet over its LAN.
    Wifi,
}

impl LinkTransport {
    pub fn other(self) -> LinkTransport {
        match self {
            LinkTransport::Hotspot => LinkTransport::Wifi,
            LinkTransport::Wifi => LinkTransport::Hotspot,
        }
    }
}

const PORT_ENV: &str = "SLOT_LINK_PORT";

pub fn link_port() -> u16 {
    let Some(raw) = std::env::var_os(PORT_ENV) else {
        return DEFAULT_LINK_PORT;
    };
    if raw.to_str().is_some_and(|s| s.trim().is_empty()) {
        return DEFAULT_LINK_PORT;
    }
    match raw.to_str().and_then(|s| s.trim().parse::<u16>().ok()) {
        None | Some(0) => {
            eprintln!(
                "slot: {PORT_ENV}={:?} is not a port a link can meet on, using {DEFAULT_LINK_PORT}",
                raw.to_string_lossy()
            );
            DEFAULT_LINK_PORT
        }
        Some(port) => port,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStep {
    Radio,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkFail {
    Radio,
    NobodyCame,
    PeerVanished,
    Cancelled,
    /// The two ends are not the same machine, core or game. Only a Famicom
    /// link can say this: its save state has no BIOS header to disagree
    /// about, so the exchange is gated on the two ends' own identities.
    DifferentGame,
    /// Same cart, but one side is running fceumm and the other Nestopia (or
    /// snes9x/supafaust). The state blob cannot cross cores, so the pair is
    /// refused with an explicit switch-core instruction instead of a generic
    /// different-game message.
    CoreMismatch,
    /// The host started a game this device has no cart for.
    MissingRom,
    /// The other end said it has no cart for the game this one started.
    PeerMissingRom,
    /// The other end said no to switching.
    PeerDeclined,
    /// The other end cannot switch right now (read-only card, write in
    /// flight, one-cart card).
    PeerBusy,
    /// This end kept failing to open its own listener: another copy is almost
    /// certainly already hosting on the same port.
    HostBusy,
}

impl LinkStep {
    pub const ALL: [LinkStep; 2] = [LinkStep::Radio, LinkStep::Waiting];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn line(self) -> &'static str {
        match self {
            LinkStep::Radio => "正在启动无线网络",
            LinkStep::Waiting => "正在寻找另一位玩家",
        }
    }

    pub fn shown(self, warm: bool) -> LinkStep {
        match self {
            LinkStep::Radio if warm => LinkStep::Waiting,
            step => step,
        }
    }
}

impl LinkFail {
    pub const SHOWN: [LinkFail; 9] = [
        LinkFail::Radio,
        LinkFail::NobodyCame,
        LinkFail::PeerVanished,
        LinkFail::DifferentGame,
        LinkFail::CoreMismatch,
        LinkFail::MissingRom,
        LinkFail::PeerMissingRom,
        LinkFail::PeerDeclined,
        LinkFail::HostBusy,
    ];

    pub fn shown(self) -> Option<usize> {
        LinkFail::SHOWN.iter().position(|f| *f == self)
    }

    pub fn line(self) -> &'static str {
        match self {
            LinkFail::Radio => "无线网络启动失败",
            LinkFail::NobodyCame => "未找到其他玩家",
            LinkFail::PeerVanished => "对方已断开连接",
            LinkFail::Cancelled => "已取消",
            LinkFail::DifferentGame => "对方的游戏不一致",
            LinkFail::CoreMismatch => "双方核心不一致，请切换相同核心",
            LinkFail::MissingRom => "本机没有主机那张卡",
            LinkFail::PeerMissingRom => "对方没有这张卡",
            LinkFail::PeerDeclined => "对方没有切换",
            LinkFail::PeerBusy => "对方现在无法切换",
            LinkFail::HostBusy => "端口被占用：这台机器上可能已经有一个主机在等待",
        }
    }
}

pub enum LinkProgress {
    At(LinkStep),
    /// The WiFi discovery reply told us the host's mode before TCP connect.
    Host(HostAdvert),
    Ready(TcpLink),
    Failed(LinkFail),
}

/// What a Famicom room host reports while it keeps listening.
pub enum RoomProgress {
    At(LinkStep),
    /// The actual address the listener bound (useful when the port was 0 in a
    /// test, and for the host page).
    Bound(std::net::SocketAddr),
    Peer(u8, TcpLink),
    Failed(LinkFail),
}

/// A host listener that keeps accepting joiners for a four-pad room.
///
/// Unlike [`LinkStarter`], this never hands over "the" peer: it reports every
/// accepted seat until the room is closed, and a released seat can be taken
/// by the next joiner.
pub struct RoomStarter {
    rx: Receiver<RoomProgress>,
    cancel: Cancel,
    release: std::sync::mpsc::Sender<u8>,
    done: bool,
}

impl RoomStarter {
    pub fn spawn(port: u16, transport: LinkTransport) -> RoomStarter {
        match transport {
            LinkTransport::Hotspot => RoomStarter::spawn_with(
                Box::new(link_radio::up),
                Box::new(link_radio::down),
                HOST_ADDR,
                port,
            ),
            LinkTransport::Wifi => RoomStarter::spawn_wifi(port),
        }
    }

    fn spawn_wifi(port: u16) -> RoomStarter {
        let (tx, rx) = channel();
        let (release, release_rx) = channel();
        let cancel = Cancel::new();
        let flag = cancel.clone();
        std::thread::spawn(move || {
            let _ = tx.send(RoomProgress::At(LinkStep::Radio));
            crate::transport::discovery::advertise(
                port.saturating_add(1),
                flag.clone(),
                LinkMode::Room,
                4,
            );
            let _ = tx.send(RoomProgress::At(LinkStep::Waiting));
            run_room_listener(tx, flag, release_rx, "0.0.0.0", port, Box::new(|| {}));
        });
        RoomStarter {
            rx,
            cancel,
            release,
            done: false,
        }
    }

    /// Testable host starter: `radio_up`/`radio_down` stand in for the real
    /// AP script and `addr` lets a test bind the loopback interface.
    pub fn spawn_with(
        mut radio_up: RadioUp,
        mut radio_down: RadioDown,
        addr: &str,
        port: u16,
    ) -> RoomStarter {
        let (tx, rx) = channel();
        let (release, release_rx) = channel();
        let cancel = Cancel::new();
        let flag = cancel.clone();
        let addr = addr.to_string();
        std::thread::spawn(move || {
            let _ = tx.send(RoomProgress::At(LinkStep::Radio));
            if let Err(error) = radio_up(LinkRole::Host, &flag) {
                let fail = match error {
                    RadioFail::NoHost => LinkFail::NobodyCame,
                    RadioFail::Cancelled => LinkFail::Cancelled,
                    RadioFail::Radio(_) => LinkFail::Radio,
                };
                radio_down();
                let _ = tx.send(RoomProgress::Failed(fail));
                return;
            }
            let _ = tx.send(RoomProgress::At(LinkStep::Waiting));
            run_room_listener(tx, flag, release_rx, &addr, port, radio_down);
        });
        RoomStarter {
            rx,
            cancel,
            release,
            done: false,
        }
    }

    pub fn poll(&mut self) -> Option<RoomProgress> {
        if self.done {
            return None;
        }
        match self.rx.try_recv() {
            Ok(progress) => {
                if matches!(progress, RoomProgress::Failed(_)) {
                    self.done = true;
                }
                Some(progress)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.done = true;
                Some(RoomProgress::Failed(LinkFail::PeerVanished))
            }
        }
    }

    /// Let the next joiner take a seat whose socket has closed.
    pub fn release(&self, seat: u8) {
        let _ = self.release.send(seat);
    }

    pub fn cancel(&mut self) {
        crate::diag::debug("room starter: cancelled explicitly");
        self.done = true;
        self.cancel.cancel();
    }
}

impl Drop for RoomStarter {
    fn drop(&mut self) {
        crate::diag::debug("room starter: dropped");
        self.cancel.cancel();
    }
}

fn run_room_listener(
    tx: std::sync::mpsc::Sender<RoomProgress>,
    cancel: Cancel,
    release: Receiver<u8>,
    addr: &str,
    port: u16,
    mut radio_down: RadioDown,
) {
    let mut listener = match crate::transport::tcp::RoomListener::bind(addr, port) {
        Ok(listener) => listener,
        Err(error) => {
            crate::diag::warn(format!("room listener failed addr={addr}:{port}: {error}"));
            let _ = tx.send(RoomProgress::Failed(LinkFail::Radio));
            radio_down();
            return;
        }
    };
    let _ = tx.send(RoomProgress::Bound(listener.local_addr()));
    loop {
        while let Ok(seat) = release.try_recv() {
            listener.release(seat);
        }
        if cancel.is_cancelled() {
            break;
        }
        match listener.accept() {
            Ok(Some((seat, link))) => {
                if tx.send(RoomProgress::Peer(seat, link)).is_err() {
                    break;
                }
            }
            Ok(None) => {}
            Err(error) => {
                crate::diag::warn(format!("room accept failed: {error}"));
                let _ = tx.send(RoomProgress::Failed(LinkFail::PeerVanished));
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    radio_down();
}

fn classify(e: &std::io::Error) -> LinkFail {
    match e.kind() {
        std::io::ErrorKind::Interrupted => LinkFail::Cancelled,
        std::io::ErrorKind::TimedOut => LinkFail::NobodyCame,
        _ => LinkFail::PeerVanished,
    }
}

type RadioUp = Box<dyn FnMut(LinkRole, &Cancel) -> Result<(), RadioFail> + Send>;
type RadioDown = Box<dyn FnMut() + Send>;
type Socket = Box<dyn FnMut(u16, &Cancel) -> std::io::Result<TcpLink> + Send>;

pub struct LinkStarter {
    rx: Receiver<LinkProgress>,
    cancel: Cancel,
    done: bool,
}

impl LinkStarter {
    pub fn spawn(role: LinkRole, port: u16) -> LinkStarter {
        LinkStarter::spawn_with(
            Box::new(link_radio::up),
            Box::new(link_radio::down),
            role,
            port,
            Box::new(move |port, cancel| match role {
                LinkRole::Host => TcpLink::host_until(HOST_ADDR, port, HOST_BOUND, cancel),
                LinkRole::Join => TcpLink::join_until(HOST_ADDR, port, HOST_BOUND, cancel),
            }),
        )
    }

    /// Hotspot mode keeps the existing AP/TCP path; Wi-Fi mode skips the AP
    /// script and discovers the host on the home LAN instead.
    pub fn spawn_transport(role: LinkRole, port: u16, transport: LinkTransport) -> LinkStarter {
        match transport {
            LinkTransport::Hotspot => LinkStarter::spawn(role, port),
            LinkTransport::Wifi => LinkStarter::spawn_wifi(role, port),
        }
    }

    fn spawn_wifi(role: LinkRole, port: u16) -> LinkStarter {
        let (tx, rx) = channel();
        let cancel = Cancel::new();
        let flag = cancel.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            crate::diag::debug(format!(
                "link wifi role={role:?} port={port} discovery_port={}",
                port.saturating_add(1)
            ));
            let _ = tx.send(LinkProgress::At(LinkStep::Radio));
            let host = if role == LinkRole::Host {
                crate::transport::discovery::advertise(
                    port.saturating_add(1),
                    flag.clone(),
                    LinkMode::Pair,
                    2,
                );
                None
            } else {
                let Some((ip, advert)) =
                    crate::transport::discovery::discover(port.saturating_add(1), &flag)
                else {
                    let fail = if flag.is_cancelled() {
                        LinkFail::Cancelled
                    } else {
                        LinkFail::NobodyCame
                    };
                    crate::diag::warn(format!(
                        "link wifi role={role:?}: no host after {} ms",
                        started.elapsed().as_millis()
                    ));
                    let _ = tx.send(LinkProgress::Failed(fail));
                    return;
                };
                crate::diag::debug(format!(
                    "link wifi role={role:?}: host={ip} mode={:?} capacity={} after {} ms",
                    advert.mode,
                    advert.capacity,
                    started.elapsed().as_millis()
                ));
                let _ = tx.send(LinkProgress::Host(advert));
                Some(ip)
            };
            let _ = tx.send(LinkProgress::At(LinkStep::Waiting));
            let result = match (role, host) {
                (LinkRole::Host, _) => TcpLink::host_until("0.0.0.0", port, HOST_BOUND, &flag),
                (LinkRole::Join, Some(ip)) => {
                    TcpLink::join_until(&ip.to_string(), port, HOST_BOUND, &flag)
                }
                (LinkRole::Join, None) => unreachable!("join must have a discovered host"),
            };
            match result {
                Ok(link) => {
                    if tx.send(LinkProgress::Ready(link)).is_err() {
                        crate::diag::warn("link wifi: nobody left to hand the link to");
                    }
                }
                Err(error) => {
                    let fail = if flag.is_cancelled() {
                        LinkFail::Cancelled
                    } else {
                        classify(&error)
                    };
                    crate::diag::warn(format!(
                        "link wifi role={role:?} socket failed after {} ms: {error} => {fail:?}",
                        started.elapsed().as_millis()
                    ));
                    let _ = tx.send(LinkProgress::Failed(fail));
                }
            }
        });
        LinkStarter {
            rx,
            cancel,
            done: false,
        }
    }

    pub fn spawn_with(
        mut radio_up: RadioUp,
        mut radio_down: RadioDown,
        role: LinkRole,
        port: u16,
        mut socket: Socket,
    ) -> LinkStarter {
        let (tx, rx) = channel();
        let cancel = Cancel::new();
        let flag = cancel.clone();
        let started = Instant::now();
        std::thread::spawn(move || {
            crate::diag::debug(format!(
                "start role={:?} addr={HOST_ADDR} port={port} radio_bound={}s",
                role,
                HOST_BOUND.as_secs()
            ));
            let _ = tx.send(LinkProgress::At(LinkStep::Radio));
            if let Err(e) = radio_up(role, &flag) {
                let fail = match &e {
                    RadioFail::NoHost => LinkFail::NobodyCame,
                    RadioFail::Cancelled => LinkFail::Cancelled,
                    RadioFail::Radio(why) => {
                        crate::diag::warn(format!(
                            "radio failed role={role:?} after {} ms: {why}",
                            started.elapsed().as_millis()
                        ));
                        LinkFail::Radio
                    }
                };
                if !matches!(e, RadioFail::Radio(_)) {
                    crate::diag::debug(format!(
                        "radio stopped role={role:?}: {fail:?} after {} ms",
                        started.elapsed().as_millis()
                    ));
                }
                radio_down();
                let _ = tx.send(LinkProgress::Failed(fail));
                return;
            }
            let _ = tx.send(LinkProgress::At(LinkStep::Waiting));
            crate::diag::debug(format!(
                "waiting role={role:?} addr={HOST_ADDR}:{port} after {} ms",
                started.elapsed().as_millis()
            ));
            match socket(port, &flag) {
                Ok(link) => {
                    crate::diag::debug(format!(
                        "peer connected role={role:?} addr={HOST_ADDR}:{port} after {} ms",
                        started.elapsed().as_millis()
                    ));
                    if tx.send(LinkProgress::Ready(link)).is_err() {
                        crate::diag::warn(format!(
                            "peer connected role={role:?} but nobody left to hand it to"
                        ));
                        radio_down();
                    }
                }
                Err(e) => {
                    let fail = classify(&e);
                    crate::diag::warn(format!(
                        "socket failed role={role:?} addr={HOST_ADDR}:{port} after {} ms: {e} ({:?}) => {fail:?}",
                        started.elapsed().as_millis(),
                        e.kind()
                    ));
                    radio_down();
                    let _ = tx.send(LinkProgress::Failed(fail));
                }
            }
        });
        LinkStarter {
            rx,
            cancel,
            done: false,
        }
    }

    pub fn poll(&mut self) -> Option<LinkProgress> {
        if self.done {
            return None;
        }
        match self.rx.try_recv() {
            Ok(progress) => {
                self.done = matches!(progress, LinkProgress::Ready(_) | LinkProgress::Failed(_));
                Some(progress)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.done = true;
                crate::diag::warn("link starter channel disconnected; treating as peer vanished");
                Some(LinkProgress::Failed(LinkFail::PeerVanished))
            }
        }
    }

    pub fn cancel(&mut self) {
        crate::diag::debug("cancel requested");
        self.cancel.cancel();
    }
}

impl Drop for LinkStarter {
    fn drop(&mut self) {
        if !self.done {
            crate::diag::debug("starter dropped before it finished; cancelling");
        }
        self.cancel.cancel();
    }
}

#[cfg(test)]
mod port_tests {
    use super::*;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn a_slow_join_has_enough_time_to_reach_the_host() {
        assert_eq!(HOST_BOUND, std::time::Duration::from_secs(60));
    }

    #[test]
    fn unset_means_the_number_both_devices_already_agree_on() {
        let _g = lock();
        std::env::remove_var(PORT_ENV);
        assert_eq!(link_port(), DEFAULT_LINK_PORT);
    }

    #[test]
    fn a_port_in_the_environment_wins() {
        let _g = lock();
        std::env::set_var(PORT_ENV, "7300");
        assert_eq!(link_port(), 7300);
        std::env::remove_var(PORT_ENV);
    }

    #[test]
    fn a_padded_port_is_still_a_port() {
        let _g = lock();
        std::env::set_var(PORT_ENV, "  7300 ");
        assert_eq!(link_port(), 7300);
        std::env::remove_var(PORT_ENV);
    }

    #[test]
    fn a_value_that_is_not_a_port_falls_back() {
        let _g = lock();
        for bad in ["banana", "-1", "70000", "7300x"] {
            std::env::set_var(PORT_ENV, bad);
            assert_eq!(
                link_port(),
                DEFAULT_LINK_PORT,
                "{bad:?} should not be taken"
            );
        }
        std::env::remove_var(PORT_ENV);
    }

    #[test]
    fn an_empty_value_is_an_unset_value() {
        let _g = lock();
        std::env::set_var(PORT_ENV, "   ");
        assert_eq!(link_port(), DEFAULT_LINK_PORT);
        std::env::remove_var(PORT_ENV);
    }

    #[test]
    fn zero_is_refused_even_though_it_parses() {
        let _g = lock();
        std::env::set_var(PORT_ENV, "0");
        assert_eq!(link_port(), DEFAULT_LINK_PORT);
        std::env::remove_var(PORT_ENV);
    }
}

#[cfg(test)]
mod room_tests {
    use super::*;
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    fn wait_bound(starter: &mut RoomStarter) -> u16 {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match starter.poll() {
                Some(RoomProgress::Bound(addr)) => return addr.port(),
                Some(RoomProgress::Failed(fail)) => panic!("room failed: {fail:?}"),
                Some(RoomProgress::At(_)) | Some(RoomProgress::Peer(..)) | None => {}
            }
            assert!(Instant::now() < deadline, "the room never bound");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_peer(starter: &mut RoomStarter) -> (u8, TcpLink) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match starter.poll() {
                Some(RoomProgress::Peer(seat, link)) => return (seat, link),
                Some(RoomProgress::Failed(fail)) => panic!("room failed: {fail:?}"),
                Some(RoomProgress::At(_)) | Some(RoomProgress::Bound(_)) | None => {}
            }
            assert!(Instant::now() < deadline, "no joiner arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_room_starter_accepts_three_and_reuses_a_released_seat() {
        let mut starter =
            RoomStarter::spawn_with(Box::new(|_, _| Ok(())), Box::new(|| {}), "127.0.0.1", 0);
        let port = wait_bound(&mut starter);

        let mut clients = Vec::new();
        for expected in 1..=3u8 {
            clients.push(TcpStream::connect(("127.0.0.1", port)).expect("client"));
            let (seat, link) = wait_peer(&mut starter);
            assert_eq!(seat, expected);
            drop(link);
        }

        starter.release(2);
        clients.push(TcpStream::connect(("127.0.0.1", port)).expect("replacement"));
        let (seat, link) = wait_peer(&mut starter);
        assert_eq!(seat, 2, "the released seat was not reused");
        drop(link);
        starter.cancel();
    }
}

#[cfg(test)]
mod step_tests {
    use super::*;

    #[test]
    fn a_warm_radio_captions_the_first_step_as_the_search() {
        assert_eq!(LinkStep::Radio.shown(true), LinkStep::Waiting);
        assert_eq!(LinkStep::Radio.shown(true).line(), "正在寻找另一位玩家");
    }

    #[test]
    fn a_cold_radio_still_says_it_is_bringing_the_radio_up() {
        assert_eq!(LinkStep::Radio.shown(false), LinkStep::Radio);
        assert_eq!(LinkStep::Radio.shown(false).line(), "正在启动无线网络");
    }

    #[test]
    fn the_socket_step_says_the_same_thing_in_both_states() {
        assert_eq!(LinkStep::Waiting.shown(true), LinkStep::Waiting);
        assert_eq!(LinkStep::Waiting.shown(false), LinkStep::Waiting);
    }

    #[test]
    fn every_sentence_a_step_can_show_is_still_one_of_the_faces() {
        for warm in [true, false] {
            for step in LinkStep::ALL {
                assert!(
                    LinkStep::ALL.contains(&step.shown(warm)),
                    "{step:?} at warm={warm} shows a sentence with no face uploaded for it"
                );
            }
        }
    }
}
