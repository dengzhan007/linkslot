//! Shared motion model for the single-main PCB core swap ("双芯换位").
//!
//! Pure geometry/timing: both QFP poses are functions of elapsed milliseconds
//! and the platform's rest-space main/bay centers and chip sizes.  App draw
//! code only maps these rest-space poses onto the moving stage via `attach`.
//!
//! Timeline (SWAP_MS = 900 ms), staggered ~10–15 ms between the two chips:
//!   release 0–80       brackets fade / press-in 1 px / LEDs dim
//!   incoming lift 60–235, glide 185–640, drop 642–708, squash 708–768
//!   outgoing lift 55–225, glide 198–648, drop 650–716, squash 716–776
//!   lock-in 780–800    new main core's white bracket snaps on
//! Close then starts at 900 ms and keeps the existing 320 ms `CLOSE_MS`.

pub const SWAP_MS: u32 = 900;
pub const SWAP_RELEASE_MS: u32 = 80;
pub const SWAP_LOCK_MS: u32 = 780;
pub const SWAP_MAIN_LED_MS: u32 = 708;
pub const SWAP_BAY_LED_MS: u32 = 716;

/// Arc amplitude relative to the main↔bay chord (design: 66 px on GBA's 363 px chord).
const ARC_IN_RATIO: f32 = 66.0 / 363.2;
const ARC_OUT_RATIO: f32 = 70.0 / 363.2;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SwapPose {
    /// Rest-space centre (logical screen pixels at the 720×480 baseline).
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
    /// Clockwise-positive radians for `Draw::Turned` (screen y points down).
    pub turn: f32,
    /// 0 seated … 1 fully airborne. Drives shadow spread and depth alpha.
    pub air: f32,
    /// Ground projection for the drop shadow (no lift/arc offset).
    pub ground: (f32, f32),
    /// LED texture state: off until `SWAP_MAIN_LED_MS` / `SWAP_BAY_LED_MS`.
    pub led_on: bool,
    /// Normalised travel progress 0..1 ("0" = origin socket).
    pub travel: f32,
    /// Local ms since this chip touched down (negative while in the air).
    pub since_landing: f32,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SwapFrame {
    /// Clamped elapsed time in ms.
    pub elapsed: f32,
    pub incoming: SwapPose,
    pub outgoing: SwapPose,
    /// 1 at press → 0 by SWAP_RELEASE_MS (old bracket/LED fade-out helper).
    pub release: f32,
    /// 0 before SWAP_LOCK_MS → 1 shortly after (new main bracket fade-in).
    pub lock: f32,
    /// Main-core LED bloom pulse after touchdown (0..1).
    pub glow: f32,
}

#[inline]
fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

#[inline]
fn smooth(t: f32) -> f32 {
    let t = clamp01(t);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn ease_in_out_cubic(t: f32) -> f32 {
    let t = clamp01(t);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

#[inline]
fn ease_in_quad(t: f32) -> f32 {
    let t = clamp01(t);
    t * t
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn pose(
    elapsed: f32,
    p0: (f32, f32),
    size0: (f32, f32),
    p1: (f32, f32),
    size1: (f32, f32),
    chord: f32,
    incoming: bool,
) -> SwapPose {
    let (lift0, lift1, tr0, tr1, drop0, drop1, lift, extra_scale, tilt_deg, dir_arc, arc_ratio) =
        if incoming {
            (60.0, 235.0, 185.0, 640.0, 642.0, 708.0, 7.0, 0.085, 6.5, -1.0, ARC_IN_RATIO)
        } else {
            (55.0, 225.0, 198.0, 648.0, 650.0, 716.0, 6.0, 0.06, -5.5, 1.0, ARC_OUT_RATIO)
        };
    let travel = ease_in_out_cubic((elapsed - tr0) / (tr1 - tr0));
    let rise = smooth((elapsed - lift0) / (lift1 - lift0));
    let fall = if elapsed < drop0 {
        1.0
    } else {
        1.0 - ease_in_quad((elapsed - drop0) / (drop1 - drop0))
    };
    let air = rise * fall;
    let arc = chord * arc_ratio;
    let x = lerp(p0.0, p1.0, travel);
    let mut y = lerp(p0.1, p1.1, travel) - lift * air + dir_arc * arc * 4.0 * travel * (1.0 - travel);
    // Release press-in: a 1 px dip at the very start, before the chip lifts off.
    let press = clamp01(elapsed / 90.0);
    y += 1.0 * (std::f32::consts::PI * press).sin();
    let sc = 1.0 + extra_scale * air;
    let mut w = lerp(size0.0, size1.0, travel) * sc;
    let mut h = lerp(size0.1, size1.1, travel) * sc;
    // Visual banking: incoming leans counter-clockwise on screen (moving left), outgoing
    // clockwise (moving right).  Draw::Turned uses clockwise-positive radians.
    let turn = -((tilt_deg as f32).to_radians()) * (std::f32::consts::PI * travel).sin();
    let since_landing = elapsed - drop1;
    // Contact squash: wider + shorter for ~60 ms, then recover.
    let squash = if (0.0..=60.0).contains(&since_landing) {
        (std::f32::consts::PI * since_landing / 60.0).sin()
    } else {
        0.0
    };
    w *= 1.0 + 0.022 * squash;
    h *= 1.0 - 0.045 * squash;
    SwapPose {
        cx: x,
        cy: y,
        w,
        h,
        turn,
        air,
        ground: (lerp(p0.0, p1.0, travel), lerp(p0.1, p1.1, travel)),
        led_on: since_landing >= 0.0,
        travel,
        since_landing,
    }
}

/// Compute both chip poses at `elapsed_ms` (0..=SWAP_MS) for a platform whose main
/// socket is `main_center/main_size` and the physical destination standby bay is
/// `bay_center/bay_size`, all in rest-space logical screen pixels.
pub fn swap_frame(
    elapsed_ms: f32,
    main_center: (f32, f32),
    main_size: (f32, f32),
    bay_center: (f32, f32),
    bay_size: (f32, f32),
) -> SwapFrame {
    let elapsed = elapsed_ms.clamp(0.0, SWAP_MS as f32);
    let chord = ((bay_center.0 - main_center.0).powi(2) + (bay_center.1 - main_center.1).powi(2)).sqrt();
    // Incoming: standby bay → main socket, upper arc, foreground.
    let incoming = pose(elapsed, bay_center, bay_size, main_center, main_size, chord, true);
    // Outgoing: main socket → standby bay, lower arc, background.
    let outgoing = pose(elapsed, main_center, main_size, bay_center, bay_size, chord, false);
    let release = release_factor(elapsed);
    let lock = lock_factor(elapsed);
    let glow = if elapsed >= SWAP_MAIN_LED_MS as f32 && elapsed <= 800.0 {
        let k = (elapsed - SWAP_MAIN_LED_MS as f32) / (800.0 - SWAP_MAIN_LED_MS as f32);
        (1.0 - k).max(0.0).powf(1.6)
    } else {
        0.0
    };
    SwapFrame {
        elapsed,
        incoming,
        outgoing,
        release,
        lock,
        glow,
    }
}

/// White-bracket lock-in factor: 0 before 780 ms, 1 by ~804 ms.
pub fn lock_factor(elapsed_ms: f32) -> f32 {
    smooth((elapsed_ms.clamp(0.0, SWAP_MS as f32) - SWAP_LOCK_MS as f32) / 24.0)
}

/// Old selection-bracket fade-out factor: 1 at press → 0 by SWAP_RELEASE_MS.
pub fn release_factor(elapsed_ms: f32) -> f32 {
    1.0 - smooth(elapsed_ms.clamp(0.0, SWAP_MS as f32) / SWAP_RELEASE_MS as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: (f32, f32) = (269.4, 235.3);
    const BAY: (f32, f32) = (632.6, 203.2);
    const MAIN_SIZE: (f32, f32) = (85.0, 88.0);
    const BAY_SIZE: (f32, f32) = (63.0, 67.0);

    fn frame(t: f32) -> SwapFrame {
        swap_frame(t, MAIN, MAIN_SIZE, BAY, BAY_SIZE)
    }

    #[test]
    fn starts_seated_at_the_two_sockets_without_rotation() {
        let f = frame(0.0);
        assert!((f.incoming.cx - BAY.0).abs() < 0.01);
        assert!((f.incoming.cy - BAY.1).abs() < 0.01);
        assert_eq!((f.incoming.w, f.incoming.h), BAY_SIZE);
        assert!((f.outgoing.cx - MAIN.0).abs() < 0.01);
        assert_eq!((f.outgoing.w, f.outgoing.h), MAIN_SIZE);
        assert_eq!(f.incoming.turn, 0.0);
        assert_eq!(f.outgoing.turn, 0.0);
        assert!(!f.incoming.led_on && !f.outgoing.led_on);
        assert_eq!(f.release, 1.0);
        assert_eq!(f.lock, 0.0);
    }

    #[test]
    fn crossing_takes_the_upper_and_lower_arcs_with_clear_vertical_separation() {
        let f = frame(420.0);
        let mid_y = (MAIN.1 + BAY.1) / 2.0;
        assert!(f.incoming.cy < mid_y - 40.0, "incoming should fly well above the chord: {}", f.incoming.cy);
        assert!(f.outgoing.cy > mid_y + 35.0, "outgoing should drop below the chord: {}", f.outgoing.cy);
        assert!(f.outgoing.cy - f.incoming.cy > 100.0, "the two chips must not stack at the crossing");
        assert!(f.incoming.turn < 0.0, "incoming banks counter-clockwise on screen");
        assert!(f.outgoing.turn > 0.0, "outgoing banks clockwise on screen");
        assert!(f.incoming.air > 0.9 && f.outgoing.air > 0.9);
        assert!(!f.incoming.led_on && !f.outgoing.led_on);
    }

    #[test]
    fn both_chips_swap_sizes_and_meet_their_destination_sockets() {
        let f = frame(SWAP_MS as f32);
        assert!((f.incoming.cx - MAIN.0).abs() < 0.01);
        assert!((f.incoming.cy - MAIN.1).abs() < 0.01);
        assert_eq!((f.incoming.w, f.incoming.h), MAIN_SIZE);
        assert!((f.outgoing.cx - BAY.0).abs() < 0.01);
        assert!((f.outgoing.cy - BAY.1).abs() < 0.01);
        assert_eq!((f.outgoing.w, f.outgoing.h), BAY_SIZE);
        assert!((f.incoming.turn).abs() < 1e-6 && (f.outgoing.turn).abs() < 1e-6);
        assert!(f.incoming.led_on && f.outgoing.led_on);
        assert_eq!(f.lock, 1.0);
        assert_eq!(f.glow, 0.0);
    }

    #[test]
    fn airborne_chips_grow_and_release_fades_out() {
        let pressed = frame(40.0);
        assert!(pressed.release < 1.0 && pressed.release > 0.0);
        let early = frame(170.0);
        assert!(early.incoming.w > BAY_SIZE.0);
        assert!(early.outgoing.w > MAIN_SIZE.0);
        assert!(early.release < 0.01);
        let late = frame(400.0);
        assert!(late.release < 0.01);
        assert!(late.incoming.w > 75.0 && late.outgoing.h > 78.0);
    }

    #[test]
    fn touchdown_lights_leds_staggered_then_locks_and_blooms() {
        let before = frame(707.0);
        assert!(!before.incoming.led_on);
        let hit = frame(709.0);
        assert!(hit.incoming.led_on);
        assert!(!hit.outgoing.led_on);
        assert!(hit.glow > 0.8);
        let both = frame(717.0);
        assert!(both.incoming.led_on && both.outgoing.led_on);
        let locked = frame(795.0);
        assert!(locked.lock > 0.5);
        let hold = frame(880.0);
        assert!(hold.lock > 0.999);
        assert_eq!(hold.glow, 0.0);
    }

    #[test]
    fn close_follows_the_swap_and_pose_holds_still_after_900ms() {
        let at_end = frame(900.0);
        let beyond = frame(1500.0);
        assert_eq!(at_end.elapsed, 900.0);
        assert_eq!(at_end.incoming, beyond.incoming);
        assert_eq!(at_end.outgoing, beyond.outgoing);
    }
}
