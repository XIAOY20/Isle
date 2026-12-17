use super::*;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    Arc,
};
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

const MAX: usize = 16 * 1024 * 1024;
const CORRUPT: &str = "升级包校验失败，请重新下载。";
const INCOMPATIBLE: &str = "此包需手动安装，请点「发布页」下载。";
const CANCELLED: &str = "下载已取消。";

pub(super) fn sha(data: &[u8]) -> Result<String> {
    let mut hash = [0u8; 32];
    let len = data.len().try_into().map_err(|_| CORRUPT)?;
    if unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            data.as_ptr(),
            len,
            hash.as_mut_ptr(),
            32,
        )
    } != 0
    {
        return Err(CORRUPT);
    }
    Ok(hash.iter().map(|n| format!("{n:02x}")).collect())
}

#[derive(Default)]
struct Shared {
    cancel: AtomicBool,
    size: AtomicUsize,
    received: AtomicUsize,
}
pub(super) struct Progress {
    pub size: usize,
    shared: Arc<Shared>,
}
impl Progress {
    pub fn check(&self) -> Result<()> {
        if self.shared.cancel.load(Relaxed) {
            Err(CANCELLED)
        } else {
            Ok(())
        }
    }
    pub fn report(&self, n: usize) {
        self.shared.received.store(n, Relaxed);
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Copy, Default)]
pub enum Phase {
    #[default]
    Idle,
    Downloading(usize, usize),
    Cancelling,
    Ready,
    Error(&'static str),
}

struct Asset {
    size: usize,
    digest: String,
    path: String,
}
fn asset(repo: &str, tag: &str, body: &[u8], current: &str) -> Result<Asset> {
    if !valid_repo(repo) || release(repo, body, current)? != State::Available(tag.to_owned()) {
        return Err("发布版本已变更，请重新检查。");
    }
    let v = config::parse(std::str::from_utf8(body).map_err(|_| INVALID)?).ok_or(INVALID)?;
    let name = format!("Isle-{tag}-windows-x64.zip");
    let mut assets = v["assets"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .filter(|a| a["name"] == name);
    let a = assets.next().ok_or(INVALID)?;
    if assets.next().is_some() || a["state"] != "uploaded" {
        return Err(INVALID);
    }
    let size = a["size"].as_u64().ok_or(INVALID)?;
    if !(1..=MAX as u64).contains(&size) {
        return Err(INCOMPATIBLE);
    }
    let digest = a["digest"]
        .as_str()
        .and_then(|v| v.strip_prefix("sha256:"))
        .ok_or(INCOMPATIBLE)?;
    if digest.len() != 64 || !digest.bytes().all(|n| n.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    let path = format!("/{repo}/releases/download/{tag}/{name}");
    if a["browser_download_url"] != format!("https://github.com{path}") {
        return Err(INVALID);
    }
    Ok(Asset {
        size: size as usize,
        digest: digest.to_ascii_lowercase(),
        path,
    })
}

// Our upgrade format puts a single uncompressed program first. Never unpack
// archive paths, scripts, DLLs or any other entry from an internet download.
fn program(zip: &[u8], asset: &Asset) -> Result<Vec<u8>> {
    if zip.len() != asset.size || sha(zip)? != asset.digest {
        return Err(CORRUPT);
    }
    if zip.len() < 30 || &zip[..4] != b"PK\x03\x04" {
        return Err(INCOMPATIBLE);
    }
    let word = |i: usize| u16::from_le_bytes([zip[i], zip[i + 1]]) as usize;
    let length = word(18) + (word(20) << 16);
    let start = 30 + word(26) + word(28);
    if word(6) & !0x800 != 0
        || word(8) != 0
        || !(1024..=MAX).contains(&length)
        || zip[18..22] != zip[22..26]
        || zip.get(30..30 + word(26)) != Some("岚屿.exe".as_bytes())
    {
        return Err(INCOMPATIBLE);
    }
    let exe = zip.get(start..start + length).ok_or(CORRUPT)?;
    let pe = u32::from_le_bytes(exe[60..64].try_into().unwrap()) as usize;
    if !exe.starts_with(b"MZ") || exe.get(pe..pe + 6) != Some(b"PE\0\0\x64\x86") {
        return Err(CORRUPT);
    }
    Ok(exe.to_vec())
}

fn retrieve(repo: &str, tag: &str, shared: Arc<Shared>) -> Result<Vec<u8>> {
    let meta = metadata(repo, None)?;
    let a = asset(repo, tag, &meta, VERSION)?;
    shared.size.store(a.size, Relaxed);
    let progress = Progress {
        size: a.size,
        shared,
    };
    let zip = get("github.com", &a.path, None, Some(&progress))?;
    progress.check()?;
    program(&zip, &a)
}

#[derive(Default)]
pub struct Transfer {
    pub phase: Phase,
    shared: Arc<Shared>,
    job: Option<JoinHandle<Result<Vec<u8>>>>,
    ready: Option<(String, Vec<u8>)>,
    tag: String,
}

impl Transfer {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.ready.is_some()
    }
    pub fn reset(&mut self) {
        if self.job.is_none() {
            self.ready = None;
            self.phase = Phase::Idle;
        }
    }
    pub(super) fn start(&mut self, repo: &'static str, tag: String) {
        if self.busy() {
            return;
        }
        self.shared = Arc::default();
        let shared = self.shared.clone();
        self.tag = tag.clone();
        self.job = thread::Builder::new()
            .name("isle-download".into())
            .spawn(move || retrieve(repo, &tag, shared))
            .ok();
        self.phase = if self.job.is_some() {
            Phase::Downloading(0, 0)
        } else {
            Phase::Error(NETWORK)
        };
    }
    pub fn cancel(&mut self) {
        if self.job.is_some() {
            self.shared.cancel.store(true, Relaxed);
            self.phase = Phase::Cancelling;
        } else {
            self.reset();
        }
    }
    pub fn poll(&mut self) -> bool {
        let Some(job) = self.job.as_ref() else {
            return false;
        };
        let before = self.phase;
        if job.is_finished() {
            let result = self.job.take().unwrap().join().unwrap_or(Err(NETWORK));
            self.phase = if self.shared.cancel.load(Relaxed) {
                Phase::Idle
            } else {
                match result {
                    Ok(bytes) => {
                        self.ready = Some((self.tag.clone(), bytes));
                        Phase::Ready
                    }
                    Err(e) => Phase::Error(e),
                }
            };
        } else if self.phase != Phase::Cancelling {
            self.phase = Phase::Downloading(
                self.shared.received.load(Relaxed),
                self.shared.size.load(Relaxed),
            );
        }
        self.phase != before
    }
    pub fn install(&mut self, tag: &str) -> Result<()> {
        let Some((saved, exe)) = &self.ready else {
            return Err(INVALID);
        };
        if saved != tag || self.phase != Phase::Ready {
            return Err(INVALID);
        }
        install::replace(tag, exe)
    }
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "explicit release acceptance test, needs network and the local package"]
    fn public_download_matches_built_program() {
        let repo = "XIAOY20/Isle";
        let meta = metadata(repo, None).unwrap();
        let tag = std::env::var("ISLE_VERIFY_TAG").unwrap();
        if let Ok(previous) = std::env::var("ISLE_VERIFY_PREVIOUS") {
            assert_eq!(release(repo, &meta, &previous), Ok(State::Available(tag.clone())));
            assert_eq!(release(repo, &meta, tag.trim_start_matches('v')), Ok(State::Current));
        }
        let a = asset(repo, &tag, &meta, "0.2.0").unwrap();
        let progress = Progress {
            size: a.size,
            shared: Arc::default(),
        };
        let zip = get("github.com", &a.path, None, Some(&progress)).unwrap();
        assert_eq!(progress.shared.received.load(Relaxed), a.size);
        assert_eq!(sha(&zip).unwrap(), a.digest);
        let local = std::fs::read(format!("target/Isle-{tag}-windows-x64.zip")).unwrap();
        assert_eq!(sha(&local).unwrap(), a.digest);
        if tag != "v0.2.1" {
            let exe = program(&zip, &a).unwrap();
            assert_eq!(
                sha(&exe).unwrap(),
                sha(&std::fs::read("target/release/Isle.exe").unwrap()).unwrap()
            );
        }
    }
    #[test]
    fn download_confined_to_release_repository_and_storage() {
        assert_eq!(
            cdn("https://release-assets.githubusercontent.com/a?b=c")
                .unwrap()
                .1,
            "/a?b=c"
        );
        for bad in [
            "http://objects.githubusercontent.com/a",
            "https://objects.githubusercontent.com.bad/a",
            "https://objects.githubusercontent.com@bad/a",
            "https://github.com/b",
            "https://objects.githubusercontent.com/abc\n",
        ] {
            assert!(cdn(bad).is_err());
        }
        let repo = "sample/Isle";
        let mut v = serde_json::json!({"draft":false,"prerelease":false,"tag_name":"v1.0.0","html_url":page(repo,"v1.0.0"),
            "assets":[{"state":"uploaded","size":1000,"digest":format!("sha256:{}","1".repeat(64)),
            "browser_download_url":"https://github.com/sample/Isle/releases/download/v1.0.0/Isle-v1.0.0-windows-x64.zip","name":"Isle-v1.0.0-windows-x64.zip"}]});
        let parse =
            |v: &serde_json::Value| asset(repo, "v1.0.0", v.to_string().as_bytes(), "0.9.9");
        assert!(parse(&v).is_ok());
        for (k, bad) in [
            ("size", serde_json::json!(MAX + 1)),
            ("digest", serde_json::json!("sha256:ff")),
            (
                "browser_download_url",
                serde_json::json!("https://example.org/a"),
            ),
        ] {
            let old = v["assets"][0][k].take();
            v["assets"][0][k] = bad;
            assert!(parse(&v).is_err());
            v["assets"][0][k] = old;
        }
    }
    #[test]
    fn only_a_matching_stored_program_is_read() {
        let name = "岚屿.exe".as_bytes();
        let mut z = vec![0u8; 30];
        z[..4].copy_from_slice(b"PK\x03\x04");
        z[19] = 4;
        z[23] = 4;
        z[26] = name.len() as u8;
        z.extend(name);
        let mut exe = vec![0u8; 1024];
        exe[..2].copy_from_slice(b"MZ");
        exe[60] = 100;
        exe[100..106].copy_from_slice(b"PE\0\0\x64\x86");
        z.extend(&exe);
        let mut a = Asset {
            path: String::new(),
            digest: sha(&z).unwrap(),
            size: z.len(),
        };
        assert_eq!(program(&z, &a).unwrap(), exe);
        z[30] = b'.';
        assert_eq!(program(&z, &a), Err(CORRUPT));
        a.digest = sha(&z).unwrap();
        assert_eq!(program(&z, &a), Err(INCOMPATIBLE));
        assert!(program(&z[..12], &a).is_err());
    }
    #[test]
    fn cancel_discards_even_a_completed_download() {
        let mut t = Transfer::default();
        t.job = Some(thread::spawn(|| Ok(vec![1])));
        t.cancel();
        while t.job.is_some() {
            t.poll();
            thread::yield_now();
        }
        assert_eq!(t.phase, Phase::Idle);
        assert!(t.ready.is_none());
    }
}
