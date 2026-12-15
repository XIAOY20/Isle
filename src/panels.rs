//! 开始菜单与搜索沿用系统绘制。只管理当前用户的两项布尔值，
//! 不更改应用深浅色、壁纸、强调色本身或搜索内容。
use std::{
    fs::File,
    io::{Read, Seek, Write},
    mem::size_of,
    os::windows::fs::OpenOptionsExt,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, WAIT_OBJECT_0},
        System::{
            Registry::*,
            Threading::{CreateEventW, WaitForSingleObject},
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::*,
        },
    },
};

const KEY: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const NAMES: [*const u16; 2] = [w!("EnableTransparency"), w!("ColorPrevalence")];
const WANT: [u32; 2] = [1, 0];
const READ: &str = "无法读取系统透明效果和强调色设置。";
const BACKUP: &str = "无法记录原来的系统设置，已暂停面板美化。";
const RESTORE: &str = "面板设置未完全恢复，请检查 Windows 个性化颜色。";

fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&raw mut hc).cast(), 0) == 0
            || hc.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

fn read_existing(i: usize) -> Result<Option<u32>, &'static str> {
    let mut v = 0u32;
    let mut length = 4;
    match unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            NAMES[i],
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut v).cast(),
            &mut length,
        )
    } {
        0 if v <= 1 => Ok(Some(v)),
        // A missing value uses the Windows default. Never create it.
        ERROR_FILE_NOT_FOUND => Ok(None),
        _ => Err(READ),
    }
}

fn read(i: usize) -> Result<u32, &'static str> {
    Ok(read_existing(i)?.unwrap_or(WANT[i]))
}

fn write(i: usize, value: u32) -> bool {
    unsafe {
        let mut key = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, 0, KEY_SET_VALUE, &mut key) != 0 {
            return false;
        }
        let status = RegSetValueExW(key, NAMES[i], 0, REG_DWORD, (&raw const value).cast(), 4);
        RegCloseKey(key);
        status == 0 && read_existing(i) == Ok(Some(value))
    }
}

fn notify() {
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            w!("ImmersiveColorSet") as isize,
            SMTO_ABORTIFHUNG,
            100,
            null_mut(),
        );
    }
}

// One bit per value originally opposite to WANT. Flush before writing Windows,
// so the next start can still restore the original after a forced shutdown.
struct Journal(File);
impl Journal {
    fn open() -> std::io::Result<(Self, u8)> {
        let path = crate::config::home()
            .ok_or(std::io::ErrorKind::NotFound)?
            .join("panels.state");
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .share_mode(0)
            .open(path)?;
        let mut data = [0; 2];
        if file.read(&mut data)? > 1 || data[0] > 3 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok((Self(file), data[0]))
    }
    fn save(&mut self, mask: u8) -> std::io::Result<()> {
        self.0.rewind()?;
        self.0.write_all(&[mask])?;
        self.0.sync_data()
    }
}

fn changes(current: [u32; 2]) -> u8 {
    u8::from(current[0] != WANT[0]) | (u8::from(current[1] != WANT[1]) << 1)
}

fn undo(
    mask: u8,
    get: impl Fn(usize) -> Result<u32, &'static str>,
    mut put: impl FnMut(usize, u32) -> bool,
) -> (u8, bool) {
    let mut remaining = mask;
    let mut changed = false;
    for (i, &want) in WANT.iter().enumerate() {
        let bit = 1 << i;
        if mask & bit == 0 {
            continue;
        }
        if let Ok(now) = get(i) {
            if now == want {
                if !put(i, 1 - want) {
                    continue;
                }
                changed = true;
            }
            remaining &= !bit;
        }
    }
    (remaining, changed)
}

// An auto-reset event coalesces changes while a wallpaper program updates
// multiple colors. No registry reads on idle ticks, no background thread.
struct Watch(HKEY, HANDLE);
impl Watch {
    fn new() -> Option<Self> {
        unsafe {
            let mut key = null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, 0, KEY_NOTIFY, &mut key) != 0 {
                return None;
            }
            let watch = Self(key, CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()));
            (!watch.1.is_null() && watch.arm()).then_some(watch)
        }
    }

    fn arm(&self) -> bool {
        unsafe { RegNotifyChangeKeyValue(self.0, 0, REG_NOTIFY_CHANGE_LAST_SET, self.1, 1) == 0 }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
            if !self.1.is_null() {
                CloseHandle(self.1);
            }
        }
    }
}

fn can_reapply(mask: u8, keep: bool, elapsed: Option<Duration>) -> bool {
    keep && mask == 2 && elapsed.is_none_or(|d| d >= Duration::from_secs(30))
}

#[derive(Default)]
pub struct Panels {
    owned: Option<(Journal, u8)>,
    watch: Option<Watch>,
    last_fix: Option<Instant>,
}
impl Panels {
    pub fn active(&self) -> bool {
        self.owned.is_some()
    }
    pub fn changed(&mut self) -> bool {
        let Some(watch) = self.watch.as_ref() else {
            return false;
        };
        if unsafe { WaitForSingleObject(watch.1, 0) } != WAIT_OBJECT_0 {
            return false;
        }
        if !watch.arm() {
            self.watch = None;
        }
        true
    }
    pub fn set(&mut self, on: bool, keep: bool) -> Result<(), &'static str> {
        if !on {
            return self.release();
        }
        if high_contrast() {
            self.release()?;
            return Err("高对比度模式下保留系统原有外观。");
        }
        let current = [read(0)?, read(1)?];
        let mask = changes(current);
        if keep && self.watch.is_none() {
            self.watch = Watch::new();
            if self.watch.is_none() {
                return Err("无法监听系统颜色变化，请关闭「保持无底色」重试。");
            }
        } else if !keep {
            self.watch = None;
            self.last_fix = None;
        }
        if self.owned.is_some() {
            if mask == 0 {
                return Ok(());
            }
            if can_reapply(mask, keep, self.last_fix.map(|t| t.elapsed())) {
                self.last_fix = Some(Instant::now());
                if read_existing(1) != Ok(Some(1)) || !write(1, 0) {
                    return Err("无法移除系统强调色底，请检查个性化设置。");
                }
                notify();
                return Ok(());
            }
            if mask == 2 && keep {
                return Err("其他程序频繁更改底色，已暂停保持。请关闭冲突软件后重新开启。");
            }
            return Err("已保留 Windows 中的更改。重新打开面板开关可再次应用。");
        }
        let (mut journal, previous) = Journal::open().map_err(|_| BACKUP)?;
        let owned = mask | previous;
        journal.save(owned).map_err(|_| BACKUP)?;
        self.owned = Some((journal, owned));
        for (i, &want) in WANT.iter().enumerate() {
            if mask & (1 << i) != 0 && (read(i) != Ok(current[i]) || !write(i, want)) {
                self.release()?;
                return Err("Windows 未应用面板设置，请检查个性化权限。");
            }
        }
        if mask != 0 {
            notify();
        }
        Ok(())
    }

    fn release(&mut self) -> Result<(), &'static str> {
        self.watch = None;
        self.last_fix = None;
        let Some((journal, mask)) = &mut self.owned else {
            return Ok(());
        };
        let (remaining, changed) = undo(
            *mask,
            |i| Ok(read_existing(i)?.unwrap_or(1 - WANT[i])),
            write,
        );
        *mask = remaining;
        if changed {
            notify();
        }
        journal.save(remaining).map_err(|_| RESTORE)?;
        if remaining != 0 {
            return Err(RESTORE);
        }
        self.owned = None;
        Ok(())
    }
}
impl Drop for Panels {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wallpaper_guard_only_removes_accent_when_opted_in() {
        for mask in [0, 1, 2, 3] {
            assert!(!can_reapply(mask, false, None));
            assert_eq!(can_reapply(mask, true, None), mask == 2);
            assert!(!can_reapply(mask, true, Some(Duration::from_secs(1))));
        }
        assert!(can_reapply(2, true, Some(Duration::from_secs(30))));
        let watch = Watch::new().expect("observe the current user's personalization key");
        drop(watch);
    }
    #[test]
    fn only_restore_our_changes_and_keep_external_edits() {
        for original in [[0, 0], [0, 1], [1, 0], [1, 1]] {
            let mut out = WANT;
            let (left, _) = undo(
                changes(original),
                |i| Ok(WANT[i]),
                |i, v| {
                    out[i] = v;
                    true
                },
            );
            assert_eq!(left, 0);
            assert_eq!(out, original);
        }
        let mut calls = vec![];
        assert_eq!(
            undo(
                3,
                |_| Ok(0),
                |i, v| {
                    calls.push((i, v));
                    true
                }
            ),
            (0, true)
        );
        assert_eq!(calls, [(1, 1)]);
        assert_eq!(undo(3, |i| Ok(WANT[i]), |i, _| i == 1), (1, true));
        assert_eq!(undo(2, |_| Err(READ), |_, _| panic!()), (2, false));
    }
}
