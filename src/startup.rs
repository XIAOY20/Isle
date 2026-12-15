//! 当前用户的登录启动项。开关以系统实际状态为准，不在 settings.json 中存第二份。
mod scheduler;
use crate::canvas::wide;
use std::{env, mem::size_of_val, path::Path, ptr::null_mut};
use windows_sys::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{
            CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, E_ACCESSDENIED,
            WAIT_OBJECT_0,
        },
        System::Registry::*,
    },
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVAL: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("岚屿");
const READ_ERROR: &str = "无法读取岚屿的登录启动项，请检查 Windows 启动应用设置。";

fn command(exe: &Path) -> Result<Vec<u16>, &'static str> {
    let path = exe.to_str().ok_or("程序路径包含无效字符。")?;
    if !exe.is_absolute() || path.contains(['"', '\0']) {
        return Err("程序路径无效，未设置开机自启。");
    }
    let cmd = wide(&format!("\"{path}\" --autostart"));
    // Run accepts at most 260 characters, excluding the terminating NUL.
    if cmd.len() > 261 {
        return Err("程序路径过长，请将岚屿移到较短的路径。");
    }
    Ok(cmd)
}

fn current_command() -> Result<Vec<u16>, &'static str> {
    command(&env::current_exe().map_err(|_| "无法定位岚屿程序。")?)
}

fn read(key: PCWSTR, kind: u32) -> Result<Option<Vec<u16>>, &'static str> {
    read_value(key, NAME, kind)
}

fn read_value(key: PCWSTR, name: PCWSTR, kind: u32) -> Result<Option<Vec<u16>>, &'static str> {
    let mut buf = [0u16; 261];
    let mut bytes = size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            kind | RRF_NOEXPAND,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        ERROR_SUCCESS if bytes % 2 == 0 => Ok(Some(buf[..bytes as usize / 2].to_vec())),
        _ => Err(READ_ERROR),
    }
}

// One local breadcrumb. Never store account names, launch paths or arguments.
// Manual launches must preserve it so a failed login remains diagnosable.
const DIAGNOSTICS: PCWSTR = w!("Software\\IsleDesktop");
const LAST_LOGIN: PCWSTR = w!("LastLogin");

pub fn report(stage: &str) {
    let t = crate::ui::local();
    let text = wide(&format!(
        "{:02}-{:02} {:02}:{:02}:{:02}  {stage}",
        t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    ));
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            DIAGNOSTICS,
            LAST_LOGIN,
            REG_SZ,
            text.as_ptr().cast(),
            size_of_val(text.as_slice()) as u32,
        );
    }
}

pub fn last_login() -> String {
    match read_value(DIAGNOSTICS, LAST_LOGIN, RRF_RT_REG_SZ) {
        Ok(Some(value)) => {
            let text = String::from_utf16_lossy(&value);
            format!("最近自启  {}", text.trim_end_matches('\0'))
        }
        Ok(None) => "本版还没有收到自启请求。重启登录后可在这里查看结果。".into(),
        Err(_) => "无法读取最近一次自启记录。".into(),
    }
}

fn owned(value: Option<&[u16]>, expected: &[u16]) -> Result<bool, &'static str> {
    match value {
        None => Ok(false),
        Some(v) if v == expected => Ok(true),
        Some(_) => Err("已有同名启动项指向其他位置，已保留原项。"),
    }
}

// Task Manager's approval format is undocumented. Never write it or assume
// an unfamiliar value grants permission to start.
fn approved(value: Option<&[u16]>) -> Result<(), &'static str> {
    match value {
        None | Some([2 | 6, 0, ..]) => Ok(()),
        Some([3 | 7, 0, ..]) => Err("Windows 已禁用岚屿自启，请在任务管理器的启动应用中启用。"),
        _ => Err(READ_ERROR),
    }
}

// Respect the current account's "Do not process the legacy run list" policy.
// Registration may otherwise succeed even though Windows will ignore it.
fn regular_allowed() -> Result<(), &'static str> {
    approved(read(APPROVAL, RRF_RT_REG_BINARY)?.as_deref())?;
    let mut disabled = 0u32;
    let mut bytes = size_of_val(&disabled) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer"),
            w!("DisableCurrentUserRun"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut disabled).cast(),
            &mut bytes,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
        ERROR_SUCCESS if disabled == 0 => Ok(()),
        ERROR_SUCCESS => Err("系统策略已停用普通自启，请联系设备管理员。"),
        _ => Err(READ_ERROR),
    }
}

fn legacy_present() -> Result<bool, &'static str> {
    let Some(value) = read(RUN, RRF_RT_REG_SZ)? else {
        return Ok(false);
    };
    owned(Some(&value), &current_command()?)
}

fn failure(hr: i32) -> &'static str {
    match hr {
        scheduler::FOREIGN => "登录任务与当前程序不匹配，已保留原任务。",
        E_ACCESSDENIED => "Windows 未允许更改登录任务，请检查当前账户权限。",
        _ => "无法访问登录任务，请检查 Windows 任务计划程序。",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Regular,
    Quick,
}

impl Mode {
    pub fn enabled(self) -> bool {
        self != Self::Off
    }
}

pub fn status() -> Result<Mode, &'static str> {
    if legacy_present()? {
        regular_allowed()?;
        return Ok(Mode::Regular);
    }
    match task_status().map_err(failure)? {
        Some(true) => Ok(Mode::Quick),
        Some(false) => Err(DISABLED),
        None => Ok(Mode::Off),
    }
}

// Invoked only by a user-initiated switch. The helper accepts neither an
// executable path nor an arbitrary task definition, even when elevated.
pub fn configure_login(on: bool, expected_user: &str) -> bool {
    let Ok(id) = scheduler::sid() else {
        return false;
    };
    id == expected_user
        && scheduler::Login::open(&id)
            .and_then(|task| task.set(on))
            .is_ok()
}

const UNAVAILABLE: &str = "当前无法使用快速自启";
const DENIED: &str = "快速自启未获授权";
const DISABLED: &str = "Windows 已停用登录任务，请先在任务计划程序中检查岚屿。";
const CHANGED: &str = "启动项状态已变化，请重新检查。";

#[derive(Debug, PartialEq)]
pub enum ChangeError {
    OfferRegular(&'static str),
    Failed(&'static str),
}

impl From<&'static str> for ChangeError {
    fn from(msg: &'static str) -> Self {
        Self::Failed(msg)
    }
}

fn request_permission(on: bool, id: &str) -> Result<(), ChangeError> {
    use windows_sys::Win32::{
        System::Threading::{GetExitCodeProcess, WaitForSingleObject},
        UI::Shell::{
            ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        },
    };
    let exe = env::current_exe().map_err(|_| READ_ERROR)?;
    let file = wide(exe.to_str().ok_or(READ_ERROR)?);
    let mode = if on { "on" } else { "off" };
    let args = wide(&format!("--login-task-{mode} {id}"));
    let mut request = SHELLEXECUTEINFOW::default();
    request.cbSize = size_of_val(&request) as u32;
    request.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
    request.lpFile = file.as_ptr();
    request.lpVerb = w!("runas");
    request.lpParameters = args.as_ptr();
    unsafe {
        if ShellExecuteExW(&mut request) == 0 {
            return Err(if on {
                ChangeError::OfferRegular(DENIED)
            } else {
                ChangeError::Failed("登录任务未获授权，已保留原设置。")
            });
        }
        if request.hProcess.is_null() {
            return Err(CHANGED.into());
        }
        let mut code = 1;
        let done = WaitForSingleObject(request.hProcess, 5000) == WAIT_OBJECT_0
            && GetExitCodeProcess(request.hProcess, &mut code) != 0;
        CloseHandle(request.hProcess);
        helper_result(on, done.then_some(code))
    }
}

fn helper_result(on: bool, code: Option<u32>) -> Result<(), ChangeError> {
    match code {
        Some(0) => Ok(()),
        Some(1) if on => Err(ChangeError::OfferRegular(UNAVAILABLE)),
        _ => Err("未确认登录任务变更，请检查当前账户的自启状态。".into()),
    }
}

fn task_status() -> Result<Option<bool>, i32> {
    scheduler::Login::open(&scheduler::sid()?)?.status()
}

// This check runs both before offering ordinary startup and on confirmation.
// A disabled or foreign entry must never get a second route around it.
fn can_use_regular(status: Result<Option<bool>, i32>) -> Result<(), &'static str> {
    match status {
        Ok(Some(false)) => Err(DISABLED),
        Ok(Some(true)) => Err(CHANGED),
        Err(scheduler::FOREIGN) => Err(failure(scheduler::FOREIGN)),
        Ok(None) | Err(_) => Ok(()),
    }
}

fn check_regular() -> Result<Vec<u16>, &'static str> {
    regular_allowed()?;
    can_use_regular(task_status())?;
    let cmd = current_command()?;
    if owned(read(RUN, RRF_RT_REG_SZ)?.as_deref(), &cmd)? {
        return Err(CHANGED);
    }
    Ok(cmd)
}

// Invoked by the Windows 11 switch or after confirming the fallback dialog.
pub fn enable_regular() -> Result<Mode, ChangeError> {
    let cmd = check_regular()?;
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            REG_SZ,
            cmd.as_ptr().cast(),
            size_of_val(cmd.as_slice()) as u32,
        )
    };
    if status != ERROR_SUCCESS {
        return Err("Windows 未允许写入普通启动项，请检查账户权限或系统策略。".into());
    }
    if !legacy_present()? {
        return Err(CHANGED.into());
    }
    regular_allowed()?;
    Ok(Mode::Regular)
}

fn change_task(on: bool) -> Result<(), ChangeError> {
    let id = scheduler::sid().map_err(failure)?;
    let task = scheduler::Login::open(&id).map_err(|hr| {
        if on && hr != scheduler::FOREIGN {
            ChangeError::OfferRegular(UNAVAILABLE)
        } else {
            ChangeError::Failed(failure(hr))
        }
    })?;
    if on {
        match task.status() {
            Ok(Some(false)) => return Err(DISABLED.into()),
            Ok(Some(true)) => return Ok(()),
            Err(scheduler::FOREIGN) => return Err(failure(scheduler::FOREIGN).into()),
            Err(_) => return Err(ChangeError::OfferRegular(UNAVAILABLE)),
            Ok(None) => {}
        }
    }
    match task.set(on) {
        Ok(()) => {}
        // A standard account has no linked admin token. Elevating as another
        // account cannot configure this user's task, so don't ask for a password.
        Err(E_ACCESSDENIED) if has_linked_admin() => {
            if let Err(error) = request_permission(on, &id) {
                // A failed helper could still have created the task. Reconcile
                // its state before allowing any alternative registration.
                if on {
                    match task.status().map_err(failure)? {
                        Some(true) => return Ok(()),
                        Some(false) => return Err(DISABLED.into()),
                        None => {}
                    }
                }
                return Err(error);
            }
        }
        Err(hr) if on && hr != scheduler::FOREIGN && task.status() == Ok(None) => {
            return Err(ChangeError::OfferRegular(if hr == E_ACCESSDENIED {
                DENIED
            } else {
                UNAVAILABLE
            }));
        }
        Err(hr) => return Err(failure(hr).into()),
    }
    if task.status().map_err(failure)? != on.then_some(true) {
        return Err(CHANGED.into());
    }
    Ok(())
}

// Never migrate an existing task silently. Turning the switch off removes
// the registered entry; the next explicit enable uses the platform default.
fn preferred_mode(modern: bool, task: Result<Option<bool>, i32>) -> Result<Mode, ChangeError> {
    match task {
        Ok(Some(true)) => Ok(Mode::Quick),
        Ok(Some(false)) => Err(DISABLED.into()),
        Err(scheduler::FOREIGN) => Err(failure(scheduler::FOREIGN).into()),
        Err(_) => Err(ChangeError::OfferRegular(UNAVAILABLE)),
        Ok(None) if modern => Ok(Mode::Regular),
        Ok(None) => Ok(Mode::Quick),
    }
}

pub fn set(on: bool) -> Result<Mode, ChangeError> {
    if legacy_present()? {
        if on {
            return status().map_err(Into::into);
        }
        // Ordinary startup can also be turned off when the scheduler is down.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            return Err("普通启动项未能移除，请检查系统权限。".into());
        }
        if legacy_present()? || task_status() == Ok(Some(true)) {
            return Err(CHANGED.into());
        }
        return Ok(Mode::Off);
    }
    if !on {
        change_task(false)?;
        return Ok(Mode::Off);
    }
    approved(read(APPROVAL, RRF_RT_REG_BINARY)?.as_deref())?;
    let result = match preferred_mode(crate::taskbar::modern_windows(), task_status()) {
        Ok(Mode::Regular) => return enable_regular(),
        Ok(_) => change_task(true),
        Err(err) => Err(err),
    };
    match result {
        Err(ChangeError::OfferRegular(reason)) => {
            check_regular()?;
            Err(ChangeError::OfferRegular(reason))
        }
        result => result.map(|_| Mode::Quick),
    }
}

fn has_linked_admin() -> bool {
    use windows_sys::Win32::Security::{TokenElevationType, TokenElevationTypeLimited};
    token_value(TokenElevationType) == Ok(TokenElevationTypeLimited as u32)
}

fn token_value(class: i32) -> Result<u32, u32> {
    process_token_value(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() }, class)
}

fn process_token_value(process: windows_sys::Win32::Foundation::HANDLE, class: i32) -> Result<u32, u32> {
    use windows_sys::Win32::{
        Foundation::GetLastError,
        Security::{GetTokenInformation, TOKEN_QUERY},
        System::Threading::OpenProcessToken,
    };
    unsafe {
        let mut current = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut current) == 0 {
            return Err(GetLastError());
        }
        let mut len = 0;
        let mut value = 0u32;
        let ok = GetTokenInformation(current, class, (&raw mut value).cast(), 4, &mut len);
        let error = GetLastError();
        CloseHandle(current);
        if ok == 0 {
            Err(error)
        } else {
            Ok(value)
        }
    }
}

// An unsplit Administrator desktop has no lower shell token to hand off to.
// Never request elevation or accept a split, elevated token here.
fn same_default_desktop() -> bool {
    use windows_sys::Win32::{
        Security::{TokenElevation, TokenElevationType, TokenElevationTypeDefault},
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
    };
    let default = Ok(TokenElevationTypeDefault as u32);
    if token_value(TokenElevationType) != default {
        return false;
    }
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(GetShellWindow(), &mut pid) == 0 || pid == 0 {
            return false;
        }
        let shell = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if shell.is_null() {
            return false;
        }
        let matched = process_token_value(shell, TokenElevationType) == default
            && process_token_value(shell, TokenElevation) == Ok(1);
        CloseHandle(shell);
        matched
    }
}

pub fn standard_login(from_desktop: bool) -> Result<bool, u32> {
    use windows_sys::Win32::{Foundation::ERROR_ACCESS_DENIED, Security::TokenElevation};
    if token_value(TokenElevation)? == 0 || same_default_desktop() {
        return Ok(true);
    }
    if from_desktop {
        return Err(ERROR_ACCESS_DENIED);
    }
    scheduler::launch_from_desktop().map_err(|hr| hr as u32)?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_prefers_regular_without_overriding_existing_tasks() {
        assert_eq!(preferred_mode(true, Ok(None)), Ok(Mode::Regular));
        assert_eq!(preferred_mode(false, Ok(None)), Ok(Mode::Quick));
        for modern in [false, true] {
            assert_eq!(preferred_mode(modern, Ok(Some(true))), Ok(Mode::Quick));
            assert_eq!(preferred_mode(modern, Ok(Some(false))), Err(DISABLED.into()));
            assert!(matches!(
                preferred_mode(modern, Err(scheduler::FOREIGN)),
                Err(ChangeError::Failed(_))
            ));
            assert!(matches!(
                preferred_mode(modern, Err(E_ACCESSDENIED)),
                Err(ChangeError::OfferRegular(_))
            ));
        }
    }

    #[test]
    fn quoted_command_and_exact_ownership() {
        let cmd = command(Path::new(r"E:\我的 应用\岚屿.exe")).unwrap();
        assert_eq!(cmd, wide(r#""E:\我的 应用\岚屿.exe" --autostart"#));
        assert_eq!(owned(None, &cmd), Ok(false));
        assert_eq!(owned(Some(&cmd), &cmd), Ok(true));
        assert!(owned(Some(&wide(r#""D:\岚屿.exe" --autostart"#)), &cmd).is_err());
        assert!(command(Path::new("岚屿.exe")).is_err());
        assert!(command(Path::new(&format!(r"E:\{}\岚屿.exe", "长".repeat(250)))).is_err());
    }

    #[test]
    fn fallback_respects_existing_or_disabled_login_tasks() {
        assert_eq!(can_use_regular(Ok(None)), Ok(()));
        assert_eq!(can_use_regular(Err(E_ACCESSDENIED)), Ok(()));
        assert_eq!(can_use_regular(Ok(Some(false))), Err(DISABLED));
        assert_eq!(can_use_regular(Ok(Some(true))), Err(CHANGED));
        assert!(can_use_regular(Err(scheduler::FOREIGN)).is_err());
    }

    #[test]
    fn only_a_definitive_registration_failure_offers_an_alternative() {
        assert_eq!(helper_result(true, Some(0)), Ok(()));
        assert_eq!(
            helper_result(true, Some(1)),
            Err(ChangeError::OfferRegular(UNAVAILABLE))
        );
        for (on, code) in [
            (true, None),
            (false, None),
            (true, Some(2)),
            (false, Some(1)),
        ] {
            assert!(matches!(
                helper_result(on, code),
                Err(ChangeError::Failed(_))
            ));
        }
    }

    #[test]
    fn system_disable_is_respected() {
        assert!(approved(None).is_ok());
        assert!(approved(Some(&[2, 0, 0, 0, 0, 0])).is_ok());
        assert!(approved(Some(&[6, 0, 0, 0, 0, 0])).is_ok());
        assert!(approved(Some(&[3, 0, 1, 0, 0, 0])).is_err());
        assert!(approved(Some(&[7, 0, 1, 0, 0, 0])).is_err());
        assert!(approved(Some(&[0])).is_err());
    }
}
