//! This computer as one of your Spotify devices: Soloist, Spotify's own
//! player without a window, run by us while the app is open. It needs a
//! key of yours (Premium). Spotify doesn't let it be handed on, so each
//! person gets it from Spotify's site, and a build lasts 90 days.
//!
//! Kept in a folder only you can read, next to the cache: the program, the
//! key (Soloist keeps it, we don't) and the pairing. Its local control API
//! has no password, so it stays off: the player takes its commands as any
//! device does, from Spotify (`music`).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;

use reqwest::Client;

const FROM: &str = "https://soloist-builds.spotifycdn.com/";
const LASTS_DAYS: i64 = 90;
/// more than any build of it
const MAX: usize = 150 << 20;
/// what it may keep of the songs played
const CACHE_MB: &str = "500";
/// its exit code when the build is too old
const EXPIRED: i32 = 10;
const PAIR_WAIT: Duration = Duration::from_secs(300);

#[cfg(windows)]
const PROGRAM: &str = "soloist.exe";
#[cfg(not(windows))]
const PROGRAM: &str = "soloist";

static RUNNING: Mutex<Option<Child>> = Mutex::new(None);
static PAIRING: Mutex<Option<Child>> = Mutex::new(None);

/// not from this process: a command that ends at once has nobody to stop it
static NOT_HERE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn not_here() {
    NOT_HERE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// How far it is set up.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Spotify has a build for this computer
    pub available: bool,
    pub installed: bool,
    /// days until the build ends; 0: it has
    pub days_left: i64,
    pub key: bool,
    pub paired: bool,
    /// what it is called among your devices
    pub name: String,
}

impl State {
    /// It can play when asked.
    pub fn ready(&self) -> bool {
        !NOT_HERE.load(std::sync::atomic::Ordering::Relaxed) && self.installed && self.days_left > 0 && self.key && self.paired
    }
}

/// The build for this computer.
fn archive() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "soloist_release_x86_64.tar.gz",
        ("linux", "aarch64") => "soloist_release_arm64.tar.gz",
        ("macos", "aarch64") => "soloist_release_osx_arm64.tar.gz",
        ("windows", "x86_64") => "soloist_release_windows_x86_64.zip",
        _ => return None,
    })
}

fn home() -> Result<PathBuf> {
    let dir = ttuyrmsh_core::cache::default_path()?.parent().context("no data dir")?.join("soloist");
    private(&dir)?;
    Ok(dir)
}

/// A folder only you can read.
fn private(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The device's name in Spotify: two computers of yours are two devices.
pub fn name() -> String {
    let host = std::fs::read_to_string("/etc/hostname").ok().or_else(|| std::env::var("COMPUTERNAME").ok()).unwrap_or_default();
    match host.trim() {
        "" => "ttuyrmsh".into(),
        h => format!("ttuyrmsh ({h})"),
    }
}

/// "soloist 2.1.1.16 build 1798221707 (20261225) …": when it was built.
fn built(version: &str) -> Option<i64> {
    let mut words = version.split_whitespace().skip_while(|w| *w != "build");
    words.nth(1)?.parse().ok()
}

fn days_left(built: i64, now: i64) -> i64 {
    // the day it ends counts as ended
    ((built + LASTS_DAYS * 86_400 - now) / 86_400).max(0)
}

pub fn state() -> State {
    let mut s = State { available: archive().is_some(), name: name(), ..Default::default() };
    let Ok(dir) = home() else { return s };
    s.installed = dir.join(PROGRAM).is_file();
    let built = std::fs::read_to_string(dir.join("version")).ok().and_then(|v| built(&v));
    s.days_left = built.map_or(0, |b| days_left(b, chrono::Utc::now().timestamp()));
    s.key = dir.join("has-key").exists();
    s.paired = dir.join("paired").exists();
    s
}

fn command() -> Result<Command> {
    let dir = home()?;
    let mut c = Command::new(dir.join(PROGRAM));
    c.current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    ttuyrmsh_core::system::no_window(&mut c);
    Ok(c)
}

/// The options every run of it takes.
fn as_device(c: &mut Command) -> Result<()> {
    let dir = home()?;
    c.arg("--device-name").arg(name()).arg("--data-dir").arg(dir.join("data")).arg("--cache-dir").arg(dir.join("cache")).args(["--cache-size", CACHE_MB, "--integrator-name", "ttuyrmsh"]);
    Ok(())
}

/// Gets the latest build from Spotify's site, in the old one's place; the
/// key and the pairing stay.
pub async fn install(http: &Client) -> Result<()> {
    let name = archive().context("Spotify has no player for this computer")?;
    let r = http.get(format!("{FROM}{name}")).timeout(Duration::from_secs(600)).send().await.context("getting Spotify's player")?.error_for_status().context("getting Spotify's player")?;
    if r.content_length().is_some_and(|n| n as usize > MAX) {
        bail!("Spotify's player is bigger than it should be");
    }
    let bytes = r.bytes().await.context("getting Spotify's player")?;
    if bytes.len() > MAX {
        bail!("Spotify's player is bigger than it should be");
    }
    tokio::task::spawn_blocking(move || unpack(name, &bytes)).await?
}

fn unpack(name: &str, bytes: &[u8]) -> Result<()> {
    let dir = home()?;
    let new = dir.join("new");
    let _ = std::fs::remove_dir_all(&new);
    private(&new)?;
    let file = new.join(name);
    std::fs::write(&file, bytes)?;
    // only the program is taken out; Windows' own tar reads .zip too
    let mut tar = Command::new("tar");
    tar.arg("-xf").arg(&file).arg("-C").arg(&new).arg(PROGRAM).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if !ttuyrmsh_core::system::no_window(&mut tar).status().context("unpacking Spotify's player")?.success() {
        bail!("couldn't unpack Spotify's player");
    }
    let program = new.join(PROGRAM);
    let mut ask = Command::new(&program);
    let out = ttuyrmsh_core::system::no_window(ask.arg("--version").stdin(Stdio::null())).output().context("Spotify's player doesn't run here")?;
    let version = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() || built(&version).is_none() {
        bail!("Spotify's player doesn't run here");
    }
    stop();
    std::fs::rename(&program, dir.join(PROGRAM)).context("putting Spotify's player in place")?;
    std::fs::write(dir.join("version"), version)?;
    let _ = std::fs::remove_dir_all(&new);
    Ok(())
}

/// Hands your key to Soloist, which keeps it; never in the command line,
/// where other programs could read it.
pub fn set_key(key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("that isn't a Soloist key");
    }
    stop();
    let dir = home()?;
    private(&dir.join("data"))?;
    let mut c = command()?;
    let mut run = c.arg("setup-api-key").arg("--data-dir").arg(dir.join("data")).stdin(Stdio::piped()).spawn().context("starting Spotify's player")?;
    if let Some(mut i) = run.stdin.take() {
        let _ = writeln!(i, "{key}");
    }
    if !run.wait()?.success() {
        bail!("Spotify's player didn't take the key");
    }
    std::fs::write(dir.join("has-key"), "")?;
    Ok(())
}

/// Shows this computer in your Spotify until you pick it there, once.
pub async fn pair() -> Result<()> {
    stop();
    pair_stop();
    private(&home()?.join("data"))?;
    let mut c = command()?;
    as_device(&mut c)?;
    *PAIRING.lock().unwrap() = Some(spawn_tied({
        c.arg("--pair");
        c
    })?);
    let began = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let ended = match PAIRING.lock().unwrap().as_mut() {
            Some(run) => run.try_wait()?,
            None => bail!("the pairing was cancelled"),
        };
        if let Some(how) = ended {
            *PAIRING.lock().unwrap() = None;
            if !how.success() {
                return Err(why(how.code()));
            }
            std::fs::write(home()?.join("paired"), "")?;
            return Ok(());
        }
        if began.elapsed() > PAIR_WAIT {
            pair_stop();
            bail!("nobody picked this computer in Spotify: try again");
        }
    }
}

/// Runs `c` so that it ends with us, however we end: Linux tells it when the
/// thread that started it is gone, so that is one of its own, that stays.
fn spawn_tied(mut c: Command) -> Result<Child> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        extern "C" {
            fn prctl(option: i32, ...) -> i32;
        }
        const PR_SET_PDEATHSIG: i32 = 1;
        const SIGTERM: std::ffi::c_ulong = 15;
        // SAFETY: one plain system call between fork and exec
        unsafe {
            c.pre_exec(|| {
                prctl(PR_SET_PDEATHSIG, SIGTERM);
                Ok(())
            });
        }
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("player".into()).stack_size(128 << 10).spawn(move || {
            let _ = tell.send(c.spawn());
            loop {
                std::thread::park();
            }
        })?;
        told.recv()?.context("starting Spotify's player")
    }
    #[cfg(not(target_os = "linux"))]
    c.spawn().context("starting Spotify's player")
}

pub fn pair_stop() {
    end(&PAIRING);
}

fn why(code: Option<i32>) -> anyhow::Error {
    match code {
        Some(EXPIRED) => anyhow!("this version of Spotify's player has ended: get the new one in Settings"),
        _ => anyhow!("Spotify's player stopped: check its key in Settings"),
    }
}

/// Runs it, unless it runs already. It takes a few seconds to show among
/// your devices.
pub fn start() -> Result<()> {
    let mut run = RUNNING.lock().unwrap();
    if let Some(r) = run.as_mut() {
        if r.try_wait()?.is_none() {
            return Ok(());
        }
    }
    end_orphan();
    let mut c = command()?;
    as_device(&mut c)?;
    *run = Some(spawn_tied(c)?);
    Ok(())
}

/// Whether the one we started has stopped by itself, and why.
pub fn failed() -> Option<anyhow::Error> {
    let mut run = RUNNING.lock().unwrap();
    let how = run.as_mut()?.try_wait().ok()??;
    *run = None;
    Some(why(how.code()))
}

/// When the app closes: the player goes with it.
pub fn stop() {
    end(&RUNNING);
    end_orphan();
}

/// One left by an app that ended without closing it: it would go on playing
/// with nobody to stop it, and keep a new one from starting. One whose app
/// is open (the window's, for the terminal) is left alone.
fn end_orphan() {
    #[cfg(target_os = "linux")]
    if let Some(pid) = orphan() {
        let _ = Command::new("kill").arg(pid.to_string()).stdin(Stdio::null()).stderr(Stdio::null()).status();
        for _ in 0..20 {
            if !Path::new(&format!("/proc/{pid}")).exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(target_os = "linux")]
fn orphan() -> Option<u32> {
    let dir = home().ok()?;
    let pid: u32 = std::fs::read_to_string(dir.join("data").join("soloist.pid")).ok()?.trim().parse().ok()?;
    // the number may be another program's by now
    if std::fs::read_link(format!("/proc/{pid}/exe")).ok()? != dir.join(PROGRAM) {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let parent = stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.to_string();
    let of = std::fs::read_to_string(format!("/proc/{parent}/comm")).unwrap_or_default();
    (!of.starts_with("ttuyrmsh")).then_some(pid)
}

fn end(what: &Mutex<Option<Child>>) {
    let Some(mut c) = what.lock().unwrap().take() else { return };
    // asked first, so that Spotify hears it leave
    #[cfg(unix)]
    {
        let _ = Command::new("kill").arg(c.id().to_string()).stdin(Stdio::null()).stderr(Stdio::null()).status();
        for _ in 0..20 {
            if !matches!(c.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = c.kill();
    let _ = c.wait();
}

/// Takes the player, its key and its pairing off this computer.
pub fn remove() -> Result<()> {
    pair_stop();
    stop();
    std::fs::remove_dir_all(home()?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_lasts_ninety_days() {
        let b = built("soloist 2.1.1.16 build 1798221707 (20261225) (gf827bc67b2) (linux/x86_64)\n").unwrap();
        assert_eq!(b, 1_798_221_707);
        assert_eq!(days_left(b, b), 90);
        assert_eq!(days_left(b, b + 89 * 86_400 + 1), 0);
        assert_eq!(days_left(b, b + 200 * 86_400), 0);
        assert_eq!(built("something else"), None);
    }

    #[test]
    fn ready_only_with_everything() {
        let s = State { available: true, installed: true, days_left: 5, key: true, paired: true, name: String::new() };
        assert!(s.ready());
        assert!(!State { days_left: 0, ..s.clone() }.ready());
        assert!(!State { key: false, ..s.clone() }.ready());
        assert!(!State { paired: false, ..s }.ready());
    }

    /// This test runs itself again as the app, and kills it.
    #[cfg(target_os = "linux")]
    #[test]
    fn it_ends_with_an_app_that_is_killed() {
        use std::io::BufRead;
        if std::env::var_os("TTUYRMSH_TIED").is_some() {
            let mut c = Command::new("sleep");
            c.arg("60");
            println!("\ntied {}", spawn_tied(c).unwrap().id());
            std::thread::sleep(Duration::from_secs(60));
        }
        let mut app = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "player::tests::it_ends_with_an_app_that_is_killed", "--nocapture"])
            .env("TTUYRMSH_TIED", "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = std::io::BufReader::new(app.stdout.take().unwrap()).lines().map_while(|l| l.ok()).find_map(|l| l.strip_prefix("tied ").map(str::to_string)).unwrap();
        // gone, or ended and not yet collected
        let runs = || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "));
        std::thread::sleep(Duration::from_millis(300));
        assert!(runs());
        app.kill().unwrap();
        app.wait().unwrap();
        let began = Instant::now();
        while runs() && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!runs());
    }

    /// The real program, with a made-up key: XDG_DATA_HOME must be a folder
    /// for this, or yours is replaced.
    #[tokio::test]
    #[ignore]
    async fn live_steps() {
        assert!(std::env::var("TTUYRMSH_PLAYER_TEST").is_ok_and(|d| home().unwrap().starts_with(d)));
        install(&Client::new()).await.unwrap();
        let s = state();
        assert!(s.installed && s.days_left > 0 && !s.key);
        assert!(set_key("two words").is_err());
        set_key("made-up-key").unwrap();
        assert!(state().key && !state().ready());
        start().unwrap();
        std::thread::sleep(Duration::from_secs(4));
        println!("stopped by itself: {:?}", failed());
        // the app gone without closing it: another start takes it away
        #[cfg(target_os = "linux")]
        {
            assert_eq!(orphan(), None, "its app is open");
            stop();
            let mut c = command().unwrap();
            as_device(&mut c).unwrap();
            // through a shell that ends at once
            assert!(Command::new("sh").args(["-c", "\"$0\" \"$@\" >/dev/null 2>&1 &"]).arg(c.get_program()).args(c.get_args()).status().unwrap().success());
            std::thread::sleep(Duration::from_secs(2));
            let left = orphan().expect("one with no app");
            start().unwrap();
            assert!(!Path::new(&format!("/proc/{left}")).exists());
            std::thread::sleep(Duration::from_secs(2));
            assert!(failed().is_none(), "the new one runs");
        }
        let began = Instant::now();
        stop();
        println!("closed in {:?}", began.elapsed());
        let pairing = tokio::spawn(pair());
        tokio::time::sleep(Duration::from_secs(3)).await;
        pair_stop();
        println!("pairing: {:?}", pairing.await.unwrap());
        // the key again, over a player that has closed: its lock is gone
        set_key("another-key").unwrap();
        remove().unwrap();
        assert!(!state().installed && !state().key);
    }
}
