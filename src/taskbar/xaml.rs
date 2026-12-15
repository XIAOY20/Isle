//! Windows 11 原生 XAML 任务栏。只调用已校验的 TranslucentTB 2026.4
//! ExplorerTAP 公开入口及 ITaskbarAppearanceService.idl 的外观方法。
use super::{backend, bars, check_conflicts, guard, Accent, Backend, Bar, CONFLICT};
use std::{
    ffi::c_void,
    mem::transmute,
    ptr::{null, null_mut},
    sync::mpsc,
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
            LibraryLoader::GetProcAddress,
        },
    },
};

type Target = Option<(Vec<Bar>, Accent)>;
type Status = Result<(), &'static str>;
type Job = (Target, mpsc::Sender<Option<Status>>);
const FAILED: &str = "Windows 11 任务栏服务不可用，请重新开启任务栏。";
const IID: GUID = GUID::from_u128(0x5bcf9150_c28a_4ef2_913c_4c3ea2f5ead0);

#[repr(C)]
struct Methods {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    appearance: unsafe extern "system" fn(*mut c_void, HWND, i32, u32) -> i32,
    blur: unsafe extern "system" fn(*mut c_void, HWND, u32, f32) -> i32,
    reset_one: usize,
    border: unsafe extern "system" fn(*mut c_void, HWND, i32) -> i32,
    reset: unsafe extern "system" fn(*mut c_void) -> i32,
    watch: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}

struct Service {
    ptr: *mut c_void,
    pid: u32,
    changed: bool,
}

impl Service {
    fn methods(&self) -> &Methods {
        unsafe { &**(self.ptr as *const *const Methods) }
    }

    fn connect(dll: &guard::Component, primary: Bar) -> Result<Self, &'static str> {
        if !guard::supported_shell(primary.pid)
            || bars().ok().and_then(|v| v.first().copied()) != Some(primary)
            || backend(primary) != Ok(Backend::Xaml)
        {
            return Err("Windows 11 任务栏已更换，请重新开启。");
        }
        if check_conflicts() != Ok(false) {
            return Err(CONFLICT);
        }
        unsafe {
            type Connect = unsafe extern "system" fn(HWND, *const GUID, *mut *mut c_void) -> i32;
            let entry =
                GetProcAddress(dll.module, c"InjectExplorerTAP".as_ptr().cast()).ok_or(FAILED)?;
            let connect = transmute::<unsafe extern "system" fn() -> isize, Connect>(entry);
            let mut ptr = null_mut();
            let hr = connect(primary.handle as HWND, &IID, &mut ptr);
            match hr as u32 {
                0x80070666 => return Err("任务栏组件版本冲突，请注销后重试。"),
                0x80070102 => return Err("Windows 11 任务栏响应超时，请稍后重新开启。"),
                _ if hr < 0 || ptr.is_null() => return Err(FAILED),
                _ => {}
            }
            let service = Self {
                ptr,
                pid: primary.pid,
                changed: false,
            };
            if (service.methods().watch)(ptr, std::process::id()) < 0 {
                return Err("无法登记退出恢复，已保留 Windows 任务栏。");
            }
            Ok(service)
        }
    }

    fn apply(&mut self, live: &[Bar], want: Accent) -> Status {
        if bars().as_deref().ok() != Some(live) || backend(live[0]) != Ok(Backend::Xaml) {
            return Err("任务栏已重建，等待重新连接。");
        }
        self.paint(live, want)
    }

    fn paint(&mut self, live: &[Bar], want: Accent) -> Status {
        self.changed = true;
        let m = self.methods();
        for bar in live {
            let hwnd = bar.handle as HWND;
            unsafe {
                let hr = if want.state == 3 {
                    (m.blur)(self.ptr, hwnd, want.abgr, 9.0)
                } else {
                    // TaskbarBrush::SolidColor = 1. ABGR = 0 removes the fill.
                    (m.appearance)(self.ptr, hwnd, 1, want.abgr)
                };
                if hr < 0 || (m.border)(self.ptr, hwnd, 0) < 0 {
                    return Err("无法设置 Windows 11 任务栏材质。");
                }
            }
        }
        Ok(())
    }

    fn restore(&mut self) -> Status {
        if self.changed && unsafe { (self.methods().reset)(self.ptr) } < 0 {
            return Err("未能恢复 Windows 11 任务栏。");
        }
        self.changed = false;
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.restore();
        unsafe {
            (self.methods().release)(self.ptr);
        }
    }
}

// The upstream connection can wait 35 seconds. Keep COM, the registered
// proxy DLL and all calls on one worker. Never block the UI on a connection.
fn run(rx: mpsc::Receiver<Job>) {
    let dll = guard::Component::open(guard::Library::Tap);
    let init = unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) };
    let mut service: Option<Service> = None;
    while let Ok(mut job) = rx.recv() {
        while let Ok(next) = rx.try_recv() {
            job = next;
        }
        let (target, reply) = job;
        let result = (|| {
            let Some((live, want)) = target else {
                return service.take().map_or(Ok(()), |mut s| s.restore());
            };
            if init < 0 {
                return Err(FAILED);
            }
            if service.as_ref().is_none_or(|s| s.pid != live[0].pid) {
                service = None;
                let component = dll.as_ref().map_err(|e| *e)?;
                service = Some(Service::connect(component, live[0])?);
            }
            // Discard a superseded request, including a pause during startup.
            if reply.send(None).is_err() {
                return Ok(());
            }
            if check_conflicts() != Ok(false) {
                return Err(CONFLICT);
            }
            service.as_mut().ok_or(FAILED)?.apply(&live, want)
        })();
        if result.is_err() {
            service = None;
        }
        let _ = reply.send(Some(result));
    }
    drop(service);
    if init >= 0 {
        unsafe {
            CoUninitialize();
        }
    }
}

#[derive(Default)]
pub(super) struct Worker {
    sender: Option<mpsc::Sender<Job>>,
    reply: Option<mpsc::Receiver<Option<Status>>>,
    target: Target,
}
impl Worker {
    pub(super) fn active(&self) -> bool {
        self.target.is_some()
    }
    pub(super) fn pending(&self) -> bool {
        self.reply.is_some()
    }

    pub(super) fn set(&mut self, target: Target) -> Result<(), String> {
        if target == self.target {
            return Ok(());
        }
        if self.sender.is_none() {
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("Isle XAML".into())
                .spawn(move || run(rx))
                .map_err(|_| FAILED)?;
            self.sender = Some(tx);
        }
        let (tx, rx) = mpsc::channel();
        self.reply = Some(rx);
        self.sender
            .as_ref()
            .ok_or(FAILED)?
            .send((target.clone(), tx))
            .map_err(|_| FAILED)?;
        self.target = target;
        Ok(())
    }

    pub(super) fn poll(&mut self) -> Option<Result<(), String>> {
        let rx = self.reply.as_ref()?;
        let result = match rx.try_recv() {
            Ok(None) => return self.poll(),
            Ok(Some(status)) => status.map_err(String::from),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err(FAILED.into()),
        };
        self.reply = None;
        if result.is_err() {
            self.target = None;
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::desired;
    use super::*;
    use std::cell::RefCell;

    thread_local! { static CALLS: RefCell<Vec<(usize,u32,i32)>> = const { RefCell::new(Vec::new()) }; }
    unsafe extern "system" fn release(_: *mut c_void) -> u32 {
        0
    }
    unsafe extern "system" fn fill(_: *mut c_void, h: HWND, brush: i32, color: u32) -> i32 {
        CALLS.with_borrow_mut(|v| v.push((h as usize, color, brush)));
        0
    }
    unsafe extern "system" fn blur(_: *mut c_void, h: HWND, color: u32, radius: f32) -> i32 {
        CALLS.with_borrow_mut(|v| v.push((h as usize, color, radius as i32)));
        0
    }
    unsafe extern "system" fn border(_: *mut c_void, h: HWND, show: i32) -> i32 {
        CALLS.with_borrow_mut(|v| v.push((h as usize, 0, show)));
        0
    }
    unsafe extern "system" fn reset(_: *mut c_void) -> i32 {
        CALLS.with_borrow_mut(|v| v.push((0, 0, -1)));
        0
    }
    unsafe extern "system" fn watch(_: *mut c_void, _: u32) -> i32 {
        0
    }

    #[test]
    fn xaml_interface_sets_both_bars_and_restores_once() {
        let methods = Methods {
            query: 0,
            add_ref: 0,
            release,
            appearance: fill,
            blur,
            reset_one: 0,
            border,
            reset,
            watch,
        };
        let mut table = &methods as *const Methods;
        let mut service = Service {
            ptr: (&raw mut table).cast(),
            pid: 1,
            changed: false,
        };
        let bars = [1, 2].map(|handle| Bar {
            handle,
            pid: 1,
            thread: 1,
        });
        service
            .paint(&bars, desired(1, 0).unwrap().unwrap())
            .unwrap();
        service
            .paint(&bars, desired(2, 50).unwrap().unwrap())
            .unwrap();
        service.restore().unwrap();
        drop(service);
        assert_eq!(
            CALLS.take(),
            [
                (1, 0, 1),
                (1, 0, 0),
                (2, 0, 1),
                (2, 0, 0),
                (1, 0x80251c16, 9),
                (1, 0, 0),
                (2, 0x80251c16, 9),
                (2, 0, 0),
                (0, 0, -1)
            ]
        );
    }
}
