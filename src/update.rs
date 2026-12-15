//! Automatic checks read only public release metadata. Download and install
//! are two separate user actions.
mod download;
mod install;
use crate::{canvas::wide, config};
pub use download::Phase;
pub use install::resume;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::{core::w, Win32::Networking::WinHttp::*};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const TRIAL: bool = option_env!("ISLE_UPDATER_TRIAL").is_some();
pub const NO_RELEASE: &str = "暂未找到公开的正式版本，当前版本可继续使用。";
const NETWORK: &str = "暂时无法连接更新服务，请检查网络后重试。";
const INVALID: &str = "无法识别版本信息，请稍后重试。";
const LIMIT: usize = 256 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

fn valid_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    (1..=39).contains(&owner.len())
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && (1..=100).contains(&name.len())
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub fn repository() -> Option<&'static str> {
    option_env!("ISLE_UPDATE_REPO").filter(|s| valid_repo(s))
}

fn version(s: &str) -> Option<[u16; 3]> {
    let mut parts = s.split('.');
    let mut out = [0; 3];
    for n in &mut out {
        let v = parts.next()?;
        *n = v.parse().ok()?;
        if n.to_string() != v {
            return None;
        }
    }
    parts.next().is_none().then_some(out)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available(String),
    Failed(&'static str),
}

// Only the tag is used, never a URL, markdown, or command from the response.
fn release(repo: &str, body: &[u8], current: &str) -> Result<State> {
    if body.len() > LIMIT {
        return Err(INVALID);
    }
    let data = config::parse(std::str::from_utf8(body).map_err(|_| INVALID)?).ok_or(INVALID)?;
    if data["draft"] != false || data["prerelease"] != false {
        return Err(INVALID);
    }
    let tag = data["tag_name"].as_str().ok_or(INVALID)?;
    let v = version(tag.strip_prefix('v').ok_or(INVALID)?).ok_or(INVALID)?;
    if !data["html_url"]
        .as_str()
        .is_some_and(|url| url.eq_ignore_ascii_case(&page(repo, tag)))
    {
        return Err(INVALID);
    }
    if v <= version(current).ok_or(INVALID)? {
        return Ok(State::Current);
    }
    let name = format!("Isle-{tag}-windows-x64.zip");
    if !data["assets"].as_array().is_some_and(|assets| {
        assets.iter().any(|a| {
            a["state"] == "uploaded" && a["name"] == name && a["size"].as_u64().unwrap_or(0) > 0
        })
    }) {
        return Err("新版下载包尚未就绪，请稍后再试。");
    }
    Ok(State::Available(tag.to_owned()))
}

fn page(repo: &str, tag: &str) -> String {
    format!("https://github.com/{repo}/releases/tag/{tag}")
}

pub fn open_page(tag: &str) -> bool {
    repository().is_some_and(|repo| {
        tag.strip_prefix('v').and_then(version).is_some()
            && crate::apps::open_target(&page(repo, tag))
    })
}

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() {
            Err(NETWORK)
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

// Requests never send credentials or cookies. Only asset downloads may
// follow a redirect, and only to GitHub's HTTPS release storage.
fn fetch(repo: &str, test_port: Option<u16>) -> Result<State> {
    release(repo, &metadata(repo, test_port)?, VERSION)
}

fn metadata(repo: &str, port: Option<u16>) -> Result<Vec<u8>> {
    get(
        "api.github.com",
        &format!("/repos/{repo}/releases/latest"),
        port,
        None,
    )
}

fn cdn(location: &str) -> Result<(&str, &str)> {
    let url = location.strip_prefix("https://").ok_or(INVALID)?;
    let (host, rest) = url.split_once('/').ok_or(INVALID)?;
    if !matches!(
        host,
        "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
    ) || rest.is_empty()
        || rest
            .bytes()
            .any(|b| b <= 32 || b >= 127 || b == b'\\' || b == b'#')
    {
        return Err(INVALID);
    }
    Ok((host, &url[host.len()..]))
}

fn get(
    host: &str,
    path: &str,
    port: Option<u16>,
    transfer: Option<&download::Progress>,
) -> Result<Vec<u8>> {
    let mut host = host.to_owned();
    let mut path = path.to_owned();
    let local = cfg!(test) && port.is_some();
    let limit = transfer.map_or(LIMIT, |t| t.size);
    let start = Instant::now();
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("IsleDesktop"),
            if local {
                WINHTTP_ACCESS_TYPE_NO_PROXY
            } else {
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
            },
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(
            session.0,
            4000,
            5000,
            5000,
            if transfer.is_some() { 15000 } else { 6000 },
        ) == 0
        {
            return Err(NETWORK);
        }
        for hop in 0..=2 {
            if let Some(t) = transfer {
                t.check()?;
            }
            let name = wide(if local { "127.0.0.1" } else { &host });
            let server = Handle::new(WinHttpConnect(
                session.0,
                name.as_ptr(),
                if local { port.unwrap() } else { 443 },
                0,
            ))?;
            let flags = WINHTTP_FLAG_REFRESH | if local { 0 } else { WINHTTP_FLAG_SECURE };
            let req = Handle::new(WinHttpOpenRequest(
                server.0,
                w!("GET"),
                wide(&path).as_ptr(),
                null(),
                null(),
                null(),
                flags,
            ))?;
            let disable = WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_AUTHENTICATION
                | WINHTTP_DISABLE_REDIRECTS;
            let accept = if transfer.is_some() {
                w!("Accept: application/octet-stream\r\n")
            } else {
                w!("Accept: application/vnd.github+json\r\n")
            };
            if WinHttpSetOption(
                req.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&raw const disable).cast(),
                4,
            ) == 0
                || WinHttpSendRequest(req.0, accept, u32::MAX, null(), 0, 0, 0) == 0
                || WinHttpReceiveResponse(req.0, null_mut()) == 0
            {
                return Err(NETWORK);
            }
            let mut status = 0u32;
            let mut size = 4;
            if WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut size,
                null_mut(),
            ) == 0
            {
                return Err(NETWORK);
            }
            match status {
                200 => {}
                301 | 302 | 303 | 307 | 308 if transfer.is_some() && hop < 2 && !local => {
                    let mut buf = vec![0u16; 8192];
                    size = (buf.len() * 2) as u32;
                    if WinHttpQueryHeaders(
                        req.0,
                        WINHTTP_QUERY_LOCATION,
                        null(),
                        buf.as_mut_ptr().cast(),
                        &mut size,
                        null_mut(),
                    ) == 0
                    {
                        return Err(INVALID);
                    }
                    let url = String::from_utf16(&buf[..size as usize / 2]).map_err(|_| INVALID)?;
                    let (next, resource) = cdn(&url)?;
                    host = next.to_owned();
                    path = resource.to_owned();
                    continue;
                }
                403 | 429 => return Err("更新服务暂时限制访问，请稍后再试。"),
                404 if transfer.is_none() => return Err(NO_RELEASE),
                _ => return Err(NETWORK),
            }
            let mut data = Vec::new();
            let mut buf = [0u8; 32768];
            loop {
                if let Some(t) = transfer {
                    t.check()?;
                }
                let mut n = 0;
                let seconds = if transfer.is_some() { 120 } else { 15 };
                if start.elapsed() > Duration::from_secs(seconds)
                    || WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                        == 0
                {
                    return Err(NETWORK);
                }
                if n == 0 {
                    break;
                }
                if data.len() + n as usize > limit {
                    return Err(INVALID);
                }
                data.extend_from_slice(&buf[..n as usize]);
                if let Some(t) = transfer {
                    t.report(data.len());
                }
            }
            return Ok(data);
        }
        Err(NETWORK)
    }
}

pub struct Checker {
    pub state: State,
    pub transfer: download::Transfer,
    job: Option<JoinHandle<Result<State>>>,
    next: Instant,
    manual: bool,
}
impl Default for Checker {
    fn default() -> Self {
        Self {
            state: State::Idle,
            transfer: download::Transfer::default(),
            job: None,
            next: Instant::now() + Duration::from_secs(60),
            manual: false,
        }
    }
}

impl Checker {
    pub fn check(&mut self, manual: bool) {
        if self.transfer.busy() {
            return;
        }
        self.transfer.reset();
        let Some(repo) = repository() else { return };
        if self.job.is_some() {
            self.manual |= manual;
            return;
        }
        self.start(manual, move || fetch(repo, None));
    }
    fn start(&mut self, manual: bool, work: impl FnOnce() -> Result<State> + Send + 'static) {
        self.next = Instant::now() + Duration::from_secs(3600);
        self.manual = manual;
        self.job = thread::Builder::new()
            .name("isle-update".into())
            .spawn(work)
            .ok();
        if manual || !matches!(self.state, State::Available(_)) {
            self.state = if self.job.is_some() {
                State::Checking
            } else {
                State::Failed("暂时无法检查更新。")
            };
        }
    }
    pub fn due(&self) -> bool {
        !self.transfer.busy()
            && self.job.is_none()
            && Instant::now() >= self.next
            && repository().is_some()
    }
    pub fn download(&mut self) {
        if self.job.is_none() {
            if let (State::Available(tag), Some(repo)) = (&self.state, repository()) {
                self.transfer.start(repo, tag.clone());
            }
        }
    }
    // Return whether a completed check was requested manually.
    pub fn finish(&mut self) -> Option<bool> {
        if !self.job.as_ref()?.is_finished() {
            return None;
        }
        let result = self.job.take()?.join().unwrap_or(Err(NETWORK));
        let delay = if result.is_ok() { 6 * 3600 } else { 3600 };
        self.next = Instant::now() + Duration::from_secs(delay);
        // Keep a known update visible through temporary connectivity failures.
        if result.is_ok() || !matches!(self.state, State::Available(_)) {
            self.state = result.unwrap_or_else(State::Failed);
        }
        Some(self.manual)
    }
}

// A manual check already shows its result in the panel. Never show a second
// notification for a release the user has seen or Windows has accepted.
pub fn should_notify(manual: bool, viewed: bool, tag: &str, previous: Option<&str>) -> bool {
    !manual && !viewed && previous != Some(tag)
}

pub fn last_notice() -> Option<String> {
    let file = config::home()?.join("update-notice.txt");
    if file.metadata().ok()?.len() > 32 {
        return None;
    }
    std::fs::read_to_string(file).ok()
}

pub fn remember(tag: &str) {
    if let Some(dir) = config::home() {
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(dir.join("update-notice.txt"), tag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    const REPO: &str = "sample/Isle";
    fn fixture(tag: &str) -> serde_json::Value {
        serde_json::json!({"tag_name":tag,"draft":false,"prerelease":false,
          "html_url":page(REPO,tag),"assets":[{"state":"uploaded","size":1000,
          "name":format!("Isle-{tag}-windows-x64.zip")}]})
    }
    #[test]
    fn only_a_new_stable_tag_with_matching_finished_archive_is_accepted() {
        let parse = |v: serde_json::Value| release(REPO, v.to_string().as_bytes(), "0.9.9");
        assert_eq!(
            parse(fixture("v0.10.0")),
            Ok(State::Available("v0.10.0".into()))
        );
        for tag in ["v0.9.9", "v0.8.0"] {
            assert_eq!(parse(fixture(tag)), Ok(State::Current))
        }
        for tag in [
            "v10.1",
            "v2.00.0",
            "v1.0.0-rc",
            "v1.0.0/../",
            "V2.0.0",
            "v65536.0.0",
        ] {
            assert!(parse(fixture(tag)).is_err())
        }
        for key in ["draft", "prerelease"] {
            let mut data = fixture("v1.0.0");
            data[key] = true.into();
            assert!(parse(data).is_err())
        }
        let mut data = fixture("v1.0.0");
        data["html_url"] = "https://example.invalid".into();
        assert!(parse(data).is_err());
        for (key, value) in [
            ("size", 0.into()),
            ("state", "new".into()),
            ("name", "file.exe".into()),
        ] {
            let mut data = fixture("v1.0.0");
            data["assets"][0][key] = value;
            assert!(parse(data).is_err())
        }
        assert!(release(REPO, &vec![0; LIMIT + 1], VERSION).is_err());
        assert!(release(REPO, b"bad json", VERSION).is_err());
        assert!(valid_repo(REPO));
        for repo in [
            "", "a/b/c", "a/..", "/a", "a/b?c", "a@b/c", "a/b#", "a/b%2f",
        ] {
            assert!(!valid_repo(repo))
        }
    }

    fn server(status: u16) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut headers = String::new();
            while !headers.contains("\r\n\r\n") {
                let mut buf = [0; 1024];
                let n = client.read(&mut buf).unwrap();
                assert_ne!(n, 0);
                headers.push_str(std::str::from_utf8(&buf[..n]).unwrap());
            }
            assert!(headers.starts_with("GET /repos/sample/Isle/releases/latest HTTP/"));
            assert!(!headers.to_lowercase().contains("authorization:"));
            let body = fixture("v12.0.0").to_string();
            write!(
                client,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        (port, handle)
    }
    #[test]
    fn loopback_update_uses_real_http_and_background_worker() {
        let (port, server) = server(200);
        let mut checker = Checker::default();
        checker.start(false, move || fetch(REPO, Some(port)));
        assert_eq!(checker.state, State::Checking);
        let start = Instant::now();
        while checker.finish().is_none() {
            assert!(start.elapsed() < Duration::from_secs(8));
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(checker.state, State::Available("v12.0.0".into()));
        assert!(!checker.due());
        server.join().unwrap();
    }
    #[test]
    fn notify_once_and_only_for_unattended_checks() {
        let tag = "v1.0.0";
        assert!(should_notify(false, false, tag, None));
        assert!(should_notify(false, false, tag, Some("v0.9.0")));
        assert!(!should_notify(false, false, tag, Some(tag)));
        assert!(!should_notify(false, true, tag, None));
        assert!(!should_notify(true, false, tag, None));
    }
    #[test]
    fn unavailable_server_does_not_report_success() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert!(fetch(REPO, Some(port)).is_err());
    }
    #[test]
    fn http_errors_are_not_reported_as_up_to_date() {
        for status in [404, 429, 500] {
            let (port, server) = server(status);
            let result = fetch(REPO, Some(port));
            assert!(result.is_err());
            assert_eq!(result == Err(NO_RELEASE), status == 404);
            server.join().unwrap();
        }
    }
}
