use std::f32::consts::PI;

const BRIGHTEN_SCANLINES: f32 = 16.0;
const BRIGHTEN_LCD: f32 = 4.0;
const OFFSETS: [f32; 3] = [PI / 2.0, PI * (0.5 - 2.0 / 3.0), PI * (0.5 - 4.0 / 3.0)];

pub fn lcd3x_factors(x: f32, y: f32) -> [f32; 3] {
    let yfactor = (BRIGHTEN_SCANLINES + (2.0 * PI * y).sin()) / (BRIGHTEN_SCANLINES + 1.0);
    OFFSETS.map(|o| yfactor * (BRIGHTEN_LCD + (2.0 * PI * x + o).sin()) / (BRIGHTEN_LCD + 1.0))
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ScreenEffect {
    None,
    Lcd3x,
    Grid,
    Dot,
    Simpletex,
    FourPass,
    /// dot.glsl 的忠实版。序号就是 `u_mode`（6），必须排在「反射」之前。
    Halftone,
    /// 反射式 LCD：慢响应残影、轻微柔化与上下两条玻璃反光。
    /// 同样必须留在末尾：序号就是 `u_mode`（7）。
    Reflective,
}

impl ScreenEffect {
    pub fn mode(self) -> f32 {
        self as u8 as f32
    }
}

/// Themaister 的 dot.glsl 默认参数（public domain）。
///
/// `GAME_FRAG` 的 `u_mode > 5.5` 分支照抄这几个数；改这里之前先看
/// [`halftone_weight`] 的单元测试。
pub const HALFTONE_GAMMA: f32 = 2.4;
pub const HALFTONE_SHINE: f32 = 0.05;
pub const HALFTONE_BLEND: f32 = 0.65;

/// 一个样本对网点的贡献：`exp(-gamma * 距离 * bloom)`。
pub fn halftone_weight(dx: f32, dy: f32, bloom: f32) -> f32 {
    (-HALFTONE_GAMMA * (dx * dx + dy * dy).sqrt() * bloom).exp()
}

/// 越亮的样本点收得越紧：`mix(1 + shine, 1 - shine, luma)`。
pub fn halftone_bloom(luma: f32) -> f32 {
    1.0 + HALFTONE_SHINE - 2.0 * HALFTONE_SHINE * luma
}

pub fn lcd3x_mask() -> [[[f32; 3]; 3]; 3] {
    let mut mask = [[[0.0f32; 3]; 3]; 3];
    for (oy, row) in mask.iter_mut().enumerate() {
        for (ox, cell) in row.iter_mut().enumerate() {
            *cell = lcd3x_factors((ox as f32 + 0.5) / 3.0, (oy as f32 + 0.5) / 3.0);
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3 倍整数缩放下，一个源纹素里三个输出像素中心的格内相位。
    const PHASES: [f32; 3] = [1.0 / 6.0, 0.5, 5.0 / 6.0];

    /// 白屏一个源纹素盖住的 3×3 输出像素，按给定的 3×3 求和/混合式算出来。
    ///
    /// `blend` 收的是 `(mid, sum) -> 输出`：忠实版是 `mix(1.2 * mid, sum, 0.65)`，
    /// 旧点阵是 `mix(原色, mix(1.2 * mid, 原色 * sum, 0.85), 0.85)`，白屏原色为 1。
    fn white_cell(weight: impl Fn(f32, f32) -> f32, blend: impl Fn(f32, f32) -> f32) -> Vec<f32> {
        let mut out = Vec::with_capacity(9);
        for &fy in &PHASES {
            for &fx in &PHASES {
                let (mut sum, mut mid) = (0.0, 0.0);
                for j in -1..=1 {
                    for i in -1..=1 {
                        let w = weight(fx - (i as f32 + 0.5), fy - (j as f32 + 0.5));
                        sum += w;
                        if i == 0 && j == 0 {
                            mid = w;
                        }
                    }
                }
                out.push(blend(mid, sum));
            }
        }
        out
    }

    fn mean(values: &[f32]) -> f32 {
        values.iter().sum::<f32>() / values.len() as f32
    }

    #[test]
    fn the_halftone_weights_match_themister_dot_glsl() {
        // 白屏：bloom = mix(1.05, 0.95, 1.0) = 0.95。
        assert!((halftone_bloom(0.0) - 1.05).abs() < 1e-6);
        assert!((halftone_bloom(1.0) - 0.95).abs() < 1e-6);
        assert!((halftone_weight(0.0, 0.0, 0.95) - 1.0).abs() < 1e-6);
        // 相邻格子中心（距离 1）比中心暗得多，这是「网点」而不是糊成一片。
        assert!(halftone_weight(1.0, 0.0, 0.95) < 0.11);
    }

    #[test]
    fn the_halftone_cell_is_much_brighter_and_punchier_than_the_old_dot() {
        let halftone = white_cell(
            |dx, dy| halftone_weight(dx, dy, 0.95),
            |mid, sum| (1.0 - HALFTONE_BLEND) * 1.2 * mid + HALFTONE_BLEND * sum,
        );
        let old_dot = white_cell(
            // 旧「点阵」：gamma 4.0，白屏 bloom 同样是 0.95。
            |dx, dy| (-4.0 * (dx * dx + dy * dy).sqrt() * 0.95).exp(),
            |mid, sum| 0.15 + 0.153 * mid + 0.7225 * sum,
        );

        // 旧点阵在 GL 像素测试里是 0.50..0.56（见 pipeline.rs 的 dot 用例），
        // 忠实版明显更亮、格内起伏更大。
        assert!(
            (0.520..0.545).contains(&mean(&old_dot)),
            "旧点阵的白屏格平均是 {}",
            mean(&old_dot)
        );
        let got = mean(&halftone);
        assert!(
            (0.900..0.925).contains(&got),
            "忠实版的白屏格平均是 {got}，不是 dot.glsl 的 ~0.91"
        );
        let min = halftone.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = halftone.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        assert!((min - 0.7875).abs() < 0.005, "格内最暗是 {min}");
        // 帧缓冲把超过 1 的亮度截断，屏幕上最亮的点就是纯白。
        assert!(max > 1.4, "格内最亮只有 {max}，点不够实");
        let clipped = mean(&halftone.iter().map(|v| v.min(1.0)).collect::<Vec<_>>());
        assert!(
            (0.855..0.875).contains(&clipped),
            "截断后白屏格平均是 {clipped}，和 GL 像素测试对不上"
        );
        assert!(
            got > mean(&old_dot) + 0.3,
            "忠实版 {} 和旧点阵 {} 拉不开差距",
            got,
            mean(&old_dot)
        );
    }
}
