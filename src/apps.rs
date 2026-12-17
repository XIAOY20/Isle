//! Dock data and Win32 application discovery. Reading a shortcut or drawing an
//! icon never invokes the shortcut, its arguments, or its URL handler.
use std::{
    ffi::c_void,
    fs::File,
    io::Read,
    mem::size_of,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::{IUnknown_Vtbl, GUID},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RPC_E_CHANGED_MODE},
        Globalization::{MultiByteToWideChar, CP_ACP},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Storage::FileSystem::{
            GetDriveTypeW, GetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT,
            INVALID_FILE_ATTRIBUTES,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED, STGM_READ,
            },
            Environment::ExpandEnvironmentStringsW,
            Threading::{
                GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Shell::{
                SHDefExtractIconW, ShellExecuteExW, ShellLink, SEE_MASK_FLAG_NO_UI,
                SHELLEXECUTEINFOW, SLGP_RAWPATH,
            },
            WindowsAndMessaging::*,
        },
    },
};

pub mod scan;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub path: String,
    /// Matching/icon hint only. Never used as launch arguments.
    pub target: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn stem(path: &str) -> &str {
    Path::new(path)
        .file_stem()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
}

pub(crate) fn drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() > 3
        && b.len() <= 32767
        && b[0].is_ascii_alphabetic()
        && &b[1..3] == b":\\"
        && !s[3..].contains([':', '/', '"', '<', '>', '|', '*', '?'])
        && !s.chars().any(char::is_control)
        && s[3..]
            .split('\\')
            .all(|c| !c.is_empty() && !c.ends_with(['.', ' ']))
}

// Do not hand a UNC destination, mapped drive, junction, or offline cloud
// placeholder to an icon handler. Walk ancestors before querying the leaf.
pub(crate) fn local_file(path: &str) -> bool {
    local_entry(path, false)
}

fn local_entry(path: &str, directory: bool) -> bool {
    if !drive_path(path)
        || !matches!(
            unsafe { GetDriveTypeW(wide(&path[..3]).as_ptr()) },
            2 | 3 | 5 | 6
        )
    {
        return false;
    }
    let mut prefix = wide(path);
    for i in 3..prefix.len() {
        let next = prefix[i];
        if next != 0 && next != b'\\' as u16 {
            continue;
        }
        prefix[i] = 0;
        let attr = unsafe { GetFileAttributesW(prefix.as_ptr()) };
        prefix[i] = next;
        if attr == INVALID_FILE_ATTRIBUTES
            || attr
                & (FILE_ATTRIBUTE_REPARSE_POINT
                    | FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
                != 0
            || ((attr & FILE_ATTRIBUTE_DIRECTORY != 0) != (next != 0 || directory))
        {
            return false;
        }
    }
    true
}

fn read_bounded(path: &str, max: usize) -> Option<Vec<u8>> {
    if !local_file(path) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= max).then_some(bytes)
}

fn toggle_path(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|v| v.to_str())
        .is_some_and(|v| v.eq_ignore_ascii_case("切换桌面图标.vbs"))
}

pub const DESKTOP_ICONS: &str = "isle:desktop-icons";

pub fn desktop_item() -> App {
    App {
        name: "切换桌面图标".into(),
        path: DESKTOP_ICONS.into(),
        target: String::new(),
    }
}

// Old pins used a script filename. Recognize it as an alias
// without opening the file, passing arguments or launching a script host.
pub fn desktop_alias(path: &str) -> bool {
    path == DESKTOP_ICONS || (drive_path(path) && toggle_path(path))
}

pub fn is_desktop_toggle(app: &App) -> bool {
    app.path == DESKTOP_ICONS
}

fn steam_game(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    let Some(id) = s
        .strip_prefix("steam://rungameid/")
        .or_else(|| s.strip_prefix("steam://run/"))
    else {
        return false;
    };
    let id = id.strip_suffix('/').unwrap_or(id);
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|c| c.is_ascii_digit())
}

#[derive(Default)]
struct Shortcut {
    target: String,
    icon: String,
    index: i32,
}

fn expanded(s: &str) -> String {
    let src = wide(s.trim().trim_matches('"'));
    let mut buf = vec![0u16; 32768];
    let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) }
        as usize;
    if n == 0 || n > buf.len() {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n - 1])
}

fn decode_ini(bytes: &[u8]) -> Option<String> {
    if let Some(raw) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let utf16: Vec<_> = raw
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        return String::from_utf16(&utf16).ok();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Some(s.trim_start_matches('\u{feff}').to_owned());
    }
    let mut buf = vec![0u16; bytes.len()];
    let n = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

fn read_url(path: &str) -> Option<Shortcut> {
    let s = decode_ini(&read_bounded(path, 64 * 1024)?)?;
    let mut link = Shortcut::default();
    let mut active = false;
    for line in s.lines().map(str::trim) {
        if line.starts_with('[') {
            active = line.eq_ignore_ascii_case("[InternetShortcut]");
            continue;
        }
        if !active {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "url" => link.target = value.trim().to_string(),
            "iconfile" => link.icon = expanded(value),
            "iconindex" => link.index = value.trim().parse().unwrap_or(0),
            _ => (),
        }
    }
    steam_game(&link.target).then_some(link)
}

// windows-sys exposes IUnknown but not these two COM interfaces. These are
// just the vtable prefixes through the last methods used (Windows SDK
// ShObjIdl_core.h and objidl.h). Load read-only. Never call Resolve or Save.
#[repr(C)]
struct ShellLinkVtable {
    unknown: IUnknown_Vtbl,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
    before_args: [usize; 6], // GetIDList through SetWorkingDirectory
    get_args: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    after_args: [usize; 5], // SetArguments through SetShowCmd
    get_icon: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> i32,
}
#[repr(C)]
struct PersistVtable {
    unknown: IUnknown_Vtbl,
    unused: [usize; 2], // GetClassID, IsDirty
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
}
struct Apartment(bool);
impl Apartment {
    fn enter() -> Option<Self> {
        let hr = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        (hr >= 0 || hr == RPC_E_CHANGED_MODE).then_some(Self(hr >= 0))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}
struct Interface(*mut c_void);
impl Drop for Interface {
    fn drop(&mut self) {
        // Every live Interface owns exactly one successful COM result.
        unsafe {
            let table = *self.0.cast::<*const IUnknown_Vtbl>();
            ((*table).Release)(self.0);
        }
    }
}

// An AppsFolder shortcut launches Explorer, but its versioned icon path can
// identify the real executable. Never run arguments or search arbitrary paths.
fn package_hint<'a>(args: &'a str, icon: &'a str) -> Option<(&'a str, &'a str)> {
    let (prefix, id) = args.trim().trim_matches('"').split_once('\\')?;
    let (family, app) = id.split_once('!')?;
    if !prefix.eq_ignore_ascii_case("shell:AppsFolder")
        || !drive_path(icon) || ext(icon) != "exe"
        || [family, app].iter().any(|s| s.is_empty() || !s.bytes().all(|c|
            c.is_ascii_alphanumeric() || b"._-".contains(&c)))
    {
        return None;
    }
    let (name, publisher) = family.rsplit_once('_')?;
    let mut parts = icon.split('\\').skip_while(|s| !s.eq_ignore_ascii_case("WindowsApps"));
    parts.next()?;
    let package = parts.next()?;
    let (old_name, rest) = package.split_once('_')?;
    let (_, old_publisher) = rest.rsplit_once('_')?;
    if !old_name.eq_ignore_ascii_case(name) || !old_publisher.eq_ignore_ascii_case(publisher) {
        return None;
    }
    let (_, tail) = icon.split_once(package)?;
    Some((family, tail.strip_prefix('\\')?))
}

fn package_exe(args: &str, icon: &str) -> Option<String> {
    use windows_sys::Win32::Storage::Packaging::Appx::{
        GetPackagePathByFullName, GetPackagesByPackageFamily,
    };
    let (family, relative) = package_hint(args, icon)?;
    let mut names = [null_mut(); 64];
    let mut buffer = vec![0u16; 16384];
    let mut count = names.len() as u32;
    let mut length = buffer.len() as u32;
    unsafe {
        if GetPackagesByPackageFamily(wide(family).as_ptr(), &mut count, names.as_mut_ptr(),
            &mut length, buffer.as_mut_ptr()) != 0 {
            return None;
        }
        let mut path = vec![0u16; 32768];
        for &name in &names[..count as usize] {
            let mut n = path.len() as u32;
            if GetPackagePathByFullName(name, &mut n, path.as_mut_ptr()) == 0 && n > 1 {
                let base = String::from_utf16(&path[..n as usize - 1]).ok()?;
                let candidate = format!(r"{base}\{relative}");
                if local_file(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub fn refresh_package_pin(app: &mut App) -> bool {
    if ext(&app.path) != "lnk" || !(stem(&app.target).eq_ignore_ascii_case("explorer")
        || app.target.to_ascii_lowercase().contains(r"\windowsapps\")) {
        return false;
    }
    if let Some(link) = read_lnk(&app.path) {
        if !link.target.eq_ignore_ascii_case(&app.target)
            && link.target.to_ascii_lowercase().contains(r"\windowsapps\")
            && local_file(&link.target)
        {
            app.target = link.target;
            return true;
        }
    }
    false
}

fn read_lnk(path: &str) -> Option<Shortcut> {
    const IID_LINK: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
    const IID_PERSIST: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);
    if !local_file(path) || std::fs::metadata(path).ok()?.len() > 1024 * 1024 {
        return None;
    }
    let _apt = Apartment::enter()?;
    unsafe {
        let mut link = null_mut();
        if CoCreateInstance(
            &ShellLink,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_LINK,
            &mut link,
        ) < 0
            || link.is_null()
        {
            return None;
        }
        let link = Interface(link);
        let table = &**link.0.cast::<*const ShellLinkVtable>();
        let mut file = null_mut();
        if (table.unknown.QueryInterface)(link.0, &IID_PERSIST, &mut file) < 0 || file.is_null() {
            return None;
        }
        let file = Interface(file);
        let persist = &**file.0.cast::<*const PersistVtable>();
        if (persist.load)(file.0, wide(path).as_ptr(), STGM_READ) < 0 {
            return None;
        }
        let mut buf = vec![0u16; 32768];
        let unpack = |b: &[u16]| {
            expanded(&String::from_utf16_lossy(
                &b[..b.iter().position(|v| *v == 0).unwrap_or(0)],
            ))
        };
        let mut result = Shortcut::default();
        if (table.get_path)(
            link.0,
            buf.as_mut_ptr(),
            buf.len() as i32,
            null_mut(),
            SLGP_RAWPATH as u32,
        ) == 0
        {
            result.target = unpack(&buf);
        }
        buf[0] = 0;
        if (table.get_icon)(
            link.0,
            buf.as_mut_ptr(),
            buf.len() as i32,
            &mut result.index,
        ) == 0
        {
            result.icon = unpack(&buf);
        }
        if stem(&result.target).eq_ignore_ascii_case("explorer") && ext(&result.icon) == "exe" {
            buf[0] = 0;
            if (table.get_args)(link.0, buf.as_mut_ptr(), buf.len() as i32) == 0 {
                let args = String::from_utf16_lossy(&buf[..buf.iter().position(|v| *v == 0)?]);
                if let Some(path) = package_exe(&args, &result.icon) {
                    result.icon = path.clone();
                    result.target = path;
                }
            }
        }
        Some(result)
    }
}

pub fn from_path(path: &str) -> Option<App> {
    if !local_file(path) {
        return None;
    }
    let target = match ext(path).as_str() {
        "exe" => path.to_owned(),
        "lnk" => {
            let target = read_lnk(path)?.target;
            if ext(&target) != "exe" || !local_file(&target) {
                return None;
            }
            target
        }
        "url" => read_url(path)?.target,
        _ => return None,
    };
    Some(App {
        name: stem(path).into(),
        path: path.into(),
        target,
    })
}

fn extract(path: &str, index: i32, size: i32) -> HICON {
    if !matches!(ext(path).as_str(), "ico" | "exe" | "dll" | "icl") || !local_file(path) {
        return null_mut();
    }
    let mut image = null_mut();
    unsafe {
        SHDefExtractIconW(
            wide(path).as_ptr(),
            index,
            0,
            &mut image,
            null_mut(),
            size.clamp(16, 256) as u32,
        );
    }
    image
}

pub fn picture_path(path: &str) -> bool {
    matches!(ext(path).as_str(), "png" | "jpg" | "jpeg" | "ico")
}

pub fn valid_icon_path(path: &str) -> bool {
    path.len() <= 4096 && drive_path(path) && picture_path(path)
}

/// Only read the artwork, never invoke a shell handler for a dropped file.
pub fn custom_icon(path: &str, size: i32) -> Option<crate::canvas::Image> {
    use crate::canvas::Image;
    if !valid_icon_path(path)
        || !local_file(path)
        || std::fs::metadata(path).ok()?.len() > 16 * 1024 * 1024
    {
        return None;
    }
    if ext(path) == "ico" {
        let mut img = Image::icon(extract(path, 0, size), size)?;
        return img.pixels().iter().any(|p| p >> 24 != 0).then_some(img);
    }
    Image::from_picture(path, size)
}

/// Caller owns a non-null result and must release it with DestroyIcon.
pub fn icon(app: &App, size: i32) -> HICON {
    let link = match ext(&app.path).as_str() {
        "lnk" => read_lnk(&app.path),
        "url" => read_url(&app.path),
        "exe" => return extract(&app.path, 0, size),
        _ => return null_mut(),
    };
    if let Some(link) = link {
        let icon = extract(&link.icon, link.index, size);
        if !icon.is_null() {
            return icon;
        }
        let icon = extract(&link.target, 0, size);
        if !icon.is_null() {
            return icon;
        }
    }
    extract(&app.target, 0, size)
}

/// Only for an explicit click. Re-read the destination at click time. Let
/// Windows retain the shortcut's own working directory and arguments.
pub fn launch(app: &App) -> bool {
    let Some(checked) = from_path(&app.path) else {
        return false;
    };
    let file = if ext(&checked.path) == "url" {
        &checked.target
    } else {
        &checked.path
    };
    open_target(file)
}

pub(crate) fn open_target(file: &str) -> bool {
    let Some(_apt) = Apartment::enter() else {
        return false;
    };
    let file = wide(file);
    let verb = wide("open");
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpFile: file.as_ptr(),
        lpVerb: verb.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut request) != 0 }
}

fn process_image(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 2048];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        (drive_path(&path) && ext(&path) == "exe").then_some(path)
    }
}

// Windows 10 can host several different apps in one ApplicationFrameHost.
// Resolve identity within this frame only. The frame itself remains the
// handle passed to switch_window, including when restoring a minimised app.
fn frame_image(frame: HWND, host: u32) -> Option<String> {
    unsafe {
        let mut child = null_mut();
        let mut hidden = None;
        loop {
            child = FindWindowExW(
                frame,
                child,
                windows_sys::w!("Windows.UI.Core.CoreWindow"),
                null(),
            );
            if child.is_null() {
                return hidden.and_then(process_image);
            }
            let mut pid = 0;
            if GetWindowThreadProcessId(child, &mut pid) == 0
                || pid == 0
                || pid == host
                || pid == GetCurrentProcessId()
            {
                continue;
            }
            if IsWindowVisible(child) != 0 {
                return process_image(pid);
            }
            hidden.get_or_insert(pid);
        }
    }
}

fn image_of(hwnd: HWND) -> Option<String> {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == 0 || pid == GetCurrentProcessId()
        {
            return None;
        }
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0
            || (style & WS_EX_APPWINDOW == 0 && !GetWindow(hwnd, GW_OWNER).is_null())
        {
            return None;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        ) == 0
            && cloaked != 0
        {
            return None;
        }
        let mut class = [0u16; 128];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "DV2ControlHost"
        ) {
            return None;
        }
        let path = process_image(pid)?;
        if class == "ApplicationFrameWindow"
            && stem(&path).eq_ignore_ascii_case("ApplicationFrameHost")
        {
            // A frame still starting up has no app yet. Let the next refresh
            // discover it rather than caching a shared host icon.
            return frame_image(hwnd, pid);
        }
        Some(path)
    }
}

fn running_app(path: String) -> App {
    let name = if path
        .to_ascii_lowercase()
        .ends_with(r"\immersivecontrolpanel\systemsettings.exe")
    {
        "设置"
    } else {
        stem(&path)
    };
    App {
        name: name.into(),
        target: path.clone(),
        path,
    }
}

fn visible() -> Vec<(HWND, App)> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        if let Some(path) = image_of(hwnd) {
            // EnumWindows calls synchronously on this thread. No window
            // captions are requested, cached, or included in the labels.
            let out = unsafe { &mut *(data as *mut Vec<(HWND, App)>) };
            if let Some((existing, _)) = out
                .iter_mut()
                .find(|(_, a)| a.path.eq_ignore_ascii_case(&path))
            {
                // A topmost sibling can precede the real foreground window.
                if hwnd == unsafe { GetForegroundWindow() } {
                    *existing = hwnd;
                }
            } else {
                out.push((hwnd, running_app(path)));
            }
        }
        1
    }
    let mut out: Vec<(HWND, App)> = Vec::new();
    unsafe {
        EnumWindows(Some(visit), (&mut out as *mut Vec<(HWND, App)>) as LPARAM);
    }
    out
}

pub fn running() -> Vec<App> {
    visible().into_iter().map(|(_, a)| a).collect()
}

pub fn matches(app: &App, running: &App) -> bool {
    // Two shortcuts may share a generic interpreter. Don't focus an
    // unrelated terminal instead of running the chosen shortcut.
    let key = if app.target.is_empty() {
        &app.path
    } else {
        &app.target
    };
    if ext(&app.path) == "lnk"
        && matches!(
            stem(key).to_ascii_lowercase().as_str(),
            "cmd" | "powershell" | "pwsh" | "wscript" | "cscript" | "rundll32" | "explorer"
        )
    {
        return false;
    }
    key.eq_ignore_ascii_case(&running.path)
}

#[derive(Debug, PartialEq, Eq)]
enum WindowAction {
    Minimize,
    Restore,
    Focus,
}

fn window_action(toggle: bool, foreground: bool, minimized: bool) -> WindowAction {
    if minimized {
        WindowAction::Restore
    } else if toggle && foreground {
        WindowAction::Minimize
    } else {
        WindowAction::Focus
    }
}

// Keep "no matching window" separate from a denied focus request. Only the
// former should start the program, otherwise a click could open a second copy.
pub fn activate(app: &App, toggle: bool) -> Option<bool> {
    let resolved = (ext(&app.path) == "lnk")
        .then(|| from_path(&app.path))
        .flatten();
    let app = resolved.as_ref().unwrap_or(app);
    let (hwnd, _) = visible().into_iter().find(|(_, a)| matches(app, a))?;
    Some(switch_window(
        hwnd,
        unsafe { GetForegroundWindow() },
        toggle,
    ))
}

fn switch_window(hwnd: HWND, front: HWND, toggle: bool) -> bool {
    unsafe {
        let action = window_action(toggle, hwnd == front, IsIconic(hwnd) != 0);
        match action {
            WindowAction::Minimize => ShowWindowAsync(hwnd, SW_MINIMIZE) != 0,
            WindowAction::Restore => {
                let posted = ShowWindowAsync(hwnd, SW_RESTORE) != 0;
                SetForegroundWindow(hwnd) != 0 || posted
            }
            WindowAction::Focus => {
                let popup = GetLastActivePopup(hwnd);
                let target = if !popup.is_null() && IsWindowVisible(popup) != 0 {
                    popup
                } else {
                    hwnd
                };
                target == front || SetForegroundWindow(target) != 0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosted_settings_has_its_own_name_and_activation_identity() {
        let settings = running_app(r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe".into());
        let frame = running_app(r"C:\Windows\System32\ApplicationFrameHost.exe".into());
        let unrelated = running_app(r"D:\Tools\SystemSettings.exe".into());
        assert_eq!(settings.name, "设置");
        assert_eq!(unrelated.name, "SystemSettings");
        assert!(matches(&settings, &settings));
        assert!(!matches(&settings, &unrelated));
        assert!(!matches(&settings, &frame));
    }

    #[test]
    fn package_identity_must_match_the_icon() {
        let args = r"shell:AppsFolder\Sample.App_pub!App";
        let icon = r"C:\Program Files\WindowsApps\Sample.App_1.2.3.4_x64__pub\app\Test.exe";
        assert_eq!(package_hint(args, icon), Some(("Sample.App_pub", r"app\Test.exe")));
        assert!(package_hint(args, &icon.replace("_pub", "_other")).is_none());
        assert!(package_hint(args, &icon.replace("app\\", "..\\")).is_none());
        assert!(package_hint(&format!("{args} /select"), icon).is_none());
        assert!(package_hint(args, r"\\server\share\Test.exe").is_none());
    }

    #[test]
    fn packaged_shortcut_matches_running_executable() {
        let Ok(path) = std::env::var("ISLE_TEST_PACKAGE_LINK") else { return };
        let target = std::env::var("ISLE_TEST_PACKAGE_EXE").unwrap();
        let mut pin = App { path, target: r"C:\Windows\explorer.exe".into(), name: "test".into() };
        assert!(refresh_package_pin(&mut pin));
        assert!(matches(&pin, &running_app(target)));
        assert!(!refresh_package_pin(&mut pin));
        let handle = icon(&pin, 96);
        assert!(!handle.is_null());
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(handle); }
    }

    #[test]
    fn running_settings_uses_the_real_icon_and_keeps_its_frame() {
        // Optional live regression check. Never open Settings or change focus.
        let Some(expected) = std::env::var("ISLE_TEST_SETTINGS_HWND").ok() else {
            return;
        };
        let expected = expected.parse::<usize>().unwrap();
        let (frame, app) = visible()
            .into_iter()
            .find(|(w, _)| *w as usize == expected)
            .expect("Settings window should be in dock");
        assert_eq!(app.name, "设置");
        assert!(stem(&app.path).eq_ignore_ascii_case("SystemSettings"));
        assert_eq!(image_of(frame).as_deref(), Some(app.path.as_str()));
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(frame, &mut pid);
        }
        let owner = process_image(pid).unwrap();
        if stem(&owner).eq_ignore_ascii_case("ApplicationFrameHost") {
            assert_eq!(frame_image(frame, pid).as_deref(), Some(app.path.as_str()));
        }
        let _graphics = crate::canvas::Graphics::init();
        let icon = crate::canvas::Image::icon(icon(&app, 96), 96).unwrap();
        println!("Settings icon resolved, frame id={}", frame as usize);
        assert!(icon.save(r"target\debug\settings-icon.png"));
    }
    #[test]
    fn dock_toggles_only_the_active_window() {
        use WindowAction::*;
        assert_eq!(window_action(true, true, false), Minimize);
        assert_eq!(window_action(true, false, false), Focus);
        assert_eq!(window_action(true, false, true), Restore);
        assert_eq!(window_action(true, true, true), Restore);
        assert_eq!(window_action(false, true, false), Focus);
        assert_eq!(window_action(false, false, true), Restore);
    }

    #[test]
    fn minimize_message_only_window_without_touching_user_focus() {
        // Supply the foreground identity, but exercise the real Win32 state
        // change on an isolated message-only child, never a desktop window.
        unsafe {
            let w = CreateWindowExW(
                WS_EX_NOACTIVATE,
                windows_sys::w!("STATIC"),
                null(),
                WS_CHILD,
                0,
                0,
                16,
                16,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!w.is_null());
            assert_eq!(IsIconic(w), 0);
            assert!(switch_window(w, w, true));
            let mut msg = MSG::default();
            for _ in 0..30 {
                if PeekMessageW(&mut msg, w, 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                if IsIconic(w) != 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let minimized = IsIconic(w) != 0;
            DestroyWindow(w);
            assert!(minimized);
        }
    }

    #[test]
    fn custom_icons_are_local_images_only() {
        assert!(valid_icon_path(r"D:\图标\小岛.PnG"));
        assert!(valid_icon_path(r"D:\图标\小岛.JPEG"));
        for path in [
            r"\\example\a.ico",
            r"D:\a.exe",
            r"D:\..\a.jpg",
            r"D:\a.png:stream.ico",
        ] {
            assert!(!valid_icon_path(path));
        }
    }
    #[test]
    fn desktop_toggle_is_internal_only() {
        let app = desktop_item();
        assert!(is_desktop_toggle(&app));
        assert!(!local_file(&app.path));
        assert!(from_path(&app.path).is_none());
        assert!(!desktop_alias(r"C:\script.vbs"));
    }
    #[test]
    fn library_rejects_non_local_or_unsupported_entries() {
        for p in [
            "https://example",
            "file:///c:/foo",
            r"\\server\A.exe",
            r"C:\script.vbs",
            r"C:\A.exe --flag",
        ] {
            assert!(from_path(p).is_none());
        }
    }
    #[test]
    fn rejects_network_paths_and_command_lines() {
        assert!(drive_path(r"C:\应用\A B.exe"));
        for path in [
            r"\\example\file.exe",
            r"C:\a\..\b.exe",
            r"C:\x.url:a.exe",
            r"C:a.exe",
            "C:\\a\0.exe",
        ] {
            assert!(!drive_path(path));
        }
        assert!(steam_game("steam://rungameid/1234"));
        for uri in [
            "steam://run/42//args",
            "https://example",
            "steam://run/",
            "file:///c:/foo",
            "steam://run/9?x",
        ] {
            assert!(!steam_game(uri));
        }
    }
}
