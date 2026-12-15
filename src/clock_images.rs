//! Clock artwork is decoded once on import. The live hands and digits are
//! drawn from the supplied local time, never from an executable skin.
use crate::{
    canvas::{Canvas, Image, R},
    clock_art::valid_file,
};
use std::{f32::consts::TAU, io::ErrorKind, path::Path};
use windows_sys::Win32::Foundation::SYSTEMTIME;

fn picture(path: &Path, size: i32) -> Option<Image> {
    if !valid_file(path) {
        return None;
    }
    Image::from_picture(path.to_str()?, size)
}

pub struct Dial(Image);

fn rotations(t: SYSTEMTIME, seconds: bool) -> [f32; 3] {
    let second = if seconds { t.wSecond as f32 / 60. } else { 0. };
    let minute = (t.wMinute as f32 + second) / 60.;
    [(f32::from(t.wHour % 12) + minute) / 12., minute, second]
}

impl Dial {
    pub fn load(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if !["png", "jpg", "jpeg"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
        {
            return None;
        }
        picture(path, 512).map(Self)
    }

    pub fn draw(&self, c: &Canvas, r: R, t: SYSTEMTIME, seconds: bool, color: u32) {
        let size = r.2.min(r.3);
        if size < 12 {
            return;
        }
        let (x, y) = (r.0 + r.2 / 2, r.1 + r.3 / 2);
        c.image(&self.0, R(x - size / 2, y - size / 2, size, size));
        let d = size as f32;
        let accent = 0xffff874d;
        let [hour, minute, second] = rotations(t, seconds);
        let hand = |turn: f32, tail: f32, tip: f32, width: f32, ink: u32| {
            let (sin, cos) = (turn * TAU).sin_cos();
            let at = |length: f32, dy: i32| {
                (
                    x + (d * length * sin).round() as i32,
                    y - (d * length * cos).round() as i32 + dy,
                )
            };
            let shadow = (d * 0.009).round().max(1.) as i32;
            let stroke = (width * d).max(1.);
            c.lines(
                &[at(-tail, shadow), at(tip, shadow)],
                stroke + 1.,
                0x66081524,
            );
            c.lines(&[at(-tail, 0), at(tip, 0)], stroke, ink);
        };
        hand(hour, 0.035, 0.255, 0.032, color);
        hand(minute, 0.046, 0.385, 0.020, color);
        if seconds {
            hand(second, 0.100, 0.430, 0.009, accent);
        }
        let hub = ((d * 0.032).round() as i32).max(2);
        c.circle(x, y, hub, if seconds { accent } else { color });
        c.circle(x, y, (hub / 2).max(1), 0xff20212a);
    }
}

pub struct Digits {
    tiles: [Image; 10],
    separator: Option<Image>,
}

// Keep artwork square. Only the built-in colon uses a narrower slot.
fn slots(r: R, text: &str, custom_colon: bool) -> Vec<(u8, R)> {
    let bytes = text.as_bytes();
    if !matches!(bytes.len(), 5 | 8)
        || !bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 2 | 5) {
                *b == b':'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return vec![];
    }
    let separators = if bytes.len() == 5 { 1 } else { 2 };
    let digits = bytes.len() as i32 - separators;
    let units = digits * 5 + separators * if custom_colon { 5 } else { 2 };
    let side = r.3.min(r.2 * 5 / units);
    if side < 6 {
        return vec![];
    }
    let colon = if custom_colon { side } else { side * 2 / 5 };
    let mut x = r.0 + (r.2 - digits * side - separators * colon) / 2;
    let y = r.1 + (r.3 - side) / 2;
    bytes
        .iter()
        .map(|&b| {
            let width = if b == b':' { colon } else { side };
            let slot = R(x, y, width, side);
            x += width;
            (b, slot)
        })
        .collect()
}

impl Digits {
    pub fn load(dir: &Path) -> Option<Self> {
        let tiles = (0..10)
            .map(|n| picture(&dir.join(format!("{n}.png")), 256))
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()?;
        let colon = dir.join("colon.png");
        let separator = match colon.symlink_metadata() {
            Ok(_) => Some(picture(&colon, 256)?),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(_) => return None,
        };
        Some(Self { tiles, separator })
    }

    pub fn draw(&self, c: &Canvas, r: R, text: &str, color: u32) {
        for (symbol, cell) in slots(r, text, self.separator.is_some()) {
            if symbol.is_ascii_digit() {
                c.image(&self.tiles[(symbol - b'0') as usize], cell);
            } else if let Some(colon) = &self.separator {
                c.image(colon, cell);
            } else {
                let center = cell.0 + cell.2 / 2;
                let radius = (cell.3 / 17).max(1);
                for step in [1, 2] {
                    c.circle(center, cell.1 + cell.3 * step / 3, radius, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_follow_local_time_across_noon() {
        let mut t = SYSTEMTIME {
            wHour: 12,
            ..Default::default()
        };
        assert_eq!(rotations(t, true), [0., 0., 0.]);
        t.wHour = 15;
        t.wMinute = 30;
        t.wSecond = 45;
        assert_eq!(rotations(t, false), [3.5 / 12., 0.5, 0.]);
        let [hour, minute, second] = rotations(t, true);
        assert!(hour > 3.5 / 12. && minute > 0.5);
        assert_eq!(second, 0.75);
    }

    #[test]
    fn artwork_stays_centered_with_either_separator() {
        for r in [R(17, 33, 435, 115), R(6, 8, 205, 38), R(0, 0, 460, 45)] {
            for text in ["00:09", "12:34:56"] {
                for custom in [false, true] {
                    let row = slots(r, text, custom);
                    assert_eq!(row.len(), text.len());
                    let left = row[0].1 .0 - r.0;
                    let last = row.last().unwrap().1;
                    let right = r.0 + r.2 - last.0 - last.2;
                    assert!(left >= 0 && right >= 0 && (left - right).abs() <= 1);
                    for (ch, cell) in row {
                        assert!(cell.1 >= r.1 && cell.1 + cell.3 <= r.1 + r.3);
                        assert_eq!(cell.2 == cell.3, custom || ch != b':');
                    }
                }
            }
        }
        assert!(slots(R(0, 0, 320, 80), "12:34 PM", true).is_empty());
    }
}
