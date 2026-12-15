//! 快捷栏材质。桌面由 Windows 合成实时背景，设置页只取自己的预览图。
use crate::canvas::{Canvas, Color, Image, R};

// Two separable box passes soften the preview without touching the icons.
pub(crate) fn soften(mut src: Vec<Color>, w: usize, h: usize, radius: usize) -> Vec<Color> {
    let mut dst = vec![0; src.len()];
    for (width, height) in [(w, h), (h, w), (w, h), (h, w)] {
        let r = radius.min(width - 1);
        for (row, line) in src.chunks_exact(width).enumerate() {
            let mut sum = [0u32; 3];
            let rgb = |p: Color| [p & 255, (p >> 8) & 255, (p >> 16) & 255];
            for &p in &line[..r] {
                let c = rgb(p);
                for k in 0..3 {
                    sum[k] += c[k];
                }
            }
            for i in 0..width {
                if i + r < width {
                    let c = rgb(line[i + r]);
                    for k in 0..3 {
                        sum[k] += c[k];
                    }
                }
                if i > r {
                    let c = rgb(line[i - r - 1]);
                    for k in 0..3 {
                        sum[k] -= c[k];
                    }
                }
                let count = ((i + r + 1).min(width) - i.saturating_sub(r)) as u32;
                dst[i * height + row] =
                    0xff000000 | (sum[2] / count << 16) | (sum[1] / count << 8) | sum[0] / count;
            }
        }
        std::mem::swap(&mut src, &mut dst);
    }
    src
}

// Keep the Win32 blur region and foreground silhouette in sync at every DPI.
pub fn corner(height: i32) -> i32 {
    ((height * 39 + 50) / 100).max(1)
}

// Each 10 × 10 tile is premultiplied. Saturated artwork carries more colour
// into the lower lip than white margins, dark backgrounds or clear pixels.
pub fn reflections(pixels: &[Color], position: impl Fn(usize) -> f32) -> Vec<(f32, [f32; 3])> {
    let count = pixels.len() / 100;
    (0..count)
        .map(|i| {
            let mut sum = [0.; 3];
            let mut total = 0.;
            for row in pixels.chunks_exact(10 * count) {
                for &p in &row[10 * i..10 * i + 10] {
                    let [b, g, r, a] = p.to_le_bytes();
                    let chroma = (r.max(g).max(b) - r.min(g).min(b)) as f32 / 255.;
                    let weight = 0.10 + chroma * chroma;
                    for (acc, value) in sum.iter_mut().zip([r, g, b]) {
                        *acc += value as f32 * weight;
                    }
                    total += a as f32 / 255. * weight;
                }
            }
            (position(i), sum.map(|v| (v / total.max(3.)).min(255.)))
        })
        .collect()
}

fn lobe(distance: f32) -> f32 {
    (1. - distance * distance).max(0.).powi(2)
}

// The unfocused glass and icon reflections stay fixed during a bounce.
// Only the area under the moving highlight needs shading each frame.
pub struct DockGlass {
    key: (R, f32, Color, i32, i32),
    colors: Vec<(f32, [f32; 3])>,
    base: Vec<Color>,
    layer: Image,
    last: Option<(f32, f32)>,
}

impl DockGlass {
    pub fn draw(
        cache: &mut Option<Self>,
        c: &Canvas,
        body: R,
        tone: Color,
        opacity: i32,
        step: i32,
        light: Option<(f32, f32)>,
        palette: impl FnOnce() -> Vec<(f32, [f32; 3])>,
    ) {
        let R(_, _, w, h) = body.scaled(c.scale);
        if h < 2 || w < h {
            return;
        }
        let key = (body, c.scale, tone, opacity, step);
        if cache.as_ref().is_none_or(|entry| entry.key != key) {
            let colors = palette();
            let mut layer = Image::new(w, h);
            shade(
                &mut layer,
                c.scale,
                tone,
                opacity,
                None,
                None,
                &colors,
                0..w,
            );
            let base = layer.pixels().to_vec();
            *cache = Some(Self {
                key,
                colors,
                base,
                layer,
                last: None,
            });
        }
        let entry = cache.as_mut().unwrap();
        if entry.last != light {
            entry.layer.pixels().copy_from_slice(&entry.base);
            if let Some((x, _)) = light {
                // Both highlight lobes vanish within one full bar height.
                let center = (x * c.scale).round() as i32;
                let cols = (center - h).max(0)..(center + h + 1).min(w);
                shade(
                    &mut entry.layer,
                    c.scale,
                    tone,
                    opacity,
                    light,
                    None,
                    &entry.colors,
                    cols,
                );
            }
            entry.last = light;
        }
        c.image(&entry.layer, body);
    }
}

pub fn paint(
    c: &Canvas,
    body: R,
    tone: Color,
    opacity: i32,
    light: Option<(f32, f32)>,
    preview: bool,
    colors: &[(f32, [f32; 3])],
) {
    let bounds = body.scaled(c.scale);
    let (w, h) = (bounds.2, bounds.3);
    if h < 2 || w < h {
        return;
    }
    let scale = c.scale;
    let backdrop = if preview {
        c.preview_pixels(bounds)
            .map(|p| soften(p, w as usize, h as usize, (h / 13).max(1) as usize))
    } else {
        None
    };
    let mut layer = Image::new(w, h);
    shade(
        &mut layer,
        scale,
        tone,
        opacity,
        light,
        backdrop.as_deref(),
        colors,
        0..w,
    );
    c.image(&layer, body);
}

fn shade(
    layer: &mut Image,
    scale: f32,
    tone: Color,
    opacity: i32,
    light: Option<(f32, f32)>,
    backdrop: Option<&[Color]>,
    colors: &[(f32, [f32; 3])],
    cols: std::ops::Range<i32>,
) {
    let (w, h) = (layer.w, layer.h);
    let pixels = layer.pixels();
    let half = h as f32 * 0.5;
    let radius = corner(h) as f32;
    let width = w as f32;
    let tint = opacity.clamp(0, 100) as f32 * 0.01;
    let (focus, strength) = light.unwrap_or((0., 0.));
    let focus = focus * scale;
    // Blend adjacent colours horizontally once per column, not once per pixel.
    let bounce: Vec<_> = cols
        .clone()
        .map(|col| {
            let mut rgb = [0.; 3];
            let mut weight = 0.;
            for &(at, color) in colors {
                let f = lobe((at * scale - col as f32) / (half * 1.94));
                for (dst, src) in rgb.iter_mut().zip(color) {
                    *dst += f * src;
                }
                weight += f;
            }
            rgb.map(|c| c / weight.max(1.))
        })
        .collect();
    for row in 0..h {
        let y = row as f32 + 0.5;
        let v = (y - half) / half;
        let dy = y - y.clamp(radius, 2. * half - radius);
        for col in cols.clone() {
            let x = col as f32 + 0.5;
            let dx = x - x.clamp(radius, width - radius);
            let len = (dx * dx + dy * dy).sqrt();
            let inset = radius - len;
            let cover = (inset + 0.5).clamp(0., 1.);
            if cover <= 0. {
                continue;
            }
            let inv = 1. / len.max(0.001);
            let (nx, ny) = (dx * inv, dy * inv);
            let p = inset / scale;
            let t = x / width;
            let bevel = (1. - inset / (half * 0.42)).max(0.).powi(2);
            let u = (x - focus) / half;
            let glow = strength * lobe(u / 1.85);
            // Two opposed soft lights catch the shoulders. The thin outer
            // glint, recessed dark band and inner caustic have separate widths.
            let key = (0.64 * nx + 0.768 * ny).powi(8);
            let sweep = lobe((t - 0.5 - 0.32 * ny) * 3.5);
            let spark = strength * lobe((u - v * 0.33) / 1.15);
            let glint = (0.15 - 0.04 * ny + key * 0.74 + 0.54 * sweep + 0.72 * spark).min(0.98);
            let rim = (1.52 - p).clamp(0., 1.) * glint;
            let well = lobe((p - 2.3) / 1.9) * (0.14 + 0.055 * ny);
            let caustic = lobe((p - 3.6 - 1.5 * nx.abs()) / 2.6)
                * (0.035 + 0.13 * key + 0.10 * sweep + 0.12 * spark);
            let reflection = 0.042
                + 0.072 * (0.5 - 0.5 * v).powi(3)
                + bevel * (0.082 - 0.036 * ny)
                + caustic
                + glow * 0.087
                + spark * 0.20 * v * v;
            let white = rim + (1. - rim) * reflection;
            let scatter = if colors.is_empty() {
                0.
            } else {
                (0.04 + 0.27 * v.max(0.).powi(2) + 0.08 * bevel) * (1. + 0.48 * glow)
            };
            let shade = 1. - (1. - well) * (1. - 0.11 * v.max(0.));
            let through = (1. - white) * (1. - shade);
            let transmission = through * (1. - scatter) * (1. - tint);
            let bg = if let Some(ref buf) = backdrop {
                // In the preview bend the softened scenery inward at the rim.
                let bend = bevel * half * 0.64;
                let sx = (col - (nx * bend).round() as i32).clamp(0, w - 1);
                let sy = (row - (ny * bend).round() as i32).clamp(0, h - 1);
                buf[(sy * w + sx) as usize]
            } else {
                0
            };
            // Output is premultiplied BGRA, so the center can stay clear
            // while the reflections keep their brightness on dark wallpaper.
            let a = if backdrop.is_some() {
                1.
            } else {
                1. - transmission
            };
            let alpha = (255. * a * cover + 0.5) as u32;
            let channel = |shift: u32, specular: f32, reflected: f32| {
                let base = ((tone >> shift) & 255) as f32;
                let scene = ((bg >> shift) & 255) as f32;
                let value = white * specular
                    + through * (scatter * reflected + (1. - scatter) * tint * base)
                    + transmission * scene;
                ((value * cover + 0.5) as u32).min(alpha) << shift
            };
            let [r, g, b] = bounce[(col - cols.start) as usize];
            pixels[(row * w + col) as usize] =
                alpha << 24 | channel(16, 246., r) | channel(8, 250., g) | channel(0, 255., b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Graphics;

    #[test]
    fn preview_softens_detail_and_preserves_uniform_color() {
        let solid = vec![0xff345678; 17 * 8];
        assert_eq!(soften(solid.clone(), 17, 8, 2), solid);
        let stripes = (0..256)
            .map(|x| if x % 2 == 0 { 0xffffffff } else { 0xff000000 })
            .collect();
        let result = soften(stripes, 32, 8, 3);
        assert!((110..145).contains(&(result[79] & 255)));
    }

    #[test]
    fn reflections_keep_the_colour_of_the_nearest_icon() {
        let _graphics = Graphics::init();
        let samples: Vec<_> = (0..200)
            .map(|i| if i % 20 < 10 { 0xffff0000 } else { 0xff0000ff })
            .collect();
        let palette = reflections(&samples, |i| 40. + 80. * i as f32);
        let c = Canvas::new(160, 64, 1.);
        paint(&c, R(0, 0, 160, 64), 0xff000000, 0, None, false, &palette);
        let row = c.preview_pixels(R(0, 56, 160, 1)).unwrap();
        let red_minus_blue = |p: u32| ((p >> 16) & 255) as i32 - (p & 255) as i32;
        assert!(red_minus_blue(row[40]) > 20 && red_minus_blue(row[120]) < -20);
    }
    #[test]
    fn cached_glass_matches_full_render_after_pointer_moves() {
        let _graphics = Graphics::init();
        let mut cache = None;
        let palette = vec![(22., [210., 70., 40.]), (301., [35., 38., 195.])];
        let r = R(0, 0, 320, 64);
        for scale in [1., 1.25, 1.5] {
            for light in [
                None,
                Some((5., 0.6)),
                Some((265., 1.)),
                Some((195., 0.15)),
                None,
            ] {
                let mut original = Canvas::new(320, 64, scale);
                let mut cached = Canvas::new(320, 64, scale);
                paint(&original, r, 0xff101010, 14, light, false, &palette);
                DockGlass::draw(&mut cache, &cached, r, 0xff101010, 14, 52, light, || {
                    palette.clone()
                });
                original.finish();
                cached.finish();
                assert!(original.img.pixels() == cached.img.pixels());
            }
        }
    }

    #[test]
    fn capsule_corners_are_clear_and_light_follows_focus() {
        let _graphics = Graphics::init();
        for scale in [0.75, 1., 1.25, 1.5, 2.] {
            let body = R(0, 0, 320, 64);
            let render = |x| {
                let mut c = Canvas::new(320, 64, scale);
                paint(&c, body, 0xff101010, 14, Some((x, 1.)), false, &[]);
                c.finish();
                let (w, h) = (c.img.w, c.img.h);
                let px = c.img.pixels();
                assert_eq!(px[0], 0);
                assert_eq!(px[px.len() - 1], 0);
                for &p in px.iter() {
                    for s in [0, 8, 16] {
                        assert!((p >> s) & 255 <= p >> 24);
                    }
                }
                let at = |x: i32, y: i32| px[(x + y * w) as usize] >> 24;
                assert!(at(w / 2, 0) > at(w / 2, h / 2));
                (at(w / 4, h / 2), at(3 * w / 4, h / 2))
            };
            let (left, right) = render(80.);
            assert!(left > right && right > 0);
            assert_eq!(render(240.), (right, left));
        }
    }
}
