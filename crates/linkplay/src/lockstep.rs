//! `LockstepEngine` — the V1 pair engine implementing [`Engine`] over a
//! [`Channel`] and the [`Cable`] lockstep state machine.
//!
//! Scope: one host (`player == 0`, P1) and one joiner (`player == 1`, P2)
//! speaking LinkPlay Protocol V1. The engine owns the handshake:
//! - host: sends its `HELLO` (single-machine pairing), serialises the console
//!   through `Host::save_state` (plus optional battery save), sends the state
//!   in `STATE` chunks, keeps them for resend until the joiner answers `READY`;
//! - joiner: sends its `HELLO`, waits for the complete state, restores it
//!   through `Host::load_state`/`load_save_ram`, primes the cable and sends
//!   `READY`;
//! - both: exchange `MASK` frames each tick, answer `PING` with `PONG`, and
//!   return `Step::RunFrame` only when both masks for the current frame are
//!   known (then advance). A repeated state transfer restarts from chunk 0.
//!
//! Rooms (4 seats / roster) are not handled here yet; the frontend's session
//! glue still drives rooms until P4's `Session` facade is wired.

use std::time::{Duration, Instant};

use crate::engine::{
    EndReason, Engine, Event, FrameInput, Host, LeaveReason, PauseReason, Phase, SeatStatus,
    Status, Step, WaitReason,
};
use crate::input::{decode_mask, ButtonMask};
use crate::proto::v1::*;
use crate::sync::lockstep::{Cable, Pairing};
use crate::transport::{Channel, NETPACKET_RELIABLE};

/// How many ticks the host waits for READY before repeating the state chunks.
pub const STATE_RESEND_TICKS: u32 = 30;
/// With progress-aware resend: how long the socket may stop writing before
/// the host repeats the state chunks.
pub const STATE_RESEND_AFTER: Duration = Duration::from_secs(3);
/// With progress-aware resend: at most this many repeats per hand-over.
pub const STATE_RESEND_MAX: u8 = 4;
/// How many ticks without the peer's HELLO before repeating our own.
pub const HELLO_RESEND_TICKS: u32 = 30;

pub struct LockstepEngine {
    player: u8,
    cable: Cable,
    pairing: Pairing,
    wire: Option<Box<dyn Channel>>,
    hello: Option<Hello>,
    hello_sent: bool,
    state_sent: bool,
    waiting_state_ticks: u32,
    /// Frontend worker behaviour: repeat state chunks only when a fully
    /// written hand-over stops making write progress.
    progress_resend: bool,
    state_resends: u8,
    state_written_base: u64,
    state_written_seen: u64,
    state_progress_at: Instant,
    ended: Option<EndReason>,
    resyncs: u32,
    playing_announced: bool,
    /// Session/control frames received from the peer for the frontend's
    /// session layer (never lockstep traffic).
    session_frames: Vec<Vec<u8>>,
    /// When anything was last heard from the peer.
    last_heard: Instant,
    /// End as Lost when the peer is silent this long; None disables it.
    silence: Option<Duration>,
    /// Host only: after a re-arm, masks from the previous lockstep generation
    /// can still arrive before the joiner's new READY; drop them until then.
    ignore_masks: bool,
    /// When true (default) RESYNC re-arms the pair inside the engine. When
    /// false the engine only reports the pause; the frontend's session layer
    /// detaches the cable and re-attaches from a fresh state (legacy flow).
    auto_rearm: bool,
    /// Ticks spent waiting for the peer's HELLO, for periodic re-sends.
    hello_wait_ticks: u32,
}

impl LockstepEngine {
    /// A pair engine. `player` is 0 for the host (P1) and 1 for the joiner (P2);
    /// its local mask is taken from `Host::poll_input()[player]`.
    pub fn pair(player: u8, pairing: Pairing) -> Self {
        let hello = match pairing {
            Pairing::SingleMachine(hello) => Some(hello),
            Pairing::PairedGba => None,
        };
        LockstepEngine {
            player,
            cable: Cable::new(player, pairing),
            pairing,
            wire: None,
            hello,
            hello_sent: false,
            state_sent: false,
            waiting_state_ticks: 0,
            progress_resend: false,
            state_resends: 0,
            state_written_base: 0,
            state_written_seen: 0,
            state_progress_at: Instant::now(),
            ended: None,
            resyncs: 0,
            playing_announced: false,
            session_frames: Vec::new(),
            last_heard: Instant::now(),
            silence: None,
            ignore_masks: false,
            auto_rearm: true,
            hello_wait_ticks: 0,
        }
    }

    /// Give the engine its transport. Before this the engine reports
    /// `Waiting(Connecting)`.
    pub fn attach(&mut self, wire: Box<dyn Channel>) {
        self.wire = Some(wire);
        self.last_heard = Instant::now();
    }

    /// End as `EndReason::Lost` when nothing has been heard from the peer for
    /// `timeout`. `None` (the default) disables the check. Any inbound frame
    /// refreshes the timer; the host should call this once the session layer
    /// has decided on its heartbeat policy.
    pub fn set_silence_timeout(&mut self, timeout: Option<Duration>) {
        self.silence = timeout;
    }

    /// Choose how RESYNC is handled: `true` (default) re-arms the pair inside
    /// the engine; `false` reports `Step::Paused(PauseReason::Resync)` and
    /// leaves the cable untouched for the frontend to detach/re-attach, and
    /// surfaces received RESYNC frames through `take_session_frames()`.
    pub fn set_auto_rearm(&mut self, enabled: bool) {
        self.auto_rearm = enabled;
    }

    /// Use the frontend worker's progress-aware state resend: the host only
    /// repeats the chunks after all of them have been written and the socket
    /// has then made no write progress for [`STATE_RESEND_AFTER`] (at most
    /// [`STATE_RESEND_MAX`] repeats). Off by default (tick-based resend).
    pub fn set_progress_aware_state_resend(&mut self, enabled: bool) {
        self.progress_resend = enabled;
    }

    /// State bytes accepted by the cable so far (hand-over progress).
    pub fn state_bytes_in(&self) -> u64 {
        self.cable.state_bytes_in()
    }

    /// Frames accepted by the cable so far.
    pub fn frames_in(&self) -> u64 {
        self.cable.frames_in()
    }

    /// Whether the cable is ready to run locked frames.
    pub fn armed(&self) -> bool {
        self.cable.armed()
    }

    pub fn primed(&self) -> bool {
        self.cable.primed()
    }

    pub fn peer_ready(&self) -> bool {
        self.cable.peer_ready()
    }

    /// What the peer announced in its HELLO, once received.
    pub fn peer_hello(&self) -> Option<Hello> {
        self.cable.peer_hello()
    }

    pub fn stalled(&self) -> u32 {
        self.cable.stalled()
    }

    /// When anything was last heard from the peer.
    pub fn last_heard(&self) -> Instant {
        self.last_heard
    }

    /// Session/control frames the peer sent that are not lockstep traffic:
    /// `LINK_MODE`, `LINK_JOIN`, `SEAT`, `SEAT_LOST`, `GAME_START`,
    /// `GAME_REFUSE`, `TIME_SYNC`, `ROSTER`, `NAME`, room controls, `SIG`
    /// and received `PONG`s. `PING`, `GAME_END` and `RESYNC` are handled
    /// by the engine itself (`RESYNC` re-arms the pair from frame 0). Draining this queue hands the frames to the session
    /// layer; it does not affect lockstep.
    pub fn take_session_frames(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.session_frames)
    }

    /// Send one raw session/control frame over the attached wire. Returns
    /// `false` when there is no open wire to send it on.
    pub fn send_control(&mut self, buf: &[u8]) -> bool {
        match self.wire.as_mut() {
            Some(wire) if !wire.is_closed() => {
                wire.send(NETPACKET_RELIABLE, buf);
                true
            }
            _ => false,
        }
    }

    pub fn frame(&self) -> u64 {
        self.cable.frame()
    }

    pub fn pairing(&self) -> Pairing {
        self.pairing
    }

    pub fn player(&self) -> u8 {
        self.player
    }

    /// Hand the transport back to the frontend (session detach / reconnect).
    /// The engine no longer owns or closes the wire after this.
    pub fn take_wire(&mut self) -> Option<Box<dyn Channel>> {
        self.wire.take()
    }

    /// Bytes the attached transport reports it has written to the socket.
    /// Zero when detached or when the channel cannot tell.
    pub fn wire_state_bytes_out(&self) -> u64 {
        self.wire
            .as_ref()
            .map(|wire| wire.state_bytes_out())
            .unwrap_or(0)
    }

    /// Whether the peer closed the attached wire.
    pub fn wire_is_closed(&self) -> bool {
        self.wire.as_ref().is_some_and(|wire| wire.is_closed())
    }

    /// Whether the peer sent its end-of-session marker on the attached wire.
    pub fn wire_peer_ended(&self) -> bool {
        self.wire.as_ref().is_some_and(|wire| wire.peer_ended())
    }

    /// Throw away the current lockstep generation and wait for a fresh state
    /// hand-over from frame 0. The host serialises again on its next tick.
    fn rearm(&mut self) {
        self.cable = Cable::new_at_frame(self.player, self.pairing, 0);
        self.hello_sent = false;
        self.state_sent = false;
        self.waiting_state_ticks = 0;
        self.playing_announced = false;
        self.hello_wait_ticks = 0;
    }

    fn send(&mut self, buf: &[u8]) {
        if let Some(wire) = self.wire.as_mut() {
            wire.send(NETPACKET_RELIABLE, buf);
        }
    }

    fn finish(&mut self, host: &mut dyn Host, reason: EndReason) -> Step {
        self.ended = Some(reason);
        host.on_event(&Event::Phase(Phase::Ended));
        Step::Ended(reason)
    }

    fn pump(&mut self, host: &mut dyn Host) -> Option<Step> {
        let mut inbox = Vec::new();
        if let Some(wire) = self.wire.as_mut() {
            while let Some(buf) = wire.try_recv() {
                inbox.push(buf);
            }
        }
        if !inbox.is_empty() {
            self.last_heard = Instant::now();
        }
        for buf in inbox {
            if is_ping(&buf) {
                self.send(&pong_packet());
                continue;
            }
            if buf.first() == Some(&KIND_GAME_END) {
                let step = self.finish(host, EndReason::PeerLeft);
                return Some(step);
            }
            if is_resync(&buf) {
                if self.auto_rearm {
                    // The peer lost frame lockstep: both ends start over from
                    // the host's fresh state at frame 0. Frames after RESYNC on
                    // the stream belong to the new generation (processed below).
                    self.rearm();
                    // Old-generation masks may arrive after RESYNC on a
                    // reordering wire. Both ends drop masks until the new
                    // generation is ready: the host until the joiner's READY,
                    // the joiner until it has restored the fresh state.
                    self.ignore_masks = true;
                } else {
                    // Legacy flow: let the session layer detach and re-attach.
                    self.session_frames.push(buf);
                }
                continue;
            }
            let stale_generation = if self.player == 0 {
                !self.cable.peer_ready()
            } else {
                !self.cable.primed()
            };
            if self.ignore_masks && stale_generation && decode_mask(&buf).is_some() {
                // A mask from the previous generation (sent before its sender
                // saw RESYNC) must not leak into the new one.
                continue;
            }
            if is_sig(&buf) || is_control(&buf) {
                // Session-layer traffic: surface it to the frontend instead
                // of letting the cable decoder drop it.
                self.session_frames.push(buf);
                continue;
            }
            self.cable.accept(&buf);
            if self.player != 0 {
                if let Some(payload) = self.cable.take_state() {
                    let (cart, sav) = match self.pairing {
                        Pairing::PairedGba => (payload, None),
                        Pairing::SingleMachine(_) => {
                            let Some((cart, sav)) = decode_single_payload(&payload) else {
                                let step = self.finish(host, EndReason::Error);
                                return Some(step);
                            };
                            (cart, sav)
                        }
                    };
                    if host.load_state(&cart).is_err() {
                        let step = self.finish(host, EndReason::Error);
                        return Some(step);
                    }
                    if let Some(sav) = sav {
                        if !sav.is_empty() && host.load_save_ram(&sav).is_err() {
                            let step = self.finish(host, EndReason::Error);
                            return Some(step);
                        }
                    }
                    self.cable.prime();
                    self.send(&ready_packet());
                }
            }
        }
        None
    }
}

impl Engine for LockstepEngine {
    fn tick(&mut self, host: &mut dyn Host) -> Step {
        if let Some(reason) = self.ended {
            return Step::Ended(reason);
        }
        let Some(wire) = self.wire.as_ref() else {
            return Step::Waiting(WaitReason::Connecting);
        };
        if wire.is_closed() || wire.peer_ended() {
            return self.finish(host, EndReason::PeerLeft);
        }
        if let Some(step) = self.pump(host) {
            return step;
        }
        if let Some(limit) = self.silence {
            if self.last_heard.elapsed() >= limit {
                return self.finish(host, EndReason::Lost);
            }
        }

        // 1. Identity first (single-machine pairing needs the peer's HELLO).
        if !self.hello_sent {
            if let Some(hello) = self.hello {
                self.send(&hello_packet(hello));
            }
            self.hello_sent = true;
        } else if let Some(hello) = self.hello {
            // Repeat our HELLO until we have proof the peer heard it: on a
            // lossy wire our own HELLO (or the peer's) may be the one lost,
            // and the peer cannot step until it hears ours. Hearing the peer
            // or being armed is not proof of that; the first real input mask
            // is — the seeded idle window is all a peer may run without our
            // HELLO, so having advanced past the seeded frames (frame > DELAY)
            // means the peer is really running with us. Then repetition stops.
            let peer_is_running = self.cable.frame() > DELAY;
            if self.cable.peer_hello().is_none() || !self.cable.armed() || !peer_is_running {
                self.hello_wait_ticks = self.hello_wait_ticks.saturating_add(1);
                if self.hello_wait_ticks.is_multiple_of(HELLO_RESEND_TICKS) {
                    self.send(&hello_packet(hello));
                }
            }
        }

        // 2. The host serialises its console once and hands the state over.
        if self.player == 0 && !self.state_sent {
            let cart = match host.save_state() {
                Ok(cart) => cart,
                Err(_) => return self.finish(host, EndReason::Error),
            };
            // Wire framing is pairing-dependent (matching V1): a SingleMachine
            // hand-over wraps state + optional SRAM in a single payload; a
            // PairedGba hand-over sends the raw (already paired) state.
            let payload = match self.pairing {
                Pairing::PairedGba => cart,
                Pairing::SingleMachine(_) => {
                    let sav = host.save_ram();
                    single_payload(&cart, sav.as_deref())
                }
            };
            self.state_written_base = self.wire_state_bytes_out();
            self.state_written_seen = self.state_written_base;
            self.state_progress_at = Instant::now();
            self.state_resends = 0;
            let packets = state_packets(&payload);
            self.cable.remember_state(packets.clone());
            for packet in &packets {
                self.send(packet);
            }
            self.state_sent = true;
        }

        if !self.cable.may_run() {
            return Step::Waiting(WaitReason::Handshake);
        }

        // 3. Wait until the peer has our state and said READY; the host repeats
        // the chunks periodically so a slow joiner is never left at chunk 0.
        if !self.cable.armed() {
            if self.player == 0 {
                if self.progress_resend {
                    let written = self.wire_state_bytes_out();
                    if written != self.state_written_seen {
                        self.state_written_seen = written;
                        self.state_progress_at = Instant::now();
                    }
                    let total: u64 = self
                        .cable
                        .state_packets_to_resend()
                        .iter()
                        .map(|packet| packet.len() as u64)
                        .sum();
                    let first_send_done =
                        total > 0 && written.saturating_sub(self.state_written_base) >= total;
                    if first_send_done
                        && !self.cable.peer_ready()
                        && self.state_resends < STATE_RESEND_MAX
                        && self.state_progress_at.elapsed() >= STATE_RESEND_AFTER
                    {
                        let resend: Vec<Vec<u8>> = self.cable.state_packets_to_resend().to_vec();
                        for packet in &resend {
                            self.send(packet);
                        }
                        self.state_resends = self.state_resends.saturating_add(1);
                        self.state_progress_at = Instant::now();
                    }
                } else {
                    self.waiting_state_ticks = self.waiting_state_ticks.saturating_add(1);
                    if self.waiting_state_ticks.is_multiple_of(STATE_RESEND_TICKS) {
                        let resend: Vec<Vec<u8>> = self.cable.state_packets_to_resend().to_vec();
                        for packet in &resend {
                            self.send(packet);
                        }
                    }
                }
            }
            return Step::Waiting(WaitReason::PeerState);
        }

        // 4. Lockstep: sample our next mask, send it, run when both are known.
        let pads = host.poll_input();
        let packet = self.cable.sample(pads[self.player as usize]);
        self.send(&packet);
        if let Some(step) = self.pump(host) {
            return step;
        }

        if let Some((p1, p2)) = self.cable.ready() {
            let frame = self.cable.frame();
            self.cable.advance();
            let pads = [p1, p2, ButtonMask::default(), ButtonMask::default()];
            if !self.playing_announced {
                self.playing_announced = true;
                host.on_event(&Event::Phase(Phase::Playing));
            }
            return Step::RunFrame(FrameInput { frame, pads });
        }
        // Hand the peer the masks it may have missed inside the delay window:
        // one lost frame inside the window is recoverable by repetition.
        let stalled_at = self.cable.frame();
        for offset in 0..=DELAY {
            if let Some(packet) = self.cable.peek_mask(stalled_at + offset) {
                self.send(&packet);
            }
        }
        self.cable.stall();
        let stalls = self.cable.stalled();
        // Only the host asks for a re-arm, and only once per cable generation.
        // Past the delay window no mask repetition can fix the frame skew, so
        // both ends restart from the host's fresh state at frame 0.
        if self.player == 0 && stalls == RESYNC_AFTER && self.cable.request_resync() {
            self.send(&resync_packet());
            self.resyncs = self.resyncs.saturating_add(1);
            host.on_event(&Event::Resynced {
                from_frame: stalled_at,
            });
            if self.auto_rearm {
                self.rearm();
                self.ignore_masks = true;
            }
            return Step::Paused(PauseReason::Resync {
                from_frame: stalled_at,
            });
        }
        if !self.auto_rearm && stalls >= QUIET_FRAMES {
            return self.finish(host, EndReason::Lost);
        }
        Step::Waiting(WaitReason::PeerInput)
    }

    fn status(&self) -> Status {
        let phase = match self.ended {
            Some(_) => Phase::Ended,
            None => {
                if self.cable.armed() {
                    Phase::Playing
                } else if self.cable.primed() {
                    Phase::Lobby
                } else {
                    Phase::Handshake
                }
            }
        };
        Status {
            phase,
            frame: self.cable.frame(),
            seats: vec![
                SeatStatus {
                    seat: 0,
                    name: String::new(),
                    rtt_ms: None,
                },
                SeatStatus {
                    seat: 1,
                    name: String::new(),
                    rtt_ms: None,
                },
            ],
            resyncs: self.resyncs,
        }
    }

    fn leave(mut self, _reason: LeaveReason) {
        if let Some(wire) = self.wire.as_mut() {
            let end = game_end_packet();
            let _ = wire.send_sync(NETPACKET_RELIABLE, &end);
            wire.send_end();
        }
        self.ended = Some(EndReason::Left);
    }
}
