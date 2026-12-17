mod flyouts;
use crate::{
    apps::{self, App},
    canvas::*,
    config::{Settings, MAX_PINS},
    startup,
    taskbar::{self, Taskbar},
    ui::*,
    update::{self, State as UpdateState},
};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
        System::{
            LibraryLoader::GetModuleHandleW,
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{
                GetCurrentProcessId, GetStartupInfoW, GetSystemTimes, STARTF_USESHOWWINDOW,
                STARTUPINFOW,
            },
        },
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            Controls::Dialogs::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

const MAIN_CLASS: *const u16 = w!("IsleDesktop.Control.01");
const LAYER_CLASS: *const u16 = w!("IsleDesktop.Layer.01");
const CLOCK_CLASS: *const u16 = w!("IsleDesktop.Clock.01");
const TRAY: u32 = WM_APP + 6;
const RESTORE: u32 = WM_APP + 7;
const TRAY_HIT: u32 = WM_APP + 8;
const CLOSE: u32 = WM_APP + 9;
const REBUILD: u32 = WM_APP + 10;
const CANCEL_DRAG: u32 = WM_APP + 21;
const EXIT: u32 = WM_APP + 11;
const ADDFILE: u32 = WM_APP + 12;
const REFRESH: u32 = WM_APP + 13;
const DISPLAYS: u32 = WM_APP + 14;
const DOCK_REFRESH_TIMER: usize = 4;
const DOCK_SETTLE_MS: u32 = 120;
const POINTER_EXIT: u32 = 0x02a3;
const DESKTOP_FOCUS: u32 = WM_APP + 33;

unsafe extern "system" fn foreground_changed(
    _: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32,
) {
    // Out-of-context events arrive on our UI thread. Recheck focus on dispatch.
    PostThreadMessageW(
        windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        DESKTOP_FOCUS, 0, 0,
    );
}

// Win+D can raise the desktop over still-visible tool windows. Place a covered
// widget immediately above Explorer, without changing focus or the topmost band.
unsafe fn uncover_widget(widget: HWND, desktop: HWND) -> bool {
    let mut above = GetWindow(widget, GW_HWNDPREV);
    for _ in 0..4096 {
        if above.is_null() {
            break;
        }
        if above == desktop {
            let prev = GetWindow(desktop, GW_HWNDPREV);
            let anchor = if prev.is_null()
                || GetWindowLongW(prev, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
            {
                HWND_TOP
            } else {
                prev
            };
            // Only this desktop-relative move may bypass the clock's bottom guard.
            return SetWindowPos(widget, anchor, 0, 0, 0, 0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER
                    | SWP_NOSENDCHANGING) != 0;
        }
        above = GetWindow(above, GW_HWNDPREV);
    }
    false
}

// Constrain only the clock. In particular, triggering a drag or restoring
// the layered window must not raise it above a normal application.
unsafe extern "system" fn clock_procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_WINDOWPOSCHANGING && lp != 0 {
        let pos = &mut *(lp as *mut WINDOWPOS);
        pos.flags |= SWP_NOACTIVATE;
        if pos.flags & SWP_SHOWWINDOW != 0 {
            pos.flags &= !SWP_NOZORDER;
        }
        if pos.flags & SWP_NOZORDER == 0 {
            pos.hwndInsertAfter = HWND_BOTTOM;
        }
    }
    procedure(hwnd, msg, wp, lp)
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    // Queue actions for the main loop, so synchronous Win32 callbacks never
    // borrow a Rust controller while another render or dialog is in progress.
    let route = match msg {
        WM_CLOSE => CLOSE,
        TRAY => TRAY_HIT,
        WM_DROPFILES => ADDFILE,
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION if wp != 0 => EXIT,
        WM_DISPLAYCHANGE => DISPLAYS,
        WM_SETTINGCHANGE | WM_DPICHANGED => REFRESH,
        WM_CAPTURECHANGED | WM_CANCELMODE => CANCEL_DRAG,
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0 => {
            return MA_NOACTIVATE as isize
        }
        _ if msg >= 0xc000 && msg == RegisterWindowMessageW(w!("TaskbarCreated")) => REBUILD,
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    };
    PostMessageW(hwnd, route, wp, lp);
    0
}
fn workarea() -> RECT {
    unsafe {
        let mut r = RECT::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0) == 0 {
            r.right = GetSystemMetrics(SM_CXSCREEN);
            r.bottom = GetSystemMetrics(SM_CYSCREEN)
        }
        r
    }
}
fn pos(hwnd: HWND) -> RECT {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r);
        r
    }
}
fn cursor() -> POINT {
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        p
    }
}
fn visible(w: HWND) -> bool {
    unsafe { IsWindowVisible(w) != 0 && IsIconic(w) == 0 }
}
fn hide(w: HWND) {
    unsafe {
        if IsWindowVisible(w) != 0 {
            ShowWindow(w, SW_HIDE);
        }
    }
}
fn panel_scale(r: RECT, dpi: f32) -> f32 {
    (dpi * text_scale())
        .min((r.right - r.left - 16) as f32 / W as f32)
        .min((r.bottom - r.top - 16) as f32 / H as f32)
        .clamp(0.4, 4.)
}
fn animations_enabled() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
    }
    enabled != 0
}
fn fullscreen() -> bool {
    unsafe {
        let w = GetForegroundWindow();
        if w.is_null() || w == GetShellWindow() || w == GetDesktopWindow() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        if pid == GetCurrentProcessId() {
            return false;
        }
        let mut class = [0u16; 80];
        let n = GetClassNameW(w, class.as_mut_ptr(), 80);
        if matches!(
            String::from_utf16_lossy(&class[..n.max(0) as usize]).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        let r = pos(w);
        r.left <= 0
            && r.top <= 0
            && r.right >= GetSystemMetrics(SM_CXSCREEN)
            && r.bottom >= GetSystemMetrics(SM_CYSCREEN)
    }
}
fn desktop_view() -> Option<HWND> {
    unsafe {
        let mut explorer = 0;
        if GetWindowThreadProcessId(GetShellWindow(), &mut explorer) == 0 || explorer == 0 {
            return None;
        }
        for class in [w!("Progman"), w!("WorkerW")] {
            let mut parent = null_mut();
            loop {
                parent = FindWindowExW(null_mut(), parent, class, null());
                if parent.is_null() {
                    break;
                }
                let view = FindWindowExW(parent, null_mut(), w!("SHELLDLL_DefView"), null());
                let mut pid = 0;
                if !view.is_null()
                    && GetWindowThreadProcessId(view, &mut pid) != 0
                    && pid == explorer
                {
                    return Some(view);
                }
            }
        }
        None
    }
}
fn desktop_icons() -> bool {
    // Explorer's View > Show desktop icons. No script or simulated input.
    desktop_view().is_some_and(|view| unsafe { PostMessageW(view, WM_COMMAND, 0x7402, 0) != 0 })
}
fn desktop_hint() -> &'static str {
    if let Some(view) = desktop_view() {
        unsafe {
            let list = FindWindowExW(view, null_mut(), w!("SysListView32"), null());
            if !list.is_null() {
                return if IsWindowVisible(list) != 0 {
                    "隐藏桌面图标"
                } else {
                    "显示桌面图标"
                };
            }
        }
    }
    "切换桌面图标"
}
enum Picker {
    App,
    Icon,
    Clock,
}
fn clock_picker_file(root: &std::path::Path, buf: &mut [u16]) -> bool {
    let path = root.join(r"时钟皮肤\精选\潮汐.json");
    let Some(name) = path.to_str().filter(|_| path.is_file()) else {
        return false;
    };
    // A full file path opens the bundled folder even when launched from the tray.
    let file = wide(name);
    let Some(dest) = buf.get_mut(..file.len()) else {
        return false;
    };
    dest.copy_from_slice(&file);
    true
}
fn choose_file(hwnd: HWND, kind: Picker) -> Option<String> {
    unsafe {
        let mut buf = vec![0u16; 32768];
        let featured = matches!(kind, Picker::Clock)
            && std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| clock_picker_file(dir, &mut buf)))
                .unwrap_or(false);
        let (filter, title) = match kind {
            Picker::Clock => (w!("时钟素材\0*.ttf;*.otf;*.png;*.jpg;*.jpeg;*.json\0数字字体\0*.ttf;*.otf\0表盘图片或数字组的 0.png\0*.png;*.jpg;*.jpeg\0时钟设计模板\0*.json\0\0"),w!("导入时钟素材")),
            Picker::Icon => (w!("图片和图标\0*.png;*.jpg;*.jpeg;*.ico\0PNG 图片\0*.png\0JPEG 图片\0*.jpg;*.jpeg\0Windows 图标\0*.ico\0\0"), w!("选择快捷栏图标")),
            Picker::App => (
                w!("应用和快捷方式\0*.exe;*.lnk;*.url\0\0"),
                w!("选择要添加的应用"),
            )
        };
        let mut of = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: hwnd,
            lpstrFilter: filter,
            // The fourth clock filter lists JSON designs only, hiding the helper font.
            nFilterIndex: if featured { 4 } else { 1 },
            lpstrTitle: title,
            lpstrFile: buf.as_mut_ptr(),
            nMaxFile: buf.len() as u32,
            Flags: OFN_EXPLORER
                | OFN_NOCHANGEDIR
                | OFN_NODEREFERENCELINKS
                | OFN_FILEMUSTEXIST
                | OFN_PATHMUSTEXIST
                | OFN_DONTADDTORECENT,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut of) == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(
            &buf[..buf.iter().position(|v| *v == 0)?],
        ))
    }
}
fn fine_speed(dy: i32) -> i32 {
    match dy {
        ..=26 => 100,
        27..=55 => 50,
        56..=85 => 25,
        _ => 10,
    }
}
fn sample() -> (u64, u64, u32) {
    unsafe {
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        GlobalMemoryStatusEx(&mut mem);
        let mut idle = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        GetSystemTimes(&mut idle, &mut k, &mut u);
        let n = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64;
        (n(idle), n(k) + n(u), mem.dwMemoryLoad)
    }
}
fn new_window(class: *const u16, title: *const u16, extra: u32) -> HWND {
    unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | extra,
            class,
            title,
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    }
}
fn register(class: *const u16, icon: HICON, callback: WNDPROC) -> bool {
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: callback,
            hInstance: GetModuleHandleW(null()),
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class,
            ..Default::default()
        }) != 0
    }
}
fn register_windows(icon: HICON) -> bool {
    register(MAIN_CLASS, icon, Some(procedure))
        && register(LAYER_CLASS, icon, Some(procedure))
        && register(CLOCK_CLASS, icon, Some(clock_procedure))
}

// The foreground layer includes transparent space for tooltips and magnified
// icons. Give the compositor a separate, click-through capsule for blur.
struct Backdrop {
    window: HWND,
    size: Option<(i32, i32)>,
    panel: bool,
}

impl Backdrop {
    fn new() -> Self {
        Self {
            window: null_mut(),
            size: None,
            panel: false,
        }
    }
    fn hide(&self) {
        if !self.window.is_null() {
            hide(self.window);
        }
    }
    fn prepare(&mut self, R(x, y, w, h): R) -> bool {
        if (!self.panel && w < h) || w < 2 || h < 2 || w > 8192 || h > 8192 {
            return false;
        }
        if self.window.is_null() {
            self.window = new_window(
                LAYER_CLASS,
                if self.panel { w!("岚屿面板磨砂") } else { w!("岚屿玻璃背景") },
                WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            );
            if self.window.is_null() {
                return false;
            }
        }
        if self.size == Some((w, h)) {
            return true;
        }
        self.size = None;
        let surface = Canvas::new(w, h, 1.);
        let radius = if self.panel {
            if taskbar::modern_windows() { (unsafe { GetDpiForSystem() } / 12) as i32 } else { 1 }
        } else {
            crate::glass::corner(h)
        };
        surface.fill(R(0, 0, w, h), radius, 0x01000000);
        surface.finish();
        if !surface.img.show(self.window, x, y) {
            return false;
        }
        unsafe {
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius * 2, radius * 2);
            if region.is_null() {
                return false;
            }
            if SetWindowRgn(self.window, region, 0) == 0 {
                DeleteObject(region);
                return false;
            }
        }
        if !taskbar::blur_background(self.window, self.panel) {
            return false;
        }
        self.size = Some((w, h));
        true
    }
    fn place(&mut self, dock: HWND, bounds: R, topmost: bool) {
        if !self.prepare(bounds) {
            self.hide();
            return;
        }
        let R(x, y, _, _) = bounds;
        unsafe {
            let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOOWNERZORDER;
            let above = GetWindowLongW(self.window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            if above != topmost {
                self.hide();
                SetWindowPos(
                    self.window,
                    if topmost {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    },
                    0,
                    0,
                    0,
                    0,
                    flags | SWP_NOMOVE,
                );
            }
            let current = pos(self.window);
            if visible(self.window)
                && current.left == x
                && current.top == y
                && GetWindow(self.window, GW_HWNDPREV) == dock
            {
                return;
            }
            if SetWindowPos(self.window, dock, x, y, 0, 0, flags | SWP_SHOWWINDOW) == 0 {
                self.hide();
            }
        }
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        if !self.window.is_null() {
            unsafe {
                DestroyWindow(self.window);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Button(Action, R),
    Slider(Slide, R, i32, f32),
    Clock(i32, i32),
    Panel(i32, i32),
}
// The menu uses the same actions as the panel. Keep new item commands here
// so secondary click and the keyboard always expose the same choices.
fn library_commands(v: &View, target: Action) -> Vec<(&'static str, Action)> {
    if v.page != 4 || v.dialog.is_some() {
        return Vec::new();
    }
    let i = match (v.library_mode, target) {
        (LibraryMode::Browse, Action::Launch(i)) | (LibraryMode::Manage, Action::Forget(i)) => i,
        (LibraryMode::Removed, Action::Recover(i)) if i < v.library.len() => {
            return vec![("恢复到应用库", Action::Recover(i))]
        }
        _ => return Vec::new(),
    };
    let Some(app) = v.library.get(i) else {
        return Vec::new();
    };
    let pinned =
        v.s.pins
            .iter()
            .any(|a| a.path.eq_ignore_ascii_case(&app.path));
    let mut commands = Vec::new();
    if pinned {
        commands.push(("取消固定", Action::Pin(i)));
    } else if v.s.pins.len() < MAX_PINS {
        commands.push(("固定到快捷栏", Action::Pin(i)));
    }
    commands.push(("删除应用", Action::Forget(i)));
    commands
}

struct LibraryPopup(HMENU);
impl LibraryPopup {
    fn new(items: &[(&str, Action)]) -> Option<Self> {
        unsafe {
            let handle = CreatePopupMenu();
            if handle.is_null() {
                return None;
            }
            let menu = Self(handle);
            for (index, &(label, action)) in items.iter().enumerate() {
                if index > 0
                    && matches!(action, Action::Forget(_))
                    && AppendMenuW(handle, MF_SEPARATOR, 0, null()) == 0
                {
                    return None;
                }
                if AppendMenuW(handle, MF_STRING, index + 1, wide(label).as_ptr()) == 0 {
                    return None;
                }
            }
            Some(menu)
        }
    }
}
impl Drop for LibraryPopup {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.0);
        }
    }
}

struct Shell {
    v: View,
    main: HWND,
    dock: HWND,
    backdrop: Backdrop,
    clock: HWND,
    area: RECT,
    dpi: f32,
    zoom: f32,
    origin: (i32, i32),
    bar: Taskbar,
    panels: crate::panels::Panels,
    flyouts: flyouts::Flyouts,
    notify: NOTIFYICONDATAW,
    tray_ok: bool,
    write_ok: bool,
    drag: Option<Drag>,
    dock_items: Vec<App>,
    dock_shell_msg: u32,
    dock_refresh_pending: bool,
    desktop_raised: bool,
    preview: Option<(Canvas, DockPreview)>,
    hot: Option<usize>,
    glint_target: Option<f32>,
    revealed: bool,
    last_hover: Instant,
    escape_hint: Option<Instant>,
    scan: Option<std::thread::JoinHandle<(apps::scan::Scan, Vec<App>)>>,
    stop: bool,
    metric: (u64, u64, u32),
    last_slow: Instant,
    stamp: (u16, u16, u16),
    last_clock: Instant,
}
impl Shell {
    fn new(v: View, icon: HICON, write_ok: bool) -> Option<Self> {
        let main = new_window(
            MAIN_CLASS,
            w!("岚屿  ·  Isle"),
            WS_EX_APPWINDOW | WS_EX_ACCEPTFILES,
        );
        let dock = new_window(
            LAYER_CLASS,
            w!("岚屿快捷栏"),
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        );
        let clock = new_window(
            CLOCK_CLASS,
            w!("岚屿时钟"),
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        );
        if main.is_null() || clock.is_null() || dock.is_null() {
            return None;
        }
        let mut notify = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: main,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: TRAY,
            hIcon: icon,
            ..Default::default()
        };
        let tip = wide("岚屿  ·  桌面控制中心");
        notify.szTip[..tip.len()].copy_from_slice(&tip);
        let dpi = unsafe { GetDpiForSystem() as f32 / 96. }.clamp(0.75, 4.0);
        let area = workarea();
        let zoom = panel_scale(area, dpi);
        let origin = (
            area.left + (area.right - area.left - (W as f32 * zoom) as i32) / 2,
            area.top + (area.bottom - area.top - (H as f32 * zoom) as i32) / 2,
        );
        let now = Instant::now();
        Some(Self {
            v,
            main,
            dock,
            backdrop: Backdrop::new(),
            clock,
            area,
            dpi,
            zoom,
            origin,
            bar: Taskbar::new(),
            panels: Default::default(),
            flyouts: flyouts::Flyouts::new(main),
            notify,
            tray_ok: false,
            write_ok,
            drag: None,
            dock_items: vec![],
            dock_shell_msg: unsafe {
                let message = RegisterWindowMessageW(w!("SHELLHOOK"));
                if message != 0 && RegisterShellHookWindow(main) != 0 {
                    message
                } else {
                    0 // The slow refresh remains available if registration fails.
                }
            },
            dock_refresh_pending: false,
            desktop_raised: false,
            preview: None,
            hot: None,
            glint_target: None,
            revealed: false,
            last_hover: now,
            escape_hint: None,
            scan: None,
            stop: false,
            metric: sample(),
            last_slow: now,
            stamp: (25, 0, 0),
            last_clock: now,
        })
    }
    fn tray(&mut self) {
        unsafe {
            self.tray_ok = Shell_NotifyIconW(NIM_ADD, &self.notify) != 0
                || Shell_NotifyIconW(NIM_MODIFY, &self.notify) != 0
        }
    }
    fn flash(&mut self, msg: &str) {
        self.v.hint = msg.to_string();
        self.escape_hint = Some(Instant::now())
    }
    fn save(&mut self) {
        if !self.write_ok {
            self.flash("无法读取旧配置，已保留原文件。本次调整仅在当前会话生效。")
        } else if self.v.s.save().is_err() {
            self.flash("本次调整已生效，但未能保存到本地。")
        }
    }
    fn draw(&mut self) {
        let (c, preview) = self.v.render_panel(self.zoom);
        if !c.img.show(self.main, self.origin.0, self.origin.1) {
            self.stop = true
        }
        self.preview = preview.map(|p| (c, p));
    }
    fn preview_frame(&mut self, now: Instant) {
        self.v.preview_motion.advance(now);
        if let Some((c, preview)) = &mut self.preview {
            preview.draw(c, &self.v.preview_motion);
            if !c.img.show(self.main, self.origin.0, self.origin.1) {
                self.stop = true
            }
            if !self.v.preview_motion.active() {
                self.preview = None;
            }
        } else {
            self.draw();
        }
    }
    fn redraw(&mut self) {
        if visible(self.main) {
            self.draw()
        }
    }
    fn open(&mut self) {
        self.v.pointer_input();
        self.v.focus = None;
        self.v.refresh_startup();
        self.draw();
        unsafe {
            ShowWindow(
                self.main,
                if IsIconic(self.main) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(self.main);
        }
    }
    fn remember_app(&mut self, path: &str) {
        self.v
            .s
            .removed
            .retain(|key, _| !key.eq_ignore_ascii_case(path));
        if path != apps::DESKTOP_ICONS
            && !self
                .v
                .s
                .library_added
                .iter()
                .any(|p| p.eq_ignore_ascii_case(path))
        {
            self.v.s.library_added.push(path.into());
        }
    }
    fn unpin(&mut self, index: usize) {
        let app = self.v.s.pins.remove(index);
        // Keep a dock-only shortcut available without restoring a hidden entry.
        if !self
            .v
            .s
            .removed
            .keys()
            .any(|p| p.eq_ignore_ascii_case(&app.path))
        {
            self.remember_app(&app.path);
        }
        self.v.pins_changed();
    }
    fn active(&self) -> bool {
        self.v.s.enabled && !self.v.paused
    }
    fn dock_layout(&self) -> DockLayout {
        DockLayout::fit(
            self.v.s.size,
            self.v.s.spacing,
            self.dock_items.len() + 1,
            ((self.area.right - self.area.left - 12) as f32 / self.dpi) as i32,
        )
    }
    fn clock_geom(&self) -> (i32, i32, i32, i32, f32) {
        let s = &self.v.s;
        let z = (s.scale as f32 / 100. * self.dpi)
            .min((self.area.right - self.area.left) as f32 / CLOCK_W as f32)
            .min((self.area.bottom - self.area.top) as f32 / CLOCK_H as f32);
        let w = (CLOCK_W as f32 * z).round() as i32;
        let h = (CLOCK_H as f32 * z).round() as i32;
        let x = self.area.left + (self.area.right - self.area.left - w) * s.cx / 1000;
        let y = self.area.top + (self.area.bottom - self.area.top - h) * s.cy / 1000;
        (x, y, w, h, z)
    }
    fn show_clock(&self) {
        let opacity = self.v.s.clock_alpha();
        if !self.active() || !self.v.s.clock || opacity == 0 {
            hide(self.clock);
            return;
        }
        let (x, y, _, _, z) = self.clock_geom();
        let c = Canvas::new(CLOCK_W, CLOCK_H, z);
        self.v.draw_clock(&c, (0, 0), 1.);
        c.finish();
        unsafe {
            let ex = GetWindowLongW(self.clock, GWL_EXSTYLE) as u32;
            let target = if self.v.s.lock {
                ex | WS_EX_TRANSPARENT
            } else {
                ex & !WS_EX_TRANSPARENT
            };
            if target != ex {
                SetWindowLongW(self.clock, GWL_EXSTYLE, target as i32);
            }
            if c.img.show_with_alpha(self.clock, x, y, opacity) && !visible(self.clock) {
                SetWindowPos(
                    self.clock,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }
    fn hover_dock(&mut self, over: Option<usize>, x: i32) {
        if self.hot == over {
            if over.is_some()
                && self
                    .v
                    .glint
                    .is_some_and(|at| at != x as f32 || self.glint_target.is_some())
            {
                self.glint_target = Some(x as f32);
            }
            return;
        }
        self.glint_target = None;
        if animations_enabled() {
            let now = Instant::now();
            if over.is_some() && self.v.s.liquid {
                self.v.glint.get_or_insert(x as f32);
                self.glint_target = Some(x as f32);
            }
            if self.v.s.liquid {
                self.v.dock_motion.retarget(self.hot, now);
            }
            if let Some(i) = over.filter(|_| self.v.s.hover_bounce) {
                self.v.dock_motion.jump(i, false, &self.v.s, now);
            }
        } else {
            self.v.glint = None;
            self.v.dock_motion = Default::default();
        }
        self.hot = over;
        self.update_desktop_hint();
        if !self.v.dock_motion.active() {
            self.show_dock()
        }
    }
    fn moving(&self) -> bool {
        self.flyouts.moving() || self.v.dock_motion.active()
            || self.glint_target.is_some() || self.v.preview_motion.active()
    }
    fn frame(&mut self, now: Instant) {
        if let Err(message) = self.flyouts.frame(now) {
            self.v.material_warning = Some(message);
            self.redraw();
        }
        if self.v.dock_motion.active() || self.glint_target.is_some() {
            if visible(self.dock) {
                self.advance_glint();
                self.v.dock_motion.advance(now);
                if self.hot.is_none() && self.v.dock_motion.light(self.hot, now) == 0. {
                    self.v.glint = None;
                }
                self.show_dock();
            } else {
                self.reset_hover();
            }
        }
        if self.v.preview_motion.active() {
            if self.v.page == 1 && visible(self.main) {
                self.preview_frame(now);
            } else {
                self.v.preview_motion = Default::default();
                self.preview = None;
            }
        }
    }
    fn advance_glint(&mut self) {
        if let (Some(at), Some(target)) = (&mut self.v.glint, self.glint_target) {
            *at += (target - *at) * 0.48;
            if (*at - target).abs() < 0.5 {
                *at = target;
                self.glint_target = None;
            }
        }
    }
    fn update_desktop_hint(&mut self) -> bool {
        let Some(item) = self
            .hot
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| self.dock_items.get_mut(i))
            .filter(|item| apps::is_desktop_toggle(item))
        else {
            return false;
        };
        let hint = desktop_hint();
        if item.name == hint {
            return false;
        }
        item.name = hint.into();
        true
    }
    fn show_dock(&mut self) {
        if !self.active() || !self.v.s.dock || (self.v.s.hide && !self.revealed) {
            self.backdrop.hide();
            hide(self.dock);
            return;
        }
        let d = self.dock_layout();
        let top = 51 + d.clearance(&self.v.s);
        let extra = d.reflection_extra(&self.v.s);
        let c = Canvas::new(d.width + 8, d.height + top + 4 + extra, self.dpi);
        c.fill(R(4, top, d.width, d.height), d.height / 2, 0x01000000);
        self.v
            .strip(&c, &d, (4, top), &self.dock_items, self.hot, false);
        c.finish();
        let x = self.area.left + (self.area.right - self.area.left - c.img.w) / 2;
        let gap = (self.v.s.gap - extra).max(0);
        let y = self.area.bottom - c.img.h - (gap as f32 * self.dpi) as i32;
        if !self.v.s.liquid {
            self.backdrop.hide();
        }
        if c.img.show(self.dock, x, y) {
            unsafe {
                let target = if self.v.s.hide {
                    HWND_TOPMOST
                } else {
                    if visible(self.main) {
                        self.main
                    } else {
                        HWND_NOTOPMOST
                    }
                };
                if !visible(self.dock)
                    || ((GetWindowLongW(self.dock, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0)
                        != self.v.s.hide)
                {
                    SetWindowPos(
                        self.dock,
                        target,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            }
            if self.v.s.liquid && visible(self.dock) {
                let R(left, top, w, h) = R(5, top + 1, d.width - 2, d.height - 2).scaled(self.dpi);
                self.backdrop
                    .place(self.dock, R(x + left, y + top, w, h), self.v.s.hide);
            } else {
                self.backdrop.hide();
            }
        } else {
            self.backdrop.hide();
        }
    }
    fn reset_hover(&mut self) {
        self.hot = None;
        self.glint_target = None;
        self.v.glint = None;
        self.v.dock_motion = Default::default();
    }
    fn sync_layers(&mut self) {
        self.reset_hover();
        self.v.dock_tiles.get_mut().clear();
        self.v.dock_glass.get_mut().take();
        self.dock_items = self.v.dock_list();
        self.show_clock();
        self.show_dock();
    }
    fn sync_panels(&mut self) {
        self.v.panel_warning = self.panels
            .set(self.v.s.enabled && self.v.s.panels, self.v.s.keep_neutral)
            .err();
        self.v.material_warning = self.flyouts
            .configure(&self.v.s, self.panels.active() && self.v.panel_warning.is_none()).err();
    }
    fn sync_bar(&mut self) {
        let s = &self.v.s;
        if s.enabled && s.bar {
            self.v.warning = self
                .bar
                .set(s.mode as u8, s.tint as u8)
                .err()
                .unwrap_or_default();
        } else {
            self.v.warning = self
                .bar
                .set(0, 0)
                .err()
                .unwrap_or_else(taskbar::conflict_warning);
        }
        self.v.bar_pending = self.bar.pending();
    }
    fn set_timer(&self) {
        unsafe {
            SetTimer(
                self.main,
                1,
                if matches!(self.v.updates.transfer.phase, update::Phase::Downloading(..) | update::Phase::Cancelling) {
                    120
                } else if self.active() && self.v.s.dock && self.v.s.hide {
                    170
                } else {
                    1000
                },
                None,
            );
        }
    }
    fn refresh_package_pins(&mut self) {
        for pin in &mut self.v.s.pins {
            if apps::refresh_package_pin(pin) {
                self.v.cache.get_mut().remove(&pin.path);
                self.v.dock_tiles.get_mut().clear();
                self.v.dock_glass.get_mut().take();
                for item in &mut self.v.library {
                    if item.path.eq_ignore_ascii_case(&pin.path) {
                        item.target.clone_from(&pin.target);
                    }
                }
            }
        }
    }
    fn refresh_dock_apps(&mut self) -> bool {
        if !(self.active() && self.v.s.dock && self.v.s.running) {
            return false;
        }
        let live = apps::running();
        if live == self.v.live {
            return false;
        }
        self.v.live = live;
        self.refresh_package_pins();
        let items = self.v.dock_list();
        if !self
            .dock_items
            .iter()
            .map(|a| &a.path)
            .eq(items.iter().map(|a| &a.path))
        {
            self.v.dock_tiles.get_mut().clear();
            self.v.dock_glass.get_mut().take();
            self.reset_hover();
        }
        self.dock_items = items;
        self.show_dock();
        self.v.page <= 1
    }
    fn queue_dock_refresh(&mut self) {
        if self.dock_refresh_pending || !(self.active() && self.v.s.dock && self.v.s.running) {
            return;
        }
        // The shell can signal before destruction is complete. Coalesce bursts
        // without pushing the deadline back on every message.
        self.dock_refresh_pending =
            unsafe { SetTimer(self.main, DOCK_REFRESH_TIMER, DOCK_SETTLE_MS, None) != 0 };
    }
    fn sync_all(&mut self) {
        self.refresh_package_pins();
        self.v.paused = self.v.s.enabled && self.v.s.pause && fullscreen();
        self.v.live = if self.active() && self.v.s.running && self.v.s.dock {
            apps::running()
        } else {
            vec![]
        };
        self.revealed = false;
        self.sync_layers();
        self.sync_panels();
        self.sync_bar();
        self.set_timer();
    }
    fn begin_scan(&mut self) {
        if self.scan.is_some() || self.v.page != 4 || self.v.library_mode != LibraryMode::Browse {
            return;
        }
        let known = self.v.library.clone();
        match std::thread::Builder::new()
            .name("isle-discovery".into())
            .spawn(move || (apps::scan::discover(), known))
        {
            Ok(worker) => {
                self.scan = Some(worker);
                self.v.scanning = true;
                self.v.hint.clear();
                self.escape_hint = None;
            }
            Err(_) => self.flash("无法开始扫描，请稍后重试。"),
        }
    }

    fn finish_scan(&mut self) -> bool {
        // Keep the grid stable during a click, drag or confirmation.
        if self.drag.is_some()
            || self.v.dialog.is_some()
            || !self.scan.as_ref().is_some_and(|job| job.is_finished())
        {
            return false;
        }
        let Some(worker) = self.scan.take() else {
            return false;
        };
        self.v.scanning = false;
        let Ok((result, mut known)) = worker.join() else {
            self.flash("扫描中断，请重试。");
            return true;
        };
        // Include items added during discovery, even if the user has left this page.
        known.extend(self.v.s.pins.iter().cloned());
        if self.v.library_mode != LibraryMode::Removed {
            known.extend(self.v.library.iter().cloned());
        }
        let new = result.additions(&known, &self.v.s.library_added, self.v.s.removed.keys());
        let count = new.len();
        let status = if result.incomplete {
            "部分位置未能扫描"
        } else {
            "扫描完成"
        };
        if count == 0 {
            self.flash(&format!("{status}，没有发现新应用。"));
            return true;
        }
        let previous_len = self.v.s.library_added.len();
        self.v
            .s
            .library_added
            .extend(new.iter().map(|app| app.path.clone()));
        // Avoid leaving a large, unsavable batch in settings for subsequent edits.
        if self.write_ok && self.v.s.save().is_err() {
            self.v.s.library_added.truncate(previous_len);
            self.flash("无法保存扫描结果，已保留原应用库。");
            return true;
        }
        let mut message = format!("{status}，已添加 {count} 个应用。");
        if self.v.library_mode != LibraryMode::Removed {
            let start = self.v.library.len();
            self.v.library.extend(new);
            if self.v.page == 4 && self.v.library_mode == LibraryMode::Browse {
                self.v.batch = start / PER_PAGE;
                self.v.hover = None;
                self.v.focus = None;
                message.push_str(&format!("新应用从第 {} 页开始。", self.v.batch + 1));
            }
        }
        if !self.write_ok {
            message.push_str("配置只读，本次添加仅在当前会话生效。");
        }
        self.flash(&message);
        true
    }

    fn poll_updates(&mut self) -> bool {
        if self.v.updates.transfer.poll() {
            self.set_timer();
            self.v.update_message = None;
            return true;
        }
        if self.write_ok && self.v.s.auto_updates && self.v.updates.due() {
            self.v.updates.check(false);
            return true;
        }
        let Some(manual) = self.v.updates.finish() else {
            return false;
        };
        self.v.update_message = None;
        if let UpdateState::Available(tag) = &self.v.updates.state {
            if self.write_ok && self.v.s.auto_updates {
                let viewed = self.v.dialog == Some(Confirm::Updates) && visible(self.main);
                let last = update::last_notice();
                let notify = update::should_notify(manual, viewed, tag, last.as_deref());
                if (viewed && last.as_ref() != Some(tag))
                    || (notify && self.tray_ok && self.notify_update(tag))
                {
                    update::remember(tag);
                }
            }
        }
        true
    }

    fn notify_update(&self, tag: &str) -> bool {
        let mut notice = self.notify;
        notice.uFlags = NIF_INFO;
        notice.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        let title = wide(&format!("岚屿 {tag} 已发布"));
        let message = wide("点击查看新版信息，当前版本可继续使用。");
        notice.szInfoTitle[..title.len()].copy_from_slice(&title);
        notice.szInfo[..message.len()].copy_from_slice(&message);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &notice) != 0 }
    }

    fn sync_desktop_order(&mut self) {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return;
            }
            let mut class = [0u16; 16];
            let len = GetClassNameW(fg, class.as_mut_ptr(), class.len() as i32);
            let desktop = self.active() && len == 7
                && (class[..7].iter().copied().eq("WorkerW".encode_utf16())
                    || class[..7].iter().copied().eq("Progman".encode_utf16()))
                && desktop_view().is_some_and(|view| GetAncestor(view, GA_ROOT) == fg);
            if desktop {
                if visible(self.dock) && !self.v.s.hide && uncover_widget(self.dock, fg) {
                    self.desktop_raised = true;
                    self.show_dock(); // Reattach the glass backdrop below the dock.
                }
                if visible(self.clock) && uncover_widget(self.clock, fg) {
                    self.desktop_raised = true;
                }
            } else if self.desktop_raised {
                self.desktop_raised = false;
                for hwnd in [self.dock, self.backdrop.window, self.clock] {
                    if !hwnd.is_null() && visible(hwnd)
                        && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
                    {
                        SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                    }
                }
            }
        }
    }
    fn tick(&mut self) {
        let mut update = self.finish_scan();
        update |= self.poll_updates();
        if self.panels.changed() {
            let prior = self.v.panel_warning;
            self.sync_panels();
            update |= prior != self.v.panel_warning;
        }
        if let Some(result) = self.bar.poll() {
            if !self.v.s.enabled || !self.v.s.bar {
                if let Err(message) = result {
                    self.flash(&message);
                }
            } else {
                self.v.warning = result.err().unwrap_or_default();
            }
            self.v.bar_pending = self.bar.pending();
            update = true;
        }
        if self.escape_hint.is_some_and(|x| x.elapsed().as_secs() >= 4) {
            self.escape_hint = None;
            self.v.hint.clear();
            update = true;
        }
        let s = &self.v.s;
        let pause = s.enabled && s.pause && fullscreen();
        if self.v.paused != pause {
            self.v.paused = pause;
            self.sync_layers();
            self.set_timer();
            update = true;
        }
        // Explorer can reorder WorkerW just after the foreground event.
        self.sync_desktop_order();
        let t = local();
        let stamp = (
            t.wHour,
            t.wMinute,
            if self.v.s.seconds { t.wSecond } else { 0 },
        );
        if self.stamp != stamp
            || (self.v.s.stats && self.last_clock.elapsed() >= Duration::from_secs(1))
        {
            self.stamp = stamp;
            self.last_clock = Instant::now();
            if self.v.s.stats {
                let n = sample();
                let d = n.1.saturating_sub(self.metric.1);
                let idle = d.min(n.0.saturating_sub(self.metric.0)).saturating_mul(100);
                if let Some(percent) = idle.checked_div(d) {
                    self.v.cpu = (100 - percent) as u32;
                }
                self.v.mem = n.2;
                self.metric = n;
            }
            if self.active() && self.v.s.clock {
                self.show_clock()
            }
            update |= matches!(self.v.page, 0 | 2 | 3);
        }
        if self.last_slow.elapsed() >= Duration::from_secs(5) {
            self.last_slow = Instant::now();
            if !self.tray_ok {
                self.tray()
            }
            if visible(self.main) && (self.v.page == 0
                || self.v.hover == Some(Action::Toggle(Key::Autostart))) {
                update |= self.v.refresh_startup();
            }
            // Only check coexistence with other tools. No polling of Explorer's
            // material, and no refresh of an active taskbar on this timer.
            if self.v.s.enabled && self.v.s.bar {
                if let Some(result) = self.bar.conflict_change() {
                    self.v.warning = result.err().unwrap_or_default();
                    self.v.bar_pending = self.bar.pending();
                    update = true;
                }
            } else if visible(self.main) {
                let warn = taskbar::conflict_warning();
                update |= self.v.warning != warn;
                self.v.warning = warn;
            }
            update |= self.refresh_dock_apps();
        }
        if self.active() && self.v.s.dock {
            let p = cursor();
            let r = pos(self.dock);
            let above = visible(self.dock)
                && p.x >= r.left
                && p.x < r.right
                && p.y >= r.top
                && p.y <= r.bottom;
            if !above && self.hot.is_some() {
                self.hover_dock(None, 0)
            } else if above && self.update_desktop_hint() {
                self.show_dock()
            }
            if self.v.s.hide {
                let x = (self.area.right + self.area.left) / 2;
                let near = (p.x - x).abs()
                    < (self.dock_layout().width as f32 * self.dpi / 2.) as i32
                    && p.y >= self.area.bottom - 7
                    && p.y <= self.area.bottom + 2;
                if near || above {
                    self.last_hover = Instant::now()
                }
                let reveal = near
                    || above
                    || (self.revealed && self.last_hover.elapsed() < Duration::from_millis(800));
                if reveal != self.revealed {
                    self.revealed = reveal;
                    self.show_dock()
                }
            }
        }
        if update {
            self.redraw()
        }
    }

    fn launch(&mut self, app: &App, from_dock: bool) {
        let (ok, error) = if apps::is_desktop_toggle(app) {
            (desktop_icons(), "无法切换桌面图标。")
        } else if let Some(ok) = apps::activate(app, from_dock) {
            (ok, "该应用已打开，但 Windows 未能切换它的窗口。")
        } else {
            (
                apps::launch(app),
                "无法打开此项目，请检查快捷方式或重新添加程序。",
            )
        };
        if !ok {
            self.flash(error);
            self.open()
        }
    }
    fn change_icon(&mut self, path: Option<&str>) -> bool {
        if !self.v.set_icon(path) {
            self.flash(
                "无法读取图标。请选择 16 MB 以内的本地 PNG、JPG 或 ICO，图片边长不超过 4096 像素。",
            );
            return false;
        }
        self.flash(if path.is_some() {
            "已更换图标。请保留原图，移动或删除后将显示默认图标。"
        } else {
            "已恢复默认图标。"
        });
        true
    }
    fn import_clock(&mut self, path: &str) -> bool {
        match crate::clock_art::Skin::load(path) {
            Ok(skin) => {
                self.v.clock_skin = Some(skin);
                self.v.s.clock_source = path.into();
                self.v.s.style = 4;
                self.flash("已应用时钟素材。请保留原文件，改好后点「DIY」可重新载入。");
                true
            }
            Err(message) => {
                self.flash(message);
                false
            }
        }
    }
    fn drop_file(&mut self, path: &str, x: i32, y: i32) {
        if self.v.page == 2 {
            if !self.import_clock(path) {
                return;
            }
        } else if apps::picture_path(path) {
            let hit = self.v.hit(x, y).map(|(_, action)| action);
            match hit {
                Some(Action::Pick(slot)) => self.v.selected = slot,
                Some(Action::ChangeIcon) => {}
                _ => {
                    self.flash("请将图片拖到「快捷栏」预览中要更换的图标上。");
                    return;
                }
            }
            if !self.change_icon(Some(path)) {
                return;
            }
        } else {
            self.add_path(path);
        }
        self.save();
        self.sync_layers();
    }
    fn add(&mut self, app: App) {
        if let Some(i) = self
            .v
            .s
            .pins
            .iter()
            .position(|a| a.path.eq_ignore_ascii_case(&app.path))
        {
            self.v.selected = i + 1;
            self.flash("该应用已固定。");
            return;
        }
        if self.v.s.pins.len() >= MAX_PINS {
            self.flash("快捷栏可固定 16 个应用，请先移除一项。");
            return;
        }
        self.v.s.pins.push(app);
        self.v.selected = self.v.s.pins.len();
        self.flash("已固定到快捷栏。");
    }
    fn add_path(&mut self, path: &str) {
        if let Some(app) = apps::from_path(path) {
            if self.v.page == 4 {
                self.remember_app(&app.path);
                self.add(app.clone());
                self.v.library_mode = LibraryMode::Browse;
                self.v.catalog();
                if let Some(i) = self
                    .v
                    .library
                    .iter()
                    .position(|a| a.path.eq_ignore_ascii_case(&app.path))
                {
                    self.v.batch = i / PER_PAGE;
                }
                if !self
                    .v
                    .s
                    .pins
                    .iter()
                    .any(|a| a.path.eq_ignore_ascii_case(&app.path))
                {
                    self.flash("已加入应用库。快捷栏已满，未自动固定。");
                }
            } else {
                self.add(app);
            }
        } else {
            self.flash("请选择可用的本地 EXE、程序快捷方式或支持的游戏链接。")
        }
    }
    fn animate(&mut self, a: Action) {
        if visible(self.main)
            && matches!(
                a,
                Action::Page(_) | Action::Mode(_) | Action::PanelMode(..) | Action::Style(_) | Action::Toggle(_)
            )
        {
            if animations_enabled() {
                self.v.begin_motion(a);
                unsafe {
                    SetTimer(self.main, 2, 16, None);
                }
            }
        }
    }
    fn request_removal(&mut self, apps: Vec<App>) {
        if apps.is_empty() || self.v.page != 4 || self.v.library_mode == LibraryMode::Removed {
            return;
        }
        if self.v.s.confirm_removal {
            self.v.dialog = Some(Confirm::Forget { apps, skip: false });
        } else {
            self.remove_apps(apps, false);
        }
    }

    fn remove_apps(&mut self, apps: Vec<App>, skip: bool) {
        // Only commit the exact shortcuts presented for confirmation, in one save.
        let paths: std::collections::HashSet<_> =
            apps.iter().map(|app| app.path.as_str()).collect();
        if paths.is_empty()
            || self
                .v
                .library
                .iter()
                .filter(|app| paths.contains(app.path.as_str()))
                .count()
                != paths.len()
        {
            self.flash("应用列表已变化，请重新选择。");
            return;
        }
        let mut next = self.v.s.clone();
        if skip {
            next.confirm_removal = false;
        }
        for app in &apps {
            next.removed.insert(app.path.clone(), app.name.clone());
        }
        if self.write_ok && next.save().is_err() {
            self.flash("无法保存，应用库和提醒设置均未更改。");
            return;
        }
        self.v.s = next;
        self.v
            .library
            .retain(|app| !paths.contains(app.path.as_str()));
        self.v.batch = self
            .v
            .batch
            .min(self.v.library.len().saturating_sub(1) / PER_PAGE);
        self.v.marked.clear();
        self.v.hover = None;
        self.v.focus = None;
        if self.v.library_mode == LibraryMode::Multi {
            self.v.library_mode = LibraryMode::Browse;
        }
        let note = if self.write_ok {
            "可在「已移除」中恢复。"
        } else {
            "本次更改仅在当前会话生效。"
        };
        self.flash(&format!("已移除 {} 个应用。{note}", paths.len()));
    }

    fn finish_startup(&mut self, result: Result<startup::Mode, startup::ChangeError>) {
        match result {
            Ok(mode) => {
                self.v.autostart = Ok(mode);
                self.flash(match mode {
                    startup::Mode::Regular => "已开启普通自启。可在任务管理器的「启动应用」中查看岚屿。",
                    startup::Mode::Quick => "已开启快速自启。登录后会自动显示所选组件。",
                    startup::Mode::Off => "已关闭开机自启，当前桌面状态保持不变。",
                });
                if mode.enabled() && !self.v.s.enabled && self.write_ok {
                    self.v.s.enabled = true;
                    self.save();
                    self.sync_all();
                }
            }
            Err(error) => {
                self.v.motion = None;
                self.v.autostart = startup::status();
                match error {
                    startup::ChangeError::OfferRegular(reason) => {
                        self.v.dialog = Some(Confirm::RegularStartup(reason));
                        self.v.focus = Some(Action::Cancel);
                        self.v.hover = None;
                    }
                    startup::ChangeError::Failed(msg) => self.flash(msg),
                }
            }
        }
    }
    fn apply(&mut self, a: Action) {
        let mut persist = false;
        let update_dialog = self.v.dialog == Some(Confirm::Updates);
        match a {
            Action::Cancel => {}
            Action::DownloadUpdate | Action::CancelDownload | Action::InstallUpdate |
            Action::CheckUpdate | Action::ReleasePage | Action::Toggle(Key::AutoUpdates)
                if update_dialog => {}
            Action::Confirm | Action::SkipPrompt if self.v.dialog.is_some() && !update_dialog => {}
            Action::DownloadUpdate | Action::CancelDownload | Action::InstallUpdate |
            Action::CheckUpdate | Action::ReleasePage | Action::Toggle(Key::AutoUpdates) => return,
            _ if self.v.dialog.is_some() => return,
            _ => {}
        }
        self.animate(a);
        match a {
            Action::Updates => {
                self.v.dialog = Some(Confirm::Updates);
                self.v.update_message = None;
                if !matches!(self.v.updates.state, UpdateState::Available(_)) {
                    self.v.updates.check(true);
                }
            }
            Action::CheckUpdate => {
                self.v.update_message = None;
                self.v.updates.check(true);
                self.v.focus = Some(Action::Cancel);
            }
            Action::DownloadUpdate => {
                self.v.update_message = None;
                self.v.updates.download();
                self.set_timer();
                self.v.focus = Some(Action::Cancel);
            }
            Action::CancelDownload => {
                self.v.update_message = None;
                self.v.updates.transfer.cancel();
                self.v.focus = Some(Action::Cancel);
            }
            Action::InstallUpdate => {
                if let UpdateState::Available(tag) = &self.v.updates.state {
                    match self.v.updates.transfer.install(tag) {
                        Ok(()) => { self.stop = true; return; }
                        Err(msg) => self.v.update_message = Some(msg),
                    }
                }
            }
            Action::ReleasePage => {
                if let UpdateState::Available(tag) = &self.v.updates.state {
                    if !update::open_page(tag) {
                        self.v.update_message = Some("无法打开发布页，请检查默认浏览器设置。");
                    }
                }
            }
            Action::Toggle(Key::AutoUpdates) => {
                self.v.s.auto_updates = !self.v.s.auto_updates;
                self.v.update_message = None;
                if !self.write_ok || self.v.s.save().is_err() {
                    self.v.s.auto_updates = !self.v.s.auto_updates;
                    self.v.update_message = Some("无法保存偏好，已保留原设置。");
                }
            }
            Action::Page(i) => {
                self.v.page = i.min(4);
                self.v.marked.clear();
                self.v.hover = None;
                self.v.hint.clear();
                if self.v.page == 4 {
                    self.v.library_mode = LibraryMode::Browse;
                    self.v.batch = 0;
                    self.v.catalog()
                } else if self.v.page == 0 {
                    self.v.refresh_startup();
                }
            }
            Action::Enable => {
                self.v.s.enabled = !self.v.s.enabled;
                persist = true;
                if self.v.s.enabled {
                    self.flash("桌面组件已启用。")
                } else {
                    self.flash(if self.v.autostart.is_ok_and(startup::Mode::enabled) {
                        "桌面组件已暂停。下次登录 Windows 时会自动启用。"
                    } else {
                        "桌面组件已暂停。"
                    })
                }
            }
            Action::Toggle(Key::Autostart) => {
                let requested = !self.v.autostart.is_ok_and(startup::Mode::enabled);
                self.finish_startup(startup::set(requested));
            }
            Action::Toggle(key @ (Key::Panels | Key::KeepNeutral | Key::ClearIcons)) => {
                let toggle = |s: &mut Settings| {
                    if key == Key::Panels {
                        s.panels = !s.panels;
                    } else if key == Key::ClearIcons {
                        s.clear_icons = !s.clear_icons;
                    } else {
                        s.keep_neutral = !s.keep_neutral;
                    }
                };
                toggle(&mut self.v.s);
                if self.write_ok && self.v.s.save().is_err() {
                    toggle(&mut self.v.s);
                    self.flash("无法保存，面板效果未更改。");
                } else {
                    self.sync_panels();
                }
            }
            Action::Toggle(Key::ConfirmRemoval) => {
                self.v.s.confirm_removal = !self.v.s.confirm_removal;
                if self.write_ok && self.v.s.save().is_err() {
                    self.v.s.confirm_removal = !self.v.s.confirm_removal;
                    self.flash("无法保存，提醒设置未更改。");
                } else if !self.write_ok {
                    self.flash("提醒设置仅在当前会话生效。");
                }
            }
            Action::Toggle(k) => {
                let s = &mut self.v.s;
                let b = match k {
                    Key::AutoUpdates
                    | Key::Autostart
                    | Key::ConfirmRemoval
                    | Key::Panels
                    | Key::ClearIcons
                    | Key::KeepNeutral => unreachable!(),
                    Key::Dock => &mut s.dock,
                    Key::Bar => &mut s.bar,
                    Key::Clock => &mut s.clock,
                    Key::Liquid => &mut s.liquid,
                    Key::Reflection => &mut s.reflection,
                    Key::Zoom => &mut s.zoom,
                    Key::HoverBounce => &mut s.hover_bounce,
                    Key::ClickBounce => &mut s.click_bounce,
                    Key::Hide => &mut s.hide,
                    Key::Running => &mut s.running,
                    Key::Seconds => &mut s.seconds,
                    Key::Date => &mut s.date,
                    Key::Twelve => &mut s.twelve,
                    Key::Lock => &mut s.lock,
                    Key::Stats => &mut s.stats,
                    Key::Dark => &mut s.dark,
                    Key::Pause => &mut s.pause,
                };
                *b = !*b;
                if k == Key::Reflection && s.reflection {
                    s.liquid = false;
                    s.glass = 0;
                } else if k == Key::Liquid && s.liquid {
                    s.reflection = false;
                }
                persist = true
            }
            Action::Theme(n) => {
                self.v.s.theme = n;
                self.v.scene.take();
                persist = true
            }
            Action::Mode(n) => {
                self.v.s.mode = n;
                persist = true
            }
            Action::PanelMode(i, n) => {
                self.v.s.panel_mode[i] = n;
                persist = true
            }
            Action::ImportClock | Action::Style(4) => {
                let path = match a {
                    Action::Style(4) if !self.v.s.clock_source.is_empty() => {
                        Some(self.v.s.clock_source.clone())
                    }
                    _ => choose_file(self.main, Picker::Clock),
                };
                if let Some(path) = path {
                    persist = self.import_clock(&path);
                }
            }
            Action::Style(n) => match crate::clock_art::Skin::preset(n) {
                Ok(skin) => {
                    self.v.clock_skin = skin;
                    self.v.s.style = n;
                    persist = true
                }
                Err(msg) => self.flash(msg),
            },
            Action::Pick(i) => {
                self.v.selected = i.min(self.v.s.pins.len());
                if animations_enabled() {
                    self.v
                        .preview_motion
                        .jump(self.v.selected, true, &self.v.s, Instant::now());
                }
            }
            Action::ChangeIcon => {
                if let Some(path) = choose_file(self.main, Picker::Icon) {
                    persist = self.change_icon(Some(&path));
                }
            }
            Action::ResetIcon => persist = self.change_icon(None),
            Action::Move(d) => {
                let Some(i) = self.v.selected.checked_sub(1) else {
                    return;
                };
                let j = i.saturating_add_signed(d as isize);
                if i < self.v.s.pins.len() && j < self.v.s.pins.len() {
                    self.v.s.pins.swap(i, j);
                    self.v.selected = j + 1;
                    persist = true
                }
            }
            Action::Remove => self.v.dialog = Some(Confirm::Remove),
            Action::SkipPrompt => {
                if let Some(Confirm::Forget { skip, .. }) = &mut self.v.dialog {
                    *skip = !*skip;
                }
            }
            Action::Cancel => {
                self.v.focus = match self.v.dialog.take() {
                    Some(Confirm::RegularStartup(_)) => Some(Action::Toggle(Key::Autostart)),
                    Some(Confirm::Updates) => Some(Action::Updates),
                    _ => None,
                };
                self.v.hover = None;
            }
            Action::Confirm => match self.v.dialog.take() {
                Some(Confirm::Remove) if (1..=self.v.s.pins.len()).contains(&self.v.selected) => {
                    self.unpin(self.v.selected - 1);
                    persist = true
                }
                Some(Confirm::RegularStartup(_)) => {
                    self.v.focus = Some(Action::Toggle(Key::Autostart));
                    self.v.hover = None;
                    self.finish_startup(startup::enable_regular());
                }
                Some(Confirm::Forget { apps, skip }) => self.remove_apps(apps, skip),
                Some(Confirm::Updates | Confirm::Remove) | None => {}
            },
            Action::LibraryMode(mode) => {
                let refresh =
                    mode == LibraryMode::Removed || self.v.library_mode == LibraryMode::Removed;
                self.v.library_mode = mode;
                self.v.hint.clear();
                self.v.hover = None;
                self.v.focus = None;
                self.v.marked.clear();
                if refresh {
                    self.v.batch = 0;
                    self.v.catalog();
                }
            }
            Action::Forget(i) => {
                if matches!(
                    self.v.library_mode,
                    LibraryMode::Browse | LibraryMode::Manage
                ) {
                    if let Some(app) = self.v.library.get(i).cloned() {
                        self.request_removal(vec![app]);
                    }
                }
            }
            Action::SelectApp(i) => {
                if self.v.library_mode == LibraryMode::Multi {
                    if let Some(app) = self.v.library.get(i) {
                        if !self.v.marked.remove(&app.path) {
                            self.v.marked.insert(app.path.clone());
                        }
                    }
                }
            }
            Action::SelectPage => {
                if self.v.library_mode == LibraryMode::Multi {
                    let all = self.v.page_selected();
                    let paths: Vec<_> = self.v.page_apps().iter().map(|a| a.path.clone()).collect();
                    for path in paths {
                        if all {
                            self.v.marked.remove(&path);
                        } else {
                            self.v.marked.insert(path);
                        }
                    }
                }
            }
            Action::ClearSelection => self.v.marked.clear(),
            Action::ForgetSelected => {
                if self.v.library_mode == LibraryMode::Multi {
                    let items = self
                        .v
                        .library
                        .iter()
                        .filter(|app| self.v.marked.contains(&app.path))
                        .cloned()
                        .collect();
                    self.request_removal(items);
                }
            }
            Action::Recover(i) => {
                if self.v.library_mode == LibraryMode::Removed {
                    if let Some(app) = self.v.library.get(i).cloned() {
                        let available = apps::is_desktop_toggle(&app)
                            || self
                                .v
                                .s
                                .pins
                                .iter()
                                .any(|a| a.path.eq_ignore_ascii_case(&app.path))
                            || apps::from_path(&app.path).is_some();
                        if available {
                            self.remember_app(&app.path);
                            self.v.catalog();
                            self.flash("已恢复到应用库。");
                            persist = true;
                        } else {
                            self.flash("原文件已移动或不可用，请返回应用库重新添加。");
                        }
                    }
                }
            }
            Action::Add => {
                if let Some(path) = choose_file(self.main, Picker::App) {
                    self.add_path(&path);
                    persist = true
                }
            }
            Action::Scan => self.begin_scan(),
            Action::AddDesktop => {
                let count = self.v.s.pins.len();
                self.add(apps::desktop_item());
                persist = self.v.s.pins.len() != count;
                if persist {
                    self.flash("已固定猫咪。点击即可显示或隐藏桌面图标。");
                }
            }
            Action::ResetClock => {
                self.v.s.cx = 500;
                self.v.s.cy = 45;
                persist = true;
                self.flash("已恢复到桌面顶部居中。")
            }
            Action::List(step) => self.v.batch = self.v.batch.saturating_add_signed(step as isize),
            Action::Pin(i) => {
                if let Some(app) = self.v.library.get(i).cloned() {
                    if let Some(j) = self
                        .v
                        .s
                        .pins
                        .iter()
                        .position(|p| p.path.eq_ignore_ascii_case(&app.path))
                    {
                        self.v.selected = 1;
                        self.unpin(j);
                        self.flash("已取消固定，原应用仍保留。")
                    } else {
                        self.add(app)
                    }
                    persist = true
                }
            }
            Action::Launch(i) => {
                if let Some(app) = self.v.library.get(i).cloned() {
                    self.launch(&app, false)
                }
            }
            Action::Min => unsafe {
                ShowWindow(self.main, SW_MINIMIZE);
            },
            Action::Hide => {
                if self.tray_ok {
                    hide(self.main)
                } else {
                    unsafe {
                        ShowWindow(self.main, SW_MINIMIZE);
                    }
                }
            }
            Action::Quit => {
                self.stop = true;
                return;
            }
            Action::Slider(_) => persist = true,
        }
        if self.v.dialog.is_some() && !update_dialog && a != Action::SkipPrompt {
            self.v.focus = Some(Action::Cancel);
            self.v.hover = None;
        }
        if persist {
            self.save();
            if matches!(a, Action::PanelMode(..) | Action::Slider(Slide::PanelTransparency(_))) {
                self.sync_panels()
            } else if matches!(
                a,
                Action::Enable
                    | Action::Slider(Slide::Tint)
                    | Action::Toggle(Key::Bar | Key::Dock | Key::Running | Key::Hide | Key::Pause)
                    | Action::Mode(_)
            ) {
                self.sync_all()
            } else {
                self.sync_layers()
            }
        }
        self.redraw()
    }
    fn scale_point(&self, l: isize, panel: bool) -> (i32, i32) {
        let z = if panel { self.zoom } else { self.dpi };
        (
            ((l as u16 as i16) as f32 / z).floor() as i32,
            (((l >> 16) as u16 as i16) as f32 / z).floor() as i32,
        )
    }
    fn start_drag(&mut self, w: HWND, d: Drag) {
        self.drag = Some(d);
        unsafe {
            SetCapture(w);
        }
    }
    fn dragging(&mut self, x: i32, y: i32) {
        match self.drag {
            Some(Drag::Button(a, r)) => {
                let over = r.inside(x, y) && self.v.hit(x, y).is_some_and(|(_, id)| id == a);
                if self.v.pressed != over.then_some(a) {
                    self.v.pressed = over.then_some(a);
                    self.v.hover = self.v.pressed;
                    self.redraw();
                }
            }
            Some(Drag::Slider(id, r, last, virtual_x)) => {
                let speed = fine_speed(y - r.1 - r.3 / 2);
                let px = (virtual_x + (x - last) as f32 * speed as f32 / 100.)
                    .clamp(r.0 as f32, (r.0 + r.2) as f32);
                self.drag = Some(Drag::Slider(id, r, x, px));
                self.v.fine = Some((id, speed));
                id.adjust(&mut self.v.s, px.round() as i32, r);
                if matches!(id, Slide::Scale | Slide::ClockTransparency) {
                    self.show_clock()
                } else if !matches!(id, Slide::Tint | Slide::PanelTransparency(_)) {
                    self.show_dock()
                }
                self.redraw();
            }
            Some(Drag::Clock(dx, dy)) => {
                let p = cursor();
                let (_, _, cw, ch, _) = self.clock_geom();
                let a = self.area;
                self.v.s.cx =
                    ((p.x - a.left - dx) * 1000 / (a.right - a.left - cw).max(1)).clamp(0, 1000);
                self.v.s.cy =
                    ((p.y - a.top - dy) * 1000 / (a.bottom - a.top - ch).max(1)).clamp(0, 1000);
                self.show_clock();
                self.redraw()
            }
            Some(Drag::Panel(dx, dy)) => {
                let p = cursor();
                let nx = p.x - dx;
                let ny = p.y - dy;
                self.origin = (nx, ny);
                unsafe {
                    SetWindowPos(
                        self.main,
                        null_mut(),
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            None => {}
        }
    }
    fn end_drag(&mut self) {
        if let Some(d) = self.drag.take() {
            unsafe {
                ReleaseCapture();
            }
            self.v.fine = None;
            if matches!(d, Drag::Button(..)) {
                self.v.pressed = None;
                self.redraw();
            } else if !matches!(d, Drag::Panel(..)) {
                self.save();
                if matches!(d, Drag::Slider(Slide::Tint, ..)) {
                    self.sync_bar()
                } else if matches!(d, Drag::Slider(Slide::PanelTransparency(_), ..)) {
                    self.sync_panels()
                }
                self.redraw()
            }
        }
    }
    fn input(&mut self, m: &MSG) {
        let w = m.hwnd;
        let (x, y) = self.scale_point(m.lParam, w == self.main);
        if m.message == WM_LBUTTONUP {
            let press = self.drag;
            self.end_drag();
            if let Some(Drag::Button(a, r)) = press {
                if w == self.main
                    && r.inside(x, y)
                    && self.v.hit(x, y).is_some_and(|(_, id)| id == a)
                {
                    self.apply(a);
                }
            }
            return;
        }
        if self.drag.is_some() {
            if m.message == WM_MOUSEMOVE {
                if m.wParam & 1 == 0 {
                    self.end_drag()
                } else {
                    self.dragging(x, y)
                }
            }
            return;
        }
        if w == self.dock {
            let d = self.dock_layout();
            let lift = d.clearance(&self.v.s);
            let dy = y - 51 - lift;
            // The original slot stays clickable while an icon is in flight.
            let i = if dy < -8 - lift {
                None
            } else {
                d.index(x - 4, dy.max(-8))
            };
            if m.message == WM_MOUSEMOVE {
                unsafe {
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.dock,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tracking);
                }
                self.hover_dock(i, x - 5);
                unsafe {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
            } else if m.message == WM_LBUTTONDOWN {
                if let Some(j) = i {
                    if j == 0 {
                        self.show_page(4)
                    } else if let Some(app) = self.dock_items.get(j - 1).cloned() {
                        self.launch(&app, true)
                    }
                    // Shell activation may block. Do not spend the jump waiting
                    // for a slow shortcut or delay the action for the animation.
                    if animations_enabled() {
                        self.v.dock_motion.jump(j, true, &self.v.s, Instant::now());
                    }
                }
            } else if m.message == WM_RBUTTONUP {
                if let Some(slot) = i.filter(|&slot| slot <= self.v.s.pins.len()) {
                    self.v.selected = slot;
                }
                self.show_page(1);
                if i.is_some_and(|slot| slot > self.v.s.pins.len()) {
                    self.flash("这是临时显示的运行窗口。请先添加到固定应用，再更换图标。");
                    self.redraw();
                }
            }
        } else if w == self.clock {
            if m.message == WM_LBUTTONDOWN && !self.v.s.lock {
                let p = cursor();
                let r = pos(w);
                self.start_drag(w, Drag::Clock(p.x - r.left, p.y - r.top))
            } else if m.message == WM_RBUTTONUP {
                self.show_page(2)
            } else if m.message == WM_MOUSEMOVE {
                unsafe {
                    SetCursor(LoadCursorW(null_mut(), IDC_SIZEALL));
                }
            }
        } else if w == self.main {
            let hit = self.v.hit(x, y);
            if m.message == WM_RBUTTONUP && self.v.page == 4 {
                if let Some((_, target)) = hit {
                    self.v.focus = None;
                    self.library_menu(target, cursor());
                }
            } else if m.message == WM_MOUSEMOVE {
                unsafe {
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.main,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tracking);
                }
                let next = hit.map(|(_, a)| a);
                if next != self.v.hover {
                    if let Some(Action::Pick(i)) = next {
                        if self.v.s.hover_bounce && animations_enabled() {
                            self.v
                                .preview_motion
                                .jump(i, false, &self.v.s, Instant::now());
                        }
                    }
                    self.v.hover = next;
                    self.redraw()
                }
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if hit.is_some() { IDC_HAND } else { IDC_ARROW },
                    ));
                }
            } else if m.message == WM_LBUTTONDOWN {
                self.v.focus = None;
                if let Some((r, a)) = hit {
                    if let Action::Slider(id) = a {
                        self.start_drag(w, Drag::Slider(id, r, x, x as f32));
                        self.dragging(x, y)
                    } else {
                        self.v.pressed = Some(a);
                        self.start_drag(w, Drag::Button(a, r));
                        self.redraw();
                    }
                } else if self.v.dialog.is_none() && y < 118 {
                    let p = cursor();
                    self.start_drag(w, Drag::Panel(p.x - self.origin.0, p.y - self.origin.1));
                }
            }
        }
    }
    fn show_page(&mut self, n: usize) {
        self.v.dialog = None;
        self.apply(Action::Page(n));
        self.open()
    }
    fn library_menu(&mut self, target: Action, at: POINT) {
        let items = library_commands(&self.v, target);
        if items.is_empty() {
            return;
        }
        let Some(menu) = LibraryPopup::new(&items) else {
            self.flash("无法打开菜单，请再试一次。");
            self.redraw();
            return;
        };
        self.v.hover = Some(target);
        self.redraw();
        let id = unsafe {
            TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                at.x,
                at.y,
                0,
                self.main,
                null(),
            )
        };
        self.v.hover = None;
        // A zero return means the user dismissed the menu.
        if let Some(&(_, action)) = id.checked_sub(1).and_then(|i| items.get(i as usize)) {
            self.apply(action);
        } else {
            self.redraw();
        }
    }
    fn show_updates(&mut self) {
        self.open();
        if self.v.dialog.is_none() {
            self.apply(Action::Updates);
        }
    }
    fn menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            for (i, t) in [
                "打开岚屿",
                "应用库",
                if self.v.s.enabled {
                    "暂停桌面"
                } else {
                    "启用桌面"
                },
                if matches!(self.v.updates.state, UpdateState::Available(_)) {
                    "查看新版"
                } else {
                    "检查更新"
                },
                "退出岚屿",
            ]
            .iter()
            .enumerate()
            {
                if i == 4 {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                }
                AppendMenuW(menu, MF_STRING, i + 1, wide(t).as_ptr());
            }
            let p = cursor();
            SetForegroundWindow(self.main);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                0,
                self.main,
                null(),
            );
            DestroyMenu(menu);
            PostMessageW(self.main, WM_NULL, 0, 0);
            match id {
                1 => self.open(),
                2 => self.show_page(4),
                3 => self.apply(Action::Enable),
                4 => self.show_updates(),
                5 => self.stop = true,
                _ => {}
            }
        }
    }
    fn route(&mut self, m: &MSG) -> bool {
        if m.hwnd == self.main
            && matches!(m.message, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL)
            && self.v.pointer_input()
        {
            self.redraw();
        }
        match m.message {
            flyouts::CHANGED | flyouts::READY | WM_TIMER if m.hwnd == self.main
                && (m.message != WM_TIMER || m.wParam == flyouts::TIMER) => {
                if let Err(message) = self.flyouts.refresh(&self.v.s, m.message == flyouts::CHANGED) {
                    if self.v.material_warning != Some(message) {
                        self.v.material_warning = Some(message);
                        self.redraw();
                    }
                } else if self.flyouts.applied() && self.v.material_warning.take().is_some() {
                    self.redraw();
                }
            }
            CANCEL_DRAG => {
                if unsafe { GetCapture() }.is_null() {
                    self.end_drag();
                }
            }
            POINTER_EXIT if m.hwnd == self.dock => self.hover_dock(None, 0),
            POINTER_EXIT if m.hwnd == self.main => {
                if self.v.hover.take().is_some() {
                    self.redraw()
                }
            }
            msg if m.hwnd == self.main && msg == self.dock_shell_msg && msg != 0 => {
                if matches!(m.wParam as u32, HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED) {
                    self.queue_dock_refresh();
                }
            }
            WM_TIMER if m.hwnd == self.main && m.wParam == DOCK_REFRESH_TIMER => {
                unsafe { KillTimer(self.main, DOCK_REFRESH_TIMER) };
                if std::mem::take(&mut self.dock_refresh_pending) && self.refresh_dock_apps() {
                    self.redraw();
                }
            }
            WM_TIMER if m.hwnd == self.main && m.wParam == 1 => self.tick(),
            WM_TIMER if m.hwnd == self.main && m.wParam == 2 => {
                if self.v.elapsed() >= 1. || !visible(self.main) {
                    unsafe {
                        KillTimer(self.main, 2);
                    }
                    self.v.motion = None;
                }
                self.redraw()
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEMOVE
                if [self.dock, self.main, self.clock].contains(&m.hwnd) =>
            {
                self.input(m)
            }
            WM_KEYDOWN
                if m.hwnd == self.main
                    && self.drag.is_none()
                    && self.v.page == 4
                    && (m.wParam == VK_APPS as usize
                        || (m.wParam == VK_F10 as usize
                            && unsafe { GetKeyState(VK_SHIFT as i32) } < 0)) =>
            {
                if m.lParam & (1 << 30) == 0 {
                    if let Some(&(r, action)) =
                        self.v.hits.iter().find(|(_, a)| Some(*a) == self.v.focus)
                    {
                        let R(x, y, w, h) = r.scaled(self.zoom);
                        self.library_menu(
                            action,
                            POINT {
                                x: self.origin.0 + x + w / 2,
                                y: self.origin.1 + y + h / 2,
                            },
                        );
                    }
                }
            }
            WM_KEYDOWN if m.hwnd == self.main => match m.wParam as u16 {
                VK_ESCAPE if self.drag.is_some() => self.end_drag(),
                _ if self.drag.is_some() => {}
                VK_TAB => {
                    self.v.hover = None;
                    self.v.tab(unsafe { GetKeyState(VK_SHIFT as i32) } < 0);
                    self.redraw();
                }
                VK_SPACE | VK_RETURN => {
                    if m.lParam & (1 << 30) == 0 {
                        if let Some(a) = self.v.focus.filter(|a| !matches!(a, Action::Slider(_))) {
                            self.apply(a);
                        }
                    }
                }
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END
                    if matches!(self.v.focus, Some(Action::Slider(_)))
                        && self.v.dialog.is_none() =>
                {
                    if let Some(Action::Slider(id)) = self.v.focus {
                        let (lo, hi, value) = id.values(&self.v.s);
                        let next = match m.wParam as u16 {
                            VK_HOME => lo,
                            VK_END => hi,
                            VK_LEFT | VK_DOWN => value - 1,
                            _ => value + 1,
                        }
                        .clamp(lo, hi);
                        if value != next {
                            id.set(&mut self.v.s, next);
                            self.apply(Action::Slider(id));
                        }
                    }
                }
                VK_ESCAPE if self.v.dialog.is_some() => self.apply(Action::Cancel),
                VK_ESCAPE | VK_DELETE | VK_A
                    if self.v.page == 4
                        && self.v.library_mode == LibraryMode::Multi
                        && self.v.dialog.is_none() =>
                {
                    if m.lParam & (1 << 30) == 0 {
                        match m.wParam as u16 {
                            VK_ESCAPE => self.apply(Action::LibraryMode(LibraryMode::Browse)),
                            VK_DELETE => self.apply(Action::ForgetSelected),
                            VK_A if unsafe { GetKeyState(VK_CONTROL as i32) } < 0
                                && !self.v.page_selected() =>
                            {
                                self.apply(Action::SelectPage)
                            }
                            _ => {}
                        }
                    }
                }
                VK_ESCAPE => self.apply(Action::Hide),
                VK_LEFT | VK_RIGHT
                    if self.v.page == 1
                        && self.v.dialog.is_none()
                        && matches!(
                            self.v.focus,
                            None | Some(Action::Pick(_) | Action::Move(_))
                        ) =>
                {
                    self.apply(Action::Move(if m.wParam == VK_LEFT as usize {
                        -1
                    } else {
                        1
                    }))
                }
                VK_LEFT | VK_RIGHT if self.v.page == 4 => {
                    self.apply(Action::List(if m.wParam == VK_LEFT as usize {
                        -1
                    } else {
                        1
                    }))
                }
                _ => return false,
            },
            WM_MOUSEWHEEL if m.hwnd == self.main && self.v.page == 4 => {
                self.apply(Action::List(if (m.wParam >> 16) as i16 > 0 {
                    -1
                } else {
                    1
                }))
            }
            CLOSE => {
                if self.v.dialog.is_some() {
                    self.apply(Action::Cancel)
                } else {
                    self.apply(Action::Hide)
                }
            }
            RESTORE => self.open(),
            EXIT => self.stop = true,
            REBUILD if m.hwnd == self.main => {
                // Explorer can start after the login task. Use its final work area.
                self.area = workarea();
                self.sync_layers();
                self.tray();
                self.sync_bar();
                if visible(self.clock) {
                    unsafe {
                        SetWindowPos(
                            self.clock,
                            HWND_BOTTOM,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
                self.redraw()
            }
            REFRESH | DISPLAYS if m.hwnd == self.main => {
                if m.message == DISPLAYS {
                    self.sync_bar();
                } else if self.panels.active() {
                    self.sync_panels();
                }
                let a = workarea();
                let dpi = unsafe { GetDpiForSystem() as f32 / 96. }.clamp(0.75, 4.);
                let scale = panel_scale(a, dpi);
                if self.zoom != scale || m.wParam == 0 {
                    self.origin = (
                        a.left + (a.right - a.left - (W as f32 * scale) as i32) / 2,
                        a.top + (a.bottom - a.top - (H as f32 * scale) as i32) / 2,
                    );
                }
                self.area = a;
                self.zoom = scale;
                self.dpi = dpi;
                self.sync_layers();
                self.redraw()
            }
            TRAY_HIT => match m.lParam as u32 {
                WM_LBUTTONUP => self.open(),
                WM_RBUTTONUP => self.menu(),
                NIN_BALLOONUSERCLICK => self.show_updates(),
                _ => {}
            },
            ADDFILE if m.hwnd == self.main => unsafe {
                let drop = m.wParam as HDROP;
                if self.v.dialog.is_none() {
                    let n = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
                    if n == 1 {
                        let mut buf = vec![0u16; 32768];
                        let k =
                            DragQueryFileW(drop, 0, buf.as_mut_ptr(), buf.len() as u32) as usize;
                        let mut pt = POINT::default();
                        DragQueryPoint(drop, &mut pt);
                        self.drop_file(
                            &String::from_utf16_lossy(&buf[..k]),
                            (pt.x as f32 / self.zoom).floor() as i32,
                            (pt.y as f32 / self.zoom).floor() as i32,
                        )
                    } else {
                        self.flash("请一次拖入一个应用或图标。")
                    }
                    self.redraw()
                }
                DragFinish(drop);
            },
            _ => return false,
        }
        true
    }
    fn run(&mut self, autostart: bool) {
        self.sync_all();
        self.tray();
        if autostart {
            startup::report(if !self.write_ok {
                "无法读取配置，已进入预览模式。"
            } else if self.v.paused {
                "已启动，前台全屏时暂停显示。"
            } else if !self.tray_ok {
                "已启动，等待 Windows 托盘就绪。"
            } else {
                "已进入桌面，托盘图标已创建。"
            });
        }
        if !self.write_ok {
            self.flash("读取配置失败，使用预览模式，原有设置已保留。")
        }
        unsafe {
            // TaskbarCreated announces a new Explorer taskbar at login/restart.
            if !autostart {
                let mut startup = STARTUPINFOW::default();
                GetStartupInfoW(&mut startup);
                let show = startup.wShowWindow as i32;
                if startup.dwFlags & STARTF_USESHOWWINDOW != 0
                    && matches!(show, SW_SHOWMINNOACTIVE | SW_SHOWNOACTIVATE)
                {
                    self.v.refresh_startup();
                    self.draw();
                    ShowWindow(self.main, show);
                } else {
                    self.open();
                }
            }
            let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND,
                null_mut(), Some(foreground_changed), 0, 0, WINEVENT_OUTOFCONTEXT);
            self.sync_desktop_order();
            let mut msg = MSG::default();
            let mut clock = crate::dock_motion::FrameClock::new();
            let mut next = None;
            while !self.stop {
                if self.moving() {
                    let now = Instant::now();
                    let deadline = next.get_or_insert(now);
                    if now >= *deadline {
                        self.frame(now);
                        // Preserve the phase across small scheduling delays. Never
                        // queue catch-up frames after a long application launch.
                        *deadline += clock.step;
                        if *deadline <= now {
                            *deadline = now + clock.step;
                        }
                    }
                    if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                        if self.moving() {
                            clock.wait(*deadline);
                        }
                        continue;
                    }
                    if msg.message == WM_QUIT {
                        break;
                    }
                } else {
                    next = None;
                    if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                        break;
                    }
                }
                if msg.message == DESKTOP_FOCUS && msg.hwnd.is_null() {
                    self.sync_desktop_order();
                    continue;
                }
                if msg.message == DISPLAYS {
                    clock = crate::dock_motion::FrameClock::new();
                }
                if !self.route(&msg) {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if !hook.is_null() {
                UnhookWinEvent(hook);
            }
        }
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        self.backdrop.hide();
        let _ = self.flyouts.stop();
        self.bar.restore();
        let _ = self.panels.set(false, false);
        unsafe {
            if self.tray_ok {
                Shell_NotifyIconW(NIM_DELETE, &self.notify);
            }
            if self.dock_shell_msg != 0 {
                DeregisterShellHookWindow(self.main);
            }
            KillTimer(self.main, DOCK_REFRESH_TIMER);
            for n in 1..=2 {
                KillTimer(self.main, n);
            }
            for w in [self.dock, self.clock, self.main] {
                DestroyWindow(w);
            }
        }
    }
}

fn apply_login_settings(s: &mut Settings, valid: bool, autostart: bool) {
    if autostart && valid {
        s.enabled = true;
    }
}

pub fn start(autostart: bool, updated: bool) -> bool {
    unsafe {
        if autostart && FindWindowW(MAIN_CLASS, null()).is_null() {
            // Login tasks can run before Explorer creates its windows. Never
            // delay a ready shell or block startup indefinitely on a custom shell.
            let start = Instant::now();
            while GetShellWindow().is_null() || FindWindowW(w!("Shell_TrayWnd"), null()).is_null() {
                if start.elapsed() >= Duration::from_secs(15) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let existing = FindWindowW(MAIN_CLASS, null());
        if !existing.is_null() {
            if autostart {
                startup::report("已有岚屿窗口，本次未重复启动。");
            } else if !updated {
                PostMessageW(existing, RESTORE, 0, 0);
            }
            return true;
        }
        let instance = GetModuleHandleW(null());
        let icon = LoadIconW(instance, 1usize as _);
        if !register_windows(icon) {
            return false;
        }
        let (mut s, allow) = Settings::load();
        apply_login_settings(&mut s, allow, autostart);
        let v = View::new(s, crate::logo());
        // The hidden login path needs no scheduler query. open() reads the
        // real mode before the first visible settings frame.
        let Some(mut shell) = Shell::new(v, icon, allow) else {
            return false;
        };
        shell.run(autostart);
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_picker_selects_installed_template_only_when_present() {
        let root = std::env::var_os("ISLE_TEST_INSTALL_ROOT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap());
        let mut buf = vec![0; 32768];
        assert!(!clock_picker_file(&root.join("missing"), &mut buf));
        assert!(!clock_picker_file(&root, &mut buf[..2]));
        assert_eq!(buf[0], 0);
        assert!(clock_picker_file(&root, &mut buf));
        let path = root.join(r"时钟皮肤\精选\潮汐.json");
        assert!(buf.starts_with(&wide(path.to_str().unwrap())));
    }
    #[test]
    fn login_enables_only_selected_components_and_preserves_safe_mode() {
        let mut s = Settings {
            clock: false,
            ..Settings::default()
        };
        apply_login_settings(&mut s, true, false);
        assert!(!s.enabled);
        apply_login_settings(&mut s, false, true);
        assert!(!s.enabled);
        apply_login_settings(&mut s, true, true);
        assert!(s.enabled && s.dock && s.bar && !s.clock);
    }
    #[test]
    fn precision_steps() {
        assert_eq!([-4, 10, 40, 70, 95].map(fine_speed), [100, 100, 50, 25, 10])
    }
    #[test]
    fn library_menu_uses_native_commands_without_launching() {
        let _graphics = Graphics::init();
        let mut v = View::new(Settings::default(), Image::new(1, 1));
        v.page = 4;
        v.library = vec![apps::desktop_item()];
        let target = Action::Launch(0);
        let _image = v.render(1.0);
        // Icon, caption and former pin hotspot are a single app target.
        for (x, y) in [(298, 168), (298, 207), (342, 148)] {
            assert_eq!(v.hit(x, y).unwrap().1, target);
        }
        assert!(!v.hits.iter().any(|(_, a)| matches!(a, Action::Pin(_))));
        let commands = library_commands(&v, target);
        assert_eq!(
            commands,
            [
                ("固定到快捷栏", Action::Pin(0)),
                ("删除应用", Action::Forget(0))
            ]
        );
        let menu = LibraryPopup::new(&commands).unwrap();
        unsafe {
            assert_eq!(GetMenuItemCount(menu.0), 3);
            assert_eq!(GetMenuItemID(menu.0, 0), 1);
            assert_eq!(GetMenuItemID(menu.0, 2), 2);
            let mut buf = [0u16; 32];
            for (id, (name, _)) in commands.iter().enumerate() {
                let n = GetMenuStringW(menu.0, (id + 1) as u32, buf.as_mut_ptr(), 32, MF_BYCOMMAND);
                assert_eq!(String::from_utf16_lossy(&buf[..n as usize]), *name);
            }
        }
        v.s.pins.push(apps::desktop_item());
        assert_eq!(
            library_commands(&v, target)[0],
            ("取消固定", Action::Pin(0))
        );
        v.dialog = Some(Confirm::Forget {
            apps: vec![v.library[0].clone()],
            skip: false,
        });
        assert!(library_commands(&v, target).is_empty());
        v.dialog = None;
        v.library_mode = LibraryMode::Removed;
        assert!(library_commands(&v, target).is_empty());
        assert_eq!(
            library_commands(&v, Action::Recover(0)),
            [("恢复到应用库", Action::Recover(0))]
        );
        assert!(library_commands(&v, Action::Recover(1)).is_empty());
    }
    #[test]
    fn no_foreground_smoke() {
        // All HWNDs remain hidden. Neither explorer settings nor a tray icon are touched.
        let _g = Graphics::init();
        assert!(register_windows(null_mut()));
        let mut v = View::new(Settings::first(), Image::new(1, 1));
        assert!(v.scene.get().is_none());
        v.catalog();
        assert_eq!(v.s.pins, [apps::desktop_item()]);
        assert_eq!(v.library, [apps::desktop_item()]);
        assert!(v.s.library_added.is_empty());
        // Exercise reordering without depending on installed applications.
        let exe = std::env::current_exe().unwrap();
        v.s.pins
            .push(apps::from_path(exe.to_str().unwrap()).unwrap());
        v.catalog();
        assert_eq!(v.library, v.s.pins);
        let mut shell = Shell::new(v, null_mut(), false).unwrap();
        assert!(shell.v.scene.get().is_none());
        shell.v.page = 1;
        shell.draw();
        assert!(shell.v.scene.get().is_some());
        assert_eq!(
            shell.v.hit(956, 358).unwrap().1,
            Action::Toggle(Key::Liquid)
        );
        assert_eq!(
            shell.v.hit(450, 458).unwrap().1,
            Action::Slider(Slide::Glass)
        );
        for (y, id) in [
            (400, Slide::Size),
            (437, Slide::Spacing),
            (474, Slide::Glass),
            (511, Slide::Gap),
        ] {
            assert_eq!(shell.v.hit(450, y).unwrap().1, Action::Slider(id));
        }
        let track = shell.v.hit(450, 437).unwrap().0;
        assert_eq!(
            shell.v.hit(437, 561).unwrap().1,
            Action::Toggle(Key::HoverBounce)
        );
        assert_eq!(
            shell.v.hit(697, 561).unwrap().1,
            Action::Toggle(Key::ClickBounce)
        );
        assert_eq!(shell.v.hit(956, 561).unwrap().1, Action::Toggle(Key::Zoom));
        assert_eq!(shell.v.hit(437, 600).unwrap().1, Action::Toggle(Key::Reflection));
        assert_eq!(shell.v.hit(670, 70).unwrap().1, Action::Toggle(Key::Hide));
        let background = shell.v.s.glass;
        let hide = shell.v.s.hide;
        shell.apply(Action::Toggle(Key::Reflection));
        assert!(shell.v.s.water_reflection());
        assert_eq!(hide, shell.v.s.hide);
        shell.apply(Action::Toggle(Key::Reflection));
        assert!(!shell.v.s.reflection && !shell.v.s.liquid && shell.v.s.glass == 0);
        shell.apply(Action::Toggle(Key::Reflection));
        Slide::Glass.set(&mut shell.v.s, 1);
        assert!(!shell.v.s.reflection);
        shell.apply(Action::Toggle(Key::Reflection));
        shell.apply(Action::Toggle(Key::Liquid));
        assert!(shell.v.s.liquid && !shell.v.s.reflection);
        Slide::Glass.set(&mut shell.v.s, background);
        let zoom = shell.v.s.zoom;
        for key in [Key::HoverBounce, Key::ClickBounce] {
            shell.apply(Action::Toggle(key));
        }
        assert!(!shell.v.s.hover_bounce && !shell.v.s.click_bounce);
        assert_eq!(shell.v.s.zoom, zoom);
        shell.apply(Action::Toggle(Key::HoverBounce));
        shell.apply(Action::Toggle(Key::ClickBounce));
        let old_spacing = shell.v.s.spacing;
        let gap = shell.v.s.gap;
        // Only exercise the hidden test controller. No input goes to the desktop.
        let key = move |k: u16| MSG {
            hwnd: shell.main,
            message: WM_KEYDOWN,
            wParam: k as usize,
            ..MSG::default()
        };
        shell.v.tab(false);
        assert_eq!(shell.v.focus, Some(Action::Page(0)));
        shell.v.tab(true);
        assert_eq!(shell.v.focus, Some(Action::Toggle(Key::Pause)));
        shell.v.focus = Some(Action::Slider(Slide::Spacing));
        let order = shell.v.s.pins.clone();
        for (k, value) in [
            (VK_HOME, 0),
            (VK_LEFT, 0),
            (VK_UP, 1),
            (VK_RIGHT, 2),
            (VK_DOWN, 1),
            (VK_END, 40),
        ] {
            assert!(shell.route(&key(k)));
            assert_eq!(shell.v.s.spacing, value);
        }
        assert_eq!(shell.v.s.pins, order);
        shell.v.s.spacing = old_spacing;
        shell.v.focus = None;
        let button = shell.v.hit(82, 139).unwrap();
        shell.drag = Some(Drag::Button(button.1, button.0));
        shell.v.pressed = Some(button.1);
        shell.dragging(0, 0);
        assert_eq!(shell.v.pressed, None);
        shell.drag = None;
        shell.drag = Some(Drag::Slider(Slide::Spacing, track, track.0, track.0 as f32));
        shell.dragging(track.0 + track.2, 437);
        assert_eq!((shell.v.s.spacing, shell.v.s.gap), (40, gap));
        shell.dragging(track.0, 437);
        assert_eq!((shell.v.s.spacing, shell.v.s.gap), (0, gap));
        shell.v.s.spacing = old_spacing;
        shell.v.fine = None;
        shell.drag = None;
        shell.v.glint = Some(30.);
        shell.glint_target = Some(180.);
        shell.advance_glint();
        assert!(shell.v.glint.is_some_and(|x| x > 30. && x < 180.));
        for _ in 0..12 {
            shell.advance_glint()
        }
        assert_eq!((shell.v.glint, shell.glint_target), (Some(180.), None));
        shell.reset_hover();
        let starting = shell.v.s.glass;
        for enabled in [false, true] {
            shell.apply(Action::Toggle(Key::Liquid));
            assert_eq!(shell.v.s.liquid, enabled);
            assert_eq!(shell.v.s.glass, starting);
        }
        // Check the material mask using only this test process's hidden window.
        let mut backdrop = Backdrop::new();
        for (w, h) in [(400, 60), (825, 82)] {
            assert!(backdrop.prepare(R(0, 0, w, h)));
            assert!(!visible(backdrop.window));
            unsafe {
                use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, GetWindowRgn, PtInRegion};
                let region = CreateRectRgn(0, 0, 0, 0);
                assert!(GetWindowRgn(backdrop.window, region) > 0);
                assert_eq!(PtInRegion(region, 0, 0), 0);
                assert_ne!(PtInRegion(region, w / 2, h / 2), 0);
                DeleteObject(region);
            }
        }
        drop(backdrop);
        // Both Win10 menu geometry and portrait Win11 flyouts must accept
        // a real blur surface without showing it or taking focus.
        let mut frost = Backdrop { panel: true, ..Backdrop::new() };
        for (w, h) in [(810, 800), (980, 800), (580, 665)] {
            assert!(frost.prepare(R(0, 0, w, h)));
            assert!(!visible(frost.window));
            let style = unsafe { GetWindowLongW(frost.window, GWL_EXSTYLE) } as u32;
            let required = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            assert_eq!(style & required, required);
        }
        drop(frost);
        for page in 0..5 {
            shell.v.page = page;
            shell.draw();
            assert!(!shell.stop);
            assert!(!visible(shell.main));
            assert!(shell.v.hits.len() >= 10);
            if page == 3 {
                assert_eq!(shell.v.hit(956, 460).unwrap().1, Action::Toggle(Key::Panels));
                assert!(!shell.v.s.enabled);
                shell.v.focus = Some(Action::Toggle(Key::Panels));
                for scale in [0.75, 1., 1.25, 1.5, 2.] {
                    for vk in [VK_SPACE, VK_RETURN] {
                        assert!(shell.route(&MSG {
                            hwnd: shell.main,
                            message: WM_KEYDOWN,
                            wParam: vk as usize,
                            ..MSG::default()
                        }));
                        assert_eq!(shell.v.s.panels, vk == VK_SPACE);
                        assert!(!shell.panels.active());
                        let _preview = shell.v.render(scale);
                        assert_eq!(shell.v.hit(956, 460).unwrap().1, Action::Toggle(Key::Panels));
                        if shell.v.s.panels {
                            assert_eq!(shell.v.hit(786, 460).unwrap().1, Action::Toggle(Key::KeepNeutral));
                            assert_eq!(shell.v.hit(956, 604).unwrap().1, Action::Toggle(Key::ClearIcons));
                            shell.apply(Action::Toggle(Key::ClearIcons));
                            assert!(shell.v.s.clear_icons);
                            let _clear = shell.v.render(scale);
                            assert!(!shell.panels.active());
                            shell.apply(Action::Toggle(Key::ClearIcons));
                            for (i, y) in [507, 560].into_iter().enumerate() {
                                assert_eq!(shell.v.hit(470, y).unwrap().1, Action::PanelMode(i, 1));
                                assert_eq!(shell.v.hit(550, y).unwrap().1, Action::PanelMode(i, 2));
                                assert_eq!(shell.v.hit(830, y).unwrap().1, Action::Slider(Slide::PanelTransparency(i)));
                            }
                            shell.apply(Action::PanelMode(0, 1));
                            assert_eq!(shell.v.s.panel_mode, [1, 2]);
                            shell.v.focus = Some(Action::Slider(Slide::PanelTransparency(1)));
                            assert!(shell.route(&key(VK_END)));
                            assert_eq!(shell.v.s.panel_transparency, [65, 100]);
                            shell.apply(Action::PanelMode(1, 0));
                            let _native = shell.v.render(scale);
                            assert!(shell.v.hit(830, 560).is_none());
                            shell.v.s.panel_transparency[1] = 65;
                            shell.apply(Action::PanelMode(0, 2));
                            shell.apply(Action::PanelMode(1, 2));
                            shell.v.focus = Some(Action::Toggle(Key::Panels));
                        }
                    }
                }
                shell.v.focus = None;
            }
            if page == 0 {
                assert_eq!(
                    shell.v.hit(150, 608).unwrap().1,
                    Action::Toggle(Key::Autostart)
                );
                assert_eq!(shell.v.hit(950, 70).unwrap().1, Action::Enable);
                assert_eq!(
                    shell.v.hit(600, 482).unwrap().1,
                    Action::Slider(Slide::Size)
                );
            }
            assert_eq!(shell.v.hit(82, 139).unwrap().1, Action::Page(0));
        }
        shell.v.page = 0;
        // Simulate the release state without a browser, tray popup, or real request.
        shell.v.updates.state = UpdateState::Available("v0.3.0".into());
        shell.draw();
        assert_eq!(shell.v.hit(76, 540).unwrap().1, Action::Updates);
        // A pointer press on the background changes modality without capturing
        // the real mouse. Opening the dialog must not outline its default action.
        let pointer = MSG {
            hwnd: shell.main,
            message: WM_RBUTTONUP,
            ..MSG::default()
        };
        assert!(shell.route(&pointer));
        shell.apply(Action::Updates);
        assert_eq!(shell.v.visible_focus(), None);
        assert_eq!(shell.v.dialog, Some(Confirm::Updates));
        assert_eq!(shell.v.focus, Some(Action::Cancel));
        for zoom in [0.75, 1., 1.25, 1.5, 2.] {
            let frame = shell.v.render(zoom);
            assert_eq!(shell.v.hits.len(), 5);
            assert_eq!(
                shell.v.hit(696, 378).unwrap().1,
                Action::Toggle(Key::AutoUpdates)
            );
            assert_eq!(shell.v.hit(667, 444).unwrap().1, Action::DownloadUpdate);
            assert_eq!(shell.v.hit(445, 444).unwrap().1, Action::ReleasePage);
            assert_eq!(shell.v.hit(336, 444).unwrap().1, Action::CheckUpdate);
            if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
                assert!(frame.img.save(&format!(r"{}\update-{}.png", dir, zoom)));
            }
        }
        assert!(shell.route(&key(VK_TAB)));
        assert_eq!(shell.v.visible_focus(), Some(Action::CheckUpdate));
        assert_eq!(shell.v.focus, Some(Action::CheckUpdate));
        shell.v.tab(false);
        assert_eq!(shell.v.focus, Some(Action::ReleasePage));
        shell.v.tab(false);
        assert_eq!(shell.v.focus, Some(Action::DownloadUpdate));
        for (stage, expected, name) in [
            (update::Phase::Downloading(462000, 850000), Action::CancelDownload, "downloading"),
            (update::Phase::Ready, Action::InstallUpdate, "ready"),
            (update::Phase::Error("升级包校验失败，请重新下载。"), Action::DownloadUpdate, "retry"),
        ] {
            shell.v.updates.transfer.phase = stage;
            for scale in [0.75,1.25,2.] {
                let frame = shell.v.render(scale);
                assert_eq!(shell.v.hit(667,444).unwrap().1, expected);
                if scale == 1.25 {
                    if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
                        assert!(frame.img.save(&format!(r"{}\{name}.png",dir)));
                    }
                }
            }
        }
        shell.v.updates.transfer.phase = update::Phase::Idle;
        shell.v.focus = Some(Action::DownloadUpdate);
        shell.apply(Action::Page(4));
        assert_eq!(shell.v.page, 0);
        assert!(shell.route(&key(VK_ESCAPE)));
        assert_eq!(shell.v.visible_focus(), Some(Action::Updates));
        assert!(shell.route(&pointer));
        assert_eq!(shell.v.visible_focus(), None);
        shell.apply(Action::Updates);
        shell.v.updates.state = UpdateState::Failed(update::NO_RELEASE);
        shell.v.hover = Some(Action::Cancel);
        assert_eq!(shell.v.visible_focus(), None);
        if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
            let frame = shell.v.render(1.25);
            assert!(frame.img.save(&format!(r"{}\pointer-dialog.png", dir)));
        }
        shell.apply(Action::Cancel);
        assert_eq!(shell.v.focus, Some(Action::Updates));
        assert_eq!(shell.v.visible_focus(), None);
        shell.v.updates.state = UpdateState::Idle;
        shell.v.hover = Some(Action::Updates);
        if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
            let frame = shell.v.render(1.25);
            assert!(frame.img.save(&format!(r"{}\pointer-sidebar.png", dir)));
        }
        shell.v.hover = None;
        if update::repository().is_none() {
            shell.apply(Action::Updates);
            let frame = shell.v.render(1.);
            assert_eq!(shell.v.hits.len(), 1);
            assert_eq!(shell.v.updates.state, UpdateState::Idle);
            if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
                assert!(frame.img.save(&format!(r"{}\update-off.png", dir)));
            }
            shell.apply(Action::Cancel);
        }
        let before = startup::status();
        shell.finish_startup(Err(startup::ChangeError::OfferRegular("快速自启未获授权")));
        assert_eq!(shell.v.focus, Some(Action::Cancel));
        for zoom in [0.75, 1., 1.25, 1.5, 2.] {
            let frame = shell.v.render(zoom);
            assert_eq!(shell.v.hits.len(), 2);
            assert_eq!(shell.v.hit(550, 402).unwrap().1, Action::Cancel);
            assert_eq!(shell.v.hit(650, 402).unwrap().1, Action::Confirm);
            if let Ok(dir) = std::env::var("ISLE_TEST_PREVIEW") {
                assert!(frame.img.save(&format!(r"{}\startup-{}.png", dir, zoom)));
            }
        }
        assert!(shell.route(&MSG {
            hwnd: shell.main,
            message: WM_KEYDOWN,
            wParam: VK_ESCAPE as usize,
            ..MSG::default()
        }));
        assert!(shell.v.dialog.is_none());
        assert_eq!(shell.v.focus, Some(Action::Toggle(Key::Autostart)));
        assert_eq!(before, startup::status());
        shell.v.focus = None;
        for zoom in [0.75, 1., 1.25, 1.5] {
            shell.zoom = zoom;
            shell.draw();
            let at = |x: i32, y: i32| -> isize {
                ((x as f32 * zoom) as isize) | (((y as f32 * zoom) as isize) << 16)
            };
            let (x, y) = shell.scale_point(at(818, 606), true);
            assert_eq!(shell.v.hit(x, y).unwrap().1, Action::Slider(Slide::Tint));
            assert_eq!(
                shell.v.hit(526, 606).unwrap().1,
                Action::Slider(Slide::Tint)
            );
            assert_eq!(shell.v.hit(960, 482).unwrap().1, Action::Toggle(Key::Dock));
            let (x, y) = shell.scale_point(at(950, 70), true);
            assert_eq!(shell.v.hit(x, y).unwrap().1, Action::Enable);
        }
        let slider = R(62, 569, 248, 42);
        shell.drag = Some(Drag::Slider(Slide::Size, slider, 62, 62.));
        shell.dragging(310, 591 + 100);
        assert_eq!(shell.v.s.size, 32);
        shell.dragging(62, 591 + 100);
        assert_eq!(shell.v.s.size, 28);
        shell.dragging(310, 591);
        assert_eq!(shell.v.s.size, 72);
        shell.drag = None;
        shell.v.fine = None;
        let count = shell
            .v
            .cache
            .borrow()
            .values()
            .filter(|x| x.is_some())
            .count();
        println!("Loaded {count} local application icons without launching");
        shell.v.page = 1;
        shell.draw();
        let before = shell.v.s.pins.clone();
        {
            assert_eq!(shell.v.selected, 1);
            assert_eq!(shell.v.hit(808, 303).unwrap().1, Action::ChangeIcon);
            let root = std::env::current_dir().unwrap();
            let png = root.join("target").join("debug").join("dock-drop.png");
            let ico = root.join("assets").join("isle.ico");
            let png = png.to_str().unwrap();
            let ico = ico.to_str().unwrap();
            let mut picture = Image::new(32, 32);
            picture.pixels().fill(0xff47adf0);
            assert!(picture.save(png));
            let slot_center = |v: &View, slot| {
                let r = v
                    .hits
                    .iter()
                    .find(|(_, a)| *a == Action::Pick(slot))
                    .unwrap()
                    .0;
                (r.0 + r.2 / 2, r.1 + r.3 / 2)
            };
            let (x, y) = slot_center(&shell.v, 1);
            shell.drop_file(png, x, y);
            assert_eq!(shell.v.s.icons[&before[0].path], png);
            assert_eq!(shell.v.s.pins, before);
            assert!(!shell.change_icon(Some(r"C:\invalid.exe")));
            assert_eq!(shell.v.s.icons[&before[0].path], png);
            assert!(shell.change_icon(Some(ico)));
            shell.draw();
            assert_eq!(shell.v.hit(688, 303).unwrap().1, Action::ResetIcon);
            shell.apply(Action::Move(1));
            assert_eq!(shell.v.s.pins[1], before[0]);
            assert_eq!(shell.v.selected, 2);
            assert_eq!(shell.v.s.icons[&shell.v.s.pins[1].path], ico);
            shell.apply(Action::Move(-1));
            assert_eq!(shell.v.s.pins, before);
            shell.apply(Action::ResetIcon);
            assert!(shell.v.s.icons.is_empty());
            let (x, y) = slot_center(&shell.v, 0);
            shell.drop_file(ico, x, y);
            assert_eq!(shell.v.selected, 0);
            assert_eq!(shell.v.s.icons[crate::config::LIBRARY_ICON], ico);
            shell.apply(Action::ResetIcon);
            shell.apply(Action::Pick(1));
            shell.apply(Action::Remove);
            shell.apply(Action::Cancel);
            assert_eq!(shell.v.s.pins, before);
        }
        shell.apply(Action::Toggle(Key::Seconds));
        assert!(shell.v.s.seconds);
        let d = shell.dock_layout();
        let c = Canvas::new(d.width + 8, d.height + 55, shell.dpi);
        shell.v.strip(&c, &d, (4, 51), &[], Some(0), false);
        c.finish();
        assert!(c.img.show(shell.dock, 0, 0));
        let c = Canvas::new(CLOCK_W, CLOCK_H, shell.dpi);
        shell.v.draw_clock(&c, (0, 0), 1.);
        c.finish();
        assert!(c.img.show(shell.clock, 0, 0));
        assert!(c.img.show_with_alpha(shell.clock, 0, 0, 128));
        assert!(!visible(shell.clock));
        // Even a direct raise request must keep the clock below our other
        // windows. Exercise the real procedure without showing any of them.
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            // Stand in for a raised desktop using a hidden window.
            let fg = GetForegroundWindow();
            SetWindowPos(shell.clock, HWND_BOTTOM, 0, 0, 0, 0, flags);
            assert!(uncover_widget(shell.clock, shell.main));
            assert_eq!(GetWindow(shell.main, GW_HWNDPREV), shell.clock);
            assert!(!uncover_widget(shell.clock, shell.main));
            assert!(!visible(shell.clock));
            assert_eq!(GetForegroundWindow(), fg);
            for requested in [HWND_TOP, HWND_TOPMOST, shell.main] {
                assert_ne!(SetWindowPos(shell.clock, requested, 0, 0, 0, 0, flags), 0);
                assert_eq!(
                    GetWindowLongW(shell.clock, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                    0
                );
                let mut above = GetWindow(shell.clock, GW_HWNDPREV);
                let mut seen = (false, false);
                for _ in 0..4096 {
                    if above.is_null() || seen == (true, true) {
                        break;
                    }
                    seen.0 |= above == shell.dock;
                    seen.1 |= above == shell.main;
                    above = GetWindow(above, GW_HWNDPREV);
                }
                assert_eq!(seen, (true, true));
            }
        }
        for w in [shell.main, shell.dock, shell.clock] {
            assert!(!visible(w));
        }
        let entry = shell.v.s.pins[1].clone();
        shell.unpin(1);
        shell.v.catalog();
        assert_eq!(shell.v.library[1], entry);
        shell.v.s.library_added.clear();
        shell.v.s.pins.push(entry.clone());
        shell.v.s.removed.insert(entry.path.clone(), entry.name);
        shell.unpin(1);
        assert!(shell.v.s.removed.contains_key(&entry.path));
        assert!(shell.v.s.library_added.is_empty());
        shell.v.s.removed.clear();
        shell.v.catalog();
        shell.v.s.pins.clear();
        shell.v.pins_changed();
        shell.v.page = 1;
        shell.draw();
        assert_eq!(shell.v.hit(640, 70).unwrap().1, Action::AddDesktop);
        assert_eq!(shell.v.hit(760, 70).unwrap().1, Action::Add);
        shell.apply(Action::AddDesktop);
        shell.apply(Action::AddDesktop);
        assert_eq!(shell.v.s.pins, [apps::desktop_item()]);
        assert_eq!(shell.v.selected, 1);
        shell.draw();
        assert!(!shell.v.hits.iter().any(|(_, a)| *a == Action::AddDesktop));
        assert!(shell.v.hit(640, 70).is_none());
        shell.apply(Action::Remove);
        shell.apply(Action::Confirm);
        assert!(shell.v.s.pins.is_empty());
        shell.apply(Action::Pin(0));
        assert_eq!(shell.v.s.pins, [apps::desktop_item()]);

        shell.apply(Action::Page(4));
        shell.apply(Action::LibraryMode(LibraryMode::Manage));
        shell.draw();
        assert_eq!(shell.v.hit(295, 175).unwrap().1, Action::Forget(0));
        shell.apply(Action::Forget(0));
        shell.apply(Action::Cancel);
        assert!(shell.v.s.removed.is_empty());
        shell.apply(Action::Forget(0));
        shell.draw();
        assert_eq!(shell.v.hit(640, 398).unwrap().1, Action::Confirm);
        assert_eq!(shell.v.focus, Some(Action::Cancel));
        assert_eq!(shell.v.hits.len(), 3);
        assert_eq!(shell.v.hit(355, 406).unwrap().1, Action::SkipPrompt);
        shell.v.tab(false);
        assert_eq!(shell.v.focus, Some(Action::Confirm));
        assert!(shell.route(&key(VK_RETURN)));
        shell.v.catalog();
        assert!(!shell.v.library.iter().any(apps::is_desktop_toggle));
        assert_eq!(shell.v.s.pins, [apps::desktop_item()]);
        shell.apply(Action::LibraryMode(LibraryMode::Removed));
        assert_eq!(shell.v.library.len(), 1);
        shell.apply(Action::Recover(0));
        shell.apply(Action::LibraryMode(LibraryMode::Browse));
        assert_eq!(shell.v.library[0], apps::desktop_item());
        assert!(shell.v.s.removed.is_empty());
        let pins = shell.v.s.pins.clone();
        shell.apply(Action::Page(2));
        shell.draw();
        assert_eq!(shell.v.hit(756, 70).unwrap().1, Action::ImportClock);
        let (track, action) = shell.v.hit(520, 450).unwrap();
        assert_eq!(action, Action::Slider(Slide::ClockTransparency));
        assert_eq!(
            shell.v.hit(520, 410).unwrap().1,
            Action::Slider(Slide::Scale)
        );
        let scale = shell.v.s.scale;
        shell.drag = Some(Drag::Slider(
            Slide::ClockTransparency,
            track,
            track.0,
            track.0 as f32,
        ));
        shell.dragging(track.0 + track.2 / 2, 450);
        assert_eq!((shell.v.s.clock_transparency, shell.v.s.scale), (50, scale));
        shell.end_drag();
        shell.v.focus = Some(action);
        for (k, value) in [(VK_RIGHT, 51), (VK_END, 100), (VK_LEFT, 99), (VK_HOME, 0)] {
            assert!(shell.route(&key(k)));
            assert_eq!(shell.v.s.clock_transparency, value);
        }
        shell.v.focus = None;
        shell.apply(Action::Style(3));
        assert_eq!(shell.v.clock_skin.as_ref().unwrap().name, "晴笺");
        let root = std::env::current_dir().unwrap();
        shell.drop_file(
            root.join("时钟皮肤").join("月笺.json").to_str().unwrap(),
            530,
            200,
        );
        assert_eq!(shell.v.s.style, 4);
        let original = shell.v.s.clock_source.clone();
        shell.drop_file(root.join("Cargo.toml").to_str().unwrap(), 530, 200);
        assert_eq!(shell.v.s.clock_source, original);
        assert_eq!(shell.v.s.pins, pins);
        for (slot, name) in [(1, "霜棱"), (3, "晴笺")] {
            shell.apply(Action::Style(slot));
            assert_eq!(shell.v.clock_skin.as_ref().unwrap().name, name);
            assert_eq!(shell.v.s.clock_source, original);
            let restored = View::new(shell.v.s.clone(), Image::new(1, 1));
            assert_eq!(restored.clock_skin.as_ref().unwrap().name, name);
        }
        shell.apply(Action::Style(2));
        assert!(shell.v.clock_skin.is_none());
        shell.apply(Action::Style(4));
        assert_eq!(shell.v.clock_skin.as_ref().unwrap().name, "月笺");
        assert!(!visible(shell.clock));

        // End-to-end scan on this installation, with persistence disabled.
        assert!(!shell.write_ok);
        shell.v.s = Settings::load().0;
        shell.v.s.enabled = false;
        shell.apply(Action::Page(4));
        let pins = shell.v.s.pins.clone();
        let before = shell.v.library.clone();
        let mut added = 0;
        for pass in 0..2 {
            shell.draw();
            assert_eq!(shell.v.hit(784, 70).unwrap().1, Action::Scan);
            let start = Instant::now();
            shell.apply(Action::Scan);
            shell.draw();
            assert!(shell.v.scanning);
            assert!(shell.v.hit(784, 70).is_none());
            while !shell.finish_scan() {
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!shell.v.scanning);
            if pass == 0 {
                added = shell.v.library.len() - before.len();
                if added > 0 {
                    assert_eq!(shell.v.batch, before.len() / PER_PAGE);
                }
                println!(
                    "Discovery: {} originals, {} additions, {:?}",
                    before.len(),
                    added,
                    start.elapsed()
                );
            }
            assert_eq!(shell.v.s.pins, pins);
            assert_eq!(shell.v.library.len(), before.len() + added);
            assert!(shell.v.library.starts_with(&before));
            let result = shell.v.library.clone();
            shell.v.catalog();
            assert_eq!(shell.v.library, result);
        }
        assert!(!visible(shell.main));
        check_removal_flow(&mut shell);
    }

    fn check_removal_flow(shell: &mut Shell) {
        assert!(!shell.write_ok);
        shell.v.batch = 0;
        shell.v.s.confirm_removal = true;
        shell.v.hint.clear();
        // Exercise the real grid in memory, without launching or writing settings.
        if shell.v.library.len() >= 5 {
            shell.apply(Action::LibraryMode(LibraryMode::Multi));
            for i in [0, 2, 4] {
                shell.apply(Action::SelectApp(i));
            }
            assert!(shell.v.render(1.25).img.save("target/debug/multi.png"));
            shell.apply(Action::ForgetSelected);
            shell.apply(Action::SkipPrompt);
            assert!(shell.v.render(1.0).img.save("target/debug/prompt.png"));
            shell.apply(Action::Cancel);
            shell.apply(Action::LibraryMode(LibraryMode::Browse));
        }
        let items: Vec<_> = (0..PER_PAGE + 2)
            .map(|i| App {
                name: "相同名称".into(),
                path: format!(r"C:\Example\{i}\app.lnk"),
                target: r"C:\Example\app.exe".into(),
            })
            .collect();
        shell.v.library = items.clone();
        shell.v.s.removed.clear();
        shell.v.s.pins = vec![items[0].clone()];
        shell.v.batch = 1;
        shell.draw();
        assert_eq!(
            shell.v.hit(858, 71).unwrap().1,
            Action::LibraryMode(LibraryMode::Multi)
        );
        shell.apply(Action::LibraryMode(LibraryMode::Multi));
        shell.draw();
        assert_eq!(shell.v.batch, 1);
        assert!(shell.v.hit(935, 70).is_none());
        assert_eq!(
            shell.v.hit(295, 175).unwrap().1,
            Action::SelectApp(PER_PAGE)
        );
        shell.apply(Action::SelectPage);
        assert_eq!(shell.v.marked.len(), 2);
        shell.apply(Action::SelectPage);
        assert!(shell.v.marked.is_empty());
        shell.apply(Action::SelectPage);
        shell.apply(Action::List(-1));
        shell.draw();
        shell.apply(Action::SelectPage);
        assert_eq!(shell.v.marked.len(), items.len());
        shell.apply(Action::ClearSelection);
        shell.apply(Action::ForgetSelected);
        assert!(shell.v.dialog.is_none());
        shell.apply(Action::SelectApp(0));
        shell.apply(Action::SelectApp(1));
        shell.apply(Action::SelectApp(1));
        shell.apply(Action::List(1));
        shell.draw();
        shell.apply(Action::SelectPage);
        assert_eq!(shell.v.marked.len(), 3);
        shell.apply(Action::ForgetSelected);
        shell.apply(Action::SkipPrompt);
        shell.apply(Action::Cancel);
        assert!(shell.v.s.confirm_removal);
        assert!(shell.v.s.removed.is_empty());
        assert_eq!(shell.v.marked.len(), 3);
        let hwnd = shell.main;
        let key = move |k: u16| MSG {
            hwnd,
            message: WM_KEYDOWN,
            wParam: k as usize,
            ..MSG::default()
        };
        assert!(shell.route(&key(VK_DELETE)));
        assert!(shell.v.dialog.is_some());
        shell.apply(Action::SkipPrompt);
        shell.v.library.swap(0, 1);
        shell.apply(Action::Confirm);
        assert!(!shell.v.s.confirm_removal);
        assert_eq!(shell.v.batch, 0);
        assert_eq!(shell.v.library, items[1..PER_PAGE]);
        assert_eq!(shell.v.s.removed.len(), 3);
        assert_eq!(shell.v.s.pins, [items[0].clone()]);
        assert!(shell.v.marked.is_empty());
        assert_eq!(shell.v.library_mode, LibraryMode::Browse);

        shell.apply(Action::Forget(0));
        assert!(shell.v.dialog.is_none());
        assert_eq!(shell.v.s.removed.len(), 4);
        shell.apply(Action::LibraryMode(LibraryMode::Multi));
        shell.apply(Action::SelectApp(0));
        assert!(shell.route(&key(VK_ESCAPE)));
        assert_eq!(shell.v.library_mode, LibraryMode::Browse);
        assert!(shell.v.marked.is_empty());
        shell.apply(Action::LibraryMode(LibraryMode::Multi));
        shell.apply(Action::SelectPage);
        shell.apply(Action::ForgetSelected);
        assert!(shell.v.library.is_empty());
        assert_eq!(shell.v.s.removed.len(), items.len());
        assert!(shell.v.dialog.is_none());
        shell.apply(Action::LibraryMode(LibraryMode::Removed));
        shell.draw();
        assert_eq!(
            shell.v.hit(820, 70).unwrap().1,
            Action::Toggle(Key::ConfirmRemoval)
        );
        shell.apply(Action::Toggle(Key::ConfirmRemoval));
        assert!(shell.v.s.confirm_removal);
        shell.apply(Action::Recover(0));
        assert_eq!(shell.v.s.removed.len(), items.len() - 1);
        shell.apply(Action::LibraryMode(LibraryMode::Browse));
        shell.apply(Action::Forget(0));
        assert!(shell.v.dialog.is_some());
        assert!(!visible(shell.main));
    }
}
