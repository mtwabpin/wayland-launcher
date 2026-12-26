//! What can be worked out about single colours, all as 0xRRGGBB.

/// How well two colours can be told apart, from 1 to 21, as the rules for websites count it.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (brightness(a), brightness(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn parts(c: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| (c >> shift & 255) as f32 / 255.0)
}
fn whole(parts: [f32; 3]) -> u32 {
    let [r, g, b] = parts.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32);
    r << 16 | g << 8 | b
}

/// As much light as the number stands for.
fn light(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// 0 to 1, as the eye weighs red, green and blue.
pub(super) fn brightness(c: u32) -> f32 {
    let [r, g, b] = parts(c).map(light);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// `a` with so much of `b` in it, as a window lets through what is behind it.
pub(super) fn mix(a: u32, b: u32, much: f32) -> u32 {
    let (a, b) = (parts(a), parts(b));
    whole(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * much))
}

/// Brightness, colour and hue (OKLCH, Björn Ottosson, public domain). The same numbers look equally bright and colourful in every hue. The hue is in
/// degrees.
pub fn lch(c: u32) -> [f32; 3] {
    let [r, g, b] = parts(c).map(light);
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, a.hypot(bb), bb.atan2(a).to_degrees().rem_euclid(360.0)]
}

/// The other way. A colour that no screen can show loses colour, not brightness.
pub fn from_lch(l: f32, c: f32, h: f32) -> u32 {
    let (sin, cos) = h.to_radians().sin_cos();
    let linear = |c: f32| {
        let (a, b) = (c * cos, c * sin);
        let ll = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * ll - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * ll + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * ll - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    };
    let shown = |v: &[f32; 3]| v.iter().all(|v| (-0.0005..=1.0005).contains(v));
    let tries = (0..=20).map(|i| linear(c * (1.0 - i as f32 / 20.0)));
    let v = tries.into_iter().find(shown).unwrap_or(linear(0.0));
    whole(v.map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_there_and_back() {
        assert!((contrast(0, 0xffffff) - 21.0).abs() < 0.001 && contrast(0x808080, 0x808080) == 1.0);
        for c in [0, 0xffffff, 0x1d2021, 0x8ec07c, 0xff0000, 0x0000ff, 0x123456] {
            let [l, k, h] = lch(c);
            let back = from_lch(l, k, h);
            let far = [16, 8, 0].map(|s| (c >> s & 255).abs_diff(back >> s & 255)).into_iter().max().unwrap();
            assert!(far <= 1, "{c:06x} became {back:06x}");
        }
        // More colour than there is: as bright, less colourful. And beyond both ends: white and black.
        assert!((lch(from_lch(0.8, 0.4, 260.0))[0] - 0.8).abs() < 0.01);
        assert_eq!([from_lch(1.0, 0.2, 30.0), from_lch(0.0, 0.0, 30.0)], [0xffffff, 0]);
        assert_eq!([mix(0x102030, 0xffffff, 0.0), mix(0, 0xffffff, 1.0), mix(0, 0xfefefe, 0.5)], [0x102030, 0xffffff, 0x7f7f7f]);
    }
}
