use std::mem::size_of;
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::*,
};
// Only check for the active taskbar plug-in in its host. No configuration
// files are needed, and running an unrelated clock skin is harmless.
pub(super) fn taskbar_plugin_loaded(pid: u32) -> bool {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
        if snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        let mut valid = Module32FirstW(snapshot, &mut entry);
        let mut loaded = false;
        while valid != 0 {
            let end = entry
                .szModule
                .iter()
                .position(|u| *u == 0)
                .unwrap_or(entry.szModule.len());
            if String::from_utf16_lossy(&entry.szModule[..end])
                .eq_ignore_ascii_case("TranslucentTaskbar.dll")
            {
                loaded = true;
                break;
            }
            valid = Module32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        loaded
    }
}

pub(super) fn owns_taskbar(exe: &str, plugin_loaded: impl FnOnce() -> bool) -> bool {
    match exe.to_ascii_lowercase().as_str() {
        "trays.exe" | "translucenttb.exe" => true,
        "rainmeter.exe" => plugin_loaded(),
        _ => false,
    }
}

pub(crate) const CONFLICT: &str = "其他工具正在管理任务栏。退出冲突工具后，岚屿会自动接管。";

// 兼容性判断只返回占用状态，不把进程名称传给界面。
pub(super) fn check_conflicts() -> Result<bool, String> {
    let mut busy = false;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err("暂时无法检查任务栏冲突".into());
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut valid = Process32FirstW(snapshot, &mut entry);
        if valid == 0 {
            CloseHandle(snapshot);
            return Err("暂时无法检查任务栏冲突".into());
        }
        while valid != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|u| *u == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if owns_taskbar(&name, || taskbar_plugin_loaded(entry.th32ProcessID)) {
                busy = true;
                break;
            }
            valid = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    Ok(busy)
}

pub fn conflict_warning() -> String {
    match check_conflicts() {
        Ok(true) => CONFLICT.into(),
        Ok(false) => String::new(),
        Err(reason) => reason,
    }
}
