#![windows_subsystem = "windows"]
mod apps;
mod canvas;
mod clock_art;
mod clock_images;
mod config;
mod dock_motion;
mod glass;
mod native;
mod panels;
mod scene;
mod startup;
#[cfg_attr(feature = "standalone-bar", path = "bar_client.rs")]
mod taskbar;
mod ui;
mod update;
use canvas::{Graphics, Image};
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
fn logo() -> Image {
    unsafe {
        let icon = LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            1usize as _,
            IMAGE_ICON,
            96,
            96,
            LR_DEFAULTCOLOR,
        );
        Image::icon(icon, 96).unwrap_or_else(|| Image::new(1, 1))
    }
}
fn main() {
    let arg = std::env::args_os().nth(1);
    if let Some(mode @ ("--login-task-on" | "--login-task-off")) =
        arg.as_deref().and_then(|a| a.to_str())
    {
        let ok = std::env::args_os().nth(2).is_some_and(|id| {
            startup::configure_login(mode == "--login-task-on", &id.to_string_lossy())
        });
        std::process::exit(i32::from(!ok));
    }
    let from_desktop = arg.as_deref() == Some(std::ffi::OsStr::new("--desktop-login"));
    let autostart = from_desktop || arg.as_deref() == Some(std::ffi::OsStr::new("--autostart"));
    if autostart {
        startup::report(if from_desktop { "已交给桌面启动" } else { "已收到启动请求" });
        match startup::standard_login(from_desktop) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                if from_desktop && error == windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED {
                    startup::report("桌面仍以管理员权限运行，已停止自启。");
                } else {
                    startup::report(&format!("启动权限检查或桌面交接失败（0x{error:08X}）"));
                }
                std::process::exit(error as i32);
            }
        }
        startup::report("正在初始化桌面组件");
    }
    let _g = Graphics::init();
    let updated = arg.as_deref() == Some(std::ffi::OsStr::new("--isle-restart"));
    if updated && !update::resume() {
        std::process::exit(1);
    }
    if arg.as_deref() == Some(std::ffi::OsStr::new("--render-preview")) {
        let current = std::env::args_os().skip(2).any(|s| s == "--current");
        let bar_only = std::env::args_os().skip(2).any(|s| s == "--taskbar");
        let s = if current {
            config::Settings::load().0
        } else {
            config::Settings::first()
        };
        let mut v = ui::View::new(s, logo());
        let scale = std::env::args_os()
            .skip(2)
            .find_map(|s| s.to_str()?.strip_prefix("--scale=")?.parse::<f32>().ok())
            .filter(|s| (0.4..=4.0).contains(s))
            .unwrap_or(1.0);
        if current {
            v.refresh_startup();
            v.warning = taskbar::conflict_warning();
        }
        if std::fs::create_dir_all("预览").is_err() {
            std::process::exit(1)
        }
        for (i, title) in ["桌面总览", "快捷栏", "时钟", "任务栏", "应用库"]
            .iter()
            .enumerate()
        {
            if bar_only && i != 3 {
                continue;
            }
            v.page = i;
            if i == 4 {
                v.catalog();
            }
            let c = v.render(scale);
            if !c.img.save(&format!("预览\\{title}.png")) {
                std::process::exit(1)
            }
        }
        return;
    }
    if !native::start(autostart, updated) {
        if autostart {
            startup::report("创建桌面窗口失败");
            std::process::exit(1);
        }
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                windows_sys::w!("无法创建桌面窗口，请确认本地桌面会话可用。"),
                windows_sys::w!("岚屿"),
                MB_ICONERROR,
            );
        }
    }
}
