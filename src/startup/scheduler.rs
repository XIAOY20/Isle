//! Windows Task Scheduler 2.0. Only the current user's own login entry.
//! Prefixes of the COM interfaces in the Windows SDK's taskschd.h.
use crate::canvas::wide;
use std::{
    ffi::c_void,
    mem::size_of_val,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::{IUnknown_Vtbl, BSTR, GUID, HRESULT},
    Win32::{
        Foundation::*,
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
            TOKEN_USER,
        },
        System::{
            Com::*,
            Threading::{GetCurrentProcess, OpenProcessToken},
            Variant::VARIANT,
        },
    },
};

type Result<T> = std::result::Result<T, HRESULT>;
type Ptr = *mut c_void;
const SERVICE: GUID = GUID::from_u128(0x0f87369f_a4e5_4cfc_bd3e_73e6154572dd);
const IID_SERVICE: GUID = GUID::from_u128(0x2faba4c7_4da9_4013_9697_20cc3fd40f85);
const NOT_FOUND: HRESULT = 0x80070002u32 as _;
pub const FOREIGN: HRESULT = 0x800700b7u32 as _;
const TASK_CREATE: i32 = 2;
const INTERACTIVE: i32 = 3;

#[repr(C)]
struct Service {
    dispatch: [usize; 7],
    folder: unsafe extern "system" fn(Ptr, BSTR, *mut Ptr) -> HRESULT,
    unused: [usize; 2],
    connect: unsafe extern "system" fn(Ptr, VARIANT, VARIANT, VARIANT, VARIANT) -> HRESULT,
}
#[repr(C)]
struct Folder {
    prefix: [usize; 13],
    get: unsafe extern "system" fn(Ptr, BSTR, *mut Ptr) -> HRESULT,
    get_tasks: usize,
    delete: unsafe extern "system" fn(Ptr, BSTR, i32) -> HRESULT,
    register: unsafe extern "system" fn(
        Ptr,
        BSTR,
        BSTR,
        i32,
        VARIANT,
        VARIANT,
        i32,
        VARIANT,
        *mut Ptr,
    ) -> HRESULT,
}
#[repr(C)]
struct Registered {
    prefix: [usize; 20],
    xml: unsafe extern "system" fn(Ptr, *mut BSTR) -> HRESULT,
}

fn check(hr: HRESULT) -> Result<()> {
    if hr < 0 {
        Err(hr)
    } else {
        Ok(())
    }
}

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}
struct Object(Ptr);
impl Drop for Object {
    fn drop(&mut self) {
        unsafe {
            ((**self.0.cast::<*const IUnknown_Vtbl>()).Release)(self.0);
        }
    }
}
impl Object {
    fn get(call: impl FnOnce(*mut Ptr) -> HRESULT) -> Result<Self> {
        let mut p = null_mut();
        check(call(&mut p))?;
        if p.is_null() {
            return Err(E_POINTER);
        }
        Ok(Self(p))
    }
}
struct Text(BSTR);
impl Text {
    fn new(s: &str) -> Result<Self> {
        let p = unsafe { SysAllocString(wide(s).as_ptr()) };
        if p.is_null() {
            Err(E_OUTOFMEMORY)
        } else {
            Ok(Self(p))
        }
    }
}
impl Drop for Text {
    fn drop(&mut self) {
        unsafe { SysFreeString(self.0) }
    }
}

pub fn sid() -> Result<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(E_FAIL);
        }
        let mut info = [0usize; 32];
        let mut len = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            info.as_mut_ptr().cast(),
            size_of_val(&info) as u32,
            &mut len,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err(E_FAIL);
        }
        let mut p = null_mut();
        if ConvertSidToStringSidW((*info.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut p) == 0 {
            return Err(E_FAIL);
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        let value = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        LocalFree(p.cast());
        Ok(value)
    }
}

fn account_name() -> Option<String> {
    use windows_sys::Win32::Security::Authentication::Identity::{
        GetUserNameExW, NameSamCompatible,
    };
    let mut name = [0u16; 512];
    let mut n = name.len() as u32;
    if !unsafe { GetUserNameExW(NameSamCompatible, name.as_mut_ptr(), &mut n) } {
        return None;
    }
    String::from_utf16(&name[..n as usize]).ok()
}

fn escape(path: &str) -> String {
    path.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn definition(id: &str, path: &str) -> String {
    let path = escape(path);
    include_str!("login.xml")
        .replace("{SID}", id)
        .replace("{EXE}", &path)
}

// Compare complete action and trigger blocks of Scheduler's serialized XML.
// A task at another path, with extra arguments or a different identity is
// never replaced or removed. Windows omits enabled=true and LeastPrivilege,
// and can expand the logon SID to the current account's SAM name.
fn validate(xml: &str, expected: &str, account: Option<&str>) -> Result<bool> {
    fn block<'a>(s: &'a str, tag: &str) -> Result<Vec<&'a str>> {
        let (_, rest) = s.split_once(&format!("<{tag}>")).ok_or(FOREIGN)?;
        let (body, _) = rest
            .split_once(&format!("</{}>", tag.split(' ').next().unwrap()))
            .ok_or(FOREIGN)?;
        Ok(body
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter(|s| !(tag == "Triggers" && *s == "<Enabled>true</Enabled>"))
            .filter(|s| !(tag == "Principals" && *s == "<RunLevel>LeastPrivilege</RunLevel>"))
            .collect())
    }
    if !xml.contains("<Source>IsleDesktop.Login.v1</Source>") {
        return Err(FOREIGN);
    }
    for tag in ["Triggers", "Principals", "Actions Context=\"User\""] {
        let mut actual = block(xml, tag)?;
        let wanted = block(expected, tag)?;
        if tag == "Triggers" {
            if let Some(name) = account {
                let alias = format!("<UserId>{}</UserId>", escape(name));
                for (line, id) in actual.iter_mut().zip(&wanted) {
                    if *line == alias && id.starts_with("<UserId>") {
                        *line = *id;
                    }
                }
            }
        }
        if actual != wanted {
            return Err(FOREIGN);
        }
    }
    let settings = block(xml, "Settings")?;
    Ok(!settings.contains(&"<Enabled>false</Enabled>"))
}

pub struct Login {
    root: Object,
    name: Text,
    xml: String,
    _apartment: Apartment,
}

impl Login {
    pub fn open(id: &str) -> Result<Self> {
        let exe = std::env::current_exe().map_err(|_| E_FAIL)?;
        let xml = definition(id, exe.to_str().ok_or(E_INVALIDARG)?);
        unsafe {
            let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
            if hr != RPC_E_CHANGED_MODE {
                check(hr)?;
            }
            let apartment = Apartment(hr >= 0);
            let svc = Object::get(|p| {
                CoCreateInstance(&SERVICE, null_mut(), CLSCTX_INPROC_SERVER, &IID_SERVICE, p)
            })?;
            let api = &**svc.0.cast::<*const Service>();
            let empty = VARIANT::default();
            check((api.connect)(svc.0, empty, empty, empty, empty))?;
            let path = Text::new("\\")?;
            let root = Object::get(|p| (api.folder)(svc.0, path.0, p))?;
            Ok(Self {
                root,
                name: Text::new(&format!("岚屿 - 登录启动 - {id}"))?,
                xml,
                _apartment: apartment,
            })
        }
    }

    fn api(&self) -> &Folder {
        unsafe { &**self.root.0.cast::<*const Folder>() }
    }
    pub fn status(&self) -> Result<Option<bool>> {
        unsafe {
            let task = match Object::get(|p| (self.api().get)(self.root.0, self.name.0, p)) {
                Err(NOT_FOUND) => return Ok(None),
                result => result?,
            };
            let mut xml = Text(null());
            check(((**task.0.cast::<*const Registered>()).xml)(
                task.0, &mut xml.0,
            ))?;
            if xml.0.is_null() {
                return Err(E_POINTER);
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(
                xml.0,
                SysStringLen(xml.0) as usize,
            ));
            validate(&text, &self.xml, account_name().as_deref()).map(Some)
        }
    }
    pub fn set(&self, on: bool) -> Result<()> {
        match (self.status()?, on) {
            (None, false) | (Some(true), true) => return Ok(()),
            (Some(false), true) => return Err(FOREIGN),
            (Some(_), false) => unsafe {
                check((self.api().delete)(self.root.0, self.name.0, 0))?;
            },
            (None, true) => {
                let xml = Text::new(&self.xml)?;
                let empty = VARIANT::default();
                unsafe {
                    Object::get(|p| {
                        (self.api().register)(
                            self.root.0,
                            self.name.0,
                            xml.0,
                            TASK_CREATE,
                            empty,
                            empty,
                            INTERACTIVE,
                            empty,
                            p,
                        )
                    })?;
                }
            }
        }
        if self.status()? != on.then_some(true) {
            return Err(E_FAIL);
        }
        Ok(())
    }
}

// Launch only this exact executable through the interactive desktop, using
// Microsoft's Explorer automation pattern (The Old New Thing, 2013-11-18).
// Interfaces follow ExDisp.h, ShObjIdl_core.h, ServProv.h and ShlDisp.h.
mod desktop {
    use super::*;
    use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::GetShellWindow};
    const WINDOWS: GUID = GUID::from_u128(0x85cb6900_4d95_11cf_960c_0080c7f4ee85);
    const PROVIDER: GUID = GUID::from_u128(0x6d5140c1_7436_11ce_8034_00aa006009fa);
    const BROWSER: GUID = GUID::from_u128(0x000214e2_0000_0000_c000_000000000046);
    const FOLDER_VIEW: GUID = GUID::from_u128(0xe7a1af80_4d96_11cf_960c_0080c7f4ee85);
    const DISPATCH: GUID = GUID::from_u128(0xa4c6892c_3ba9_11d2_9dea_00c04fb16162);
    #[repr(C)]
    struct Windows {
        prefix: [usize; 15],
        find: unsafe extern "system" fn(
            Ptr,
            *mut VARIANT,
            *mut VARIANT,
            i32,
            *mut i32,
            i32,
            *mut Ptr,
        ) -> HRESULT,
    }
    #[repr(C)]
    struct Provider {
        prefix: [usize; 3],
        service: unsafe extern "system" fn(Ptr, *const GUID, *const GUID, *mut Ptr) -> HRESULT,
    }
    #[repr(C)]
    struct Browser {
        prefix: [usize; 15],
        view: unsafe extern "system" fn(Ptr, *mut Ptr) -> HRESULT,
    }
    #[repr(C)]
    struct View {
        prefix: [usize; 15],
        item: unsafe extern "system" fn(Ptr, u32, *const GUID, *mut Ptr) -> HRESULT,
    }
    #[repr(C)]
    struct Dual {
        prefix: [usize; 7],
        application: unsafe extern "system" fn(Ptr, *mut Ptr) -> HRESULT,
    }
    #[repr(C)]
    struct Dispatch {
        prefix: [usize; 31],
        execute:
            unsafe extern "system" fn(Ptr, BSTR, VARIANT, VARIANT, VARIANT, VARIANT) -> HRESULT,
    }
    fn query(obj: &Object, iid: &GUID) -> Result<Object> {
        unsafe {
            Object::get(|p| {
                ((**obj.0.cast::<*const IUnknown_Vtbl>()).QueryInterface)(obj.0, iid, p)
            })
        }
    }
    fn shell() -> Result<Object> {
        unsafe {
            if GetShellWindow().is_null() {
                return Err(E_FAIL);
            }
            let windows = Object::get(|p| {
                CoCreateInstance(&ShellWindows, null_mut(), CLSCTX_LOCAL_SERVER, &WINDOWS, p)
            })?;
            let desk = Object::get(|p| {
                ((**windows.0.cast::<*const Windows>()).find)(
                    windows.0,
                    &mut VARIANT::default(),
                    &mut VARIANT::default(),
                    SWC_DESKTOP,
                    &mut 0,
                    SWFO_NEEDDISPATCH,
                    p,
                )
            })?;
            let provider = query(&desk, &PROVIDER)?;
            let browser = Object::get(|p| {
                ((**provider.0.cast::<*const Provider>()).service)(
                    provider.0,
                    &SID_STopLevelBrowser,
                    &BROWSER,
                    p,
                )
            })?;
            let view =
                Object::get(|p| ((**browser.0.cast::<*const Browser>()).view)(browser.0, p))?;
            let background = Object::get(|p| {
                ((**view.0.cast::<*const View>()).item)(
                    view.0,
                    SVGIO_BACKGROUND as u32,
                    &GUID::from_u128(0x00020400_0000_0000_c000_000000000046),
                    p,
                )
            })?;
            let folder = query(&background, &FOLDER_VIEW)?;
            let app =
                Object::get(|p| ((**folder.0.cast::<*const Dual>()).application)(folder.0, p))?;
            query(&app, &DISPATCH)
        }
    }

    #[test]
    fn desktop_dispatch_available_without_launching() {
        unsafe {
            check(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32)).unwrap();
            let _apt = Apartment(true);
            if !GetShellWindow().is_null() {
                let _desktop = shell().unwrap();
            }
        }
    }

    pub(super) fn launch() -> Result<()> {
        use std::time::{Duration, Instant};
        unsafe {
            check(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32))?;
            let _apt = Apartment(true);
            let start = Instant::now();
            // The desktop may be starting concurrently. Retry discovery only.
            let shell = loop {
                match shell() {
                    Ok(s) => break s,
                    Err(e) if start.elapsed() >= Duration::from_secs(30) => return Err(e),
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            };
            let exe = std::env::current_exe().map_err(|_| E_FAIL)?;
            let file = Text::new(exe.to_str().ok_or(E_INVALIDARG)?)?;
            let args = Text::new("--desktop-login")?;
            let mut value = VARIANT::default();
            value.Anonymous.Anonymous.vt = windows_sys::Win32::System::Variant::VT_BSTR;
            value.Anonymous.Anonymous.Anonymous.bstrVal = args.0;
            let empty = VARIANT::default();
            check(((**shell.0.cast::<*const Dispatch>()).execute)(
                shell.0, file.0, value, empty, empty, empty,
            ))
        }
    }
}

pub fn launch_from_desktop() -> Result<()> {
    desktop::launch()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_own_interactive_logon_task_is_managed() {
        let path = r"E:\A & B\岚屿.exe";
        let xml = definition("S-1-5-21-1", path);
        assert!(xml.contains(r"E:\A &amp; B\岚屿.exe"));
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(!xml.contains("<Delay>"));
        assert_eq!(validate(&xml, &xml, None), Ok(true));
        let saved = xml
            .replacen("S-1-5-21-1", r"PC\Example", 1)
            .replace("<Enabled>true</Enabled>", "")
            .replace("<RunLevel>LeastPrivilege</RunLevel>", "");
        assert_eq!(validate(&saved, &xml, Some(r"PC\Example")), Ok(true));
        assert_eq!(validate(&saved, &xml, Some(r"PC\Other")), Err(FOREIGN));
        for change in [
            xml.replace("S-1-5-21-1", "S-1-5-21-2"),
            xml.replace("岚屿.exe", "other.exe"),
            xml.replace("--autostart", "--test"),
            xml.replace("LeastPrivilege", "HighestAvailable"),
            xml.replace("</Exec>", "</Exec><Exec/>"),
            xml.replace("IsleDesktop.Login.v1", "unrelated"),
            xml.replace("<LogonTrigger>", "<LogonTrigger><Delay>PT1M</Delay>"),
        ] {
            assert_eq!(validate(&change, &xml, None), Err(FOREIGN));
        }
        let disabled = xml.replace("<Settings>", "<Settings>\n<Enabled>false</Enabled>");
        assert_eq!(validate(&disabled, &xml, None), Ok(false));
    }
    #[test]
    fn can_query_scheduler_without_writing() {
        let user = sid().unwrap();
        assert!(user.starts_with("S-1-"));
        let task = Login::open(&user).unwrap();
        assert!(matches!(task.status(), Ok(_) | Err(FOREIGN)));
    }
}
