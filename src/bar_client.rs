//! Packaged edition. The optional taskbar utility has a plain text CLI.
//! This process uses Windows APIs for its own blur and never loads its DLLs.
#[path = "taskbar/conflicts.rs"]
mod conflicts;
pub use conflicts::conflict_warning;
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{channel, Receiver},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            SystemInformation::{GetVersionExW, OSVERSIONINFOW},
            Threading::{GetCurrentProcessId, CREATE_NO_WINDOW},
        },
        UI::WindowsAndMessaging::GetWindowThreadProcessId,
    },
};

fn build() -> u32 {
    let mut v = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    if unsafe { GetVersionExW(&mut v) } != 0 {
        v.dwBuildNumber
    } else {
        0
    }
}
pub fn modern_windows() -> bool {
    build() >= 22000
}
pub fn blur_background(hwnd: HWND, panel: bool) -> bool {
    #[repr(C)]
    struct Data {
        id: u32,
        value: *mut [u32; 4],
        bytes: usize,
    }
    type Set = unsafe extern "system" fn(HWND, *mut Data) -> i32;
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid != GetCurrentProcessId() {
            return false;
        }
        let Some(proc) = GetProcAddress(
            GetModuleHandleW(w!("user32.dll")),
            c"SetWindowCompositionAttribute".as_ptr().cast(),
        ) else {
            return false;
        };
        let set: Set = std::mem::transmute(proc);
        let mut policy = if panel && build() >= 22621 {
            [4, 2, 0x0114171e, 0]
        } else {
            [3, 0, 0, 0]
        };
        set(
            hwnd,
            &mut Data {
                id: 19,
                value: &mut policy,
                bytes: 16,
            },
        ) != 0
    }
}

const LOST: &str = "任务栏工具不可用，请退出岚屿并重新运行完整安装包。";
struct Session {
    child: Child,
    input: ChildStdin,
    output: Receiver<String>,
}
impl Session {
    fn open() -> std::io::Result<Self> {
        let path = std::env::current_exe()?.with_file_name("BarTool.exe");
        let mut child = Command::new(path)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, output) = channel();
        std::thread::Builder::new()
            .name("Taskbar status".into())
            .spawn(move || {
                for line in reader.lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            child,
            input,
            output,
        })
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = writeln!(self.input, "quit");
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(650)
            && matches!(self.child.try_wait(), Ok(None))
        {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[derive(Default)]
pub struct Taskbar {
    session: Option<Session>,
    pending: bool,
}
impl Taskbar {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&mut self, mode: u8, tint: u8) -> Result<(), String> {
        let verb = match mode {
            0 => {
                self.restore();
                return Ok(());
            }
            1 => "clear",
            2 => "blur",
            _ => return Err("未知任务栏模式".into()),
        };
        if self.session.is_none() {
            self.session = Some(Session::open().map_err(|_| LOST)?)
        }
        let session = self.session.as_mut().unwrap();
        if writeln!(session.input, "{} {}", verb, tint.min(100)).is_err() {
            self.restore();
            return Err(LOST.into());
        }
        self.pending = true;
        Ok(())
    }
    pub fn pending(&self) -> bool {
        self.pending
    }
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        let session = self.session.as_mut()?;
        if session.child.try_wait().ok().flatten().is_some() {
            self.restore();
            return Some(Err(LOST.into()));
        }
        let line = session.output.try_iter().last()?;
        self.pending = false;
        Some(if line == "ok" {
            Ok(())
        } else {
            Err(line.strip_prefix("error ").unwrap_or(LOST).into())
        })
    }
    pub fn conflict_change(&mut self) -> Option<Result<(), String>> {
        self.poll()
    }
    pub fn restore(&mut self) {
        self.pending = false;
        self.session = None;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn off_never_starts_an_external_program() {
        let mut bar = super::Taskbar::new();
        assert!(bar.set(5, 0).is_err());
        assert_eq!(bar.set(0, 0), Ok(()));
        assert!(bar.session.is_none() && !bar.pending());
    }
}
