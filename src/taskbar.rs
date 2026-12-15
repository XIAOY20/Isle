//! Windows 10、早期混合任务栏和新版 XAML 分别使用对应的 Explorer 组件。
mod guard;
mod xaml;

use std::{
    mem::{size_of, transmute},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        UI::WindowsAndMessaging::{
            EnumChildWindows, FindWindowExW, GetClassNameW, GetShellWindow, GetWindowTextW,
            GetWindowThreadProcessId, SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK,
            WM_DWMCOMPOSITIONCHANGED,
        },
    },
};

mod conflicts;
use conflicts::{check_conflicts, CONFLICT};
pub use conflicts::conflict_warning;
#[cfg(test)]
use conflicts::{owns_taskbar, taskbar_plugin_loaded};

// 使用文档中的 Get/SetWindowCompositionAttribute 调用约定。WCA_ACCENT_POLICY
// 本身不是稳定的 Windows SDK 合约，故动态查找并在不支持时明确报告。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(C)]
struct Accent {
    state: u32,
    flags: u32,
    abgr: u32,
    animation: u32,
}

fn desired(mode: u8, opacity: u8) -> Result<Option<Accent>, String> {
    let state = match mode {
        0 => return Ok(None),
        1 => 2, // TRANSPARENTGRADIENT
        2 => 3, // BLURBEHIND
        _ => return Err("未知任务栏模式".into()),
    };
    let alpha = (u32::from(opacity.min(100)) * 255 + 50) / 100;
    let abgr = if alpha == 0 {
        0
    } else {
        (alpha << 24) | 0x00251c16
    };
    Ok(Some(Accent {
        state,
        flags: 2,
        abgr,
        animation: 0,
    }))
}

#[repr(C)]
struct Attribute {
    id: u32,
    data: *mut Accent,
    bytes: usize,
}
type Composition = unsafe extern "system" fn(HWND, *mut Attribute) -> i32;

#[derive(Clone, Copy)]
struct Api {
    get: Option<Composition>,
    set: Composition,
}

impl Api {
    fn load() -> Option<Self> {
        // user32 已由 Win32 UI 导入，借用模块句柄，无需加载外部 DLL。
        unsafe {
            let module = GetModuleHandleW(w!("user32.dll"));
            if module.is_null() {
                return None;
            }
            let set = GetProcAddress(module, c"SetWindowCompositionAttribute".as_ptr().cast())?;
            let get = GetProcAddress(module, c"GetWindowCompositionAttribute".as_ptr().cast());
            Some(Self {
                get: get.map(|f| transmute::<unsafe extern "system" fn() -> isize, Composition>(f)),
                set: transmute::<unsafe extern "system" fn() -> isize, Composition>(set),
            })
        }
    }

    fn call(op: Composition, hwnd: HWND, policy: &mut Accent) -> bool {
        let mut a = Attribute {
            id: 19,
            data: policy,
            bytes: size_of::<Accent>(),
        };
        unsafe { op(hwnd, &mut a) != 0 }
    }
    fn read(self, bar: Bar) -> Option<Accent> {
        let mut result = Accent {
            state: u32::MAX,
            flags: 0,
            abgr: 0,
            animation: 0,
        };
        (Self::call(self.get?, bar.handle as HWND, &mut result) && result.state <= 5)
            .then_some(result)
    }
    fn write(self, bar: Bar, mut policy: Accent) -> bool {
        Self::call(self.set, bar.handle as HWND, &mut policy)
    }
}

pub(crate) fn modern_windows() -> bool {
    guard::build() >= 22000
}

// Blur only our own click-through backdrop, never the text or the host UI.
pub(crate) fn blur_background(hwnd: HWND, panel: bool) -> bool {
    let mut pid = 0;
    unsafe {
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != windows_sys::Win32::System::Threading::GetCurrentProcessId()
        {
            return false;
        }
    }
    let acrylic = panel && guard::build() >= 22621;
    let mut blur = Accent {
        state: if acrylic { 4 } else { 3 },
        flags: if acrylic { 2 } else { 0 },
        abgr: if acrylic { 0x0114171e } else { 0 },
        animation: 0,
    };
    Api::load().is_some_and(|api| Api::call(api.set, hwnd, &mut blur))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Bar {
    handle: usize,
    pid: u32,
    thread: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Backend {
    Classic,
    Xaml,
}

// 参照 TranslucentTB 2026.4 GetTaskbarType。22000 的混合任务栏有两个
// XAML 区域，底色仍由经典接口控制。无法辨认的布局不尝试加载组件。
fn choose_backend(build: u32, islands: usize, rebar: bool) -> Result<Backend, &'static str> {
    match (build, islands) {
        (18362..=21999, _) | (22000.., 2) => Ok(Backend::Classic),
        (22000.., 0) if rebar => Ok(Backend::Classic),
        (22000.., 1) => Ok(Backend::Xaml),
        (22000.., _) => Err("尚未识别 Windows 11 任务栏布局"),
        _ => Err("任务栏需要 Windows 10 1903 或更高版本"),
    }
}

unsafe extern "system" fn count_islands(hwnd: HWND, data: isize) -> i32 {
    let mut buf = [0u16; 96];
    let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if buf[..n as usize]
        .iter()
        .copied()
        .eq("Windows.UI.Composition.DesktopWindowContentBridge".encode_utf16())
    {
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if buf[..n as usize]
            .iter()
            .copied()
            .eq("DesktopWindowXamlSource".encode_utf16())
        {
            *(data as *mut usize) += 1;
        }
    }
    1
}

fn backend(primary: Bar) -> Result<Backend, &'static str> {
    let build = guard::build();
    if build < 22000 {
        return choose_backend(build, 0, false);
    }
    let h = primary.handle as HWND;
    let mut count = 0usize;
    unsafe {
        EnumChildWindows(h, Some(count_islands), (&raw mut count) as isize);
        choose_backend(
            build,
            count,
            !FindWindowExW(h, null_mut(), w!("ReBarWindow32"), null()).is_null(),
        )
    }
}

fn bars() -> Result<Vec<Bar>, String> {
    let mut list = Vec::new();
    unsafe {
        let mut shell = 0;
        if GetWindowThreadProcessId(GetShellWindow(), &mut shell) == 0 || shell == 0 {
            return Err("等待桌面就绪".into());
        }
        for (i, class) in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")]
            .into_iter()
            .enumerate()
        {
            let mut last = null_mut();
            loop {
                let h = FindWindowExW(null_mut(), last, class, null());
                if h.is_null() || h == last {
                    break;
                }
                last = h;
                let mut pid = 0;
                let thread = GetWindowThreadProcessId(h, &mut pid);
                if pid != shell || thread == 0 {
                    continue;
                }
                list.push(Bar {
                    handle: h as usize,
                    pid,
                    thread,
                });
            }
            if i == 0 && list.is_empty() {
                return Err("等待任务栏就绪".into());
            }
        }
    }
    Ok(list)
}

struct Change {
    bar: Bar,
    initial: Option<Accent>,
    applied: Accent,
    observed: Option<Accent>,
}

impl Change {
    fn covers(&self, bar: Bar, want: Accent) -> bool {
        self.bar == bar && self.applied == want
    }

    fn undo(&self, api: Api, yielding: bool) -> bool {
        let current = api.read(self.bar);
        // 用户或其他程序后来修改的状态优先，避免退出时覆盖。
        if current.is_some() && current != Some(self.applied) && current != self.observed {
            return true;
        }
        if yielding && current != Some(self.applied) {
            return true;
        }
        if let Some(old) = self.initial {
            if current == Some(old) || api.write(self.bar, old) {
                return true;
            }
        }
        // 部分系统不提供旧策略。请 Explorer 按当前系统主题自行重绘。
        unsafe {
            SendMessageTimeoutW(
                self.bar.handle as HWND,
                WM_DWMCOMPOSITIONCHANGED,
                0,
                0,
                SMTO_BLOCK | SMTO_ABORTIFHUNG,
                120,
                null_mut(),
            ) != 0
        }
    }
}

pub struct Taskbar {
    api: Option<Api>,
    requested: Option<Accent>,
    changed: Vec<Change>,
    guard: Option<guard::Guard>,
    xaml: xaml::Worker,
    retries: u8,
    waiting_for_tool: bool,
}

impl Taskbar {
    pub fn new() -> Self {
        Self {
            api: Api::load(),
            requested: None,
            changed: Vec::new(),
            guard: None,
            xaml: Default::default(),
            retries: 0,
            waiting_for_tool: false,
        }
    }

    /// 0 恢复、1 透明、2 模糊，opacity 为 0..100 的遮罩不透明度。
    pub fn set(&mut self, mode: u8, opacity: u8) -> Result<(), String> {
        self.requested = desired(mode, opacity)?;
        self.retries = 4;
        self.waiting_for_tool = false;
        if self.requested.is_none() {
            return self.release(false);
        }
        self.apply(check_conflicts()?)
    }

    // Explorer may announce a new taskbar before XAML is ready. Retry only
    // discovery, for a bounded time. Never refresh a working bar on a timer.
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        if self.retries > 0 {
            self.retries -= 1;
            return Some(check_conflicts().and_then(|busy| self.apply(busy)));
        }
        let result = self.xaml.poll()?;
        if result.as_ref().err().map(String::as_str) == Some(CONFLICT) {
            self.waiting_for_tool = true;
        }
        if self.waiting_for_tool && result.is_ok() {
            return Some(Err(CONFLICT.into()));
        }
        Some(result)
    }

    pub fn pending(&self) -> bool {
        self.xaml.pending()
    }

    // A competing program starting or leaving is a change of ownership.
    // In steady state this path never reads or writes a composition policy.
    pub fn conflict_change(&mut self) -> Option<Result<(), String>> {
        if self.requested.is_none()
            || (self.guard.is_none() && !self.xaml.active() && !self.waiting_for_tool)
        {
            return None;
        }
        let busy = check_conflicts().ok()?;
        if self.waiting_for_tool == busy {
            return None;
        }
        Some(self.apply(busy))
    }

    fn apply(&mut self, busy: bool) -> Result<(), String> {
        let Some(want) = self.requested else {
            return self.release(false);
        };
        self.waiting_for_tool = busy;
        if self.waiting_for_tool {
            let _ = self.release(true);
            return Err(CONFLICT.into());
        }
        let (live, kind) = match bars().and_then(|live| {
            let kind = backend(live[0])?;
            Ok((live, kind))
        }) {
            Ok(found) => found,
            Err(message) => {
                self.guard = None;
                return Err(message);
            }
        };
        self.retries = 0;
        self.changed.retain(|entry| live.contains(&entry.bar));
        if kind == Backend::Xaml {
            self.guard = None;
            return self.xaml.set(Some((live, want)));
        }
        self.xaml.set(None)?;
        let api = self.api.ok_or("系统不支持任务栏特效")?;
        if !self.guard.as_ref().is_some_and(|g| g.covers(&live)) {
            self.guard = None;
            match guard::Guard::start(&live) {
                Ok(guard) => self.guard = Some(guard),
                Err(message) => {
                    let _ = self.release(false);
                    return Err(message.into());
                }
            }
        }
        for bar in live {
            if self.changed.iter().any(|c| c.covers(bar, want)) {
                continue;
            }
            let current = api.read(bar);
            if current != Some(want) && !api.write(bar, want) {
                let _ = self.release(false);
                return Err("系统拒绝任务栏效果".into());
            }
            let entry = self.changed.iter_mut().find(|c| c.bar == bar);
            let initial = entry.as_ref().map_or(current, |c| c.initial);
            let next = Change {
                bar,
                initial,
                applied: want,
                observed: api.read(bar),
            };
            if let Some(c) = entry {
                *c = next;
            } else {
                self.changed.push(next);
            }
        }
        Ok(())
    }

    fn release(&mut self, yielding: bool) -> Result<(), String> {
        // Explorer must be able to apply its own settings during undo.
        self.retries = 0;
        self.guard = None;
        self.xaml.set(None)?;
        if self.changed.is_empty() {
            return Ok(());
        }
        let api = self.api.ok_or("当前系统不支持恢复任务栏")?;
        let live = bars()?;
        self.changed
            .retain(|c| live.contains(&c.bar) && !c.undo(api, yielding));
        if self.changed.is_empty() {
            Ok(())
        } else {
            Err("未能完整恢复任务栏".into())
        }
    }

    pub fn restore(&mut self) {
        self.requested = None;
        self.waiting_for_tool = false;
        let _ = self.release(false);
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        self.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_taskbar_by_build_and_xaml_layout() {
        assert_eq!(choose_backend(19045, 0, true), Ok(Backend::Classic));
        assert_eq!(choose_backend(22000, 2, false), Ok(Backend::Classic));
        assert_eq!(choose_backend(22631, 1, false), Ok(Backend::Xaml));
        assert_eq!(choose_backend(26100, 1, false), Ok(Backend::Xaml));
        assert_eq!(choose_backend(26100, 0, true), Ok(Backend::Classic));
        assert!(choose_backend(26100, 0, false).is_err());
        assert!(choose_backend(26100, 3, false).is_err());
        assert!(choose_backend(17763, 0, true).is_err());
    }

    #[test]
    fn composition_roundtrip_uses_only_a_hidden_test_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_POPUP,
        };
        unsafe {
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Isle test"),
                WS_POPUP,
                0,
                0,
                40,
                40,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!h.is_null());
            assert_eq!(IsWindowVisible(h), 0);
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(h, &mut pid);
            assert_eq!(
                pid,
                windows_sys::Win32::System::Threading::GetCurrentProcessId()
            );
            let owned = Bar {
                handle: h as usize,
                pid,
                thread,
            };
            let api = Api::load().expect("Win10 composition API");
            let initial = api.read(owned);
            for mode in [1, 2] {
                let applied = desired(mode, 30).unwrap().unwrap();
                assert!(api.write(owned, applied));
                let observed = api.read(owned);
                let change = Change {
                    bar: owned,
                    applied,
                    observed,
                    initial,
                };
                assert!(change.undo(api, false));
                let restored = api.read(owned);
                println!("Hidden window: mode {}, readback {:?}, initial readable {}, restore matched {}",mode,observed.map(|v|v.state),initial.is_some(),initial==restored);
                if let Some(old) = initial {
                    assert_eq!(restored, Some(old));
                }
            }
            assert_eq!(IsWindowVisible(h), 0);
            DestroyWindow(h);
        }
    }

    #[test]
    fn only_taskbar_owners_block_the_feature() {
        assert!(!owns_taskbar("other.exe", || unreachable!()));
        assert!(owns_taskbar("TrayS.exe", || unreachable!()));
        assert!(owns_taskbar("TranslucentTB.exe", || unreachable!()));
        assert!(!owns_taskbar("Rainmeter.exe", || false));
        assert!(owns_taskbar("Rainmeter.exe", || true));
        assert!(!taskbar_plugin_loaded(std::process::id()));
    }

    #[test]
    fn accent_modes_and_tint() {
        assert_eq!(size_of::<Accent>(), 16);
        assert!(desired(0, 90).unwrap().is_none());
        assert!(desired(9, 0).is_err());
        assert_eq!(desired(1, 0).unwrap().unwrap().abgr, 0);
        let blur = desired(2, 50).unwrap().unwrap();
        assert_eq!(blur.state, 3);
        assert_eq!(blur.abgr >> 24, 128);
        assert_eq!(desired(1, 150).unwrap(), desired(1, 100).unwrap());
    }

    #[test]
    fn unchanged_settings_never_repaint_even_when_policy_cannot_be_read() {
        let applied = desired(1, 0).unwrap().unwrap();
        let other = desired(2, 25).unwrap().unwrap();
        let mut c = Change {
            bar: Bar {
                handle: 0,
                pid: 1,
                thread: 2,
            },
            initial: None,
            observed: Some(applied),
            applied,
        };
        for observed in [None, Some(other), Some(applied)] {
            c.observed = observed;
            assert!(c.covers(c.bar, applied));
            assert!(!c.covers(c.bar, other));
        }
    }

    #[test]
    fn only_a_new_taskbar_or_changed_setting_needs_initialization() {
        let applied = desired(1, 0).unwrap().unwrap();
        let c = Change {
            bar: Bar {
                handle: 1,
                pid: 1,
                thread: 1,
            },
            initial: None,
            observed: None,
            applied,
        };
        assert!(c.covers(c.bar, applied));
        assert!(!c.covers(Bar { pid: 2, ..c.bar }, applied));
        assert!(!c.covers(Bar { handle: 2, ..c.bar }, applied));
        assert!(!c.covers(Bar { thread: 2, ..c.bar }, applied));
        assert!(!c.covers(c.bar, desired(1, 25).unwrap().unwrap()));
        let mut paused = Taskbar::new();
        assert!(paused.conflict_change().is_none());
    }
}
