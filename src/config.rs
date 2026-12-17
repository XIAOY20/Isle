use crate::apps::{self, App};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::PathBuf,
};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

// Only shallow local settings. Bound the depth before serde ever sees nested input.
pub fn parse(text: &str) -> Option<Value> {
    if text.len() > 4 * 1024 * 1024 {
        return None;
    }
    let mut depth = 0u32;
    let (mut quote, mut escape) = (false, false);
    for b in text.bytes() {
        if escape {
            escape = false;
            continue;
        }
        match b {
            b'\\' if quote => escape = true,
            b'"' => quote = !quote,
            b'[' | b'{' if !quote => {
                depth += 1;
                if depth > 40 {
                    return None;
                }
            }
            b']' | b'}' if !quote => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub enabled: bool,
    pub dock: bool,
    pub clock: bool,
    pub bar: bool,
    pub panels: bool,
    pub panel_mode: [i32; 2],
    pub panel_transparency: [i32; 2],
    pub clear_icons: bool,
    pub keep_neutral: bool,
    pub size: i32,
    pub spacing: i32,
    pub glass: i32,
    pub liquid: bool,
    pub reflection: bool,
    pub gap: i32,
    pub zoom: bool,
    pub hover_bounce: bool,
    pub click_bounce: bool,
    pub hide: bool,
    pub running: bool,
    pub style: i32,
    pub clock_source: String,
    pub scale: i32,
    pub clock_transparency: i32,
    pub seconds: bool,
    pub date: bool,
    pub twelve: bool,
    pub stats: bool,
    pub cx: i32,
    pub cy: i32,
    pub lock: bool,
    pub dark: bool,
    pub mode: i32,
    pub tint: i32,
    pub pause: bool,
    pub theme: i32,
    pub pins: Vec<App>,
    pub removed: BTreeMap<String, String>,
    pub confirm_removal: bool,
    pub auto_updates: bool,
    pub library_added: Vec<String>,
    // Key by shortcut path, not by position or by shared launch target.
    pub icons: BTreeMap<String, String>,
}
pub const MAX_PINS: usize = 16;
pub const LIBRARY_ICON: &str = "library";
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            dock: true,
            clock: true,
            bar: true,
            panels: false,
            panel_mode: [2, 2],
            panel_transparency: [65, 65],
            clear_icons: false,
            keep_neutral: false,
            size: 44,
            spacing: 11,
            glass: 42,
            liquid: true,
            reflection: false,
            gap: 12,
            zoom: true,
            hover_bounce: true,
            click_bounce: true,
            hide: false,
            running: true,
            style: 0,
            clock_source: String::new(),
            scale: 100,
            clock_transparency: 0,
            seconds: false,
            date: true,
            twelve: false,
            stats: false,
            cx: 500,
            cy: 45,
            lock: false,
            dark: false,
            mode: 1,
            tint: 0,
            pause: true,
            theme: 0,
            pins: Vec::new(),
            removed: BTreeMap::new(),
            confirm_removal: true,
            auto_updates: true,
            library_added: Vec::new(),
            icons: BTreeMap::new(),
        }
    }
}
pub(crate) fn home() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("IsleDesktop"))
}
impl Settings {
    pub fn water_reflection(&self) -> bool {
        self.reflection && !self.liquid && self.glass == 0
    }

    pub fn panel_alpha(&self, index: usize) -> u8 {
        // The native panel includes its text and icons. Never make it invisible.
        let strength = self.panel_transparency[index].clamp(0, 100);
        (255 - (strength * 153 + 50) / 100) as u8
    }

    pub fn clock_alpha(&self) -> u8 {
        let visible = 100 - self.clock_transparency.clamp(0, 100);
        ((visible * 255 + 50) / 100) as u8
    }

    fn encode(&self) -> Value {
        let mut v = json!({"version":1,"pins": self.pins.iter().map(|p|json!({"name":p.name,"path":p.path,"target":p.target})).collect::<Vec<_>>()});
        if !self.icons.is_empty() {
            v["icons"] = json!(self.icons);
        }
        if !self.clock_source.is_empty() {
            v["clock_source"] = json!(self.clock_source);
        }
        if !self.removed.is_empty() {
            v["removed"] = json!(self.removed);
        }
        if !self.confirm_removal {
            v["confirm_removal"] = json!(false);
        }
        if !self.auto_updates {
            v["auto_updates"] = json!(false);
        }
        if self.panels {
            v["panels"] = json!(true);
        }
        if self.clear_icons {
            v["clear_icons"] = json!(true);
        }
        if self.panel_mode != [2, 2] || self.panel_transparency != [65, 65] {
            v["panel_mode"] = json!(self.panel_mode);
            v["panel_transparency"] = json!(self.panel_transparency);
        }
        if self.keep_neutral {
            v["keep_neutral"] = json!(true);
        }
        if !self.library_added.is_empty() {
            v["library_added"] = json!(self.library_added);
        }
        macro_rules! fields {($($key:ident),*)=>{$(v[stringify!($key)]=json!(self.$key);)*}}
        fields!(
            enabled, dock, clock, bar, size, spacing, glass, liquid, gap, zoom, hide, running,
            style, scale, seconds, date, twelve, stats, cx, cy, lock, dark, mode, tint, pause,
            theme
        );
        if self.clock_transparency != 0 {
            v["clock_transparency"] = json!(self.clock_transparency);
        }
        fields!(hover_bounce, click_bounce, reflection);
        v
    }
    fn decode(v: Value) -> Option<Self> {
        if v["version"].as_u64() != Some(1) {
            return None;
        }
        let mut s = Self::default();
        macro_rules! flags{($($key:ident),*)=>{$(s.$key=v[stringify!($key)].as_bool().unwrap_or(s.$key);)*}}
        macro_rules! nums{($($key:ident:$min:literal..$max:literal),*)=>{$(s.$key=v[stringify!($key)].as_i64().unwrap_or(s.$key as i64).clamp($min,$max) as i32;)*}}
        flags!(
            enabled,
            dock,
            clock,
            bar,
            panels,
            clear_icons,
            keep_neutral,
            zoom,
            hover_bounce,
            click_bounce,
            hide,
            running,
            seconds,
            date,
            twelve,
            stats,
            lock,
            dark,
            pause,
            auto_updates,
            confirm_removal
        );
        nums!(size:28..72,glass:0..100,gap:0..80,style:0..4,scale:65..160,cx:0..1000,cy:0..1000,mode:1..2,tint:0..100,theme:0..2);
        // Old releases calculated this from the icon size on every draw.
        s.spacing = (s.size * 27 / 100).clamp(5, 20);
        nums!(spacing:0..40,clock_transparency:0..100);
        for i in 0..2 {
            if let Some(mode) = v["panel_mode"][i].as_i64() {
                s.panel_mode[i] = mode.clamp(0, 2) as i32;
            }
            if let Some(amount) = v["panel_transparency"][i].as_i64() {
                s.panel_transparency[i] = amount.clamp(0, 100) as i32;
            }
        }
        let valid = |p: &str| p.len() <= 4096 && apps::drive_path(p);
        if let Some(path) = v["clock_source"].as_str().filter(|p| valid(p)) {
            s.clock_source = path.into();
        }
        if let Some(items) = v["removed"].as_object() {
            for (path, name) in items {
                if valid(path) || path == apps::DESKTOP_ICONS {
                    if let Some(name) = name.as_str() {
                        s.removed
                            .insert(path.clone(), name.chars().take(80).collect());
                    }
                }
            }
        }
        if let Some(paths) = v["library_added"].as_array() {
            s.library_added = paths
                .iter()
                .filter_map(Value::as_str)
                .filter(|p| valid(p))
                .map(str::to_owned)
                .collect();
        }
        // A legacy zero-opacity dock intentionally has no background.
        s.liquid = v["liquid"].as_bool().unwrap_or(s.glass > 0);
        s.reflection = !s.liquid && s.glass == 0 && v["reflection"].as_bool().unwrap_or(true);
        for p in v["pins"].as_array()?.iter().take(MAX_PINS) {
            let path = p["path"].as_str()?;
            if apps::desktop_alias(path) {
                if !s.pins.iter().any(apps::is_desktop_toggle) {
                    s.pins.push(apps::desktop_item());
                }
                if let Some(icon) = v["icons"][path]
                    .as_str()
                    .filter(|p| apps::valid_icon_path(p))
                {
                    s.icons.insert(apps::DESKTOP_ICONS.into(), icon.into());
                }
                continue;
            }
            if path.len() > 4096 || path.as_bytes().get(1) != Some(&b':') || path.contains('\0') {
                continue;
            }
            s.pins.push(App {
                name: p["name"].as_str()?.chars().take(80).collect(),
                path: path.into(),
                target: p["target"].as_str().unwrap_or("").into(),
            });
        }
        if let Some(icons) = v["icons"].as_object() {
            for key in std::iter::once(LIBRARY_ICON).chain(s.pins.iter().map(|p| p.path.as_str())) {
                if let Some(path) = icons
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|p| apps::valid_icon_path(p))
                {
                    s.icons.insert(key.into(), path.into());
                }
            }
        }
        Some(s)
    }
    pub fn first() -> Self {
        Self {
            pins: vec![apps::desktop_item()],
            ..Self::default()
        }
    }
    pub fn load() -> (Self, bool) {
        let Some(dir) = home() else {
            return (Self::first(), false);
        };
        Self::load_from(dir)
    }
    fn load_from(dir: PathBuf) -> (Self, bool) {
        let p = dir.join("settings.json");
        if !p.exists() {
            return (Self::first(), true);
        }
        if p.metadata().is_ok_and(|m| m.len() <= 1024 * 1024) {
            if let Some(s) = fs::read_to_string(p)
                .ok()
                .and_then(|t| parse(&t))
                .and_then(Self::decode)
            {
                return (s, true);
            }
        }
        (Self::first(), false)
    }
    pub fn save(&self) -> io::Result<()> {
        let dir = home().ok_or_else(|| io::Error::other("无本地目录"))?;
        self.save_to(dir)
    }
    fn save_to(&self, dir: PathBuf) -> io::Result<()> {
        fs::create_dir_all(&dir)?;
        let tmp = dir.join("settings.tmp");
        let p = dir.join("settings.json");
        let encoded = self.encode().to_string();
        if encoded.len() > 1024 * 1024 {
            return Err(io::Error::other("设置超过 1 MB"));
        }
        let mut f = fs::File::create(&tmp)?;
        f.write_all(encoded.as_bytes())?;
        f.sync_all()?;
        drop(f);
        let wide = |p: &std::path::Path| {
            use std::os::windows::ffi::OsStrExt;
            p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>()
        };
        if unsafe {
            MoveFileExW(
                wide(&tmp).as_ptr(),
                wide(&p).as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn reflection_preference_survives_restart_and_respects_opaque_backgrounds() {
        let mut s = Settings::decode(json!({"version":1,"pins":[],"glass":0,"liquid":false})).unwrap();
        assert!(s.water_reflection());
        s.reflection = false;
        assert!(!Settings::decode(s.encode()).unwrap().water_reflection());
        s.reflection = true;
        assert!(Settings::decode(s.encode()).unwrap().water_reflection());
        s.liquid = true;
        assert!(!Settings::decode(s.encode()).unwrap().reflection);
    }
    use super::*;
    #[test]
    fn panel_material_is_independent_and_bounded() {
        let mut s = Settings::first();
        s.mode = 1;
        s.tint = 37;
        s.panel_mode = [2,1];
        s.panel_transparency = [90,40];
        let mut v = s.encode();
        let restored = Settings::decode(v.clone()).unwrap();
        assert_eq!((restored.mode, restored.tint, restored.panel_mode), (1, 37, [2,1]));
        assert_eq!(restored.panel_transparency, [90,40]);
        v["panel_transparency"] = json!([130,-10]);
        v["panel_mode"] = json!([0,5]);
        let bounded = Settings::decode(v).unwrap();
        assert_eq!((bounded.panel_mode, bounded.panel_alpha(0)), ([0,2],102));
        assert_eq!(bounded.panel_alpha(1), 255);
    }
    #[test]
    fn panel_effects_are_opt_in_and_round_trip() {
        let mut s = Settings::first();
        let old = s.encode();
        assert!(old.get("panels").is_none());
        assert!(!Settings::decode(old.clone()).unwrap().panels);
        assert!(!Settings::decode(old.clone()).unwrap().clear_icons);
        s.clear_icons = true;
        s.panels = true;
        s.keep_neutral = true;
        let mut active = Settings::decode(s.encode()).unwrap();
        assert!(active.panels && active.keep_neutral && active.clear_icons);
        active.clear_icons = false;
        active.panels = false;
        active.keep_neutral = false;
        assert_eq!(old, active.encode());
    }
    #[test]
    fn update_preference_keeps_older_settings_compatible() {
        let mut s = Settings::first();
        let old = s.encode();
        assert!(old.get("auto_updates").is_none());
        assert!(Settings::decode(old.clone()).unwrap().auto_updates);
        s.auto_updates = false;
        let mut restored = Settings::decode(s.encode()).unwrap();
        assert!(!restored.auto_updates);
        restored.auto_updates = true;
        assert_eq!(restored.encode(), old);
    }

    #[test]
    fn atomic_write_reopen() {
        let dir = PathBuf::from("target")
            .join("debug")
            .join("isle-settings-test");
        let mut settings = Settings::default();
        settings.save_to(dir.clone()).unwrap();
        settings.pins.push(App {
            name: "测试程序".into(),
            path: r"C:\Example\App.exe".into(),
            target: "".into(),
        });
        settings.theme = 2;
        settings
            .icons
            .insert(settings.pins[0].path.clone(), r"D:\图标\小岛.png".into());
        settings
            .icons
            .insert(LIBRARY_ICON.into(), r"C:\Test.ico".into());
        settings.glass = 0;
        settings.spacing = 26;
        settings.liquid = false;
        settings.stats = true;
        settings.clock_source = r"C:\Example\时钟.json".into();
        settings.style = 4;
        settings.clock_transparency = 37;
        settings
            .removed
            .insert(apps::DESKTOP_ICONS.into(), "切换桌面图标".into());
        assert!(Settings::decode(settings.encode()).unwrap().confirm_removal);
        settings.confirm_removal = false;
        settings.library_added.push(r"C:\Example\App.exe".into());
        settings.save_to(dir.clone()).unwrap();
        assert!(!dir.join("settings.tmp").exists());
        let (s, valid) = Settings::load_from(dir);
        assert!(valid);
        assert!(!s.confirm_removal);
        assert_eq!(s.encode(), settings.encode());
    }
    #[test]
    fn bounce_settings_are_independent_of_zoom() {
        let mut s = Settings::decode(json!({"version":1,"pins":[],"zoom":false})).unwrap();
        assert!(s.hover_bounce && s.click_bounce && !s.zoom);
        for (hover, click) in [(false, true), (true, false), (false, false)] {
            s.hover_bounce = hover;
            s.click_bounce = click;
            let restored = Settings::decode(s.encode()).unwrap();
            assert_eq!(
                (restored.hover_bounce, restored.click_bounce, restored.zoom),
                (hover, click, false)
            );
        }
    }
    #[test]
    fn clock_transparency_preserves_legacy_appearance() {
        let mut s = Settings::decode(json!({"version":1,"pins":[]})).unwrap();
        assert_eq!((s.clock_transparency, s.clock_alpha()), (0, 255));
        for (requested, saved, alpha) in [(-1, 0, 255), (50, 50, 128), (101, 100, 0)] {
            s.clock_transparency = requested;
            let restored = Settings::decode(s.encode()).unwrap();
            assert_eq!(
                (restored.clock_transparency, restored.clock_alpha()),
                (saved, alpha)
            );
        }
    }
    #[test]
    fn dock_spacing_preserves_old_layout_and_is_independent_of_size() {
        let mut s = Settings::decode(json!({"version":1,"pins":[],"size":46,"gap":13})).unwrap();
        assert_eq!(s.spacing, 12);
        s.size = 72;
        for (requested, expected) in [(0, 0), (12, 12), (80, 40), (-1, 0)] {
            s.spacing = requested;
            let saved = Settings::decode(s.encode()).unwrap();
            assert_eq!((saved.spacing, saved.size, saved.gap), (expected, 72, 13));
        }
    }
    #[test]
    fn dock_material_keeps_legacy_opacity_and_explicit_choice() {
        for opacity in [0, 14, 100] {
            let mut s = Settings::decode(json!({"version":1,"pins":[],"glass":opacity})).unwrap();
            assert_eq!(s.liquid, opacity > 0);
            s.liquid = !s.liquid;
            let saved = Settings::decode(s.encode()).unwrap();
            assert_eq!((saved.liquid, saved.glass), (s.liquid, opacity));
        }
    }
    #[test]
    fn safe_defaults() {
        let s = Settings::default();
        assert!(!s.enabled);
        assert!(s.pause)
    }
    #[test]
    fn desktop_pin_has_no_script_dependency() {
        let legacy = json!({"version":1,"pins":[
            {"name":"A","path":"D:\\A.exe"},
            {"name":"切换桌面图标","path":"D:\\旧目录\\切换桌面图标.vbs","target":"unused"},
            {"name":"duplicate","path":"isle:desktop-icons"},
            {"name":"B","path":"D:\\B.exe"}],
            "icons":{"D:\\旧目录\\切换桌面图标.vbs":"D:\\旧图标.jpg"}
        });
        let s = Settings::decode(legacy).unwrap();
        assert_eq!(s.pins.len(), 3);
        assert_eq!(s.pins[1], apps::desktop_item());
        assert_eq!(s.icons[apps::DESKTOP_ICONS], r"D:\旧图标.jpg");
        let saved = s.encode();
        assert!(!saved.to_string().contains(".vbs"));
        assert_eq!(Settings::decode(saved.clone()).unwrap().encode(), saved);
    }

    #[test]
    fn optional_icons_do_not_change_old_pins() {
        let mut old =
            json!({"version":1,"pins":[{"path":"D:\\A.lnk","name":"A","target":"D:\\App.exe"}]});
        let baseline = Settings::decode(old.clone()).unwrap();
        assert!(baseline.icons.is_empty());
        assert!(baseline.encode().get("icons").is_none());
        old["icons"] = json!({"library":"C:\\grid.ico","D:\\A.lnk":"C:\\image.JPG","D:\\B.exe":"C:\\other.png"});
        let edited = Settings::decode(old.clone()).unwrap();
        assert_eq!(edited.pins, baseline.pins);
        assert_eq!(edited.icons.len(), 2);
        old["icons"]["D:\\A.lnk"] = json!("C:\\program.exe");
        assert_eq!(Settings::decode(old).unwrap().icons.len(), 1);
    }
    #[test]
    fn bounds_and_escapes() {
        assert!(parse(&"[".repeat(41)).is_none());
        assert_eq!(parse(r#"{"v":"a\"{b"}"#).unwrap()["v"], "a\"{b");
        assert!(parse(r#"[}"#).is_none());
    }
    #[test]
    fn roundtrip() {
        let mut s = Settings::default();
        s.pins.push(App {
            name: "测试".into(),
            path: r"C:\Test.exe".into(),
            target: "".into(),
        });
        s.glass = 0;
        s.size = 55;
        s.stats = true;
        assert_eq!(Settings::decode(s.encode()).unwrap().encode(), s.encode())
    }
    #[test]
    fn malformed() {
        assert!(Settings::decode(json!({"version":2})).is_none());
        let s = Settings::decode(json!({"version":1,"pins":[],"size":-2,"cy":54321,"theme":123}))
            .unwrap();
        assert_eq!((s.size, s.cy, s.theme), (28, 1000, 2))
    }
}
