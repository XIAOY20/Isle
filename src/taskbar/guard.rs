//! TranslucentTB 2026.4 的经典任务栏组件。协议见上游
//! ExplorerHooks/swcadetour.cpp 和 Common/constants.hpp。
//! 仅同步拒绝当前任务栏的背景替换。回调中不读写材质，也不等待主界面。
use super::{bars, Bar};
use std::{
    cell::OnceCell,
    env,
    fs::File,
    io::Read,
    mem::{size_of, transmute},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    ptr::{null, null_mut},
    sync::mpsc,
    thread::{self, JoinHandle},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, FreeLibrary, HMODULE, HWND},
        Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
        Storage::FileSystem::FILE_SHARE_READ,
        System::{
            LibraryLoader::{
                GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
            },
            SystemInformation::{GetSystemWindowsDirectoryW, GetVersionExW, OSVERSIONINFOW},
            Threading::{
                GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::WindowsAndMessaging::*,
    },
};

const WORKER: *const u16 = w!("TTB_WorkerWindow");
const REQUEST: *const u16 = w!("TTBHook_RequestAttributeRefresh");
pub(super) enum Library {
    Hooks,
    Tap,
}

impl Library {
    fn spec(&self) -> (&'static str, usize, [u8; 32]) {
        match self {
            Self::Hooks => (
                "ExplorerHooks.dll",
                209_160,
                [
                    0x9a, 0xfe, 0xbe, 0x70, 0x4d, 0x11, 0x8e, 0xba, 0x5d, 0xd8, 0x42, 0x72, 0x05,
                    0xfb, 0xf3, 0x10, 0x9c, 0x59, 0x3c, 0x54, 0xca, 0xca, 0xbd, 0x70, 0x33, 0x7d,
                    0x9d, 0xed, 0x75, 0xcd, 0xd6, 0xb2,
                ],
            ),
            Self::Tap => (
                "ExplorerTAP.dll",
                575_920,
                [
                    0xee, 0x40, 0x51, 0xd9, 0xe1, 0x80, 0x5d, 0xc9, 0xb9, 0x40, 0xca, 0xa7, 0x78,
                    0x16, 0x42, 0x3f, 0x9c, 0xba, 0x31, 0xa9, 0xf9, 0xb5, 0xea, 0x51, 0xdb, 0x84,
                    0x04, 0x05, 0xd3, 0x65, 0xd1, 0x9c,
                ],
            ),
        }
    }

    fn verified(&self, bytes: &[u8]) -> bool {
        let (_, size, expected) = self.spec();
        let mut digest = [0; 32];
        bytes.len() == size
            && unsafe {
                BCryptHash(
                    BCRYPT_SHA256_ALG_HANDLE,
                    null(),
                    0,
                    bytes.as_ptr(),
                    size as u32,
                    digest.as_mut_ptr(),
                    32,
                ) == 0
            }
            && digest == expected
    }
}

pub(super) fn build() -> u32 {
    unsafe {
        let mut v = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        if GetVersionExW(&mut v) != 0 && v.dwMajorVersion == 10 {
            v.dwBuildNumber
        } else {
            0
        }
    }
}

pub(super) fn supported_shell(pid: u32) -> bool {
    unsafe {
        let mut buf = [0u16; 1024];
        let n = GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) as usize;
        if n == 0 || n >= buf.len() {
            return false;
        }
        let expected = format!(r"{}\explorer.exe", String::from_utf16_lossy(&buf[..n]));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        ok != 0 && String::from_utf16_lossy(&buf[..len as usize]).eq_ignore_ascii_case(&expected)
    }
}

// Keep the verified file open without write/delete sharing throughout use.
pub(super) struct Component {
    _file: File,
    pub(super) module: HMODULE,
    registration: HHOOK,
}

impl Component {
    pub(super) fn open(library: Library) -> Result<Self, &'static str> {
        let (name, size, _) = library.spec();
        const MISSING: &str = "缺少任务栏组件，请从完整的岚屿目录启动。";
        let path = env::current_exe()
            .map_err(|_| MISSING)?
            .with_file_name(name);
        let mut file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .map_err(|_| MISSING)?;
        let mut data = Vec::with_capacity(size);
        if (&mut file)
            .take((size + 1) as u64)
            .read_to_end(&mut data)
            .is_err()
            || !library.verified(&data)
        {
            return Err("任务栏组件校验失败，已停止加载");
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let module =
            unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return Err("无法加载任务栏组件");
        }
        Ok(Self {
            _file: file,
            module,
            registration: null_mut(),
        })
    }

    fn register(&mut self, live: &[Bar]) -> Result<(), &'static str> {
        // The upstream component is process-scoped. The primary classic
        // taskbar owns the registration for its Explorer instance.
        let primary = live.first().ok_or("等待任务栏就绪")?;
        if !supported_shell(primary.pid)
            || bars().as_deref().ok() != Some(live)
            || super::backend(*primary) != Ok(super::Backend::Classic)
        {
            return Err("未检测到支持的经典任务栏");
        }
        unsafe {
            let entry = GetProcAddress(self.module, c"InjectExplorerHook".as_ptr().cast())
                .ok_or("任务栏组件版本不兼容")?;
            type RegisterTaskbar = unsafe extern "system" fn(HWND) -> HHOOK;
            let register =
                transmute::<unsafe extern "system" fn() -> isize, RegisterTaskbar>(entry);
            self.registration = register(primary.handle as HWND);
        }
        if self.registration.is_null() {
            return Err("无法接管当前资源管理器的任务栏");
        }
        Ok(())
    }
}

impl Drop for Component {
    fn drop(&mut self) {
        unsafe {
            if !self.registration.is_null() {
                UnhookWindowsHookEx(self.registration);
            }
            FreeLibrary(self.module);
        }
    }
}

struct Binding {
    request: u32,
    live: Vec<Bar>,
}

impl Binding {
    fn accepts(&self, hwnd: HWND) -> bool {
        let Some(bar) = self.live.iter().find(|b| b.handle == hwnd as usize) else {
            return false;
        };
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        thread != 0 && thread == bar.thread && pid == bar.pid
    }
}

thread_local! {
    static BINDING: OnceCell<Binding> = const { OnceCell::new() };
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg >= 0xc000 {
        // Returning 1 makes the original component skip Explorer's proposed
        // change *before* it is committed. Never queue a subsequent repaint.
        return BINDING.with(|cell| {
            cell.get()
                .is_some_and(|b| msg == b.request && wp == 0 && b.accepts(lp as HWND))
        }) as isize;
    }
    if msg == WM_CLOSE {
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

// Explorer gives the response window 100 ms. Keep all UI, I/O and settings
// work off this thread, including when a file picker is open.
fn respond(live: Vec<Bar>, ready: mpsc::Sender<u32>) {
    unsafe {
        let request = RegisterWindowMessageW(REQUEST);
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: WORKER,
            lpfnWndProc: Some(procedure),
            ..Default::default()
        };
        if request == 0 || RegisterClassW(&class) == 0 {
            return;
        }
        BINDING.with(|cell| {
            let _ = cell.set(Binding { request, live });
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            WORKER,
            WORKER,
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if !hwnd.is_null() {
            if FindWindowW(WORKER, WORKER) == hwnd && ready.send(GetCurrentThreadId()).is_ok() {
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&msg);
                }
            }
            DestroyWindow(hwnd);
        }
        UnregisterClassW(WORKER, instance);
    }
}

pub(super) struct Guard {
    live: Vec<Bar>,
    thread_id: u32,
    responder: Option<JoinHandle<()>>,
    component: Component,
}

impl Guard {
    pub(super) fn covers(&self, live: &[Bar]) -> bool {
        self.live == live
    }

    pub(super) fn start(live: &[Bar]) -> Result<Self, &'static str> {
        const FAILED: &str = "无法启动任务栏响应窗口";
        if unsafe { !FindWindowW(WORKER, WORKER).is_null() } {
            return Err("已有其他程序接管任务栏");
        }
        let component = Component::open(Library::Hooks)?;
        let targets = live.to_vec();
        let (ready, rx) = mpsc::channel();
        let responder = thread::Builder::new()
            .name("Isle taskbar".into())
            .spawn(move || respond(targets, ready))
            .map_err(|_| FAILED)?;
        let thread_id = rx.recv().map_err(|_| FAILED)?;
        let mut guard = Self {
            live: live.to_vec(),
            thread_id,
            responder: Some(responder),
            component,
        };
        guard.component.register(live)?;
        Ok(guard)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0 {
            if let Some(thread) = self.responder.take() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_release_and_tamper_rejection() {
        for lib in [Library::Hooks, Library::Tap] {
            let (name, size, _) = lib.spec();
            let mut data = std::fs::read(name).unwrap();
            assert!(lib.verified(&data));
            data[size - 1] ^= 1;
            assert!(!lib.verified(&data));
            assert!(!lib.verified(&data[..size - 1]));
        }
    }

    #[test]
    fn response_only_for_exact_live_window() {
        let hwnd = unsafe { GetShellWindow() };
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        assert_ne!(thread, 0);
        let mut binding = Binding {
            request: 0xc001,
            live: vec![Bar {
                handle: hwnd as usize,
                thread,
                pid,
            }],
        };
        assert!(binding.accepts(hwnd));
        assert!(!binding.accepts(null_mut()));
        binding.live[0].pid = 0;
        assert!(!binding.accepts(hwnd));
        binding.live[0].pid = pid;
        binding.live[0].thread = 0;
        assert!(!binding.accepts(hwnd));
    }
}
