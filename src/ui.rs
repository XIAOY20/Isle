use crate::{
    apps::{self, App},
    canvas::*,
    clock_art::Skin,
    config::{Settings, LIBRARY_ICON, MAX_PINS},
    glass, scene,
    startup::Mode as StartupMode,
    update::{self, State as UpdateState},
};
use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

pub const W: i32 = 1032;
pub const H: i32 = 696;
const RAIL: i32 = 198;
const L: i32 = RAIL + 28;
const D: i32 = W - L - 28;
const DOCK_PREVIEW: R = R(L, 118, D, 150);
pub const PER_PAGE: usize = 24;
pub const WHITE: u32 = 0xfff3f3f3;
const NAV: [&str; 5] = ["桌面总览", "快捷栏", "时钟", "任务栏", "应用库"];

const BASE: Color = 0xff0a0a0a;
const RAIL_BG: Color = 0xff101010;
const CARD: Color = 0xff1a1a1a;
const SOFT: Color = 0xffb5b5b5;
const FOOTER: Color = 0xffdedede;
const LINE: Color = 0xff2e2e2e;
const TRACK: Color = 0xff464646;
const GREEN: Color = 0xff9ddbbc;
const GOLD: Color = 0xffff9156;

fn preference(path: *const u16, key: *const u16, fallback: u32) -> u32 {
    use windows_sys::Win32::System::Registry::*;
    let mut value = 0u32;
    let mut size = 4;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path,
            key,
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    if result == 0 {
        value
    } else {
        fallback
    }
}
pub fn text_scale() -> f32 {
    use windows_sys::w;
    preference(
        w!("Software\\Microsoft\\Accessibility"),
        w!("TextScaleFactor"),
        100,
    )
    .clamp(100, 225) as f32
        / 100.
}

pub const CLOCK_W: i32 = 460;
pub const CLOCK_H: i32 = 186;

fn desktop_cat() -> Option<Image> {
    let jpg = Image::embedded_jpeg(include_bytes!("../assets/桌面猫咪.jpg"), 192)?;
    // Clip the default tile once, without disturbing the live preview's clip.
    let mut tile = Canvas::new(192, 192, 1.);
    let bounds = R(0, 0, 192, 192);
    tile.clip(bounds, 46);
    tile.image(&jpg, bounds);
    tile.finish();
    let mut icon = Image::new(192, 192);
    icon.pixels().copy_from_slice(tile.img.pixels());
    Some(icon)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    AutoUpdates,
    ConfirmRemoval,
    Autostart,
    Dock,
    Clock,
    Bar,
    Panels,
    KeepNeutral,
    ClearIcons,
    Liquid,
    Reflection,
    Zoom,
    HoverBounce,
    ClickBounce,
    Hide,
    Running,
    Seconds,
    Date,
    Twelve,
    Stats,
    Lock,
    Dark,
    Pause,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    Size,
    Spacing,
    Glass,
    Gap,
    Scale,
    ClockTransparency,
    PanelTransparency(usize),
    Tint,
}
impl Slide {
    pub fn values(self, s: &Settings) -> (i32, i32, i32) {
        match self {
            Self::Size => (28, 72, s.size),
            Self::Spacing => (0, 40, s.spacing),
            Self::Glass => (0, 100, s.glass),
            Self::Gap => (0, 80, s.gap),
            Self::Scale => (65, 160, s.scale),
            Self::ClockTransparency => (0, 100, s.clock_transparency),
            Self::PanelTransparency(i) => (0, 100, s.panel_transparency[i]),
            Self::Tint => (0, 100, s.tint),
        }
    }
    pub fn adjust(self, s: &mut Settings, x: i32, r: R) {
        let (lo, hi, _) = self.values(s);
        let v = lo + ((x - r.0).clamp(0, r.2) * (hi - lo) + r.2 / 2) / r.2;
        self.set(s, v);
    }
    pub fn set(self, s: &mut Settings, v: i32) {
        let (lo, hi, _) = self.values(s);
        *match self {
            Self::Size => &mut s.size,
            Self::Spacing => &mut s.spacing,
            Self::Glass => &mut s.glass,
            Self::Gap => &mut s.gap,
            Self::Scale => &mut s.scale,
            Self::ClockTransparency => &mut s.clock_transparency,
            Self::PanelTransparency(i) => &mut s.panel_transparency[i],
            Self::Tint => &mut s.tint,
        } = v.clamp(lo, hi);
        if self == Self::Glass && s.glass > 0 {
            s.reflection = false;
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Updates,
    CheckUpdate,
    DownloadUpdate,
    CancelDownload,
    InstallUpdate,
    ReleasePage,
    Page(usize),
    Enable,
    Toggle(Key),
    Slider(Slide),
    Theme(i32),
    Mode(i32),
    PanelMode(usize, i32),
    Style(i32),
    Pick(usize),
    ChangeIcon,
    ResetIcon,
    Move(i32),
    Remove,
    Add,
    AddDesktop,
    Scan,
    ResetClock,
    ImportClock,
    Launch(usize),
    Pin(usize),
    LibraryMode(LibraryMode),
    Forget(usize),
    SelectApp(usize),
    SelectPage,
    ClearSelection,
    ForgetSelected,
    SkipPrompt,
    Recover(usize),
    List(i32),
    Min,
    Hide,
    Quit,
    Cancel,
    Confirm,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryMode {
    Browse,
    Manage,
    Multi,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    Updates,
    RegularStartup(&'static str),
    Remove,
    Forget { apps: Vec<App>, skip: bool },
}
pub struct View {
    pub updates: update::Checker,
    pub update_message: Option<&'static str>,
    pub s: Settings,
    pub page: usize,
    /// Dock slot. Zero is the library, then pinned applications from one.
    pub selected: usize,
    pub batch: usize,
    pub focus: Option<Action>,
    // Dialogs keep a default action for Enter, even after a mouse click.
    keyboard_navigation: bool,
    pub pressed: Option<Action>,
    pub hover: Option<Action>,
    pub hits: Vec<(R, Action)>,
    pub dialog: Option<Confirm>,
    pub hint: String,
    pub warning: String,
    pub panel_warning: Option<&'static str>,
    pub material_warning: Option<&'static str>,
    pub bar_pending: bool,
    pub autostart: Result<StartupMode, &'static str>,
    login_note: String,
    pub paused: bool,
    pub cpu: u32,
    pub mem: u32,
    pub live: Vec<App>,
    pub library: Vec<App>,
    // Indices can move when the grid is refreshed. Key selections by shortcut.
    pub marked: HashSet<String>,
    pub library_mode: LibraryMode,
    pub scanning: bool,
    pub clock_skin: Option<Skin>,
    pub logo: Image,
    pub dock_motion: crate::dock_motion::DockMotion,
    pub preview_motion: crate::dock_motion::DockMotion,
    pub dock_tiles: RefCell<Vec<DockTile>>,
    pub dock_glass: RefCell<Option<glass::DockGlass>>,
    pub glint: Option<f32>,
    pub motion: Option<(Action, i32, std::time::Instant)>,
    pub fine: Option<(Slide, i32)>,
    pub scene: OnceCell<Image>,
    pub cache: RefCell<HashMap<String, Option<Image>>>,
    custom: HashMap<String, Image>,
}
impl View {
    pub fn new(s: Settings, logo: Image) -> Self {
        let selected = usize::from(!s.pins.is_empty());
        let clock_skin = match s.style {
            4 => Skin::load(&s.clock_source).ok(),
            n => Skin::preset(n).unwrap_or_default(),
        };
        let custom = s
            .icons
            .iter()
            .filter_map(|(key, path)| apps::custom_icon(path, 128).map(|img| (key.clone(), img)))
            .collect();
        Self {
            dock_motion: Default::default(),
            preview_motion: Default::default(),
            dock_tiles: RefCell::new(Vec::new()),
            dock_glass: RefCell::new(None),
            glint: None,
            motion: None,
            fine: None,
            s,
            page: 0,
            selected,
            batch: 0,
            focus: None,
            keyboard_navigation: false,
            pressed: None,
            hover: None,
            hits: vec![],
            dialog: None,
            hint: String::new(),
            warning: String::new(),
            panel_warning: None,
            material_warning: None,
            bar_pending: false,
            autostart: Ok(StartupMode::Off),
            login_note: String::new(),
            updates: update::Checker::default(),
            update_message: None,
            paused: false,
            cpu: 0,
            mem: 0,
            live: vec![],
            library: vec![],
            marked: HashSet::new(),
            library_mode: LibraryMode::Browse,
            scanning: false,
            clock_skin,
            logo,
            scene: OnceCell::new(),
            cache: RefCell::new(HashMap::new()),
            custom,
        }
    }
    fn selected_key(&self) -> Option<&str> {
        if self.selected == 0 {
            Some(LIBRARY_ICON)
        } else {
            self.s.pins.get(self.selected - 1).map(|p| p.path.as_str())
        }
    }
    pub fn set_icon(&mut self, path: Option<&str>) -> bool {
        let Some(key) = self.selected_key().map(str::to_owned) else {
            return false;
        };
        if let Some(path) = path {
            // Validate before replacing the old image, even for the same path.
            let Some(img) = apps::custom_icon(path, 128) else {
                return false;
            };
            self.custom.insert(key.clone(), img);
            self.s.icons.insert(key, path.to_owned());
        } else {
            self.custom.remove(&key);
            self.s.icons.remove(&key);
        }
        true
    }
    pub fn pins_changed(&mut self) {
        self.selected = self.selected.min(self.s.pins.len());
        self.s
            .icons
            .retain(|key, _| key == LIBRARY_ICON || self.s.pins.iter().any(|a| a.path == *key));
        self.custom.retain(|key, _| self.s.icons.contains_key(key));
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<(R, Action)> {
        self.hits.iter().rev().copied().find(|(r, a)| {
            if matches!(a, Action::Slider(_)) {
                R(r.0 - 8, r.1, r.2 + 16, r.3).inside(x, y)
            } else {
                r.inside(x, y)
            }
        })
    }
    pub fn page_apps(&self) -> &[App] {
        let start = (self.batch * PER_PAGE).min(self.library.len());
        &self.library[start..(start + PER_PAGE).min(self.library.len())]
    }
    pub fn page_selected(&self) -> bool {
        !self.page_apps().is_empty()
            && self
                .page_apps()
                .iter()
                .all(|app| self.marked.contains(&app.path))
    }
    pub fn catalog(&mut self) {
        self.marked.clear();
        self.hover = None;
        if self.library_mode == LibraryMode::Removed {
            self.library = self
                .s
                .removed
                .iter()
                .map(|(path, name)| App {
                    path: path.clone(),
                    name: name.clone(),
                    target: String::new(),
                })
                .collect();
            return;
        }
        self.library = vec![apps::desktop_item()];
        self.library.extend(self.s.pins.iter().cloned());
        let hidden = &self.s.removed;
        let mut paths = std::collections::HashSet::new();
        self.library.retain(|a| {
            !hidden.keys().any(|p| p.eq_ignore_ascii_case(&a.path))
                && paths.insert(a.path.to_lowercase())
        });
        for path in &self.s.library_added {
            if !hidden.keys().any(|p| p.eq_ignore_ascii_case(path))
                && paths.insert(path.to_lowercase())
            {
                if let Some(app) = apps::from_path(path) {
                    self.library.push(app);
                }
            }
        }
    }
    pub fn dock_list(&self) -> Vec<App> {
        let mut list = self.s.pins.clone();
        if self.s.running {
            for app in &self.live {
                if list.len() >= MAX_PINS {
                    break;
                }
                if !list.iter().any(|a| apps::matches(a, app)) {
                    list.push(app.clone())
                }
            }
        }
        list
    }
    pub fn icon(&self, c: &Canvas, a: &App, r: R) {
        if let Some(img) = self.custom.get(&a.path) {
            c.image(img, r);
            return;
        }
        let mut map = self.cache.borrow_mut();
        if map.len() > 120 {
            map.clear()
        }
        let img = map.entry(a.path.clone()).or_insert_with(|| {
            if apps::is_desktop_toggle(a) {
                desktop_cat()
            } else {
                Image::icon(apps::icon(a, 96), 96)
            }
        });
        if let Some(i) = img {
            c.image(i, r)
        } else {
            c.fill(r, r.2 / 4, 0xff3e3e3e);
            c.center(
                r,
                &a.name.chars().take(1).collect::<String>(),
                (r.2 * 5 / 10).max(10),
                WHITE,
            )
        }
    }
    pub fn refresh_startup(&mut self) -> bool {
        let status = crate::startup::status();
        let note = crate::startup::last_login();
        let changed = self.autostart != status || self.login_note != note;
        self.autostart = status;
        self.login_note = note;
        changed
    }

    pub fn add_hit(&mut self, r: R, a: Action) {
        self.hits.push((r, a))
    }

    pub fn begin_motion(&mut self, a: Action) {
        let from = match a {
            Action::Page(_) => self.page as i32,
            Action::Mode(_) => self.s.mode - 1,
            Action::PanelMode(i, _) => self.s.panel_mode[i],
            Action::Style(_) => self.s.style,
            _ => 0,
        };
        self.motion = Some((a, from, std::time::Instant::now()));
    }
    pub fn elapsed(&self) -> f32 {
        self.motion
            .map(|(_, _, start)| (start.elapsed().as_secs_f32() / 0.205).clamp(0., 1.))
            .unwrap_or(1.)
    }
    fn position(&self, a: Action, to: i32) -> f32 {
        if let Some((moving, from, _)) = self.motion {
            if a == moving {
                let p = self.elapsed();
                return to as f32 + (from - to) as f32 * (1. - p).powi(3);
            }
        }
        to as f32
    }
    pub fn visible_focus(&self) -> Option<Action> {
        self.focus.filter(|_| self.keyboard_navigation)
    }
    pub fn pointer_input(&mut self) -> bool {
        let had_ring = self.visible_focus().is_some();
        self.keyboard_navigation = false;
        had_ring
    }
    pub fn tab(&mut self, back: bool) {
        self.keyboard_navigation = true;
        let mut order = Vec::new();
        for &(_, a) in &self.hits {
            if !order.contains(&a) {
                order.push(a);
            }
        }
        let len = order.len();
        if len == 0 {
            self.focus = None;
            return;
        }
        let i = self.focus.and_then(|a| order.iter().position(|&b| b == a));
        self.focus = Some(
            order[match i {
                Some(i) if back => (i + len - 1) % len,
                Some(i) => (i + 1) % len,
                None if back => len - 1,
                None => 0,
            }],
        );
    }
    fn feedback(&self, c: &Canvas, r: R, radius: i32, a: Action) {
        if self.pressed == Some(a) {
            c.fill(r, radius, 0x30000000);
        } else if self.hover == Some(a) {
            c.fill(r, radius, alpha(WHITE, 26));
        }
    }
    fn button(&mut self, c: &Canvas, r: R, a: Action, text: &str, active: bool) {
        let radius = r.3 / 2;
        c.fill(r, radius, if active { WHITE } else { CARD });
        if !active {
            c.stroke(r, radius, alpha(SOFT, 55));
        }
        if active && self.hover == Some(a) {
            c.fill(r, radius, 0x22000000);
        }
        self.feedback(c, r, radius, a);
        c.text(
            r,
            text,
            14,
            if active { BASE } else { WHITE },
            (UI, active),
            1,
        );
        self.add_hit(r, a);
    }
    fn switch(&mut self, c: &Canvas, x: i32, y: i32, k: Key, on: bool) {
        let a = Action::Toggle(k);
        let r = R(x, y, 44, 24);
        let progress = if self.motion.is_some_and(|(m, _, _)| m == a) {
            self.elapsed()
        } else {
            1.
        };
        let t = 1. - (1. - progress).powi(3);
        let z = if on { t } else { 1. - t };
        if self.hover == Some(a) {
            c.fill(r.inset(-4), 16, alpha(WHITE, 30));
        }
        c.fill(r, 12, if on { WHITE } else { TRACK });
        let cx = x + 12 + (20. * z).round() as i32;
        let stretch = if self.pressed == Some(a) { 2 } else { 0 };
        c.fill(
            R(cx - 9 - stretch, y + 3, 18 + 2 * stretch, 18),
            9,
            if on { RAIL_BG } else { WHITE },
        );
        self.add_hit(r.inset(-6), a)
    }
    fn badge(&mut self, c: &Canvas, r: R, a: Action, ico: char) {
        let close = a == Action::Hide && self.hover == Some(a);
        if close {
            c.fill(r, 8, 0xffc42b37);
        }
        self.feedback(c, r, 8, a);
        c.glyph(r, ico, 14, WHITE);
        self.add_hit(r, a);
    }
    fn panel(&self, c: &Canvas, r: R) {
        c.fade(r, 16, CARD, 0xff111111);
        c.stroke(r, 16, LINE);
    }
    fn segment(&mut self, c: &Canvas, r: R, actions: &[(Action, &str)], which: usize) {
        c.fill(r, 11, BASE);
        let w = (r.2 - 6) / actions.len() as i32;
        let f = self.position(actions[which].0, which as i32);
        let selected = R(r.0 + 3 + (f * w as f32).round() as i32, r.1 + 3, w, r.3 - 6);
        c.fill(selected, 8, WHITE);
        c.stroke(selected, 8, alpha(SOFT, 56));
        for (i, &(a, name)) in actions.iter().enumerate() {
            let block = R(r.0 + 3 + i as i32 * w, r.1 + 3, w, r.3 - 6);
            self.feedback(c, block, 8, a);
            c.text(
                block,
                name,
                14,
                if i == which { BASE } else { WHITE },
                (UI, i == which),
                1,
            );
            self.add_hit(block, a);
        }
    }
    fn track(&mut self, c: &Canvas, x: i32, y: i32, w: i32, id: Slide, unit: &str) {
        let (lo, hi, v) = id.values(&self.s);
        let dx = (w * (v - lo) + (hi - lo) / 2) / (hi - lo);
        let a = Action::Slider(id);
        let hot = self.hover == Some(a) || self.fine.is_some_and(|(k, _)| k == id);
        c.fill(R(x, y - 2, w, 4), 2, TRACK);
        if dx > 0 {
            c.fill(R(x, y - 2, dx, 4), 2, WHITE);
        }
        if hot {
            c.circle(x + dx, y, 15, alpha(WHITE, 36));
        }
        c.circle(x + dx, y + 1, 11, 0x90000000);
        c.circle(x + dx, y, 10, WHITE);

        c.text(
            R(x + w + 16, y - 18, 68, 36),
            &format!("{v} {unit}"),
            15,
            WHITE,
            (NUM, true),
            2,
        );
        self.add_hit(R(x, y - 18, w, 36), a);
    }
    fn slider(&mut self, c: &Canvas, y: i32, label: &str, id: Slide, unit: &str) {
        c.label(R(L + 22, y + 6, 150, 46), label, 14, WHITE);
        self.track(c, L + 185, y + 29, D - 291, id, unit);
    }
    fn pair(&mut self, c: &Canvas, y: i32, left: (&str, Key, bool), right: (&str, Key, bool)) {
        for (i, (name, k, on)) in [left, right].iter().enumerate() {
            let x = L + i as i32 * (D / 2);
            c.label(R(x + 22, y, D / 2 - 100, 46), name, 14, WHITE);
            self.switch(c, x + D / 2 - 68, y + 11, *k, *on);
        }
    }
    // Small line symbols share a 20-unit grid at all display scales.
    fn symbol(&self, c: &Canvas, i: usize, x: i32, y: i32, color: Color) {
        let line = |pts: &[(i32, i32)]| c.lines(pts, 1.6, color);
        let frame = R(x - 9, y - 7, 18, 14);
        match i {
            0 => {
                c.stroke(frame, 3, color);
                line(&[(x - 5, y + 10), (x + 5, y + 10)]);
                line(&[(x, y + 7), (x, y + 10)]);
            }
            1 => {
                c.stroke(R(x - 10, y - 6, 20, 12), 5, color);
                for dx in [-5, 0, 5] {
                    c.fill(R(x + dx - 1, y - 2, 3, 4), 1, color);
                }
            }
            2 => {
                c.stroke(R(x - 9, y - 9, 18, 18), 9, color);
                line(&[(x, y - 6), (x, y), (x + 4, y + 2)]);
            }
            3 => {
                c.stroke(frame, 3, color);
                line(&[(x - 9, y + 2), (x + 9, y + 2)]);
                for dx in [-6, -3, 0] {
                    c.circle(x + dx, y + 4, 1, color);
                }
            }
            _ => {
                for dx in [-9, 2] {
                    for dy in [-9, 2] {
                        c.stroke(R(x + dx, y + dy, 7, 7), 2, color);
                    }
                }
            }
        }
    }
    fn shell(&mut self, c: &Canvas) {
        let bounds = R(0, 0, W, H);
        c.fill(bounds, 18, BASE);
        c.clip(bounds, 18);
        c.fill(R(0, 0, RAIL, H), 0, RAIL_BG);
        c.fill(R(RAIL, 0, 1, H), 0, LINE);
        c.reset();
        c.stroke(bounds.inset(1), 17, alpha(SOFT, 58));
        c.image(&self.logo, R(26, 41, 38, 38));
        c.text(R(73, 38, 52, 44), "岚屿", 21, WHITE, (UI, true), 0);
        c.text(R(124, 40, 52, 44), "Isle", 17, SOFT, (NUM, false), 0);
        let pos = self.position(Action::Page(self.page), self.page as i32);
        c.fill(
            R(14, 118 + (pos * 50.).round() as i32, RAIL - 28, 42),
            11,
            0xff272727,
        );
        for (i, name) in NAV.iter().enumerate() {
            let r = R(14, 118 + i as i32 * 50, RAIL - 28, 42);
            let a = Action::Page(i);
            let active = self.page == i;
            let col = if active { WHITE } else { SOFT };
            if !active || self.pressed == Some(a) {
                self.feedback(c, r, 11, a);
            }
            self.symbol(c, i, 42, r.1 + 21, col);
            c.text(R(65, r.1, 110, 42), name, 15, col, (UI, active), 0);
            self.add_hit(r, a);
        }
        let updates = R(14, 518, RAIL - 28, 42);
        let (label, version, color) = match &self.updates.state {
            UpdateState::Available(tag) if self.updates.transfer.phase == update::Phase::Ready => ("安装新版", tag.as_str(), GOLD),
            UpdateState::Available(tag) if self.updates.transfer.busy() => ("下载中…", tag.as_str(), SOFT),
            UpdateState::Available(tag) => ("发现新版", tag.as_str(), GOLD),
            UpdateState::Checking => ("检查中…", update::VERSION, SOFT),
            _ => ("检查更新", update::VERSION, SOFT),
        };
        self.feedback(c, updates, 10, Action::Updates);
        c.glyph(R(21, 518, 24, 42), '\u{e895}', 16, color);
        c.label(R(52, 518, 64, 42), label, 14, color);
        c.text(R(116, 518, 59, 42), version, 12, color, (UI, false), 2);
        self.add_hit(updates, Action::Updates);
        c.fill(R(25, 573, RAIL - 50, 1), 0, LINE);
        c.label(
            R(25, 587, 65, 42),
            "开机自启",
            14,
            if self.autostart.is_err() { GOLD } else { WHITE },
        );
        let mode = match self.autostart {
            Ok(StartupMode::Quick) => "快速",
            Ok(StartupMode::Regular) => "普通",
            Ok(StartupMode::Off) => "",
            Err(_) => "检查",
        };
        c.label(
            R(90, 587, 34, 42),
            mode,
            12,
            if self.autostart.is_err() { GOLD } else { SOFT },
        );
        self.switch(
            c,
            RAIL - 70,
            596,
            Key::Autostart,
            self.autostart.is_ok_and(StartupMode::enabled),
        );
        let exit = R(14, 634, RAIL - 28, 40);
        self.feedback(c, exit, 10, Action::Quit);
        c.glyph(R(21, 634, 24, 40), '\u{e7e8}', 16, SOFT);
        c.label(R(52, 634, 111, 40), "退出岚屿", 14, SOFT);
        self.add_hit(exit, Action::Quit);
        self.badge(c, R(W - 93, 5, 42, 32), Action::Min, '\u{e921}');
        self.badge(c, R(W - 48, 5, 42, 32), Action::Hide, '\u{e8bb}');
        let title = if self.page == 2 {
            "桌面时钟"
        } else {
            NAV[self.page]
        };
        c.text(R(L - 2, 42, 150, 56), title, 28, WHITE, (UI, true), 0);
        if (1..=3).contains(&self.page) {
            let (k, on) = match self.page {
                1 => (Key::Dock, self.s.dock),
                2 => (Key::Clock, self.s.clock),
                _ => (Key::Bar, self.s.bar),
            };
            let state = match (on, self.s.enabled) {
                (false, _) => "已关闭",
                (true, false) => "已选用",
                _ if self.page == 3 && !self.warning.is_empty() => "未生效",
                _ if self.page == 3 && self.bar_pending => "连接中",
                _ => "已开启",
            };
            c.label(R(L + D - 117, 52, 64, 36), state, 14, SOFT);
            self.switch(c, L + D - 45, 58, k, on);
        } else if self.page == 0 {
            let (status, col) = if !self.s.enabled {
                ("仅预览", GOLD)
            } else if self.paused {
                ("已暂停", GOLD)
            } else if (!self.warning.is_empty() && self.s.bar) || self.panel_warning.is_some() {
                ("部分生效", GOLD)
            } else if self.bar_pending {
                ("连接中", SOFT)
            } else {
                ("运行中", GREEN)
            };
            c.circle(L + D - 199, 70, 4, col);
            c.label(R(L + D - 187, 52, 80, 36), status, 14, SOFT);
            self.button(
                c,
                R(L + D - 108, 51, 108, 38),
                Action::Enable,
                if self.s.enabled {
                    "暂停桌面"
                } else {
                    "启用桌面"
                },
                true,
            );
        }
    }
    pub fn render(&mut self, dpi: f32) -> Canvas {
        self.render_panel(dpi).0
    }
    pub fn render_panel(&mut self, dpi: f32) -> (Canvas, Option<DockPreview>) {
        self.hits.clear();
        let c = Canvas::new(W, H, dpi);
        self.shell(&c);
        match self.page {
            1 => self.dock_page(&c),
            2 => self.clock_page(&c),
            3 => self.taskbar_page(&c),
            4 => self.library_page(&c),
            _ => self.overview(&c),
        }
        let warning = !self.warning.is_empty() && self.s.bar && matches!(self.page, 0 | 3);
        let target = self.hover.or(self.visible_focus());
        let (msg, col) = if !self.hint.is_empty() {
            (self.hint.as_str(), WHITE)
        } else if self.page == 4 && self.scanning {
            ("正在扫描桌面和开始菜单，仍可使用其他功能。", FOOTER)
        } else if self.page == 4 && target == Some(Action::Scan) {
            (
                "查找桌面和开始菜单中的应用，跳过重复项和已移除的应用。",
                FOOTER,
            )
        } else if target == Some(Action::Updates) {
            (
                "在岚屿里下载并安装新版。只有点击「发布页」才会打开浏览器。",
                FOOTER,
            )
        } else if target == Some(Action::Toggle(Key::Autostart)) {
            match self.autostart {
                Err(reason) => (reason, GOLD),
                Ok(mode) if mode.enabled() && !self.login_note.is_empty() => {
                    (self.login_note.as_str(), FOOTER)
                }
                Ok(StartupMode::Regular) => (
                    "已加入 Windows 启动应用。登录后会显示桌面组件，设置窗口收在托盘。",
                    FOOTER,
                ),
                Ok(StartupMode::Quick) if crate::taskbar::modern_windows() => (
                    "当前使用登录任务。若重启后未生效，关闭再开启即可改用普通自启。",
                    FOOTER,
                ),
                Ok(StartupMode::Quick) => ("已登记登录任务。登录后会自动显示桌面组件。", FOOTER),
                Ok(StartupMode::Off) if crate::taskbar::modern_windows() => (
                    "开启后加入 Windows 启动应用，仅对当前账户生效。",
                    FOOTER,
                ),
                Ok(StartupMode::Off) => (
                    "登录后自动显示桌面组件。快速自启可能需要授权，受限时可选择普通自启。",
                    FOOTER,
                ),
            }
        } else if warning {
            (self.warning.as_str(), GOLD)
        } else if self.page == 0 && self.panel_warning.is_some() {
            (self.panel_warning.unwrap_or_default(), GOLD)
        } else if self.page == 3 && target == Some(Action::Toggle(Key::ClearIcons)) {
            ("仅在本机内存中处理打开的面板画面，不保存、不上传。收起后释放。", FOOTER)
        } else if self.page == 3 && target == Some(Action::Toggle(Key::KeepNeutral)) {
            ("保持期间会移除手动设置的面板强调色。要自行配色，请先关闭此开关。", FOOTER)
        } else if self.page == 3 && target == Some(Action::Toggle(Key::Panels)) {
            ("暂停桌面、关闭此开关或退出岚屿时，恢复原来的系统设置。", FOOTER)
        } else {
            (
                match self.page {
                    1 if target == Some(Action::Toggle(Key::Hide)) => "鼠标离开后收起快捷栏，靠近屏幕底部中央时再次显示。",
                    1 if target == Some(Action::Toggle(Key::Reflection)) => "开启倒影会关闭液态玻璃，并将背景不透明度调至 0%。",
                    1 if self.s.pins.iter().all(apps::is_desktop_toggle) => "点「添加应用」固定常用程序，也可以在应用库中点「一键扫描」。",
                    1 => "选中上方图标后可更换图片，也可以把 PNG、JPG 或 ICO 拖到对应图标上。",
                    2 if self.s.clock_transparency == 100 => "时钟已完全透明。向左拖动「时钟透明度」即可重新显示。",
                    2 if target == Some(Action::Slider(Slide::ClockTransparency)) => "向右拖动可淡化整个时钟。0% 保留原样，100% 完全透明。",
                    2 if self.s.style==4 && self.clock_skin.is_none()=>"找不到上次的素材，暂用轻盈样式。点「导入素材」重新选择。",
                    2 if matches!(self.s.style, 1 | 3) && self.clock_skin.is_none() => "无法载入内置字体，暂用轻盈样式。",
                    2 => "拖入字体、表盘图片、数字组文件夹或 JSON 模板。点「DIY」可重新载入上次的素材。",
                    3 => "深色遮罩只影响任务栏。开始菜单和搜索面板可分别设置。",
                    4 if self.library_mode == LibraryMode::Removed => "点击应用即可恢复到应用库，不会启动程序或改变快捷栏。",
                    4 if self.library_mode == LibraryMode::Multi => "翻页会保留勾选。Ctrl+A 全选本页，Delete 移除所选，Esc 退出多选。",
                    4 if self.library_mode == LibraryMode::Manage => "点选要移除的应用。原程序和快捷栏固定项都会保留。",
                    4 if self.library.iter().all(apps::is_desktop_toggle) => "点「一键扫描」查找桌面和开始菜单中的应用，或点「添加应用」手动选择。",
                    4 => "单击打开应用，右键可固定到快捷栏、取消固定或从应用库删除。",
                    _ if self.s.enabled => "关闭窗口后，岚屿仍会运行。双击托盘图标可再次打开。",
                    _ => "选择要显示的组件，点击「启用桌面」即可生效。",
                },
                FOOTER,
            )
        };
        let info = R(L + 25, 647, D - 26, 36);
        c.glyph(R(L, 647, 19, 36), '\u{e946}', 15, col);
        if let Some((_, speed)) = self.fine {
            c.footer_text(
                info,
                &format!(
                    "调节速度  {:.2}×      向下拖离滑杆可减速，松开保存",
                    speed as f32 / 100.
                ),
                FOOTER,
            );
        } else if let Some(
            Action::Launch(i) | Action::Forget(i) | Action::Recover(i) | Action::SelectApp(i),
        ) = target.filter(|_| self.page == 4 && self.hint.is_empty())
        {
            if let Some(app) = self.library.get(i) {
                let action = match target {
                    Some(Action::Recover(_)) => "恢复",
                    Some(Action::Forget(_)) => "从应用库移除",
                    Some(Action::SelectApp(_)) if self.marked.contains(&app.path) => "取消选择",
                    Some(Action::SelectApp(_)) => "选择",
                    _ if apps::is_desktop_toggle(app) => "切换桌面图标",
                    _ => "打开",
                };
                let hint = if matches!(target, Some(Action::Launch(_))) {
                    "    ·    右键查看更多操作"
                } else {
                    ""
                };
                c.footer_text(info, &format!("{action}「{}」{hint}", app.name), FOOTER);
            }
        } else {
            c.footer_text(info, msg, col);
        }
        if self.dialog == Some(Confirm::Updates) {
            self.update_dialog(&c);
        } else if let Some(what) = &self.dialog {
            self.hits.clear();
            c.fill(R(0, 0, W, H), 18, 0xa0080808);
            let x = (W - 440) / 2;
            self.panel(&c, R(x, 246, 440, 204));
            let (title, sub, confirm) = match what {
                Confirm::Updates => unreachable!(),
                Confirm::RegularStartup(reason) => (
                    *reason,
                    "改用普通自启？仅对当前账户生效，登录后可能稍晚显示。",
                    "普通自启",
                ),
                Confirm::Remove => (
                    "取消固定？",
                    "将从快捷栏移除，保留原应用和快捷方式。",
                    "取消固定",
                ),
                Confirm::Forget { .. } => (
                    "从应用库移除？",
                    "保留原程序和快捷栏固定项，可在「已移除」中恢复。",
                    "移除",
                ),
            };
            c.text(R(x + 24, 262, 392, 44), title, 19, WHITE, (UI, true), 0);
            if let Confirm::Forget { apps, skip } = what {
                let summary = match apps.as_slice() {
                    [app] => app.name.clone(),
                    _ => format!("共 {} 个应用", apps.len()),
                };
                c.label(R(x + 24, 305, 392, 29), &summary, 15, WHITE);
                c.label(R(x + 24, 337, 392, 32), sub, 14, SOFT);
                let check = R(x + 17, 388, 121, 38);
                self.feedback(&c, check, 9, Action::SkipPrompt);
                let tile = R(x + 26, 398, 18, 18);
                if *skip {
                    c.fill(tile, 5, WHITE);
                    c.glyph(tile, '\u{e73e}', 13, BASE);
                } else {
                    c.stroke(tile, 5, SOFT);
                }
                c.label(R(x + 52, 388, 84, 38), "不再提醒", 14, WHITE);
                self.add_hit(check, Action::SkipPrompt);
            } else {
                c.label(R(x + 24, 311, 392, 42), sub, 14, SOFT);
            }
            self.button(&c, R(x + 201, 388, 98, 38), Action::Cancel, "取消", false);
            self.button(&c, R(x + 310, 388, 106, 38), Action::Confirm, confirm, true);
        }
        if let Some(a) = self.focus {
            let target = self.hits.iter().find(|(_, id)| *id == a);
            if target.is_none() {
                self.focus = None;
            } else if let Some(&(r, _)) = target.filter(|_| self.keyboard_navigation) {
                let rect = if matches!(a, Action::Slider(_)) {
                    R(r.0 - 12, r.1 + 3, r.2 + 24, r.3 - 6)
                } else {
                    r
                };
                c.stroke(rect.inset(-2), 10, CARD);
                c.stroke(rect.inset(-3), 11, WHITE);
                c.stroke(rect.inset(-4), 12, WHITE);
            }
        }
        let preview = if self.page == 1 && self.dialog.is_none() {
            let (d, off) = self.preview_layout();
            let bounds = DOCK_PREVIEW.scaled(dpi);
            let tiles = self.tiles(&self.s.pins, d.tile_size(dpi));
            let base = self
                .preview_motion
                .active()
                .then(|| c.preview_pixels(bounds))
                .flatten();
            d.draw_tiles(&c, off, &tiles, &self.preview_motion, true);
            base.map(|pixels| DockPreview {
                bounds,
                pixels,
                d,
                off,
                tiles,
            })
        } else {
            None
        };
        c.finish();
        (c, preview)
    }

    fn update_dialog(&mut self, c: &Canvas) {
        use update::Phase;
        self.hits.clear();
        c.fill(R(0, 0, W, H), 18, 0xa0080808);
        let x = (W - 460) / 2;
        let available = matches!(self.updates.state, UpdateState::Available(_));
        let configured = !matches!(self.updates.state, UpdateState::Idle) || update::repository().is_some();
        let top = if configured { 210 } else { 246 };
        let bottom = H - top;
        self.panel(c, R(x, top, 460, bottom - top));
        let phase = self.updates.transfer.phase;
        let title = match &self.updates.state {
            UpdateState::Available(tag) => match phase {
                Phase::Downloading(..) => format!("正在下载岚屿 {tag}"),
                Phase::Cancelling => "正在取消下载…".into(),
                Phase::Ready => format!("岚屿 {tag} 已准备好"),
                Phase::Error(_) => "下载未完成".into(),
                Phase::Idle => format!("岚屿 {tag} 已发布"),
            },
            UpdateState::Current => "已是最新版本".into(),
            UpdateState::Checking => "正在检查更新…".into(),
            UpdateState::Failed(update::NO_RELEASE) | UpdateState::Idle => "软件更新".into(),
            UpdateState::Failed(_) => "暂时无法检查更新".into(),
        };
        c.text(R(x + 24, top + 16, 412, 40), &title, 20, WHITE, (UI, true), 0);
        let suffix = if update::TRIAL { "  ·  内置更新测试版" } else { "" };
        c.label(R(x + 24, top + 56, 412, 26),
            &format!("当前版本   {}{suffix}", update::VERSION), 14, SOFT);
        let mut detail = match &self.updates.state {
            UpdateState::Available(_) => match phase {
                Phase::Idle => "可直接在岚屿中下载，安装前会等你确认。",
                Phase::Ready => "校验通过。安装会重启岚屿，保留设置和任务栏组件。",
                Phase::Downloading(_, 0) => "正在连接下载服务…",
                Phase::Downloading(..) => "关闭窗口后仍会继续下载。",
                Phase::Cancelling => "将保留当前版本。",
                Phase::Error(reason) => reason,
            },
            UpdateState::Failed(reason) => reason,
            UpdateState::Current => "你正在使用最新的正式版。",
            UpdateState::Checking => "可以先关闭此窗口，检查会在后台继续。",
            UpdateState::Idle if !configured => "这个版本尚未接入更新服务，不会联网检查。",
            UpdateState::Idle => "可手动检查是否有新版本。",
        }.to_owned();
        if let Phase::Downloading(n, total) = phase {
            if total > 0 {
                let fraction = n.min(total) as f64 / total as f64;
                detail = if n == total { "下载完成，正在校验升级包…".into() } else {
                    format!("{:.0}%    {:.2} / {:.2} MB", (fraction*100.).floor(), n as f64/1048576., total as f64/1048576.)
                };
                c.fill(R(x+24, top+119, 412, 5), 2, TRACK);
                let width = (fraction*412.).round() as i32;
                if width > 0 { c.fill(R(x+24, top+119, width, 5), 2, WHITE); }
            }
        }
        c.label(R(x + 24, top + 87, 412, 30), self.update_message.unwrap_or(&detail), 14, FOOTER);
        if configured {
            c.fill(R(x + 24, top + 132, 412, 1), 0, LINE);
            c.label(R(x + 24, top + 142, 325, 29), "自动检查更新", 15, WHITE);
            c.label(R(x + 24, top + 171, 339, 25), "每 6 小时检查一次，仅提醒，不自动安装。", 13, SOFT);
            self.switch(c, x + 392, top + 156, Key::AutoUpdates, self.s.auto_updates);
        }
        let y = bottom - 62;
        let checking = self.updates.state == UpdateState::Checking;
        let close_x = if !configured || checking || phase == Phase::Cancelling {
            x + 338
        } else if available { x + 220 } else { x + 218 };
        self.button(c, R(close_x, y, if available && phase != Phase::Cancelling {82} else {98}, 38),
            Action::Cancel, "关闭", !configured);
        if available {
            if matches!(phase, Phase::Idle | Phase::Error(_)) {
                self.button(c, R(x+24, y, 92, 38), Action::CheckUpdate, "重新检查", false);
            } else if phase == Phase::Ready {
                self.button(c, R(x+24, y, 92, 38), Action::CancelDownload, "放弃安装", false);
            }
            self.button(c, R(x+126, y, 84, 38), Action::ReleasePage, "发布页", false);
            let right = R(x+312, y, 124, 38);
            match phase {
                Phase::Idle => self.button(c, right, Action::DownloadUpdate, "下载更新", true),
                Phase::Downloading(..) => self.button(c, right, Action::CancelDownload, "取消下载", false),
                Phase::Cancelling => {}
                Phase::Ready => self.button(c, right, Action::InstallUpdate, "安装并重启", true),
                Phase::Error(_) => self.button(c, right, Action::DownloadUpdate, "重试下载", true),
            }
        } else if configured && !checking {
            self.button(c, R(x + 328, y, 108, 38), Action::CheckUpdate, "重新检查", true);
        }
    }

    fn scene_bg(&self, c: &Canvas, r: R) {
        c.clip(r, 17);
        let h = (r.2 * 5 / 12).max(r.3);
        let shift = if self.page == 2 { 34 } else { 0 };
        let scene = self.scene.get_or_init(|| scene::make(self.s.theme));
        c.image(scene, R(r.0, r.1 + (r.3 - h) / 2 + shift, r.2, h));
        // Keep the preview legible without modifying the desktop or the skin.
        if self.page == 2 || (self.page == 0 && self.s.clock) {
            let tint = if self.s.dark { 0xfff6f6f6 } else { 0xff080808 };
            let amount = if self.s.dark {
                184
            } else if self.page == 2 {
                90
            } else {
                12
            };
            c.fade(r, 17, alpha(tint, amount), alpha(tint, amount / 3));
        }
        c.reset();
        c.stroke(r, 17, 0x24ffffff);
    }
    fn sample_bar(&self, c: &Canvas, r: R) {
        c.clip(r, 16);
        let y = r.1 + r.3 - 27;
        let tint = if self.s.bar {
            alpha(
                if self.s.mode == 1 {
                    0xff101010
                } else {
                    0xff555555
                },
                if self.s.mode == 1 {
                    self.s.tint * 255 / 100
                } else {
                    100 + self.s.tint * 155 / 100
                },
            )
        } else {
            0xff232323
        };
        c.fill(R(r.0, y, r.2, 27), 0, tint);
        c.glyph(R(r.0 + 12, y, 23, 27), '\u{e782}', 12, WHITE);
        c.glyph(R(r.0 + 39, y, 23, 27), '\u{e721}', 12, WHITE);
        c.glyph(R(r.0 + r.2 - 117, y, 22, 27), '\u{e70e}', 10, WHITE);
        c.glyph(R(r.0 + r.2 - 92, y, 18, 27), '\u{e701}', 11, WHITE);
        c.glyph(R(r.0 + r.2 - 71, y, 18, 27), '\u{e767}', 11, WHITE);
        c.text(
            R(r.0 + r.2 - 56, y, 44, 27),
            &time_string(local(), false, false),
            11,
            WHITE,
            (NUM, false),
            1,
        );
        c.reset();
    }

    fn overview(&mut self, c: &Canvas) {
        let s = &self.s;
        let r = R(L, 118, D, 274);
        self.scene_bg(c, r);
        c.clip(r, 17);
        if s.clock {
            let z = s.scale as f32 / 100. * 0.63;
            let width = (CLOCK_W as f32 * z) as i32;
            let height = (CLOCK_H as f32 * z) as i32;
            let origin = (
                L + (D - width) * s.cx / 1000,
                r.1 + 11 + (r.3 - height - 35) * s.cy / 1000,
            );
            self.preview_clock(c, origin, z);
        }
        if s.dock {
            let d = DockLayout::fit(
                s.size * 64 / 100,
                s.spacing * 64 / 100,
                s.pins.len() + 1,
                D - 32,
            );
            let off = L + (D - d.width) / 2;
            let y = r.1 + r.3 - 37 - (s.gap / 3).max(d.reflection_extra(s)) - d.height;
            self.strip(c, &d, (off, y), &s.pins, None, true);
        }
        c.reset();
        self.sample_bar(c, r);
        c.text(R(L, 398, 180, 48), "快速调整", 18, WHITE, (UI, true), 0);
        c.label(R(L + D - 175, 398, 75, 48), "背景色调", 13, SOFT);
        for (i, (top, base)) in [
            (0xff777777, 0xffe6d9cd),
            (0xff142958, 0xff95aef9),
            (0xff8a373a, 0xffffab58),
        ]
        .into_iter()
        .enumerate()
        {
            let x = L + D - 88 + i as i32 * 35;
            let a = Action::Theme(i as i32);
            let dot = R(x - 10, 412, 20, 20);
            c.fade(dot, 10, top, base);
            if self.s.theme == i as i32 {
                c.stroke(dot.inset(-3), 13, WHITE);
                c.stroke(dot.inset(-4), 14, WHITE);
            } else if self.hover == Some(a) {
                c.stroke(dot.inset(-3), 13, SOFT);
            }
            self.feedback(c, dot, 10, a);
            self.add_hit(dot.inset(-7), a);
        }
        self.panel(c, R(L, 451, D, 186));
        let rows = [
            (Key::Dock, self.s.dock, "图标大小", Slide::Size, "px"),
            (Key::Clock, self.s.clock, "时钟缩放", Slide::Scale, "%"),
            (Key::Bar, self.s.bar, "深色遮罩", Slide::Tint, "%"),
        ];
        for (i, (key, on, label, id, unit)) in rows.into_iter().enumerate() {
            let y = 482 + i as i32 * 62;
            if i > 0 {
                c.fill(R(L + 20, y - 31, D - 40, 1), 0, LINE);
            }
            let r = R(L + 10, y - 22, 176, 44);
            let a = Action::Page(i + 1);
            self.feedback(c, r, 10, a);
            c.fill(R(L + 20, y - 16, 32, 32), 9, 0xff303030);
            self.symbol(c, i + 1, L + 36, y, 0xffffffff);
            c.text(
                R(L + 64, y - 20, 86, 40),
                NAV[i + 1],
                15,
                WHITE,
                (UI, true),
                0,
            );
            c.glyph(R(L + 147, y - 20, 24, 40), '\u{e76c}', 12, SOFT);
            self.add_hit(r, a);
            c.label(R(L + 209, y - 20, 100, 40), label, 14, SOFT);
            self.track(c, L + 300, y, D - 486, id, unit);
            self.switch(c, L + D - 66, y - 12, key, on);
        }
    }
    fn preview_layout(&self) -> (DockLayout, (i32, i32)) {
        let d = DockLayout::fit(
            self.s.size.min(64),
            self.s.spacing,
            self.s.pins.len() + 1,
            D - 32,
        );
        (
            d,
            (
                L + (D - d.width) / 2,
                DOCK_PREVIEW.1 + (DOCK_PREVIEW.3 - d.height - d.reflection_extra(&self.s)) / 2 - 2,
            ),
        )
    }
    fn dock_page(&mut self, c: &Canvas) {
        let add_desktop = !self.s.pins.iter().any(apps::is_desktop_toggle) && self.s.pins.len() < MAX_PINS;
        let end = L + D - if add_desktop { 459 } else { 310 };
        c.label(R(end - 122, 47, 76, 46), "自动隐藏", 14, SOFT);
        self.switch(c, end - 44, 58, Key::Hide, self.s.hide);
        if add_desktop {
            self.button(
                c,
                R(L + D - 435, 52, 137, 36),
                Action::AddDesktop,
                "添加桌面图标开关",
                false,
            );
        }
        if self.s.pins.len() < MAX_PINS {
            self.button(
                c,
                R(L + D - 286, 52, 108, 36),
                Action::Add,
                "添加应用",
                true,
            );
        }
        c.fill(R(L + D - 147, 60, 1, 21), 0, LINE);
        self.scene_bg(c, DOCK_PREVIEW);
        let (d, off) = self.preview_layout();
        self.strip(c, &d, off, &self.s.pins, None, true);
        for i in 0..=self.s.pins.len() {
            let x = off.0 + d.slot(i);
            let a = Action::Pick(i);
            let rr = R(x - d.step / 2, off.1, d.step, d.height);
            if i == self.selected {
                let y = off.1 + d.height + d.reflection_extra(&self.s) + 5;
                c.lines(&[(x - 4, y + 3), (x, y), (x + 4, y + 3)], 1.8, WHITE)
            }
            if self.hover == Some(a) {
                c.stroke(rr.inset(1), 10, 0x88ffffff)
            }
            self.feedback(c, rr, 10, a);
            self.add_hit(rr, a);
        }
        let thumbnail = R(L + 3, 287, 32, 32);
        let custom = self
            .selected_key()
            .is_some_and(|k| self.s.icons.contains_key(k));
        let missing = custom
            && self
                .selected_key()
                .is_some_and(|k| !self.custom.contains_key(k));
        if self.selected == 0 {
            self.library_icon(c, thumbnail);
            c.label(R(L + 46, 277, 167, 52), "应用库", 14, WHITE);
        } else if let Some(cur) = self.s.pins.get(self.selected - 1) {
            self.icon(c, cur, thumbnail);
            c.label(R(L + 46, 277, 167, 52), &cur.name, 14, WHITE);
            if self.selected > 1 {
                self.badge(c, R(L + 216, 286, 37, 34), Action::Move(-1), '\u{e76b}')
            }
            if self.selected < self.s.pins.len() {
                self.badge(c, R(L + 257, 286, 37, 34), Action::Move(1), '\u{e76c}')
            }
            c.fill(R(L + D - 120, 293, 1, 20), 0, LINE);
            self.button(
                c,
                R(L + D - 99, 286, 99, 34),
                Action::Remove,
                "取消固定",
                false,
            );
        }
        if self.hover == Some(Action::ChangeIcon) {
            c.stroke(thumbnail.inset(-3), 9, WHITE);
        }
        self.add_hit(thumbnail.inset(-4), Action::ChangeIcon);
        let end = L + D - if self.selected == 0 { 0 } else { 142 };
        if custom {
            if missing {
                c.label(R(end - 326, 286, 108, 34), "原图不可用", 13, GOLD);
            }
            self.button(
                c,
                R(end - 213, 286, 98, 34),
                Action::ResetIcon,
                "恢复默认",
                false,
            );
        }
        self.button(
            c,
            R(end - 104, 286, 104, 34),
            Action::ChangeIcon,
            "更换图标",
            false,
        );
        self.panel(c, R(L, 336, D, 194));
        c.label(R(L + 23, 335, 125, 46), "液态玻璃", 14, WHITE);
        c.label(
            R(L + 185, 335, D - 295, 46),
            if self.s.liquid {
                "边缘映出图标色彩，高光随鼠标移动"
            } else if self.s.water_reflection() {
                "开启液态玻璃将关闭水面倒影"
            } else {
                "开启后，玻璃边缘会映出图标色彩"
            },
            13,
            SOFT,
        );
        self.switch(c, L + D - 68, 346, Key::Liquid, self.s.liquid);
        c.fill(R(L + 22, 378, D - 44, 1), 0, LINE);
        self.slider(c, 371, "图标大小", Slide::Size, "px");
        self.slider(c, 408, "图标间距", Slide::Spacing, "px");
        self.slider(c, 445, "背景不透明度", Slide::Glass, "%");
        self.slider(c, 482, "底部间距", Slide::Gap, "px");
        self.panel(c, R(L, 539, D, 84));
        let switches = [
            ("悬停轻弹", Key::HoverBounce, self.s.hover_bounce),
            ("点击弹跳", Key::ClickBounce, self.s.click_bounce),
            ("点击放大", Key::Zoom, self.s.zoom),
            ("水面倒影", Key::Reflection, self.s.reflection),
            ("显示运行中的应用", Key::Running, self.s.running),
            ("全屏时暂停桌面组件", Key::Pause, self.s.pause),
        ];
        for (i, (name, key, on)) in switches.into_iter().enumerate() {
            let x = L + i as i32 % 3 * (D / 3);
            let y = 538 + i as i32 / 3 * 39;
            c.label(R(x + 22, y, D / 3 - 95, 46), name, 14, WHITE);
            self.switch(c, x + D / 3 - 68, y + 11, key, on);
        }
    }
    fn clock_page(&mut self, c: &Canvas) {
        self.button(
            c,
            R(L + D - 310, 52, 124, 36),
            Action::ImportClock,
            "导入素材",
            true,
        );
        c.fill(R(L + D - 147, 60, 1, 21), 0, LINE);
        let r = R(L, 118, D, 212);
        self.scene_bg(c, r);
        c.clip(r, 17);
        let z = (0.78 * self.s.scale as f32 / 100.).min(0.94);
        self.preview_clock(
            c,
            (
                L + (D - (CLOCK_W as f32 * z) as i32) / 2,
                r.1 + (r.3 - (CLOCK_H as f32 * z) as i32) / 2,
            ),
            z,
        );
        c.reset();
        self.panel(c, R(L, 343, D, 140));
        c.label(R(L + 22, 346, 100, 50), "时钟样式", 14, WHITE);
        if let Some(skin) = &self.clock_skin {
            c.label(R(L + 113, 346, 170, 50), &skin.name, 14, SOFT);
        }
        self.segment(
            c,
            R(L + D - 480, 352, 456, 37),
            &[
                (Action::Style(0), "轻盈"),
                (Action::Style(1), "霜棱"),
                (Action::Style(2), "醒目"),
                (Action::Style(3), "晴笺"),
                (Action::Style(4), "DIY"),
            ],
            self.s.style as usize,
        );
        self.slider(c, 382, "时钟缩放", Slide::Scale, "%");
        self.slider(c, 422, "时钟透明度", Slide::ClockTransparency, "%");
        self.panel(c, R(L, 496, D, 135));
        self.pair(
            c,
            500,
            ("显示日期", Key::Date, self.s.date),
            ("显示秒数", Key::Seconds, self.s.seconds),
        );
        self.pair(
            c,
            540,
            ("12 小时制", Key::Twelve, self.s.twelve),
            ("显示 CPU 和内存", Key::Stats, self.s.stats),
        );
        self.pair(
            c,
            580,
            ("使用深色文字", Key::Dark, self.s.dark),
            ("锁定并穿透", Key::Lock, self.s.lock),
        );
        self.button(
            c,
            R(L + D - 130, 278, 112, 34),
            Action::ResetClock,
            "位置居中",
            false,
        );
    }
    fn sample_panels(&self, c: &Canvas, r: R) {
        for (i, mode) in self.s.panel_mode.into_iter().enumerate() {
            let body = R(r.0 + 24 + i as i32 * 246, r.1 + 12, 228, 126);
            let bounds = body.scaled(c.scale);
            if mode == 2 && self.s.panel_alpha(i) < 255 {
                if let Some(data) = c.preview_pixels(bounds) {
                    let mut frost = Image::new(bounds.2, bounds.3);
                    frost.pixels().copy_from_slice(&glass::soften(
                        data, bounds.2 as usize, bounds.3 as usize, (8. * c.scale) as usize,
                    ));
                    c.clip(body, 11);
                    c.image(&frost, body);
                    c.reset();
                }
            }
            // Use a separate background when preserving foreground contrast.
            let mut layer = Canvas::new(body.2, body.3, c.scale);
            let bg = R(0, 0, body.2, body.3);
            let clarity = mode != 0 && self.s.clear_icons;
            let opacity = if clarity { self.s.panel_alpha(i) } else { 255 };
            layer.fill(bg, 11, alpha(0xff14171e, opacity as i32));
            layer.stroke(bg, 11, 0x52ffffff);
            layer.text(R(17, 7, 180, 32), if i == 0 { "开始菜单" } else { "搜索" },
                14, WHITE, (UI, true), 0);
            if i == 0 {
                for (n, (icon, color)) in [
                    ('\u{e8b7}',0xffffd78e), ('\u{e91b}',0xffa4d5ff),
                    ('\u{e787}',0xffc7e6fa), ('\u{e713}',WHITE),
                ].iter().enumerate() {
                    layer.glyph(R(16 + 51 * n as i32, 40, 40, 36), *icon, 21, *color);
                }
                layer.fill(R(0, 85, 228, 1), 0, 0x32ffffff);
                layer.glyph(R(11, 87, 30, 36), '\u{e77b}', 16, WHITE);
                layer.glyph(R(185, 87, 30, 36), '\u{e7e8}', 16, WHITE);
            } else {
                layer.fill(R(14, 42, 200, 30), 10, 0x24ffffff);
                layer.glyph(R(20, 42, 24, 30), '\u{e721}', 14, WHITE);
                layer.label(R(49, 42, 154, 30), "搜索应用和文件", 13, WHITE);
                layer.glyph(R(20, 80, 24, 32), '\u{e713}', 16, 0xffa4d5ff);
                layer.label(R(49, 80, 154, 32), "设置", 13, WHITE);
            }
            layer.finish();
            if mode != 0 && !clarity {
                let a = self.s.panel_alpha(i) as u16;
                for pixel in layer.img.pixels() {
                    *pixel = u32::from_le_bytes(pixel.to_le_bytes().map(|n| ((n as u16 * a + 127) / 255) as u8));
                }
            }
            c.image(&layer.img, body);
        }
    }

    fn taskbar_page(&mut self, c: &Canvas) {
        let r = R(L, 118, D, 177);
        self.scene_bg(c, r);
        if self.s.panels {
            self.sample_panels(c, r);
        }
        self.sample_bar(c, r);
        self.panel(c, R(L, 309, D, 109));
        c.label(R(L + 22, 316, 140, 44), "任务栏材质", 14, WHITE);
        self.segment(
            c,
            R(L + D - 235, 320, 210, 37),
            &[(Action::Mode(1), "透明"), (Action::Mode(2), "磨砂")],
            (self.s.mode - 1) as usize,
        );
        self.slider(c, 359, "深色遮罩", Slide::Tint, "%");
        let warning = self.panel_warning.or(self.material_warning);
        let status = match (self.s.panels, self.s.enabled, warning) {
            (_, _, Some(_)) => "请检查",
            (false, _, _) => "已关闭",
            (true, false, _) => "仅预览",
            _ => "已开启",
        };
        self.panel(c, R(L, 432, D, if self.s.panels { 198 } else { 142 }));
        c.text(R(L + 22, 442, 210, 36), "开始菜单与搜索", 16, WHITE, (UI, true), 0);
        c.label(R(L + D - 130, 442, 62, 36), status, 14, SOFT);
        self.switch(c, L + D - 68, 448, Key::Panels, self.s.panels);
        if !self.s.panels {
            c.label(R(L + 22, 482, D - 44, 32),
                "开启后，可分别设置透明或磨砂。系统透明效果将开启，开始菜单、任务栏和通知中心会移除强调色底。",
                14, SOFT);
            c.label(R(L + 22, 519, D - 44, 32),
                warning.unwrap_or("关闭此开关或退出岚屿时，恢复原来的系统设置。"),
                14, if warning.is_some() { GOLD } else { SOFT });
            return;
        }
        c.label(R(L + D - 323, 442, 88, 36), "保持无底色", 14, WHITE);
        self.switch(c, L + D - 235, 448, Key::KeepNeutral, self.s.keep_neutral);
        c.fill(R(L + 22, 482, D - 44, 1), 0, LINE);
        for (i, label) in ["开始菜单", "搜索面板"].into_iter().enumerate() {
            let y = 507 + 53 * i as i32;
            let mode = self.s.panel_mode[i];
            c.label(R(L + 22, y - 18, 106, 36), label, 14, WHITE);
            self.segment(c, R(L + 134, y - 18, 222, 37), &[
                (Action::PanelMode(i, 0), "原生"),
                (Action::PanelMode(i, 1), "透明"),
                (Action::PanelMode(i, 2), "磨砂"),
            ], mode as usize);
            if mode == 0 {
                c.label(R(L + 384, y - 18, 260, 36), "透明度由 Windows 控制", 14, SOFT);
            } else {
                c.label(R(L + 384, y - 18, 86, 36), "透明强度", 14, WHITE);
                self.track(c, L + 475, y, D - 581, Slide::PanelTransparency(i), "%");
            }
        }
        c.label(R(L + 22, 588, D - 205, 32),
            warning.unwrap_or(if self.s.clear_icons {
                "在本机内存中增强图标和文字，面板收起后释放画面。"
            } else {
                "透明度越高，图标和文字越淡。开启右侧选项可保持清晰。"
            }),
            14, if warning.is_some() { GOLD } else { SOFT });
        c.label(R(L + D - 178, 586, 110, 36), "保持图标清晰", 14, WHITE);
        self.switch(c, L + D - 68, 592, Key::ClearIcons, self.s.clear_icons);
    }
    fn library_page(&mut self, c: &Canvas) {
        use LibraryMode::*;
        let mode = self.library_mode;
        let pages = self.library.len().div_ceil(PER_PAGE).max(1);
        self.batch = self.batch.min(pages - 1);
        c.text(
            R(L + 104, 53, 225, 38),
            &if mode == Multi {
                format!("已选择 {} 个应用", self.marked.len())
            } else if mode == Removed {
                format!("已移除  {}", self.library.len())
            } else {
                format!(
                    "{} 个应用   ·   已固定 {} 个",
                    self.library.len(),
                    self.s.pins.len()
                )
            },
            14,
            SOFT,
            (UI, false),
            0,
        );
        let right = L + D;
        match mode {
            Browse => {
                self.button(
                    c,
                    R(right - 455, 54, 94, 34),
                    Action::LibraryMode(Removed),
                    &format!("已移除 {}", self.s.removed.len()),
                    false,
                );
                self.button(
                    c,
                    R(right - 352, 54, 82, 34),
                    Action::LibraryMode(Manage),
                    "移除应用",
                    false,
                );
                let scan = R(right - 261, 54, 82, 34);
                if self.scanning {
                    c.fill(scan, 17, CARD);
                    c.center(scan, "扫描中…", 14, SOFT);
                } else {
                    self.button(c, scan, Action::Scan, "一键扫描", false);
                }
                self.button(
                    c,
                    R(right - 170, 54, 62, 34),
                    Action::LibraryMode(Multi),
                    "多选",
                    false,
                );
                self.button(c, R(right - 99, 52, 99, 38), Action::Add, "添加应用", true);
            }
            Multi => {
                let count = self.marked.len();
                if !self.library.is_empty() {
                    self.button(
                        c,
                        R(right - 430, 54, 92, 34),
                        Action::SelectPage,
                        if self.page_selected() {
                            "取消本页"
                        } else {
                            "全选本页"
                        },
                        false,
                    );
                }
                let clear = R(right - 329, 54, 92, 34);
                let remove = R(right - 136, 52, 136, 38);
                if count > 0 {
                    self.button(c, clear, Action::ClearSelection, "清空选择", false);
                } else {
                    c.center(clear, "清空选择", 14, 0xff858585);
                }
                self.button(
                    c,
                    R(right - 228, 54, 83, 34),
                    Action::LibraryMode(Browse),
                    "取消",
                    false,
                );
                if count > 0 {
                    self.button(
                        c,
                        remove,
                        Action::ForgetSelected,
                        &format!("移除所选 ({count})"),
                        true,
                    );
                } else {
                    c.fill(remove, 19, CARD);
                    c.center(remove, "移除所选 (0)", 14, 0xff858585);
                }
            }
            Manage | Removed => {
                c.label(R(right - 290, 52, 88, 38), "移除前确认", 14, SOFT);
                self.switch(
                    c,
                    right - 200,
                    59,
                    Key::ConfirmRemoval,
                    self.s.confirm_removal,
                );
                self.button(
                    c,
                    R(right - 115, 52, 115, 38),
                    Action::LibraryMode(Browse),
                    if mode == Removed {
                        "返回应用库"
                    } else {
                        "完成"
                    },
                    true,
                );
            }
        }
        self.panel(c, R(L, 118, D, 456));
        let start = self.batch * PER_PAGE;
        for i in start..(start + PER_PAGE).min(self.library.len()) {
            let cell = (D - 16) / 6;
            let x = L + 8 + ((i - start) % 6) as i32 * cell;
            let y = 128 + ((i - start) / 6) as i32 * 109;
            let r = R(x, y, cell - 2, 107);
            let app = &self.library[i];
            let a = match mode {
                Browse => Action::Launch(i),
                Manage => Action::Forget(i),
                Multi => Action::SelectApp(i),
                Removed => Action::Recover(i),
            };
            let checked = mode == Multi && self.marked.contains(&app.path);
            if checked {
                c.fill(r.inset(2), 12, 0xff343434);
                c.stroke(r.inset(2), 12, 0x88ffffff);
            }
            self.feedback(c, r, 12, a);
            self.icon(c, app, R(x + cell / 2 - 25, y + 13, 48, 48));
            c.center(R(x + 1, y + 66, cell - 4, 30), &app.name, 13, WHITE);
            self.add_hit(r, a);
            let badge = R(x + cell - 34, y + 3, 30, 30);
            match mode {
                Browse => {}
                Multi => {
                    let tile = badge.inset(6);
                    if checked {
                        c.fill(tile, 9, WHITE);
                        c.glyph(tile, '\u{e73e}', 12, BASE);
                    } else {
                        c.stroke(tile, 9, SOFT);
                    }
                }
                Manage => {
                    c.fill(badge.inset(3), 11, 0x33ff8866);
                    c.glyph(badge, '\u{e711}', 12, GOLD);
                }
                Removed => {
                    c.fill(badge.inset(3), 11, 0x229ddbbc);
                    c.glyph(badge, '\u{e7a7}', 13, GREEN);
                }
            }
        }
        if self.library.is_empty() {
            c.center(
                R(L, 310, D, 50),
                if mode == Removed {
                    "暂无已移除的应用"
                } else {
                    "请添加本地程序或快捷方式"
                },
                16,
                SOFT,
            )
        }
        c.center(
            R(L + D / 2 - 90, 588, 180, 38),
            &format!("{}  /  {}", self.batch + 1, pages),
            14,
            SOFT,
        );
        if self.batch > 0 {
            self.badge(
                c,
                R(L + D / 2 - 100, 588, 36, 38),
                Action::List(-1),
                '\u{e76b}',
            )
        }
        if self.batch + 1 < pages {
            self.badge(
                c,
                R(L + D / 2 + 64, 588, 36, 38),
                Action::List(1),
                '\u{e76c}',
            )
        }
    }
    fn preview_clock(&self, c: &Canvas, origin: (i32, i32), z: f32) {
        let opacity = self.s.clock_alpha();
        match opacity {
            0 => return,
            255 => return self.draw_clock(c, origin, z),
            _ => {}
        }
        // Fade the completed clock like UpdateLayeredWindow. Scaling each layer
        // separately would change the balance of overlapping text and artwork.
        let w = (CLOCK_W as f32 * z).round() as i32;
        let h = (CLOCK_H as f32 * z).round() as i32;
        let mut layer = Canvas::new(w, h, c.scale);
        self.draw_clock(&layer, (0, 0), z);
        layer.finish();
        for p in layer.img.pixels().iter_mut().filter(|p| **p != 0) {
            // The bitmap stores premultiplied BGRA, so all four channels fade.
            *p = u32::from_ne_bytes(
                p.to_ne_bytes()
                    .map(|v| ((u16::from(v) * u16::from(opacity) + 127) / 255) as u8),
            );
        }
        c.image(&layer.img, R(origin.0, origin.1, w, h));
    }

    pub fn draw_clock(&self, c: &Canvas, (x, y): (i32, i32), z: f32) {
        let s = &self.s;
        let t = local();
        if let Some(skin) = &self.clock_skin {
            skin.draw(c, (x, y), z, s, t, (self.cpu, self.mem));
            return;
        }
        let fmt = time_string(t, s.twelve, s.seconds);
        let date = format!(
            "{}月{}日    星 期 {}",
            t.wMonth,
            t.wDay,
            ["日", "一", "二", "三", "四", "五", "六"][t.wDayOfWeek as usize % 7]
        );
        let col = if s.dark { 0xff0f182a } else { 0xfffdfdff };
        let (font, bold) = match s.style {
            2 => (NUM, true),
            _ => (LIGHT, false),
        };
        let sz = if s.seconds {
            if s.twelve {
                58
            } else {
                76
            }
        } else if s.twelve {
            78
        } else {
            96
        };
        let scaled = |v: i32| (v as f32 * z).round() as i32;
        let label = |text: &str, top: i32, h: i32, size: i32, f: &'static str, b: bool| {
            let outer = R(x, y + scaled(top), scaled(CLOCK_W), scaled(h));
            let ink = if s.dark { 0x30ffffff } else { 0x44081126 };
            c.text(
                R(outer.0, outer.1 + scaled(2), outer.2, outer.3),
                text,
                scaled(size),
                ink,
                (f, b),
                1,
            );
            c.text(outer, text, scaled(size), col, (f, b), 1)
        };
        let ofs = if s.stats { 0 } else { 10 };
        label(&fmt, ofs + if s.date { 0 } else { 14 }, 117, sz, font, bold);
        if s.date {
            label(&date, ofs + 110, 31, 20, UI, false)
        }
        if s.stats {
            label(
                &format!("CPU  {}%      RAM  {}%", self.cpu, self.mem),
                if s.date { 145 } else { 127 },
                28,
                16,
                NUM,
                true,
            )
        }
    }
    fn library_icon(&self, c: &Canvas, r: R) {
        if let Some(img) = self.custom.get(LIBRARY_ICON) {
            c.image(img, r);
            return;
        }
        let size = r.2;
        let (cx, cy) = (r.0 + size / 2, r.1 + size / 2);
        let tile = r.inset((size / 18).max(1));
        c.fill(tile, size / 4, 0x620d1321);
        c.fade(tile, size / 4, 0x3cffffff, 0x1cffffff);
        for a in -1..=1 {
            for b in -1..=1 {
                let k = (size / 8).max(2);
                let p = (size * 23 / 100).max(k + 1);
                c.fill(
                    R(cx + a * p - k / 2, cy + b * p - k / 2, k, k),
                    k / 3,
                    WHITE,
                );
            }
        }
    }
    fn tiles(&self, apps: &[App], size: i32) -> Vec<DockTile> {
        (0..=apps.len())
            .map(|i| {
                let mut tile = Canvas::new(size, size, 1.);
                let bounds = R(0, 0, size, size);
                if i == 0 {
                    self.library_icon(&tile, bounds)
                } else {
                    self.icon(&tile, &apps[i - 1], bounds)
                }
                tile.finish();
                let reflection = self.s.water_reflection().then(|| water_image(&mut tile.img));
                DockTile { tile, reflection }
            })
            .collect()
    }
    pub fn strip(
        &self,
        c: &Canvas,
        d: &DockLayout,
        (x, y): (i32, i32),
        apps: &[App],
        hot: Option<usize>,
        preview: bool,
    ) {
        let pad = d.pad;
        let w = d.width;
        let h = d.height;
        let now = std::time::Instant::now();
        let b = R(x + 1, y + 1, w - 2, h - 2);
        let opacity = self.s.glass;
        let tone = [0xff101010, 0xff101d39, 0xff331c12][self.s.theme as usize];
        if self.s.liquid {
            let focus = if preview {
                match self.hover {
                    Some(Action::Pick(i)) if self.page == 1 => Some(i),
                    _ => None,
                }
            } else {
                hot
            };
            let position = |i| (d.slot(i) - 1) as f32;
            let mut light = focus.map(|i| (position(i), 1.));
            if !preview {
                if let Some(x) = self.glint {
                    let strength = self.dock_motion.light(hot, now);
                    light = Some((x, strength));
                }
            }
            // Reflect the same artwork as the dock, including custom icons.
            let palette = || {
                let mut sample = Canvas::new((apps.len() as i32 + 1) * 10, 10, 1.);
                self.library_icon(&sample, R(0, 0, 10, 10));
                for (i, app) in apps.iter().enumerate() {
                    self.icon(&sample, app, R((i as i32 + 1) * 10, 0, 10, 10));
                }
                sample.finish();
                glass::reflections(sample.img.pixels(), position)
            };
            if preview {
                glass::paint(c, b, tone, opacity, light, true, &palette());
            } else {
                glass::DockGlass::draw(
                    &mut self.dock_glass.borrow_mut(),
                    c,
                    b,
                    tone,
                    opacity,
                    d.step,
                    light,
                    palette,
                );
            }
        } else if opacity > 0 {
            c.fill(b, h / 2, alpha(tone, opacity * 255 / 100));
            c.stroke(b, h / 2, alpha(WHITE, (opacity * 3 / 4 + 28).min(118)));
        }
        let static_preview = preview && (self.page != 1 || self.dialog.is_some());
        if static_preview && self.s.water_reflection() {
            let tiles = self.tiles(apps, d.tile_size(c.scale));
            d.draw_tiles(c, (x, y), &tiles, &Default::default(), true);
        }
        if !preview {
            let mut tiles = self.dock_tiles.borrow_mut();
            let tile_size = d.tile_size(c.scale);
            if tiles.len() != apps.len() + 1 || tiles[0].tile.img.w != tile_size
                || tiles[0].reflection.is_some() != self.s.water_reflection() {
                *tiles = self.tiles(apps, tile_size);
            }
            d.draw_tiles(c, (x, y), &tiles, &self.dock_motion, false);
        }
        for i in 0..=apps.len() {
            let cx = x + d.slot(i);
            if static_preview && !self.s.water_reflection() {
                let r = R(cx - d.size / 2, y + pad, d.size, d.size);
                if i == 0 {
                    self.library_icon(c, r);
                } else {
                    self.icon(c, &apps[i - 1], r);
                }
            }
            if i != 0 {
                let app = &apps[i - 1];
                if self.s.running && self.live.iter().any(|a| apps::matches(app, a)) {
                    let half = (d.size * 17 / 100).clamp(3, 11);
                    let at = y + h - (pad + 1) / 2;
                    let line = [(cx - half, at), (cx + half, at)];
                    let weight = if pad < 8 { 1.7 } else { 2.4 };
                    c.lines(&line, weight + 1.8, 0x76071020);
                    c.lines(&line, weight, 0xfaffffff);
                }
            }
        }
        if let Some(i) = hot {
            let name = if i == 0 {
                "应用库"
            } else if let Some(app) = apps.get(i - 1) {
                &app.name
            } else {
                return;
            };
            let width = (26
                + name
                    .chars()
                    .map(|ch| if ch.is_ascii() { 8 } else { 14 })
                    .sum::<i32>())
            .clamp(72, 200)
            .min(w);
            let label = R(
                (x + d.slot(i) - width / 2).clamp(x, x + w - width),
                y - 44 - d.clearance(&self.s),
                width,
                28,
            );
            c.fill(label, 10, 0xeb101010);
            c.center(label, name, 13, WHITE);
        }
    }
}
pub fn local() -> SYSTEMTIME {
    unsafe {
        let mut t = SYSTEMTIME::default();
        GetLocalTime(&mut t);
        t
    }
}
pub fn time_string(t: SYSTEMTIME, twelve: bool, sec: bool) -> String {
    let hr = if twelve {
        (t.wHour + 11) % 12 + 1
    } else {
        t.wHour
    };
    let mut res = format!("{hr:02}:{:02}", t.wMinute);
    if sec {
        res.push_str(&format!(":{:02}", t.wSecond))
    }
    if twelve {
        res.push_str(if t.wHour >= 12 { " PM" } else { " AM" })
    }
    res
}
pub struct DockTile {
    tile: Canvas,
    reflection: Option<Image>,
}

// Cache the reflected lower portion of the icon. DIB pixels are premultiplied,
// so the fade must attenuate all four channels, including transparent edges.
fn water_image(icon: &mut Image) -> Image {
    let n = icon.w as usize;
    let rows = (n / 2).max(2);
    let mut image = Image::new(icon.w, rows as i32);
    let src = icon.pixels();
    for (y, row) in image.pixels().chunks_exact_mut(n).enumerate() {
        let t = y as f32 / (rows - 1) as f32;
        let wave = (t * 27.).sin() + 0.45 * (t * 53.).sin();
        let dx = (wave * t * n as f32 * 0.035).round() as isize;
        let sy = n - 1 - (t * (n - 1) as f32 * 0.70).round() as usize;
        let alpha = (110. * (1. - t).powi(2) * (1. + 0.09 * wave)) as u32;
        for (x, pixel) in row.iter_mut().enumerate() {
            let sx = x as isize + dx;
            if (0..n as isize).contains(&sx) {
                let p = src[sy * n + sx as usize];
                let rb = ((p & 0x00ff00ff) * alpha >> 8) & 0x00ff00ff;
                let ag = (((p >> 8) & 0x00ff00ff) * alpha) & 0xff00ff00;
                *pixel = rb | ag;
            }
        }
    }
    image
}

// A settings redraw replaces the snapshot. Between redraws only the strip
// underneath the icons needs restoring, even with glass enabled.
pub struct DockPreview {
    bounds: R,
    pixels: Vec<Color>,
    d: DockLayout,
    off: (i32, i32),
    tiles: Vec<DockTile>,
}
impl DockPreview {
    pub fn draw(&self, c: &mut Canvas, motion: &crate::dock_motion::DockMotion) {
        let R(x, y, w, _) = self.bounds;
        let width = c.img.w as usize;
        let pixels = c.img.pixels();
        for (i, row) in self.pixels.chunks_exact(w as usize).enumerate() {
            let start = (y as usize + i) * width + x as usize;
            pixels[start..start + row.len()].copy_from_slice(row);
        }
        self.d.draw_tiles(c, self.off, &self.tiles, motion, true);
        c.finish();
    }
}
#[derive(Clone, Copy, Debug)]
pub struct DockLayout {
    pub size: i32,
    pub step: i32,
    pub height: i32,
    pub width: i32,
    pub pad: i32,
}
impl DockLayout {
    pub fn reflection_extra(&self, s: &Settings) -> i32 {
        if s.water_reflection() {
            (self.size + 1) / 2 + 3 - self.pad
        } else {
            0
        }
    }
    fn tile_size(&self, scale: f32) -> i32 {
        (self.size as f32 * 1.28 * scale).ceil() as i32
    }
    fn draw_tiles(
        &self,
        c: &Canvas,
        (x, y): (i32, i32),
        tiles: &[DockTile],
        motion: &crate::dock_motion::DockMotion,
        preview: bool,
    ) {
        let now = std::time::Instant::now();
        let size = self.size as f32;
        let growth = (0.26 * size).min(((self.step - self.size) as f32 * 1.4).max(0.10 * size));
        // The largest preview icon still needs a margin above its peak.
        let travel = if preview {
            (0.78 * size).min(28.)
        } else {
            size
        };
        for (i, tile) in tiles.iter().enumerate() {
            let pose = motion.pose(i, now);
            let grow = pose.zoom * growth;
            let cy = (y + self.height / 2) as f32 - pose.lift * travel - grow * 0.5;
            let cx = (x + self.slot(i)) as f32;
            if let Some(reflection) = &tile.reflection {
                let lift = (pose.lift * travel).max(0.).min(size * 0.5);
                let surface = (y + self.pad + self.size + 2) as f32;
                c.dock_image(reflection, cx, surface + lift * 0.6,
                    size + grow, size * 0.5 - lift * 0.6);
            }
            c.dock_tile(&tile.tile.img, cx, cy, size + grow);
        }
    }
    fn custom(size: i32, spacing: i32, n: i32) -> Self {
        let pad = (size / 4).clamp(5, 14);
        let step = size + spacing;
        Self {
            size,
            step,
            height: size + 2 * pad,
            width: 2 * pad + step * n,
            pad,
        }
    }
    pub fn fit(size: i32, spacing: i32, count: usize, limit: i32) -> Self {
        let n = count as i32;
        for fitted in (12..=size).rev() {
            let d = Self::custom(fitted, spacing * fitted / size, n);
            if d.width <= limit {
                return d;
            }
        }
        Self::custom(12, ((limit - 10) / n - 12).max(0), n)
    }
    pub fn clearance(&self, s: &Settings) -> i32 {
        let fraction = if s.click_bounce {
            0.54
        } else if s.hover_bounce {
            0.22
        } else {
            0.
        };
        (self.size as f32 * fraction).ceil() as i32
    }
    pub fn slot(&self, i: usize) -> i32 {
        self.pad + self.step / 2 + self.step * i as i32
    }
    pub fn index(&self, x: i32, y: i32) -> Option<usize> {
        if y >= -8 && y < self.height && x >= self.pad && x < self.width - self.pad {
            Some(((x - self.pad) / self.step) as usize)
        } else {
            None
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn water_only_on_fully_clear_dock() {
        let _graphics = Graphics::init();
        let mut v = View::new(Settings::first(), Image::new(1, 1));
        v.s.reflection = true;
        let mut icon = Image::new(48, 48);
        icon.pixels().fill(0xff0000ff);
        icon.pixels()[47*48..].fill(0xffff0000);
        let mut mirror = water_image(&mut icon);
        assert_eq!(mirror.pixels()[0], 0x6d6d0000);
        assert_eq!(*mirror.pixels().last().unwrap(), 0);
        for dpi in [0.75, 1., 1.25, 2.] {
            for size in [28, 46, 72] {
                let d = DockLayout::fit(size, 10, 2, 900);
                for (liquid, glass, reflected) in [
                    (true, 0, false), (false, 0, true), (false, 1, false),
                    (false, 100, false), (false, 0, true), (true, 42, false),
                ] {
                    v.s.liquid = liquid;
                    v.s.glass = glass;
                    let extra = d.reflection_extra(&v.s);
                    assert_eq!(extra > 0, reflected);
                    let mut c = Canvas::new(d.width, d.height + extra + 4, dpi);
                    v.strip(&c, &d, (0, 0), &v.s.pins, None, false);
                    c.finish();
                    let width = c.img.w as usize;
                    let tail = ((d.height + 1) as f32 * dpi).ceil() as usize * width;
                    assert_eq!(v.dock_tiles.borrow()[1].reflection.is_some(), reflected);
                    let pixels = c.img.pixels();
                    assert_eq!(pixels[tail..].iter().any(|p| *p >> 24 > 0), reflected);
                    assert!(pixels[pixels.len()-width..].iter().all(|p| *p == 0));
                }
                v.s.liquid = false;
                v.s.glass = 0;
                v.s.reflection = false;
                assert_eq!(d.reflection_extra(&v.s), 0);
                let c = Canvas::new(d.width, d.height + 4, dpi);
                v.strip(&c, &d, (0, 0), &v.s.pins, None, false);
                assert!(v.dock_tiles.borrow()[1].reflection.is_none());
                v.s.reflection = true;
            }
        }
    }
    #[test]
    fn login_modes_keep_switch_visible() {
        let _graphics = Graphics::init();
        let mut v = View::new(Settings::first(), Image::new(1, 1));
        v.hover = Some(Action::Toggle(Key::Autostart));
        v.login_note = "最近自启  12-13 08:15:00  已进入桌面，托盘图标已创建。".into();
        for mode in [StartupMode::Off, StartupMode::Regular, StartupMode::Quick] {
            v.autostart = Ok(mode);
            for scale in [0.75, 1., 1.25, 1.5, 2.] {
                let c = v.render(scale);
                assert_eq!(v.hit(150, 608).unwrap().1, Action::Toggle(Key::Autostart));
                if mode == StartupMode::Regular && scale == 1.25 {
                    if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
                        assert!(c.img.save(&format!(r"{}\login.png", dir)));
                    }
                }
            }
        }
    }

    #[test]
    fn preview_lands_without_trails_at_max_size() {
        let _graphics = Graphics::init();
        let mut v = View::new(Settings::first(), Image::new(1, 1));
        v.page = 1;
        v.s.size = 72;
        v.s.spacing = 40;
        for dpi in [0.75, 1.25] {
            let bounds = DOCK_PREVIEW.scaled(dpi);
            let still = v.render(dpi).preview_pixels(bounds).unwrap();
            let t = std::time::Instant::now();
            v.preview_motion.jump(1, true, &v.s, t);
            let (mut c, cache) = v.render_panel(dpi);
            let cache = cache.unwrap();
            v.preview_motion = Default::default();
            v.preview_motion.jump(
                1,
                true,
                &v.s,
                std::time::Instant::now() - std::time::Duration::from_millis(154),
            );
            cache.draw(&mut c, &v.preview_motion);
            assert!(still != c.preview_pixels(bounds).unwrap());
            v.preview_motion
                .advance(t + std::time::Duration::from_secs(2));
            cache.draw(&mut c, &v.preview_motion);
            assert!(still == c.preview_pixels(bounds).unwrap());
        }
    }
    #[test]
    fn cat_is_black_on_white_with_rounded_corners() {
        let _graphics = Graphics::init();
        let mut tile = desktop_cat().unwrap();
        let px = tile.pixels();
        assert_eq!(px[0] >> 24, 0);
        assert!(px[12 * 192 + 96] & 255 > 240);
        assert!(px[96 * 192 + 96] & 255 < 20);
    }
    #[test]
    fn clock_formats() {
        let mut t = SYSTEMTIME::default();
        assert_eq!(time_string(t, true, true), "12:00:00 AM");
        t.wHour = 12;
        assert_eq!(time_string(t, true, false), "12:00 PM");
        t.wHour = 23;
        t.wMinute = 59;
        assert_eq!(time_string(t, false, false), "23:59");
        assert_eq!(time_string(t, true, false), "11:59 PM");
    }
    #[test]
    fn fits_and_hits() {
        for n in 1..=MAX_PINS + 1 {
            for w in [480, 768, 1280, 1920] {
                let d = DockLayout::fit(72, 40, n, w);
                assert!(d.width <= w);
                assert_eq!(d.index(d.width, 2), None);
                for i in 0..n {
                    assert_eq!(d.index(d.slot(i), 3), Some(i));
                }
            }
        }
    }
    #[test]
    fn dock_spacing_and_underline_follow_the_slots() {
        let _graphics = Graphics::init();
        let app = App {
            path: r"C:\Example.exe".into(),
            name: "A".into(),
            target: String::new(),
        };
        let mut view = View::new(Settings::default(), Image::new(1, 1));
        view.live.push(app.clone());
        view.custom.insert(app.path.clone(), Image::new(32, 32));
        for spacing in [0, 4, 12, 40] {
            let d = DockLayout::fit(46, spacing, 2, 900);
            assert_eq!(d.slot(1) - d.slot(0) - d.size, spacing);
            for liquid in [true, false] {
                view.s.liquid = liquid;
                let render = |v: &View| {
                    let c = Canvas::new(d.width, d.height, 1.);
                    v.strip(&c, &d, (0, 0), std::slice::from_ref(&app), None, false);
                    c.preview_pixels(R(0, d.height - 6, d.width, 1)).unwrap()
                };
                view.s.running = false;
                let off = render(&view);
                view.s.running = true;
                let on = render(&view);
                let changed: Vec<_> = on
                    .iter()
                    .zip(&off)
                    .enumerate()
                    .filter_map(|(i, (a, b))| (a != b).then_some(i as i32))
                    .collect();
                assert!(changed.len() >= 14);
                assert!(changed.iter().all(|x| (x - d.slot(1)).abs() <= 10));
            }
        }
    }
    #[test]
    fn transparency_fades_the_composited_clock() {
        let _graphics = Graphics::init();
        let mut v = View::new(Settings::default(), Image::new(1, 1));
        for style in [0, 1, 3] {
            v.s.style = style;
            v.clock_skin = Skin::preset(style).unwrap();
            for percent in [0, 50, 100] {
                v.s.clock_transparency = percent;
                let mut c = Canvas::new(CLOCK_W, CLOCK_H, 1.);
                v.preview_clock(&c, (0, 0), 1.);
                c.finish();
                let px = c.img.pixels();
                assert_eq!(
                    px.iter().map(|p| p >> 24).max(),
                    Some(u32::from(v.s.clock_alpha()))
                );
                assert!(px.iter().all(|p| p.to_le_bytes()[..3]
                    .iter()
                    .all(|&b| u32::from(b) <= p >> 24)));
            }
        }
    }

    #[test]
    fn slider_clamps() {
        let mut s = Settings::default();
        let rc = R(30, 0, 180, 40);
        Slide::Size.adjust(&mut s, -42, rc);
        assert_eq!(s.size, 28);
        Slide::Spacing.adjust(&mut s, 120, rc);
        assert_eq!((s.spacing, s.size, s.gap), (20, 28, 12));
        Slide::Tint.adjust(&mut s, 230, rc);
        assert_eq!(s.tint, 100);
    }
}
