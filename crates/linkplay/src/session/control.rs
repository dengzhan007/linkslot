//! Session-layer control frames: classification and replies.
//!
//! The frontend's session glue used to decode every incoming control frame in
//! its own `link_control` chain. The classification now lives here so the
//! session layer shares one decoder vocabulary with the engines. The order of
//! checks mirrors the original chain: `GAME_START` first, then ping/pong,
//! refusal, clock sync, and finally any other control frame counts as the peer
//! ending its game.

use crate::proto::v1::*;

/// What one session-window frame means to the session layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlFrame {
    /// The peer announced (or re-announced) the game it is running.
    GameStart(GameStart),
    /// Keepalive probe; answer with [`pong_reply`] on the session wire.
    Ping,
    /// Keepalive answer (only refreshes liveness/timing).
    Pong,
    /// The peer refused to follow us into a game.
    Refused(FollowRefusal),
    /// Host clock sharing.
    TimeSync { utc: i64, offset_min: i16 },
    /// A control frame that ends the peer's game (`GAME_END`, `ROOM_END`, …).
    PeerEnded,
}

/// Classify one frame received in the session window. Returns `None` for
/// frames that are not session control traffic (cable masks, state chunks,
/// `HELLO`/`READY`, `RESYNC`, `SIG`, `PADS`, unknown bytes).
pub fn classify(frame: &[u8]) -> Option<ControlFrame> {
    if let Some(start) = decode_game_start(frame) {
        return Some(ControlFrame::GameStart(start));
    }
    if is_ping(frame) {
        return Some(ControlFrame::Ping);
    }
    if is_pong(frame) {
        return Some(ControlFrame::Pong);
    }
    if let Some(reason) = decode_refuse(frame) {
        return Some(ControlFrame::Refused(reason));
    }
    if let Some((utc, offset_min)) = decode_time_sync(frame) {
        return Some(ControlFrame::TimeSync { utc, offset_min });
    }
    if is_control(frame) {
        return Some(ControlFrame::PeerEnded);
    }
    None
}

/// The packet answering a [`ControlFrame::Ping`].
pub fn pong_reply() -> [u8; 1] {
    pong_packet()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_start_is_decoded_first_and_keeps_its_fields() {
        let start = GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        };
        assert_eq!(
            classify(&game_start_packet(&start)),
            Some(ControlFrame::GameStart(start))
        );
    }

    #[test]
    fn ping_pong_refusal_and_clock_are_classified() {
        assert_eq!(classify(&ping_packet()), Some(ControlFrame::Ping));
        assert_eq!(classify(&pong_packet()), Some(ControlFrame::Pong));
        for reason in [
            FollowRefusal::Declined,
            FollowRefusal::MissingRom,
            FollowRefusal::Busy,
        ] {
            assert_eq!(
                classify(&refuse_packet(reason)),
                Some(ControlFrame::Refused(reason))
            );
        }
        assert_eq!(
            classify(&time_sync_packet(1_700_000_000, 480)),
            Some(ControlFrame::TimeSync {
                utc: 1_700_000_000,
                offset_min: 480
            })
        );
        assert_eq!(
            classify(&time_sync_packet(-5, -300)),
            Some(ControlFrame::TimeSync {
                utc: -5,
                offset_min: -300
            })
        );
    }

    #[test]
    fn other_control_frames_mean_the_peer_ended_its_game() {
        assert_eq!(classify(&game_end_packet()), Some(ControlFrame::PeerEnded));
        assert_eq!(classify(&room_end_packet()), Some(ControlFrame::PeerEnded));
        assert_eq!(
            classify(&room_leave_packet()),
            Some(ControlFrame::PeerEnded)
        );
        assert_eq!(
            classify(&room_frame_packet(9)),
            Some(ControlFrame::PeerEnded)
        );
        assert_eq!(
            classify(&room_pending_packet()),
            Some(ControlFrame::PeerEnded)
        );
        assert_eq!(classify(&seat_packet(1, 4)), Some(ControlFrame::PeerEnded));
    }

    #[test]
    fn non_control_traffic_is_not_classified() {
        for frame in [
            vec![],
            encode(1, 2).to_vec(),
            pads_packet(1, [1, 2, 3, 4]).to_vec(),
            vec![KIND_HELLO; HELLO_LEN],
            vec![KIND_READY],
            resync_packet().to_vec(),
            sig_packet(1, 2).to_vec(),
            state_packets(b"abc").remove(0),
            vec![0xff, 0x00, 0x13],
        ] {
            assert_eq!(classify(&frame), None, "{frame:?}");
        }
    }

    #[test]
    fn pong_reply_is_the_pong_packet() {
        assert_eq!(pong_reply(), pong_packet());
        assert_eq!(classify(&pong_reply()), Some(ControlFrame::Pong));
    }
}
