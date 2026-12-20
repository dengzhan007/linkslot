//! Game announcements in the session window: send `GAME_START` once per game
//! identity (ROM digest + core), and again only when either changes.
//!
//! The frontend still owns the wire and the logging; `Announcer` tracks what
//! has been announced so a repeated poll does not flood the peer.

use crate::proto::v1::{game_start_packet, GameStart};

/// Remembers the last `(rom, core)` announced on the current session wire.
#[derive(Clone, Debug, Default)]
pub struct Announcer {
    announced: Option<([u8; 32], u8)>,
}

impl Announcer {
    pub fn new() -> Self {
        Announcer::default()
    }

    /// Forget what was announced (a new socket, or the peer went away).
    pub fn reset(&mut self) {
        self.announced = None;
    }

    /// Whether this exact game was already announced.
    pub fn is_announced(&self, game: &GameStart) -> bool {
        self.announced == Some((game.rom, game.core))
    }

    /// The `GAME_START` packet to send for `game`, or `None` when the same
    /// `(rom, core)` was already announced. Marks it announced on `Some`.
    pub fn packet_for(&mut self, game: &GameStart) -> Option<Vec<u8>> {
        if self.is_announced(game) {
            return None;
        }
        self.announced = Some((game.rom, game.core));
        Some(game_start_packet(game).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::v1::decode_game_start;

    fn game(name: &str, core: u8, rom: [u8; 32]) -> GameStart {
        GameStart {
            platform: 3,
            core,
            rom,
            name: name.into(),
        }
    }

    #[test]
    fn one_announcement_per_rom_and_core() {
        let mut announcer = Announcer::new();
        let contra = game("Contra", 2, [7; 32]);
        let packet = announcer.packet_for(&contra).expect("first announcement");
        assert_eq!(decode_game_start(&packet), Some(contra.clone()));
        assert!(announcer.packet_for(&contra).is_none(), "no repeat");
        assert!(announcer.is_announced(&contra));
    }

    #[test]
    fn a_different_core_or_rom_announces_again() {
        let mut announcer = Announcer::new();
        let rom = [7; 32];
        assert!(announcer.packet_for(&game("Contra", 2, rom)).is_some());
        // Same cart on another core is a new identity (the joiner must switch).
        let other_core = game("Contra", 6, rom);
        assert!(announcer.packet_for(&other_core).is_some());
        assert!(announcer.packet_for(&other_core).is_none());
        // A different ROM on the same core announces too.
        let other_rom = game("Contra", 6, [8; 32]);
        assert!(announcer.packet_for(&other_rom).is_some());
        // The original is now new again (only the last one is remembered).
        assert!(announcer.packet_for(&game("Contra", 2, rom)).is_some());
    }

    #[test]
    fn reset_forgets_the_last_announcement() {
        let mut announcer = Announcer::new();
        let contra = game("Contra", 2, [7; 32]);
        assert!(announcer.packet_for(&contra).is_some());
        announcer.reset();
        assert!(!announcer.is_announced(&contra));
        let again = announcer
            .packet_for(&contra)
            .expect("announced after reset");
        assert_eq!(decode_game_start(&again), Some(contra));
    }
}
