//! Tiny bit helpers for RGB565/SBAN and the BGM rhythm LED sample.

/// Pack `(env, alt_mix)` in `0..=1000`; bit 31 marks an active sample.
pub fn pack_rhythm_sample(active: bool, env_0_1000: u16, alt_mix_0_1000: u16) -> u32 {
    if !active {
        return 0;
    }
    (1u32 << 31)
        | ((u32::from(env_0_1000.min(1000))) << 16)
        | u32::from(alt_mix_0_1000.min(1000))
}

/// Unpack `(env, alt_mix)` in `0.0..=1.0`, or `None` when inactive.
pub fn unpack_rhythm_sample(raw: u32) -> Option<(f32, f32)> {
    if (raw & (1u32 << 31)) == 0 {
        return None;
    }
    let env = ((raw >> 16) & 0x7FF).min(1000) as f32 / 1000.0;
    let alt_mix = (raw & 0x7FF).min(1000) as f32 / 1000.0;
    Some((env, alt_mix))
}
