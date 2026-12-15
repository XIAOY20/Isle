//! Windows draws and owns both panels. Only a verified Win10 Start host may
//! keep its alpha while cloaked. Pixel work and blur require a visible panel.
mod ink;
use super::*;
use std::cell::Cell;
use windows_sys::Win32::{
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Gdi::GetWindowRgnBox,
    },
    System::{
        SystemInformation::GetSystemWindowsDirectoryW,
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
};

pub(super) const CHANGED: u32 = WM_APP + 22;
pub(super) const READY: u32 = WM_APP + 23;
pub(super) const TIMER: usize = 3;
const CORE: *const u16 = w!("Windows.UI.Core.CoreWindow");
const FAILED: &str = "Windows 未接受面板透明度。请切回「原生」再试。";
type Status = Result<(), &'static str>;

thread_local! { static OWNER: Cell<HWND> = const { Cell::new(null_mut()) }; }

fn core_window(h: HWND) -> bool {
    let mut name = [0; 48];
    let len = unsafe { GetClassNameW(h, name.as_mut_ptr(), name.len() as i32) };
    name[..len as usize]
        .iter()
        .copied()
        .eq("Windows.UI.Core.CoreWindow".encode_utf16())
}

// Out-of-context system notifications run on our own message thread. Do not
// read titles, UI contents or input, and never change focus from this callback.
unsafe extern "system" fn notify(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == 0 && !h.is_null() && core_window(h) {
        let main = OWNER.get();
        if !main.is_null() {
            PostMessageW(main, CHANGED, 0, 0);
        }
    }
}

fn host(path: &str, windows: &str) -> Option<usize> {
    let path = path.to_ascii_lowercase();
    let relative = path.strip_prefix(&windows.to_ascii_lowercase())?;
    match relative {
        r"\systemapps\microsoft.windows.startmenuexperiencehost_cw5n1h2txyewy\startmenuexperiencehost.exe" => {
            Some(0)
        }
        r"\systemapps\microsoft.windows.search_cw5n1h2txyewy\searchapp.exe"
        | r"\systemapps\microsoftwindows.client.cbs_cw5n1h2txyewy\searchhost.exe"
        | r"\systemapps\microsoft.windows.cortana_cw5n1h2txyewy\searchui.exe" => Some(1),
        _ => None,
    }
}

fn identify(pid: u32) -> Option<usize> {
    unsafe {
        let mut buf = [0u16; 1024];
        let n = GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) as usize;
        if n == 0 || n >= buf.len() {
            return None;
        }
        let root = String::from_utf16(&buf[..n]).ok()?;
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(p);
        if ok == 0 {
            return None;
        }
        host(&String::from_utf16(&buf[..len as usize]).ok()?, &root)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    h: HWND,
    pid: u32,
    thread: u32,
    index: usize,
}

impl Target {
    fn valid(self) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(self.h, &mut pid) == self.thread && pid == self.pid }
    }

    fn hidden_start(self) -> bool {
        let mut cloak = 0u32;
        self.index == 0
            && self.valid()
            && core_window(self.h)
            && !taskbar::modern_windows()
            && unsafe {
                DwmGetWindowAttribute(self.h, DWMWA_CLOAKED as u32, (&raw mut cloak).cast(), 4) >= 0
                    && cloak & 2 != 0
            }
    }
}

fn bounds(window: R, region: Option<R>, dpi: i32, classic_start: bool) -> Option<R> {
    let R(x, y, w, h) = window;
    let R(left, top, width, height) = region.unwrap_or(R(0, 0, w, h));
    if width < 100 || height < 100 {
        return None;
    }
    // Win10 Start uses a desktop-sized host. The actual panel is the window
    // region minus the shadow, not the bounding rectangle of the host.
    let inset = if classic_start && width < w && height < h {
        (12 * dpi + 48) / 96
    } else {
        0
    };
    let l = (left + inset).max(0);
    let t = (top + inset).max(0);
    let r = (left + width - inset).min(w);
    let b = (top + height - inset).min(h);
    if r - l < 96 || b - t < 96 || (r - l > 1500 * dpi / 96 && b - t > 850 * dpi / 96) {
        return None;
    }
    Some(R(x + l, y + t, r - l, b - t))
}

fn panel_bounds(target: Target) -> Option<R> {
    let h = target.h;
    let mut reg = RECT::default();
    let kind = unsafe { GetWindowRgnBox(h, &mut reg) };
    let classic = target.index == 0 && !taskbar::modern_windows();
    if kind == 1 || (classic && kind == 0) {
        return None;
    }
    let region = (kind >= 2).then_some(R(
        reg.left,
        reg.top,
        reg.right - reg.left,
        reg.bottom - reg.top,
    ));
    let rc = pos(h);
    let window = R(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
    bounds(
        window,
        region,
        unsafe { GetDpiForWindow(h) }.max(96) as i32,
        classic,
    )
}

fn locate() -> (Option<(Target, R)>, bool) {
    unsafe {
        let mut h = null_mut();
        let mut opening = false;
        let mut start = None;
        loop {
            let next = FindWindowExW(null_mut(), h, CORE, null());
            if next.is_null() || next == h {
                break;
            }
            h = next;
            let mut cloaked = 0u32;
            if IsWindowVisible(h) == 0
                || DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4) < 0
                || cloaked != 0
            {
                continue;
            }
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(h, &mut pid);
            if thread == 0 {
                continue;
            }
            let Some(index) = identify(pid) else {
                continue;
            };
            let target = Target {
                h,
                pid,
                thread,
                index,
            };
            let Some(rect) = panel_bounds(target) else {
                opening = true;
                continue;
            };
            if index == 1 {
                return (Some((target, rect)), false);
            }
            start = Some((target, rect));
        }
        (start, opening)
    }
}

struct Change {
    target: Target,
    // Keep the last value actually written separate from the destination.
    // Closing halfway through a fade must still restore our own style.
    alpha: u8,
    goal: u8,
    started: Option<Instant>,
}

const FADE: Duration = Duration::from_millis(200);

fn fade_alpha(goal: u8, elapsed: Duration) -> u8 {
    let t = (elapsed.as_secs_f32() / FADE.as_secs_f32()).min(1.0);
    let eased = t * t * (3.0 - 2.0 * t);
    255 - ((255 - goal) as f32 * eased).round() as u8
}

fn opacity(h: HWND) -> Option<u8> {
    let (mut value, mut flags) = (0, 0);
    let ok = unsafe { GetLayeredWindowAttributes(h, null_mut(), &mut value, &mut flags) };
    (ok != 0 && flags == LWA_ALPHA).then_some(value)
}

fn responsive(h: HWND) -> bool {
    unsafe {
        SendMessageTimeoutW(
            h,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            80,
            null_mut(),
        ) != 0
    }
}

impl Change {
    fn apply(target: Target, goal: u8, animate: bool) -> Result<Self, &'static str> {
        let alpha = if animate { 255 } else { goal };
        if !target.valid() || !responsive(target.h) {
            return Err(FAILED);
        }
        unsafe {
            let h = target.h;
            let style = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            // Do not take over a layered window maintained by another program.
            if style & WS_EX_LAYERED != 0 {
                return Err("其他程序已在管理此面板的透明度。");
            }
            SetLastError(0);
            let before = SetWindowLongW(h, GWL_EXSTYLE, (style | WS_EX_LAYERED) as i32);
            if before == 0 && GetLastError() != 0 {
                return Err(FAILED);
            }
            if SetLayeredWindowAttributes(h, 0, alpha, LWA_ALPHA) == 0 || opacity(h) != Some(alpha)
            {
                if target.valid() {
                    let current = GetWindowLongW(h, GWL_EXSTYLE) as u32;
                    SetWindowLongW(h, GWL_EXSTYLE, (current & !WS_EX_LAYERED) as i32);
                }
                return Err(FAILED);
            }
        }
        Ok(Self {
            target,
            alpha,
            goal,
            started: None,
        })
    }

    fn begin(&mut self, now: Instant) {
        if self.alpha != self.goal {
            self.started.get_or_insert(now);
        }
    }

    fn advance(&mut self, now: Instant) -> Status {
        let Some(started) = self.started else {
            return Ok(());
        };
        let h = self.target.h;
        if !self.target.valid() || opacity(h) != Some(self.alpha) {
            return Err(FAILED);
        }
        let next = fade_alpha(self.goal, now.saturating_duration_since(started));
        if next != self.alpha {
            if unsafe { SetLayeredWindowAttributes(h, 0, next, LWA_ALPHA) } == 0 {
                return Err(FAILED);
            }
            self.alpha = next;
        }
        if self.alpha == self.goal {
            self.started = None;
        }
        Ok(())
    }

    fn restore(&self) -> Status {
        let h = self.target.h;
        if !self.target.valid() || opacity(h) != Some(self.alpha) {
            return Ok(());
        }
        if !responsive(h) {
            return Err("等待系统面板响应后恢复原有外观。");
        }
        unsafe {
            let style = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if style & WS_EX_LAYERED != 0 {
                SetWindowLongW(h, GWL_EXSTYLE, (style & !WS_EX_LAYERED) as i32);
                if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0 {
                    return Err("无法恢复面板，请关闭再重新打开开始菜单。");
                }
            }
        }
        Ok(())
    }
}

pub(super) struct Flyouts {
    main: HWND,
    hooks: Vec<HWINEVENTHOOK>,
    backdrop: Backdrop,
    change: Option<Change>,
    parked_start: Option<Change>,
    ink: Option<ink::Ink>,
    retries: u8,
    failures: u8,
}

impl Flyouts {
    pub fn new(main: HWND) -> Self {
        Self {
            main,
            hooks: vec![],
            backdrop: Backdrop {
                panel: true,
                ..Backdrop::new()
            },
            change: None,
            parked_start: None,
            ink: None,
            retries: 0,
            failures: 0,
        }
    }

    pub fn configure(&mut self, settings: &Settings, enabled: bool) -> Status {
        if !enabled || !settings.panels || !settings.enabled || settings.panel_mode == [0, 0] {
            return self.stop();
        }
        if self.hooks.is_empty() {
            OWNER.set(self.main);
            for (lo, hi) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE),
                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            ] {
                let hook = unsafe {
                    SetWinEventHook(
                        lo,
                        hi,
                        null_mut(),
                        Some(notify),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                };
                if hook.is_null() {
                    let _ = self.stop();
                    return Err("无法监听开始菜单与搜索，请重新开启面板效果。");
                }
                self.hooks.push(hook);
            }
        }
        self.prepare_start(settings)?;
        self.refresh(settings, true)
    }

    fn release_start(&mut self) -> Status {
        if let Some(change) = &self.parked_start {
            change.restore()?;
        }
        self.parked_start = None;
        Ok(())
    }

    fn prepare_start(&mut self, s: &Settings) -> Status {
        let goal = s.panel_alpha(0);
        if s.panel_mode[0] != 1 || goal == 255 || taskbar::modern_windows() {
            return self.release_start();
        }
        if let Some(c) = &self.parked_start {
            if c.goal == goal && c.target.valid() && opacity(c.target.h) == Some(goal) {
                return Ok(());
            }
            self.release_start()?;
        }
        // Start is normally a persistent shell-cloaked CoreWindow. Set its
        // final alpha before Windows starts revealing it. Do not touch the
        // suspended Search process, or capture anything while hidden.
        let mut h = null_mut();
        loop {
            let next = unsafe { FindWindowExW(null_mut(), h, CORE, null()) };
            if next.is_null() || next == h {
                break;
            }
            h = next;
            let mut pid = 0;
            let thread = unsafe { GetWindowThreadProcessId(h, &mut pid) };
            let target = Target {
                h,
                pid,
                thread,
                index: 0,
            };
            if thread != 0 && target.hidden_start() && identify(pid) == Some(0) {
                self.parked_start = Change::apply(target, goal, false).ok();
                break;
            }
        }
        Ok(())
    }

    fn dismiss(&mut self, s: &Settings) -> Status {
        if self.parked_start.is_none()
            && self.change.as_ref().is_some_and(|c| {
                s.panel_mode[0] == 1
                    && c.alpha == s.panel_alpha(0)
                    && c.target.hidden_start()
                    && opacity(c.target.h) == Some(c.alpha)
            })
        {
            self.parked_start = self.change.take();
        }
        self.clear()
    }

    fn clear(&mut self) -> Status {
        self.ink = None;
        self.backdrop.hide();
        if let Some(change) = &mut self.change {
            change.started = None;
            change.restore()?;
        }
        self.change = None;
        Ok(())
    }

    pub fn stop(&mut self) -> Status {
        if !self.hooks.is_empty() {
            OWNER.set(null_mut());
        }
        unsafe {
            for hook in self.hooks.drain(..) {
                UnhookWinEvent(hook);
            }
            KillTimer(self.main, TIMER);
        }
        let active = self.clear();
        active.and(self.release_start())
    }

    pub fn refresh(&mut self, s: &Settings, wake: bool) -> Status {
        if self.hooks.is_empty() {
            return Ok(());
        }
        if wake {
            self.retries = 0;
            self.failures = 0;
        }
        let (found, opening) = locate();
        let animate = found.is_some_and(|(target, _)| {
            self.change.as_ref().is_none_or(|c| c.target != target) && animations_enabled()
        });
        let result = self.update(s, found, animate);
        if result.is_err() {
            self.failures = self.failures.saturating_add(1);
        } else if self.ink.as_ref().is_none_or(|i| !i.window.is_null()) {
            self.failures = 0;
        }
        // A foreground event can precede both the region and the DWM uncloak.
        // Once closed, allow a few retries for a temporarily busy host.
        let retry = self.retries < if opening || result.is_err() { 12 } else { 4 };
        unsafe {
            if (found.is_some() && (self.failures < 4 || self.change.is_some()))
                || (found.is_none() && retry)
            {
                if found.is_some() {
                    self.retries = 0;
                } else {
                    self.retries += 1;
                }
                SetTimer(
                    self.main,
                    TIMER,
                    if self.failures >= 4 {
                        400
                    } else if found.is_none() && self.retries <= 4 {
                        12
                    } else {
                        80
                    },
                    None,
                );
            } else {
                self.retries = 0;
                KillTimer(self.main, TIMER);
            }
        }
        // Opening animations can briefly produce empty frames. Only report
        // capture failure if the bounded retry sequence also failed.
        if result == Err(ink::FAILED_INK) && self.failures < 4 {
            return Ok(());
        }
        result
    }

    pub fn applied(&self) -> bool {
        self.change.is_some() && self.failures == 0
    }

    pub fn moving(&self) -> bool {
        self.change.as_ref().is_some_and(|c| c.started.is_some())
            || self.ink.as_ref().is_some_and(ink::Ink::moving)
    }

    pub fn frame(&mut self, now: Instant) -> Status {
        if let Some(ink) = &mut self.ink {
            if let Err(message) = ink.advance(now) {
                self.discard_ink()?;
                self.failures = self.failures.saturating_add(1);
                if self.failures < 4 {
                    return Ok(());
                }
                return Err(message);
            }
        }
        if let Some(change) = &mut self.change {
            if let Err(message) = change.advance(now) {
                self.clear()?;
                return Err(message);
            }
        }
        Ok(())
    }

    fn discard_ink(&mut self) -> Status {
        // Release stale pixels immediately. Keep the host alpha during the
        // bounded retries, restoring native appearance only on final failure.
        self.ink = None;
        if self.failures >= 3 {
            self.clear()?;
        }
        Ok(())
    }

    fn update(&mut self, s: &Settings, found: Option<(Target, R)>, animate: bool) -> Status {
        let Some((target, rect)) = found else {
            return self.dismiss(s);
        };
        let mode = s.panel_mode[target.index];
        let alpha = s.panel_alpha(target.index);
        if mode == 0 || alpha == 255 {
            return self.clear();
        }
        if self.change.as_ref().is_some_and(|c| c.target != target) {
            self.dismiss(s)?;
        } else if self.change.as_ref().is_some_and(|c| c.goal != alpha) {
            self.clear()?;
        }
        if target.index == 0 && self.change.is_none() {
            if self.parked_start.as_ref().is_some_and(|c| {
                c.target == target && c.goal == alpha && opacity(target.h) == Some(alpha)
            }) {
                self.change = self.parked_start.take();
            } else {
                self.release_start()?;
            }
        }
        // Transparent panels already have a Windows reveal animation. A
        // second, opposite opacity ramp would produce a visible brightness peak.
        if self.change.is_none() {
            self.change = Some(Change::apply(target, alpha, animate && mode == 2)?);
        }
        if self
            .ink
            .as_ref()
            .is_some_and(|i| !s.clear_icons || i.target != target || i.rect != rect)
        {
            self.ink = None;
        }
        let mut above_blur = target.h;
        if s.clear_icons {
            let frame = match &mut self.ink {
                Some(ink) => ink.poll(),
                None => ink::Ink::new(self.main, target, rect, animate && mode == 1).map(|ink| {
                    self.ink = Some(ink);
                    false
                }),
            };
            match frame {
                Ok(false) => {}
                Ok(true) => above_blur = self.ink.as_ref().unwrap().window,
                Err(message) => {
                    self.discard_ink()?;
                    return Err(message);
                }
            }
        }
        // Start once the original colors are behind the panel. Repeated
        // notifications and resized frames must not rewind the transition.
        if !s.clear_icons || above_blur != target.h {
            if let Some(change) = &mut self.change {
                change.begin(Instant::now());
            }
        }
        if mode == 2 {
            self.backdrop.place(above_blur, rect, true);
            if self.backdrop.window.is_null() || !visible(self.backdrop.window) {
                return Err("当前系统未启用背景模糊，面板已使用透明效果。");
            }
        } else {
            self.backdrop.hide();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fade_is_monotone_and_stops_at_selected_strength() {
        for goal in 102..=255 {
            let mut last = fade_alpha(goal, Duration::ZERO);
            assert_eq!(last, 255);
            for ms in 1..=250 {
                let value = fade_alpha(goal, Duration::from_millis(ms));
                assert!((goal..=last).contains(&value));
                last = value;
            }
            assert_eq!(last, goal);
            assert_eq!(fade_alpha(goal, FADE), goal);
        }
        assert!(fade_alpha(102, FADE / 4) > 216);
        assert!(fade_alpha(102, FADE * 3 / 4) < 141);
    }

    #[test]
    fn only_system_panel_hosts_are_eligible() {
        let win = r"C:\Windows";
        assert_eq!(
            host(
                r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe",
                win
            ),
            Some(0)
        );
        assert_eq!(
            host(
                r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe",
                win
            ),
            Some(1)
        );
        assert_eq!(
            host(
                r"C:\Windows\SystemApps\Microsoft.Windows.Search_cw5n1h2txyewy\SearchApp.exe",
                win
            ),
            Some(1)
        );
        assert_eq!(host(r"D:\Other\SearchApp.exe", win), None);
    }
    #[test]
    fn bounds_respect_actual_menu_not_its_desktop_sized_window() {
        let desktop = R(0, 0, 2560, 1390);
        assert_eq!(
            bounds(desktop, Some(R(-14, 575, 839, 830)), 120, true),
            Some(R(1, 590, 809, 800))
        );
        assert_eq!(bounds(desktop, None, 120, true), None);
        assert_eq!(
            bounds(R(-1000, 590, 980, 800), Some(R(0, 0, 980, 800)), 120, false),
            Some(R(-1000, 590, 980, 800))
        );
        assert_eq!(bounds(desktop, Some(R(0, 0, 0, 0)), 120, false), None);
    }
    #[test]
    fn hidden_local_window_roundtrip_preserves_other_styles() {
        unsafe {
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                110,
                110,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!h.is_null());
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(h, &mut pid);
            let target = Target {
                h,
                pid,
                thread,
                index: 0,
            };
            let before = GetWindowLongW(h, GWL_EXSTYLE);
            let a = Change::apply(target, 155, false).unwrap();
            assert_eq!(opacity(h), Some(155));
            assert!(Change::apply(target, 110, false).is_err());
            a.restore().unwrap();
            assert_eq!(GetWindowLongW(h, GWL_EXSTYLE), before);
            let mut effects = Flyouts::new(h);
            let mut s = Settings {
                panel_mode: [1, 1],
                panel_transparency: [20, 75],
                ..Settings::default()
            };
            for index in 0..2 {
                let active = Some((Target { index, ..target }, R(0, 0, 110, 110)));
                effects.update(&s, active, false).unwrap();
                assert_eq!(opacity(h), Some(s.panel_alpha(index)));
                assert!(!effects.moving());
                effects.update(&s, None, false).unwrap();
                assert_eq!(GetWindowLongW(h, GWL_EXSTYLE), before);
                // Transparent mode starts at the target, even with motion on.
                effects.update(&s, active, true).unwrap();
                assert_eq!(opacity(h), Some(s.panel_alpha(index)));
                assert!(!effects.moving());
                effects.update(&s, None, false).unwrap();
                // Exercise the frosted host ramp independently of DWM blur.
                for interrupt in [true, false] {
                    effects.change = Some(
                        Change::apply(Target { index, ..target }, s.panel_alpha(index), true)
                            .unwrap(),
                    );
                    effects.update(&s, active, true).unwrap();
                    let at = effects.change.as_ref().unwrap().started.unwrap();
                    assert_eq!(opacity(h), Some(255));
                    effects.frame(at + FADE / 2).unwrap();
                    let mid = fade_alpha(s.panel_alpha(index), FADE / 2);
                    assert_eq!(opacity(h), Some(mid));
                    effects.update(&s, active, true).unwrap();
                    assert_eq!(effects.change.as_ref().unwrap().started, Some(at));
                    assert_eq!(opacity(h), Some(mid));
                    if !interrupt {
                        effects.frame(at + FADE).unwrap();
                        assert_eq!(opacity(h), Some(s.panel_alpha(index)));
                        assert!(!effects.moving());
                    }
                    effects.update(&s, None, false).unwrap();
                    assert!(!effects.moving());
                    assert_eq!(GetWindowLongW(h, GWL_EXSTYLE), before);
                }
                // This hidden STATIC is ineligible for capture. Even when the
                // worker has no pixels yet, the first update must set alpha.
                s.clear_icons = true;
                effects.update(&s, active, true).unwrap();
                assert_eq!(opacity(h), Some(s.panel_alpha(index)));
                assert!(!effects.moving());
                effects.discard_ink().unwrap();
                assert!(effects.ink.is_none());
                assert_eq!(opacity(h), Some(s.panel_alpha(index)));
                effects.failures = 3;
                effects.discard_ink().unwrap();
                assert_eq!(GetWindowLongW(h, GWL_EXSTYLE), before);
                effects.failures = 0;
                effects.update(&s, None, false).unwrap();
                effects.update(&s, active, false).unwrap();
                assert_eq!(opacity(h), Some(s.panel_alpha(index)));
                assert!(effects.ink.as_ref().unwrap().window.is_null());
                effects
                    .update(
                        &s,
                        Some((Target { index, ..target }, R(0, 0, 120, 115))),
                        false,
                    )
                    .unwrap();
                assert_eq!(opacity(h), Some(s.panel_alpha(index)));
                effects.update(&s, None, false).unwrap();
                assert!(effects.ink.is_none());
                assert_eq!(GetWindowLongW(h, GWL_EXSTYLE), before);
                s.clear_icons = false;
                s.panel_mode[index] = 0;
                effects.update(&s, active, false).unwrap();
                assert_eq!(GetWindowLongW(h, GWL_EXSTYLE), before);
            }
            effects.parked_start = Some(Change::apply(target, 102, false).unwrap());
            effects.stop().unwrap();
            assert_eq!(GetWindowLongW(h, GWL_EXSTYLE), before);
            assert!(!visible(h));
            DestroyWindow(h);
        }
    }
}
