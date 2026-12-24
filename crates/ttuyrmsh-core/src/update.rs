//! New versions of ttuyrmsh itself: once a day the project's latest
//! release is asked of GitHub (nothing about you goes with the question),
//! and a newer one is offered. Nothing installs by itself: you say when.
//!
//! How it installs is how this copy came: the `.deb` through apt (which
//! asks for your password), the `.tar.gz` by replacing the two programs in
//! their folder, the Windows installer by running the new one. A copy built
//! from source only hears of the new version. What is downloaded must be
//! from the project's own releases and match the SHA-256 GitHub gives.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Where a person gets it by hand.
pub const PAGE: &str = "https://rafaelsolli.github.io/ttuyrmsh/download.html";
const LATEST: &str = "https://api.github.com/repos/rafaelsolli/ttuyrmsh/releases/latest";
const FILES: &str = "https://github.com/rafaelsolli/ttuyrmsh/releases/download/";
const NOTES: &str = "https://github.com/rafaelsolli/ttuyrmsh/releases/";
const DAY_MS: i64 = 24 * 3600 * 1000;
/// No download of ours is near this.
const MOST_BYTES: u64 = 400 << 20;
const PROGRAMS: [&str; 2] = ["ttuyrmsh", "ttuyrmsh-gui"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// "0.2.0"
    pub version: String,
    /// what is new in it
    pub page: String,
    files: Vec<File>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct File {
    name: String,
    url: String,
    size: u64,
    sha256: String,
}

/// What is remembered between checks, shared by the programs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// don't ask by itself
    off: bool,
    checked_ms: i64,
    latest: Option<Release>,
}

/// What the front-ends show.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub current: &'static str,
    /// a version newer than this one
    pub new: Option<Release>,
    /// asked once a day
    pub auto: bool,
    /// last asked at (0: never)
    pub checked_ms: i64,
    /// this copy can install it (else: the download page)
    pub installs: bool,
}

/// How this copy came to this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Came {
    Deb,
    /// the .tar.gz: the programs' folder
    Folder(PathBuf),
    /// the Windows installer: its folder
    Setup(PathBuf),
    /// built from source, or the Windows .zip
    ByHand,
}

/// How to ask for the password a system package needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// sudo, in this terminal
    Terminal,
    /// the desktop's own dialog
    Desktop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    /// in place: it runs from the next start on
    Installed,
    /// the Windows installer is running: this program must close now, and
    /// the installer opens the new one
    CloseNow,
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut it = v.trim().trim_start_matches('v').split('.').map(|n| n.parse::<u64>());
    let v = [it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?];
    it.next().is_none().then_some(v)
}

fn newer(a: &str, b: &str) -> bool {
    matches!((numbers(a), numbers(b)), (Some(a), Some(b)) if a > b)
}

fn kept_path() -> Result<PathBuf> {
    Ok(ttuyrmsh_teams::session::config_dir()?.join("update.json"))
}

fn kept() -> Kept {
    kept_path().ok().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn keep(k: &Kept) -> Result<()> {
    ttuyrmsh_teams::session::write_private(&kept_path()?, &serde_json::to_vec(k)?)
}

fn status_of(k: Kept) -> Status {
    Status {
        current: CURRENT,
        new: k.latest.filter(|r| newer(&r.version, CURRENT)),
        auto: !k.off,
        checked_ms: k.checked_ms,
        installs: came() != Came::ByHand,
    }
}

/// What is known already; asks nobody.
pub fn status() -> Status {
    status_of(kept())
}

pub fn set_auto(on: bool) -> Result<()> {
    keep(&Kept { off: !on, ..kept() })
}

/// GitHub's answer, only what we use, and only what is ours.
fn parse(v: &Value) -> Result<Release> {
    let tag = v["tag_name"].as_str().unwrap_or_default();
    let version = tag.trim_start_matches('v').to_string();
    ensure!(numbers(&version).is_some(), "not a version: {tag:?}");
    let page = v["html_url"].as_str().filter(|u| u.starts_with(NOTES)).unwrap_or(PAGE).to_string();
    let files = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let url = a["browser_download_url"].as_str().filter(|u| u.starts_with(FILES))?;
            let sha256 = a["digest"].as_str()?.strip_prefix("sha256:").filter(|h| h.len() == 64)?;
            Some(File { name: a["name"].as_str()?.into(), url: url.into(), size: a["size"].as_u64()?, sha256: sha256.to_lowercase() })
        })
        .collect();
    Ok(Release { version, page, files })
}

fn http() -> Result<crate::reqwest::Client> {
    Ok(crate::reqwest::Client::builder().user_agent(concat!("ttuyrmsh/", env!("CARGO_PKG_VERSION"))).connect_timeout(Duration::from_secs(15)).build()?)
}

/// Asks GitHub now.
pub async fn check() -> Result<Status> {
    let res = http()?.get(LATEST).header("accept", "application/vnd.github+json").timeout(Duration::from_secs(20)).send().await.context("asking GitHub")?;
    ensure!(res.status().is_success(), "GitHub answered {}", res.status());
    let latest = parse(&res.json().await?)?;
    // read again: another of our programs may have changed it meanwhile
    let k = Kept { checked_ms: chrono::Utc::now().timestamp_millis(), latest: Some(latest), ..kept() };
    keep(&k)?;
    Ok(status_of(k))
}

/// Asks GitHub when a day has gone by since the last time (and you didn't
/// turn it off); else what is known.
pub async fn check_daily() -> Result<Status> {
    let s = status();
    let age = chrono::Utc::now().timestamp_millis() - s.checked_ms;
    if !s.auto || (0..DAY_MS).contains(&age) {
        return Ok(s);
    }
    check().await
}

/// For a program that stays open: `tell` hears of a new version once, now
/// or whenever it comes out.
pub async fn watch(tell: impl Fn(Status)) {
    tidy();
    let mut told = String::new();
    loop {
        // offline, or GitHub down: the next round
        if let Ok(s) = check_daily().await {
            if let Some(r) = s.new.as_ref().filter(|r| s.auto && r.version != told) {
                told = r.version.clone();
                tell(s);
            }
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

fn came() -> Came {
    // only the Release workflow's builds: a source build is not ours to replace
    if option_env!("TTUYRMSH_RELEASE").is_none() || !cfg!(target_arch = "x86_64") {
        return Came::ByHand;
    }
    let Some(exe) = std::env::current_exe().and_then(|p| p.canonicalize()).ok() else { return Came::ByHand };
    let Some(dir) = exe.parent() else { return Came::ByHand };
    if cfg!(windows) {
        return if dir.join("uninstall.exe").exists() { Came::Setup(dir.into()) } else { Came::ByHand };
    }
    if !cfg!(target_os = "linux") {
        return Came::ByHand;
    }
    if !dir.starts_with("/usr") || dir.starts_with("/usr/local") {
        return Came::Folder(dir.into());
    }
    let owned = Command::new("dpkg").arg("-S").arg(&exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if owned.is_ok_and(|s| s.success()) { Came::Deb } else { Came::ByHand }
}

fn file_for(came: &Came) -> Option<&'static str> {
    match came {
        Came::Deb => Some("ttuyrmsh_amd64.deb"),
        Came::Folder(_) => Some("ttuyrmsh-linux-x86_64.tar.gz"),
        Came::Setup(_) => Some("ttuyrmsh-setup.exe"),
        Came::ByHand => None,
    }
}

fn download_dir() -> Result<PathBuf> {
    Ok(ttuyrmsh_teams::session::cache_dir()?.join("update"))
}

/// Downloads `f` into `dir`, telling how far it is (0 to 100).
async fn fetch(f: &File, dir: &Path, progress: impl Fn(u8)) -> Result<PathBuf> {
    ensure!(f.size <= MOST_BYTES, "the download is too big");
    std::fs::create_dir_all(dir)?;
    let part = dir.join(format!("{}.part", f.name));
    let mut res = http()?.get(&f.url).send().await.context("downloading")?.error_for_status()?;
    let mut out = std::fs::File::create(&part)?;
    let (mut sha, mut got, mut said) = (Sha256::new(), 0u64, 0u8);
    progress(0);
    while let Some(b) = tokio::time::timeout(Duration::from_secs(60), res.chunk()).await.context("the download stopped")?? {
        got += b.len() as u64;
        ensure!(got <= f.size, "the download is bigger than it should be");
        sha.update(&b);
        std::io::Write::write_all(&mut out, &b)?;
        let now = (got * 100 / f.size.max(1)) as u8;
        if now != said {
            said = now;
            progress(now);
        }
    }
    drop(out);
    let sum: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sum != f.sha256 {
        let _ = std::fs::remove_file(&part);
        bail!("the download is not the file GitHub describes; try again");
    }
    let to = dir.join(&f.name);
    std::fs::rename(&part, &to)?;
    Ok(to)
}

/// Downloads the new version and installs it. `reopen`: this is the
/// window, which the Windows installer must open again.
pub async fn install(r: &Release, ask: Ask, reopen: bool, progress: impl Fn(u8)) -> Result<Done> {
    ensure!(newer(&r.version, CURRENT), "{} is not newer than this one", r.version);
    let name = file_for(&came()).ok_or_else(|| anyhow!("this copy was not installed from a download: get the new one at {PAGE}"))?;
    let f = r.files.iter().find(|f| f.name == name).ok_or_else(|| anyhow!("version {} has no {name}", r.version))?;
    let path = fetch(f, &download_dir()?, progress).await?;
    let p = path.clone();
    let done = tokio::task::spawn_blocking(move || install_file(&p, ask, reopen)).await??;
    if done == Done::Installed {
        let _ = std::fs::remove_file(path);
    }
    Ok(done)
}

/// Installs a package already here, the way this copy came.
pub fn install_file(path: &Path, ask: Ask, reopen: bool) -> Result<Done> {
    let path = path.canonicalize().with_context(|| format!("{}", path.display()))?;
    match came() {
        Came::Deb => deb(&path, ask),
        Came::Folder(dir) => unpack(&path, &dir),
        Came::Setup(dir) => setup(&path, &dir, reopen),
        Came::ByHand => bail!("this copy was not installed from a download: get the new one at {PAGE}"),
    }
}

fn deb(path: &Path, ask: Ask) -> Result<Done> {
    let root = Command::new("id").arg("-u").output().is_ok_and(|o| o.stdout.trim_ascii() == b"0");
    let mut cmd = match (root, ask) {
        (true, _) => Command::new("apt-get"),
        (_, Ask::Terminal) => Command::new("sudo"),
        (_, Ask::Desktop) => Command::new("pkexec"),
    };
    if !root {
        cmd.arg("apt-get");
    }
    cmd.args(["install", "-y"]).arg(path);
    if ask == Ask::Terminal {
        let s = cmd.status().context("running apt-get")?;
        ensure!(s.success(), "apt-get could not install it");
        return Ok(Done::Installed);
    }
    let out = cmd.stdin(Stdio::null()).output().context("asking for your password (pkexec)")?;
    match out.status.code() {
        Some(0) => Ok(Done::Installed),
        Some(126 | 127) => bail!("not installed: it needs your password. In a terminal: ttuyrmsh update"),
        _ => bail!("apt-get could not install it: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or_default()),
    }
}

/// The two programs replaced in their folder, each at once: what runs
/// keeps running the old one.
fn unpack(tar: &Path, dir: &Path) -> Result<Done> {
    let new = dir.join(".ttuyrmsh-update");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir(&new).with_context(|| format!("no permission to write in {}", dir.display()))?;
    let res = (|| {
        let out = Command::new("tar")
            .arg("-xzf").arg(tar).arg("-C").arg(&new)
            .args(["--no-same-owner", "--strip-components=1"])
            .args(PROGRAMS.map(|p| format!("ttuyrmsh/{p}")))
            .output()
            .context("running tar")?;
        ensure!(out.status.success(), "could not unpack it: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or_default());
        for p in PROGRAMS {
            ensure!(new.join(p).symlink_metadata().is_ok_and(|m| m.is_file()), "{p} is not in the download");
        }
        for p in PROGRAMS {
            std::fs::rename(new.join(p), dir.join(p))?;
        }
        Ok(Done::Installed)
    })();
    let _ = std::fs::remove_dir_all(&new);
    res
}

fn setup(exe: &Path, dir: &Path, reopen: bool) -> Result<Done> {
    // a program that runs can be renamed, not written over: the terminal
    // app may be open, or serving an agent. The copy is what gets replaced.
    let cli = dir.join("ttuyrmsh.exe");
    if cli.exists() {
        let old = dir.join(format!("ttuyrmsh-{}.old", chrono::Utc::now().timestamp_millis()));
        std::fs::rename(&cli, &old).and_then(|()| std::fs::copy(&old, &cli)).with_context(|| format!("no permission to write in {}", dir.display()))?;
    }
    // passive: its progress bar, no questions; /R opens the window after
    if reopen {
        Command::new(exe).args(["/P", "/R", "/UPDATE"]).spawn().context("running the installer")?;
        return Ok(Done::CloseNow);
    }
    let s = Command::new(exe).args(["/S", "/UPDATE"]).status().context("running the installer")?;
    ensure!(s.success(), "the installer did not finish");
    Ok(Done::Installed)
}

/// What an earlier update left behind.
fn tidy() {
    if let Ok(d) = download_dir() {
        let old = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(3600));
        for e in std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| old(&e.path())) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if let Came::Setup(dir) = came() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            // still running: Windows says no, and the next start tries again
            if n.starts_with("ttuyrmsh-") && n.ends_with(".old") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("0.10.0", "0.9.9") && newer("v1.0.0", "0.99.0"));
        assert!(!newer("0.1.0", "0.1.0") && !newer("0.1.0", "0.2.0"));
        // a trial version is nobody's update
        assert!(!newer("9.0.0-beta.1", "0.1.0") && !newer("nine", "0.1.0") && !newer("9.0", "0.1.0"));
    }

    #[test]
    fn only_our_files_with_a_sum_count() {
        let sum = format!("sha256:{}", "a".repeat(64));
        let r = parse(&json!({
            "tag_name": "v1.2.3", "html_url": "https://evil.example/x",
            "assets": [
                { "name": "ttuyrmsh_amd64.deb", "size": 3, "digest": sum, "browser_download_url": format!("{FILES}v1.2.3/ttuyrmsh_amd64.deb") },
                { "name": "ttuyrmsh-setup.exe", "size": 3, "digest": sum, "browser_download_url": "https://evil.example/ttuyrmsh-setup.exe" },
                { "name": "ttuyrmsh-linux-x86_64.tar.gz", "size": 3, "digest": null, "browser_download_url": format!("{FILES}v1.2.3/x") },
            ]
        }))
        .unwrap();
        assert_eq!((r.version.as_str(), r.page.as_str()), ("1.2.3", PAGE));
        assert_eq!(r.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["ttuyrmsh_amd64.deb"]);
        assert!(parse(&json!({ "tag_name": "nightly" })).is_err());
    }

    #[tokio::test]
    async fn a_download_must_match_its_sum() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/f", l.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut b = [0; 2048];
                let _ = s.read(&mut b).await;
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello").await;
            }
        });
        let dir = std::env::temp_dir().join(format!("ttuyrmsh-fetch-{}", std::process::id()));
        let good = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let f = |size, sha: &str| File { name: "f".into(), url: url.clone(), size, sha256: sha.into() };
        let p = fetch(&f(5, good), &dir, |_| ()).await.unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"hello");
        std::fs::remove_file(&p).unwrap();
        assert!(fetch(&f(5, &"0".repeat(64)), &dir, |_| ()).await.is_err());
        assert!(fetch(&f(4, good), &dir, |_| ()).await.is_err());
        assert!(!p.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_programs_are_replaced_together_or_not_at_all() {
        let t = std::env::temp_dir().join(format!("ttuyrmsh-unpack-{}", std::process::id()));
        let (src, bin) = (t.join("src/ttuyrmsh"), t.join("bin"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let pack = |name: &str| {
            let to = t.join(name);
            assert!(Command::new("tar").arg("-C").arg(t.join("src")).arg("-czf").arg(&to).arg("ttuyrmsh").status().unwrap().success());
            to
        };
        for p in PROGRAMS {
            std::fs::write(bin.join(p), "old").unwrap();
        }
        std::fs::write(src.join("ttuyrmsh"), "new").unwrap();
        assert!(unpack(&pack("half.tar.gz"), &bin).is_err());
        assert_eq!(std::fs::read(bin.join("ttuyrmsh")).unwrap(), b"old");
        std::fs::write(src.join("ttuyrmsh-gui"), "new").unwrap();
        std::fs::write(src.join("install.sh"), "x").unwrap();
        unpack(&pack("all.tar.gz"), &bin).unwrap();
        for p in PROGRAMS {
            assert_eq!(std::fs::read(bin.join(p)).unwrap(), b"new");
        }
        assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 2);
        std::fs::remove_dir_all(t).unwrap();
    }
}
