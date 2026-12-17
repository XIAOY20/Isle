//! Same-directory, no-elevation handoff. No command line accepts a path.
use super::{download::sha, version, Result, VERSION};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::{self, Command},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0},
        Storage::FileSystem::*,
        System::Threading::*,
    },
};

const LOCKED: &str = "无法替换程序，请检查目录写入权限或从发布页手动升级。";
const WRONG: &str = "新版程序信息与发布版本不符，已停止安装。";
const ROLLED_BACK: &str = "新版未能启动，已恢复原程序。";
const RESTORE: &str = "未能完成还原。请先从发布页手动恢复主程序再退出。";

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn matches_version(path: &Path, v: [u16; 3]) -> bool {
    let path = wide(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if n == 0 || n > 1024 * 1024 {
            return false;
        }
        let mut buf = vec![0u32; (n as usize).div_ceil(4)];
        let mut info = null_mut();
        let mut len = 0;
        if GetFileVersionInfoW(path.as_ptr(), 0, n, buf.as_mut_ptr().cast()) == 0
            || VerQueryValueW(buf.as_ptr().cast(), w!("\\"), &mut info, &mut len) == 0
            || info.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return false;
        }
        let f = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        f.dwSignature == 0xfeef04bd
            && f.dwFileVersionMS == ((v[0] as u32) << 16 | v[1] as u32)
            && f.dwFileVersionLS == (v[2] as u32) << 16
    }
}
fn move_new(from: &Path, to: &Path) -> bool {
    unsafe {
        MoveFileExW(
            wide(from).as_ptr(),
            wide(to).as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        ) != 0
    }
}
fn backup(path: &Path, pid: u32) -> PathBuf {
    path.with_extension(format!("isle-{pid}.previous"))
}
fn event_name(pid: u32, ver: &str) -> Vec<u16> {
    crate::canvas::wide(&format!(r"Local\Isle.Update.{pid}.{ver}"))
}

fn exchange(live: &Path, stage: &Path, old: &Path, launch: impl FnOnce() -> bool) -> Result<()> {
    if !move_new(live, old) {
        return Err(LOCKED);
    }
    if !move_new(stage, live) {
        return Err(if move_new(old, live) { LOCKED } else { RESTORE });
    }
    if launch() {
        return Ok(());
    }
    if move_new(live, stage) && move_new(old, live) {
        Err(ROLLED_BACK)
    } else {
        Err(RESTORE)
    }
}

fn launch(live: &Path, ver: &str, digest: &str) -> bool {
    let pid = process::id();
    let name = event_name(pid, ver);
    unsafe {
        let signal = Handle(CreateEventW(null(), 1, 0, name.as_ptr()));
        if signal.0.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return false;
        }
        let mut cmd = Command::new(live);
        cmd.arg("--isle-restart").arg(pid.to_string()).arg(digest);
        let Ok(mut child) = cmd.spawn() else {
            return false;
        };
        let objects = [signal.0, child.as_raw_handle()];
        if WaitForMultipleObjects(2, objects.as_ptr(), 0, 6000) == WAIT_OBJECT_0 {
            return true;
        }
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        false
    }
}

pub(super) fn replace(tag: &str, exe: &[u8]) -> Result<()> {
    let ver = tag.strip_prefix('v').ok_or(WRONG)?;
    let v = version(ver).ok_or(WRONG)?;
    if v <= version(VERSION).ok_or(WRONG)? {
        return Err(WRONG);
    }
    if unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } != 0 {
        return Err("请以普通权限运行岚屿，再安装更新。");
    }
    let live = std::env::current_exe().map_err(|_| LOCKED)?;
    let old = backup(&live, process::id());
    let stage = live.with_extension(format!("isle-{}.new", process::id()));
    let hash = sha(&fs::read(&live).map_err(|_| LOCKED)?)?;
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&stage)
        .map_err(|_| LOCKED)?;
    let result = (|| {
        f.write_all(exe)
            .and_then(|_| f.sync_all())
            .map_err(|_| LOCKED)?;
        drop(f);
        // Keep writes excluded across validation, rename and process launch.
        let _lock = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(&stage)
            .map_err(|_| LOCKED)?;
        if fs::read(&stage).map_err(|_| LOCKED)? != exe || !matches_version(&stage, v) {
            return Err(WRONG);
        }
        exchange(&live, &stage, &old, || launch(&live, ver, &hash))
    })();
    if result.is_err()
        && result != Err(RESTORE)
        && fs::read(&stage).is_ok_and(|s| exe.starts_with(&s))
    {
        let _ = fs::remove_file(stage);
    }
    result
}

// The child signals only after loading its own runtime, then waits for the
// old process to release its tray icon, hooks and single-instance window.
pub fn resume() -> bool {
    let mut args = std::env::args().skip(2);
    let Some(pid) = args.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let Some(digest) = args.next() else {
        return false;
    };
    if pid == 0
        || pid == process::id()
        || digest.len() != 64
        || !digest.bytes().all(|n| n.is_ascii_hexdigit())
    {
        return false;
    }
    let Ok(live) = std::env::current_exe() else {
        return false;
    };
    let old = backup(&live, pid);
    unsafe {
        let parent = Handle(OpenProcess(PROCESS_SYNCHRONIZE, 0, pid));
        let signal = Handle(OpenEventW(
            EVENT_MODIFY_STATE,
            0,
            event_name(pid, VERSION).as_ptr(),
        ));
        if parent.0.is_null() || signal.0.is_null() || SetEvent(signal.0) == 0 {
            return false;
        }
        if WaitForSingleObject(parent.0, 30000) != WAIT_OBJECT_0 {
            return false;
        }
    }
    if fs::symlink_metadata(&old).is_ok_and(|m| m.is_file() && m.len() < 32 * 1024 * 1024)
        && fs::read(&old)
            .ok()
            .and_then(|data| sha(&data).ok())
            .as_ref()
            == Some(&digest)
    {
        let _ = fs::remove_file(old);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    // Run only from a throwaway copy of this test binary in the build
    // directory. The regular instance absorbs duplicate startup without focus.
    #[test]
    #[ignore = "requires an isolated runner, a running original and a built newer version"]
    fn exercise_real_handoff() {
        let current = std::env::current_exe().unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("build-support");
        assert!(current
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .starts_with(root.canonicalize().unwrap()));
        assert_eq!(current.file_name().unwrap(), "岚屿验证.exe");
        assert!(!unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(
                w!("IsleDesktop.Control.01"),
                null(),
            )
        }
        .is_null());
        let exe = fs::read(root.parent().unwrap().join("release").join("Isle.exe")).unwrap();
        assert_eq!(
            sha(&exe).unwrap(),
            std::env::var("ISLE_HANDOFF_SHA").unwrap()
        );
        let tag = std::env::var("ISLE_VERIFY_TAG").unwrap();
        assert_eq!(replace(&format!("v{VERSION}"), &exe), Err(WRONG));
        replace(&tag, &exe).unwrap();
    }
    #[test]
    fn failed_launch_restores_only_the_previous_program() {
        let dir = std::env::temp_dir().join(format!("岚屿 安装测试-{}", process::id()));
        fs::create_dir(&dir).unwrap();
        let live = dir.join("岚屿.exe");
        let stage = dir.join("new");
        let old = backup(&live, 1);
        fs::write(&live, b"original").unwrap();
        fs::write(&stage, b"upgrade").unwrap();
        fs::write(&old, b"unrelated").unwrap();
        assert_eq!(exchange(&live, &stage, &old, || panic!()), Err(LOCKED));
        assert_eq!(fs::read(&old).unwrap(), b"unrelated");
        fs::remove_file(&old).unwrap();
        assert_eq!(exchange(&live, &stage, &old, || false), Err(ROLLED_BACK));
        assert_eq!(fs::read(&live).unwrap(), b"original");
        assert_eq!(fs::read(&stage).unwrap(), b"upgrade");
        exchange(&live, &stage, &old, || true).unwrap();
        assert_eq!(fs::read(&live).unwrap(), b"upgrade");
        assert_eq!(fs::read(&old).unwrap(), b"original");
        fs::remove_file(live).unwrap();
        fs::remove_file(old).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
