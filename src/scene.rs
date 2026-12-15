//! A tiny self-contained wallpaper for the settings preview. No wallpaper access.
use crate::canvas::{Color, Image};
fn rgb(a: Color, b: Color, t: f32) -> Color {
    let f = (t.clamp(0.0, 1.0) * 256.) as u32;
    let mix = |n: u32| ((((a >> n) & 255) * (256 - f) + ((b >> n) & 255) * f) >> 8) << n;
    0xff000000 | mix(0) | mix(8) | mix(16)
}
fn noise(k: i32) -> f32 {
    let mut x = (k as u32).wrapping_mul(0x9E3779B9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x85ebca6b);
    x ^= x >> 13;
    (x as f32) / (u32::MAX as f32)
}
fn hill(x: f32, offset: i32) -> f32 {
    let t = x.floor();
    let k = t as i32 + offset;
    let f = x - t;
    let blend = f * f * (3. - 2. * f);
    noise(k) * (1. - blend) + noise(k + 1) * blend - 0.5
}
pub fn make(theme: i32) -> Image {
    let (w, h) = (1440, 600);
    let mut image = Image::new(w, h);
    let px = image.pixels();
    let (sky, mid, rim, far, near, base) = match theme {
        1 => (0x101930, 0x506fb0, 0xd6c6d6, 0x66759c, 0x1a294c, 0x0c142b),
        2 => (0x38212a, 0xb85c47, 0xffcd8d, 0x925055, 0x3b242d, 0x191217),
        _ => (0x17181a, 0x53575c, 0xd4c9ba, 0x787777, 0x242528, 0x08090a),
    };
    let palette = |v: f32| {
        if v < 0.37 {
            rgb(sky, mid, v / 0.37)
        } else {
            rgb(mid, rim, (v - 0.37) / 0.28)
        }
    };
    let water = 0.692;
    for i in 0..w {
        let u = i as f32 / w as f32;
        let mut peaks = [0.; 6];
        for (k, v) in peaks.iter_mut().enumerate() {
            let d = k as f32;
            let x = u * 5. + 4.8 * d;
            let mut r = 0.;
            for (s, m) in [
                (1., 0.18),
                (2.3, 0.07),
                (5.5, 0.043),
                (11., 0.021),
                (24., 0.010),
                (58., 0.006),
                (120., 0.003),
            ] {
                r += hill(x * s, 129 * k as i32) * m;
            }
            let edge = (u - 0.535).abs() * 1.94;
            *v = 0.620 + d * 0.036 - edge.powf(1.7) * (0.28 + d * 0.026) + r;
        }
        for j in 0..h {
            let v = j as f32 / h as f32;
            let refl = v > water;
            let ripple = (noise(j + 269) - 0.5) * 0.024 + hill(u * 42., j * 411) * 0.012;
            let y = if refl {
                water - (v - water) * 0.77 + ripple
            } else {
                v
            };
            let dx = (u - 0.758) * 2.4;
            let dy = y - 0.426;
            let rad = (dx * dx + dy * dy).sqrt();
            let shade = (u - 0.5).abs() * 0.16;
            let mut c = palette(y - shade * 0.38 + dx * 0.026);
            c = rgb(c, 0xff8844, 0.38 * (-6.9 * rad).exp());
            c = rgb(c, 0xffb06a, 0.56 * (-18.0 * (rad - 0.044).max(0.0)).exp());
            c = rgb(c, 0xffe6be, (0.047 - rad) * 500.);
            let cloud = hill(u * 2.7 + y * 13., 33)
                + 0.4 * hill(u * 7. + y * 49., 78)
                + 0.18 * hill(u * 11. + y * 174., 11);
            c = rgb(
                c,
                rim,
                ((cloud - 0.09) * 0.26).clamp(0., 0.16) * (1. - (y - 0.41).abs() * 5.).max(0.),
            );
            if y < 0.33 && noise(i + j * w) > 0.99946 {
                c = rgb(c, 0xffffff, 0.42)
            }
            for (k, &p) in peaks.iter().enumerate() {
                if y < p {
                    continue;
                }
                let f = k as f32 / 5.;
                let start = rgb(far, near, f);
                let tone = rgb(start, rim, ((y - p) * 1.25 + 0.12) * (1. - f).powi(2));
                c = rgb(c, tone, ((y - p) * 500.).min(1.));
            }
            if refl {
                let d = (v - water) / (1. - water);
                c = rgb(c, base, 0.43 + 0.55 * d);
                c = rgb(
                    c,
                    0xffbe94,
                    (0.50 - d * 0.57).max(0.) * (-18. * dx.abs()).exp() * noise(j) * 2.,
                );
                c = rgb(c, rim, ((noise(j) - 0.5) * 0.13 + 0.02).max(0.) * (1. - d));
            }
            let grain = noise(i + j * w + 1000) - 0.5;
            px[(j * w + i) as usize] = rgb(
                c,
                if grain > 0. { 0xffffff } else { 0 },
                grain.abs() * 0.067,
            );
        }
    }
    image
}
