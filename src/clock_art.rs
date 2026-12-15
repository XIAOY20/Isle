//! 本机时钟素材。只读取图像、字体和声明式布局。
use crate::{
    apps,
    canvas::{alpha, Canvas, Image, PrivateFont, LIGHT, NUM, R, UI},
    clock_images::{Dial, Digits},
    config::{self, Settings},
    ui::{time_string, CLOCK_H, CLOCK_W},
};
use serde_json::{json, Value};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Foundation::SYSTEMTIME;

const FROST: &str = include_str!("../时钟皮肤/霜棱.json");
const BAD: &str = "时钟模板格式有误，请参考「时钟皮肤」里的月笺.json。";
const FILE: &str = "素材不可用。请选择 16 MB 以内的本地文件，图片每边最多 4096 像素。";
const FONT: &str = "该字体无法完整显示时钟字符，请换用支持数字和冒号的 TTF 或 OTF。";
const DIGITS: &str = "数字素材需包含同一目录下的 0.png 至 9.png，可选 colon.png。";
type Result<T> = std::result::Result<T, &'static str>;

pub fn valid_file(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|p| p.len() <= 4096 && apps::local_file(p))
        && path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Graphics;

    #[test]
    fn templates_require_a_clock_and_cannot_reach_outside_the_folder() {
        let dir = Path::new(".");
        for layer in [
            json!({"type":"time","rect":[0,0,350,120],"font":"../font.ttf"}),
            json!({"type":"time","rect":[0,0,500,40]}),
            json!({"type":"time","rect":[0,0,410,40],"color":"invalid"}),
            json!({"type":"command","rect":[0,0,140,80]}),
            json!({"type":"date","rect":[0,0,240,40]}),
        ] {
            assert!(Skin::layout(json!({"isleClock":1,"layers":[layer]}), dir).is_err());
        }
        assert!(Skin::load(r"\\server\share\skin.json").is_err());
    }

    #[test]
    fn clock_sources_render_real_time() {
        let _g = Graphics::init();
        let root = std::env::current_dir().unwrap();
        let temp = root.join(r"target\debug\clock-test");
        std::fs::create_dir_all(&temp).unwrap();
        let frame = |skin: &Skin, hour: u16, minutes: u16, seconds: bool, twelve: bool| {
            let mut c = Canvas::new(CLOCK_W, CLOCK_H, 1.);
            let s = Settings {
                seconds,
                twelve,
                stats: true,
                ..Settings::default()
            };
            let t = SYSTEMTIME {
                wHour: hour,
                wMinute: minutes,
                wSecond: 39,
                wDayOfWeek: 3,
                wMonth: 12,
                wDay: 19,
                ..Default::default()
            };
            skin.draw(&c, (0, 0), 1., &s, t, (8, 20));
            c.finish();
            let pixels = c.img.pixels().to_vec();
            assert!(pixels.iter().filter(|p| **p >> 24 > 0).count() > 150);
            pixels
        };
        let check = |p: &Path| {
            let skin = Skin::load(p.to_str().unwrap()).unwrap();
            assert_ne!(
                frame(&skin, 0, 22, false, false),
                frame(&skin, 13, 39, false, false)
            );
            assert_ne!(
                frame(&skin, 13, 39, false, false),
                frame(&skin, 13, 39, true, true)
            );
        };
        check(&root.join(r"时钟皮肤\月笺.json"));
        let installed = std::env::var_os("ISLE_TEST_INSTALL_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.clone());
        let featured = installed.join(r"时钟皮肤\精选");
        for name in ["潮汐", "山月", "雾笺", "月弦"] {
            let path = featured.join(format!("{name}.json"));
            check(&path);
            let skin = Skin::load(path.to_str().unwrap()).unwrap();
            assert_eq!(skin.name, name);
            if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
                let c = Canvas::new(CLOCK_W, CLOCK_H, 1.);
                c.fill(R(0, 0, CLOCK_W, CLOCK_H), 0, 0xff292932);
                let t = SYSTEMTIME {
                    wHour: 20,
                    wMinute: 23,
                    wSecond: 8,
                    wDayOfWeek: 3,
                    wMonth: 12,
                    wDay: 16,
                    ..Default::default()
                };
                let s = Settings {
                    date: true,
                    seconds: true,
                    ..Settings::default()
                };
                skin.draw(&c, (0, 0), 1., &s, t, (0, 0));
                c.finish();
                assert!(c.img.save(&format!(r"{}\{name}.png", dir)));
            }
        }
        let compare_preset = |slot, path: &Path| {
            let bundled = Skin::preset(slot).unwrap().unwrap();
            let imported = Skin::load(path.to_str().unwrap()).unwrap();
            assert_eq!(bundled.name, imported.name);
            for (seconds, twelve) in [(false, false), (true, true)] {
                assert_eq!(
                    frame(&bundled, 19, 20, seconds, twelve),
                    frame(&imported, 19, 20, seconds, twelve)
                );
            }
        };
        compare_preset(1, &root.join(r"时钟皮肤\霜棱.json"));
        check(&root.join(r"assets\桌面猫咪.jpg"));
        let script = Skin::preset(3).unwrap().unwrap();
        assert_eq!(script.name, "晴笺");
        assert_ne!(
            frame(&script, 9, 0, false, false),
            frame(&script, 19, 20, true, true)
        );
        check(&root.join(r"时钟皮肤\霜棱.ttf"));
        if let Some(path) = std::env::var_os("ISLE_TEST_CLOCK") {
            check(Path::new(&path));
        }
        for i in 0..10 {
            let tile = Canvas::new(90, 90, 1.);
            tile.center(R(0, 0, 90, 90), &i.to_string(), 60, 0xffffffff);
            tile.finish();
            assert!(tile
                .img
                .save(temp.join(format!("{i}.png")).to_str().unwrap()));
        }
        check(&temp);
        check(&temp.join("0.png"));
        check(&temp.join("1.png"));
    }
}

pub struct Skin {
    pub name: String,
    layers: Vec<Layer>,
}

enum Item {
    Time,
    Date,
    Weekday,
    Stats,
    Text(String),
    Image(Image),
    Dial(Dial),
    Digits(Box<Digits>),
}
struct Layer {
    item: Item,
    bounds: R,
    size: i32,
    color: Option<u32>,
    opacity: i32,
    family: &'static str,
    font: Option<PrivateFont>,
}

fn local_asset(dir: &Path, file: &str) -> Result<PathBuf> {
    if file.is_empty() || file.contains(['\\', '/', ':']) || matches!(file, "." | "..") {
        return Err(BAD);
    }
    let path = dir.join(file);
    if !valid_file(&path) {
        return Err(FILE);
    }
    Ok(path)
}

fn read_text(file: &Path) -> Result<String> {
    let mut b = Vec::new();
    std::fs::File::open(file)
        .map_err(|_| FILE)?
        .take(65537)
        .read_to_end(&mut b)
        .map_err(|_| FILE)?;
    if b.len() > 65536 {
        return Err(BAD);
    }
    if let Some(raw) = b.strip_prefix(&[0xff, 0xfe]) {
        return String::from_utf16(
            &raw.chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .map_err(|_| BAD);
    }
    String::from_utf8(b).map_err(|_| BAD)
}

impl Skin {
    // Keep the five saved style slots. Presets never change the DIY source.
    pub fn preset(style: i32) -> Result<Option<Self>> {
        let layout = match style {
            1 => config::parse(FROST).ok_or(BAD)?,
            3 => Self::script_clock(),
            _ => return Ok(None),
        };
        Self::build(layout, None).map(Some)
    }

    fn script_clock() -> Value {
        json!({"isleClock":1,"name":"晴笺","layers":[
            {"type":"weekday","rect":[6,2,448,125],"font":"script","opacity":40,"size":104},
            {"type":"time","rect":[6,53,448,68],"font":"sans","size":68},
            {"type":"date","rect":[0,122,460,30],"size":19},
            {"type":"stats","rect":[0,155,460,26],"size":15}
        ]})
    }
    pub fn load(source: &str) -> Result<Self> {
        if source.len() > 4096 || !apps::drive_path(source) {
            return Err(FILE);
        }
        let path = Path::new(source);
        let group = valid_file(&path.join("0.png"));
        let path = if group {
            path.join("0.png")
        } else {
            path.to_owned()
        };
        if !valid_file(&path) {
            return Err(FILE);
        }
        let dir = path.parent().ok_or(FILE)?;
        let name = path.file_stem().and_then(|v| v.to_str()).unwrap_or("DIY");
        let file = path.file_name().and_then(|v| v.to_str()).ok_or(FILE)?;
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut main = json!({"type":"time","rect":[4,8,452,108],"size":112});
        let mut date = json!({"type":"date","rect":[0,119,460,34],"size":20});
        let mut stats = json!({"type":"stats","rect":[0,155,460,26],"size":15});
        let mut title = name.to_owned();
        match ext.as_str() {
            "json" => return Self::layout(config::parse(&read_text(&path)?).ok_or(BAD)?, dir),
            "ttf" | "otf" => main["font"] = json!(file),
            "png" if name == "0" => {
                title = dir
                    .file_name()
                    .and_then(|v| v.to_str())
                    .unwrap_or("数字组")
                    .to_string();
                main["type"] = json!("digits");
            }
            "png" | "jpg" | "jpeg" => {
                main = json!({"type":"dial","file":file,"rect":[157,1,146,146]});
                date = json!({"type":"date","rect":[0,150,460,22],"size":15});
                stats = json!({"type":"stats","rect":[0,171,460,15],"size":11});
            }
            _ => return Err("支持 TTF、OTF、PNG、JPG 和时钟 JSON 模板。"),
        }
        let mut skin = Self::layout(
            json!({"isleClock":1,"name":title,"layers":[main,date,stats]}),
            dir,
        )?;
        if let Some(f) = &skin.layers[0].font {
            skin.name = f.name().to_owned();
        }
        Ok(skin)
    }

    fn layout(v: Value, dir: &Path) -> Result<Self> {
        Self::build(v, Some(dir))
    }

    fn build(v: Value, dir: Option<&Path>) -> Result<Self> {
        if v["isleClock"].as_u64() != Some(1) {
            return Err(BAD);
        }
        let list = v["layers"].as_array().ok_or(BAD)?;
        if !(1..=12).contains(&list.len()) {
            return Err(BAD);
        }
        let mut layers = Vec::new();
        let mut fonts = 0;
        let mut has_time = false;
        for l in list {
            let rect = l["rect"].as_array().ok_or(BAD)?;
            if rect.len() != 4 {
                return Err(BAD);
            }
            let n = |i: usize| {
                rect[i]
                    .as_i64()
                    .filter(|n| (0..=CLOCK_W as i64).contains(n))
                    .map(|n| n as i32)
                    .ok_or(BAD)
            };
            let bounds = R(n(0)?, n(1)?, n(2)?, n(3)?);
            if bounds.2 < 12
                || bounds.3 < 12
                || bounds.0 + bounds.2 > CLOCK_W
                || bounds.1 + bounds.3 > CLOCK_H
            {
                return Err(BAD);
            }
            let file = || local_asset(dir.ok_or(BAD)?, l["file"].as_str().ok_or(BAD)?);
            let item = match l["type"].as_str().ok_or(BAD)? {
                "time" => Item::Time,
                "date" => Item::Date,
                "weekday" => Item::Weekday,
                "stats" => Item::Stats,
                "text" => Item::Text(l["text"].as_str().ok_or(BAD)?.chars().take(80).collect()),
                "image" => {
                    let p = file()?;
                    if !p.extension().and_then(|v| v.to_str()).is_some_and(|s| {
                        matches!(s.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")
                    }) {
                        return Err(FILE);
                    }
                    Item::Image(Image::artwork(p.to_str().ok_or(FILE)?).ok_or(FILE)?)
                }
                "dial" => Item::Dial(Dial::load(&file()?).ok_or(FILE)?),
                "digits" => Item::Digits(Box::new(Digits::load(dir.ok_or(BAD)?).ok_or(DIGITS)?)),
                _ => return Err(BAD),
            };
            if matches!(item, Item::Time | Item::Dial(_) | Item::Digits(_)) {
                has_time = true
            }
            let mut font = None;
            let family = match l["font"].as_str().unwrap_or("sans") {
                "sans" => {
                    if matches!(item, Item::Time) {
                        LIGHT
                    } else {
                        UI
                    }
                }
                "serif" => "Georgia",
                "script" => "Segoe Script",
                "mono" => "Consolas",
                s => {
                    fonts += 1;
                    if fonts > 3 {
                        return Err(BAD);
                    }
                    let weekday = matches!(item, Item::Weekday);
                    font = Some(if let Some(dir) = dir {
                        let p = local_asset(dir, s)?;
                        if weekday {
                            PrivateFont::load_weekday(&p)
                                .ok_or("星期字体缺少英文字母或格式不受支持。")?
                        } else {
                            PrivateFont::load(&p).ok_or(FONT)?
                        }
                    } else {
                        let bytes: &'static [u8] = match s {
                            "霜棱.ttf" => include_bytes!("../时钟皮肤/霜棱.ttf"),
                            _ => return Err(FONT),
                        };
                        PrivateFont::embedded(bytes, weekday).ok_or(FONT)?
                    });
                    NUM
                }
            };
            if font.is_none() && matches!(item, Item::Time | Item::Weekday) {
                font = PrivateFont::system(family);
            }
            let color = if l["color"].is_null() {
                None
            } else {
                let hex = l["color"]
                    .as_str()
                    .and_then(|s| s.strip_prefix('#'))
                    .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or(BAD)?;
                Some(u32::from_str_radix(hex, 16).map_err(|_| BAD)?)
            };
            let size = l["size"].as_i64().unwrap_or(22).clamp(8, 180) as i32;
            let opacity = l["opacity"].as_i64().unwrap_or(100).clamp(1, 100) as i32;
            layers.push(Layer {
                item,
                bounds,
                size,
                color,
                opacity,
                family,
                font,
            });
        }
        if !has_time {
            return Err("模板中需要时间、数字组或指针表盘。");
        }
        Ok(Self {
            name: v["name"]
                .as_str()
                .unwrap_or("DIY")
                .chars()
                .take(48)
                .collect(),
            layers,
        })
    }
    pub fn draw(
        &self,
        c: &Canvas,
        origin: (i32, i32),
        z: f32,
        s: &Settings,
        t: SYSTEMTIME,
        stats: (u32, u32),
    ) {
        let time = time_string(t, s.twelve, s.seconds);
        let day = t.wDayOfWeek as usize % 7;
        let px = |n: i32| (n as f32 * z).round() as i32;
        for l in &self.layers {
            let R(x, y, w, h) = l.bounds.scaled(z);
            let r = R(origin.0 + x, origin.1 + y, w, h);
            let color = alpha(
                l.color.unwrap_or(if s.dark { 0x101928 } else { 0xfffdf7 }),
                l.opacity * 255 / 100,
            );
            let text = match &l.item {
                Item::Time => time.clone(),
                Item::Weekday if s.date => [
                    "Sunday",
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                ][day]
                    .into(),
                Item::Date if s.date => format!(
                    "{}月{}日    星 期 {}",
                    t.wMonth,
                    t.wDay,
                    ["日", "一", "二", "三", "四", "五", "六"][day]
                ),
                Item::Stats if s.stats => format!("CPU  {}%      RAM  {}%", stats.0, stats.1),
                Item::Text(text) => text.clone(),
                Item::Image(img) => {
                    c.image(img, r);
                    continue;
                }
                Item::Dial(d) => {
                    d.draw(c, r, t, s.seconds, color);
                    continue;
                }
                Item::Digits(d) => {
                    if let Some((digits, period)) = time.split_once(' ') {
                        let label = px(44).min(w / 4);
                        d.draw(c, R(r.0, r.1, w - label, h), digits, color);
                        c.center(R(r.0 + w - label, r.1, label, h), period, px(16), color);
                    } else {
                        d.draw(c, r, &time, color)
                    }
                    continue;
                }
                _ => continue,
            };
            let mut size = px(l.size).max(1);
            if let Some(f) = &l.font {
                let mut area = r;
                let mut formatted = text.as_str();
                if matches!(l.item, Item::Time) {
                    if let Some((digits, period)) = text.split_once(' ') {
                        let label = px(44).min(w / 4);
                        area.2 -= label;
                        formatted = digits;
                        c.center(R(r.0 + area.2, r.1, label, h), period, px(16), color);
                    }
                    let mut shadow = area;
                    shadow.1 += px(2);
                    c.private_text(
                        f,
                        shadow,
                        formatted,
                        size,
                        alpha(0x081220, 60 * l.opacity / 100),
                    );
                }
                if c.private_text(f, area, formatted, size, color) {
                    continue;
                }
            }
            if matches!(l.item, Item::Time) {
                size = size
                    .min((w as f32 / (text.len() as f32 * 0.65 + 0.2)) as i32)
                    .min(h * 4 / 5)
                    .max(1);
            }
            if matches!(l.item, Item::Time | Item::Date) {
                c.text(
                    R(r.0, r.1 + px(2), w, h),
                    &text,
                    size,
                    0x42081220,
                    (l.family, false),
                    1,
                );
            }
            c.text(r, &text, size, color, (l.family, false), 1);
        }
    }
}
