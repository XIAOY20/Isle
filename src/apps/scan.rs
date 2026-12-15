//! User-requested discovery. Only examine launch entries, never run or repair them.
use super::{ext, from_path, local_entry, stem, Apartment, App};
use std::{collections::HashSet, fs, os::windows::fs::MetadataExt, ptr::null_mut};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    },
    UI::Shell::{
        SHGetFolderPathW, CSIDL_COMMON_DESKTOPDIRECTORY, CSIDL_COMMON_PROGRAMS,
        CSIDL_DESKTOPDIRECTORY, CSIDL_FLAG_DONT_VERIFY, CSIDL_PROGRAMS,
    },
};

#[derive(Default)]
pub struct Scan {
    pub apps: Vec<App>,
    pub incomplete: bool,
}

fn folder(id: u32) -> Option<String> {
    let mut path = [0u16; 260];
    let hr = unsafe {
        SHGetFolderPathW(
            null_mut(),
            (id | CSIDL_FLAG_DONT_VERIFY) as i32,
            null_mut(),
            0,
            path.as_mut_ptr(),
        )
    };
    if hr != 0 {
        return None;
    }
    String::from_utf16(&path[..path.iter().position(|&x| x == 0)?]).ok()
}

fn maintenance(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "卸载",
        "解除安装",
        "uninstall",
        "unins00",
        "uninst.",
        "uninst_",
        "uninst-",
    ]
    .iter()
    .any(|key| n.contains(key))
        || matches!(
            n.as_str(),
            "setup"
                | "install"
                | "installer"
                | "updater"
                | "uninst"
                | "update"
                | "安装"
                | "安装程序"
        )
}

fn candidate(app: &App) -> bool {
    let exe = stem(&app.target).to_ascii_lowercase();
    !maintenance(&app.name)
        && !maintenance(&exe)
        && !matches!(
            exe.as_str(),
            "cmd"
                | "powershell"
                | "pwsh"
                | "wscript"
                | "cscript"
                | "mshta"
                | "rundll32"
                | "regsvr32"
                | "msiexec"
                | "explorer"
                | "shutdown"
                | "logoff"
        )
}

impl Scan {
    fn visit(&mut self, root: &str, depth: usize, desktop: bool, budget: &mut usize) {
        if !local_entry(root, true) {
            self.incomplete = true;
            return;
        }
        let Ok(entries) = fs::read_dir(root) else {
            self.incomplete = true;
            return;
        };
        for entry in entries {
            if *budget == 0 {
                self.incomplete = true;
                break;
            }
            *budget -= 1;
            let Ok(entry) = entry else {
                self.incomplete = true;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                self.incomplete = true;
                continue;
            };
            if meta.file_attributes()
                & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_REPARSE_POINT)
                != 0
            {
                continue;
            }
            let path = entry.path();
            let Some(path) = path.to_str() else { continue };
            if meta.is_dir() {
                let limit = if desktop { 2 } else { 8 };
                if depth < limit {
                    self.visit(path, depth + 1, desktop, budget);
                }
                continue;
            }
            // Avoid collecting helpers and DLL tools in unpacked desktop folders.
            let supported = match ext(path).as_str() {
                "lnk" | "url" => true,
                "exe" => !desktop || depth == 0,
                _ => false,
            };
            if !supported || path.len() > 4096 || maintenance(stem(path)) {
                continue;
            }
            if let Some(app) = from_path(path).filter(candidate) {
                self.apps.push(app);
            }
        }
    }

    /// Compare against current state when the worker finishes, including removals
    /// made while scanning. Original shortcuts keep their own launch arguments.
    pub fn additions<'a>(
        &self,
        known: &[App],
        saved: &[String],
        removed: impl Iterator<Item = &'a String>,
    ) -> Vec<App> {
        let hidden: HashSet<_> = removed.map(|p| p.to_lowercase()).collect();
        let mut paths: HashSet<_> = known
            .iter()
            .map(|a| a.path.to_lowercase())
            .chain(saved.iter().map(|p| p.to_lowercase()))
            .collect();
        let mut targets: HashSet<_> = known
            .iter()
            .chain(
                self.apps
                    .iter()
                    .filter(|a| hidden.contains(&a.path.to_lowercase())),
            )
            .map(|a| a.target.to_lowercase())
            .collect();
        let mut new = Vec::new();
        for app in &self.apps {
            let path = app.path.to_lowercase();
            if hidden.contains(&path)
                || !paths.insert(path)
                || !targets.insert(app.target.to_lowercase())
            {
                continue;
            }
            new.push(app.clone());
        }
        new
    }
}

pub fn discover() -> Scan {
    let _apt = Apartment::enter();
    let mut result = Scan::default();
    for (id, desktop) in [
        (CSIDL_DESKTOPDIRECTORY, true),
        (CSIDL_COMMON_DESKTOPDIRECTORY, true),
        (CSIDL_PROGRAMS, false),
        (CSIDL_COMMON_PROGRAMS, false),
    ] {
        if let Some(path) = folder(id) {
            let mut budget = 8192;
            result.visit(&path, 0, desktop, &mut budget);
        } else {
            result.incomplete = true;
        }
    }
    result
        .apps
        .sort_by_cached_key(|a| (a.name.to_lowercase(), a.path.to_lowercase()));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(path: &str, target: &str) -> App {
        App {
            path: path.into(),
            target: target.into(),
            name: stem(path).into(),
        }
    }
    #[test]
    fn merging_preserves_removals_and_distinct_installations() {
        let old = app(r"C:\Old.lnk", r"C:\app.exe");
        let hidden = app(r"C:\Hidden.lnk", r"C:\hidden.exe");
        let first = app(r"C:\Desktop\Tool.lnk", r"C:\One\tool.exe");
        let second = app(r"C:\Shared\Tool.lnk", r"C:\Two\tool.exe");
        let scan = Scan {
            incomplete: false,
            apps: vec![
                app(r"C:\Alias.lnk", r"c:\APP.exe"),
                app(r"C:\Alternate.lnk", r"C:\hidden.exe"),
                hidden.clone(),
                first.clone(),
                second.clone(),
                first.clone(),
            ],
        };
        let removed = [hidden.path.to_uppercase()];
        let mut known = vec![old];
        let added = scan.additions(&known, &[], removed.iter());
        assert_eq!(added, [first, second]);
        known.extend(added);
        assert!(scan.additions(&known, &[], removed.iter()).is_empty());
    }
    #[test]
    fn filters_maintenance_and_indirect_launchers() {
        assert!(!candidate(&app(r"C:\卸载软件.lnk", r"C:\helper.exe")));
        assert!(!candidate(&app(r"C:\App.lnk", r"C:\UnIns000.exe")));
        assert!(!candidate(&app(
            r"C:\App.lnk",
            r"C:\Windows\System32\cmd.exe"
        )));
        assert!(candidate(&app(r"C:\Game.url", "steam://rungameid/100")));
        assert!(candidate(&app(r"C:\软件.lnk", r"C:\app.exe")));
    }
}
