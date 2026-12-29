//! A terminal's keeper: a small process of its own, this program run as
//! `--term-host`, that holds the pty, so a session goes on while the window
//! is closed, updated or gone. The window talks to it over a socket and,
//! opened again, finds it there with the last of what it wrote.
//!
//! Frames, both ways: a kind, the length (4 bytes, big end first), the
//! bytes. A kind it does not know is skipped: the keeper may be of an
//! earlier version than the window.
//!
//!   from the keeper: H who it is (once connected) · R the replay's size
//!     (once attached) · O what the terminal wrote · E ended, 1: well
//!   from the window: A attach · I typed · S its size · K end it

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::process::CommandExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::term::{io, size, spawn, Spec};

pub const FLAG: &str = "--term-host";
/// of what it wrote, kept to show again
const KEPT: usize = 512 << 10;
/// a longer frame is not one of ours
const LONGEST: usize = 4 << 20;

extern "C" {
    fn setsid() -> i32;
}

/// Who a keeper is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hello {
    pub id: String,
    /// what runs there
    pub pid: u32,
    /// since when, ms
    pub at: i64,
}

/// What comes first once attached: `bytes` of what was written before, for
/// a terminal of this size.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Replay {
    pub cols: u16,
    pub rows: u16,
    pub bytes: usize,
}

fn send(mut to: &UnixStream, kind: u8, bytes: &[u8]) -> std::io::Result<()> {
    let mut head = [kind, 0, 0, 0, 0];
    head[1..].copy_from_slice(&(bytes.len() as u32).to_be_bytes());
    to.write_all(&head)?;
    to.write_all(bytes)
}

fn receive(mut from: &UnixStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let n = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if n > LONGEST {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; n];
    from.read_exact(&mut bytes)?;
    Ok((head[0], bytes))
}

/// Where the sockets are: a folder only you can open, and one for each
/// ttuyrmsh configuration, so that a test never meets your sessions.
fn folder() -> Result<PathBuf, String> {
    let config = ttuyrmsh_core::session::config_dir().map_err(crate::live::err)?;
    let dir = match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()) {
        Some(run) => {
            // FNV-1a: the same in every version, which std's hasher is not
            let sum = config.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
            run.join(format!("ttuyrmsh-{sum:016x}"))
        }
        None => config.join("terms"),
    };
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(io)?;
    let meta = std::fs::symlink_metadata(&dir).map_err(io)?;
    if !meta.is_dir() || meta.mode() & 0o077 != 0 {
        return Err(format!("{} is open to others", dir.display()));
    }
    Ok(dir)
}

fn socket(id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err("not a session's id".into());
    }
    // short: a socket's path has little room (104 bytes on macOS)
    Ok(folder()?.join(id.replace('-', "")))
}

// -- the window's side

/// A connection to a keeper.
pub struct Link {
    pub hello: Hello,
    stream: UnixStream,
    well: Arc<Mutex<Option<bool>>>,
}

impl Link {
    fn to(path: &Path) -> Result<Link, std::io::Error> {
        let stream = UnixStream::connect(path)?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let (kind, bytes) = receive(&stream)?;
        let hello = serde_json::from_slice(&bytes).ok().filter(|_| kind == b'H').ok_or(std::io::ErrorKind::InvalidData)?;
        stream.set_read_timeout(None)?;
        Ok(Link { hello, stream, well: Arc::default() })
    }

    /// From now on what it writes is read here, from the replay on.
    pub fn attach(&self) -> Result<(Replay, Output), String> {
        send(&self.stream, b'A', &[]).map_err(io)?;
        let stream = self.stream.try_clone().map_err(io)?;
        loop {
            let (kind, bytes) = receive(&stream).map_err(io)?;
            if kind == b'R' {
                let replay = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                return Ok((replay, Output { stream, left: Vec::new(), at: 0, well: self.well.clone() }));
            }
        }
    }

    /// Not attached: whether it is still there.
    pub fn alive(&self) -> bool {
        let mut one = [0u8; 1];
        let _ = self.stream.set_nonblocking(true);
        let got = (&self.stream).read(&mut one);
        let _ = self.stream.set_nonblocking(false);
        matches!(got, Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
    }

    pub fn write(&self, bytes: &[u8]) -> Result<(), String> {
        bytes.chunks(LONGEST).try_for_each(|b| send(&self.stream, b'I', b)).map_err(io)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let (c, r) = (cols.to_be_bytes(), rows.to_be_bytes());
        send(&self.stream, b'S', &[c[0], c[1], r[0], r[1]]).map_err(io)
    }

    /// Ends it, and waits a little for it to be gone.
    pub fn end(&self) {
        let _ = send(&self.stream, b'K', &[]);
        let _ = self.stream.set_read_timeout(Some(Duration::from_millis(200)));
        let from = std::time::Instant::now();
        while from.elapsed() < Duration::from_secs(3) {
            match receive(&self.stream) {
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
                Ok(_) => {}
            }
        }
    }

    /// It ended by itself, and well.
    pub fn well(&self) -> bool {
        self.well.lock().is_ok_and(|w| *w == Some(true))
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both); // its reader too
    }
}

/// What the terminal writes, as a pty's reader gives it.
pub struct Output {
    stream: UnixStream,
    left: Vec<u8>,
    at: usize,
    well: Arc<Mutex<Option<bool>>>,
}

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.at == self.left.len() {
            match receive(&self.stream)? {
                (b'O', bytes) => (self.left, self.at) = (bytes, 0),
                (b'E', bytes) => {
                    if let Ok(mut w) = self.well.lock() {
                        *w = Some(bytes.first() == Some(&1));
                    }
                    return Ok(0);
                }
                _ => {}
            }
        }
        let n = buf.len().min(self.left.len() - self.at);
        buf[..n].copy_from_slice(&self.left[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// A keeper for `spec`, started.
pub fn start(spec: &Spec) -> Result<Link, String> {
    let path = socket(&spec.id)?;
    // this very program, though an update put another in its place
    let me = if cfg!(target_os = "linux") { PathBuf::from("/proc/self/exe") } else { std::env::current_exe().map_err(io)? };
    let mut child = Command::new(me).arg0("ttuyrmsh-term").arg(FLAG).current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(io)?;
    let told = (|| {
        let mut line = serde_json::to_vec(spec).map_err(|e| e.to_string())?;
        line.push(b'\n');
        child.stdin.take().ok_or("no input")?.write_all(&line).map_err(io)?;
        let mut said = String::new();
        std::io::BufReader::new(child.stdout.take().ok_or("no output")?).read_line(&mut said).map_err(io)?;
        match said.trim() {
            "ok" => Ok(()),
            "" => Err("the terminal's keeper did not start".to_string()),
            e => Err(e.to_string()),
        }
    })();
    // waited for, so that it leaves nothing behind while the window is open
    let _ = std::thread::Builder::new().name("term-wait".into()).stack_size(64 << 10).spawn(move || child.wait());
    told?;
    Link::to(&path).map_err(io)
}

/// The keepers there are, left by a window that closed.
pub fn found() -> Vec<Link> {
    let Ok(dir) = folder() else { return Vec::new() };
    let mut all = Vec::new();
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match Link::to(&f.path()) {
            Ok(l) => all.push(l),
            // killed, without the time to take its socket away
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => drop(std::fs::remove_file(f.path())),
            Err(_) => {}
        }
    }
    all
}

pub fn find(id: &str) -> Result<Link, String> {
    Link::to(&socket(id)?).map_err(|_| "that terminal is closed".into())
}

// -- the keeper

/// The last of what was written, and the modes set before it.
#[derive(Default)]
struct Past {
    bytes: Vec<u8>,
    /// private modes (`CSI ? n h`) of the part let go: the mouse, the
    /// pastes, the cursor… A window that comes later must have them too
    modes: BTreeMap<u32, bool>,
}

impl Past {
    fn add(&mut self, b: &[u8]) {
        self.bytes.extend_from_slice(b);
        if self.bytes.len() < 2 * KEPT {
            return;
        }
        // let go up to a line's end, never in the middle of a sequence
        let from = self.bytes.len() - KEPT;
        let cut = self.bytes[from..].iter().position(|b| *b == b'\n').map_or(from, |i| from + i + 1);
        for (n, on) in modes(&self.bytes[..cut]) {
            self.modes.insert(n, on);
        }
        self.bytes.drain(..cut);
    }

    fn whole(&self) -> Vec<u8> {
        let mut all = Vec::with_capacity(self.bytes.len() + 64);
        // 2026 holds the drawing till its end, which may be long gone
        for (n, on) in self.modes.iter().filter(|(n, _)| **n != 2026) {
            all.extend_from_slice(format!("\x1b[?{n}{}", if *on { 'h' } else { 'l' }).as_bytes());
        }
        all.extend_from_slice(&self.bytes);
        all
    }
}

fn modes(b: &[u8]) -> Vec<(u32, bool)> {
    let mut all = Vec::new();
    let mut i = 0;
    while let Some(at) = b[i..].windows(3).position(|w| w == b"\x1b[?") {
        i += at + 3;
        let n = b[i..].iter().take_while(|c| c.is_ascii_digit() || **c == b';').count();
        if let Some(end @ (b'h' | b'l')) = b.get(i + n) {
            let list = String::from_utf8_lossy(&b[i..i + n]);
            all.extend(list.split(';').filter_map(|x| x.parse().ok()).map(|x| (x, *end == b'h')));
        }
        i += n;
    }
    all
}

struct Keeper {
    past: Past,
    /// the window attached; one at a time, the last to come
    to: Option<UnixStream>,
    cols: u16,
    rows: u16,
}

/// This process, as a keeper: what to run comes in its input.
pub fn run() {
    // away from the window's session: its end is not ours
    // SAFETY: no arguments; it only fails for a group's leader
    unsafe { setsid() };
    let told = |s: &str| {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{}", s.replace('\n', " ")).and_then(|_| out.flush());
    };
    if let Err(e) = keep(|| told("ok")) {
        told(&e);
    }
}

fn keep(ready: impl FnOnce()) -> Result<(), String> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(io)?;
    let spec: Spec = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    drop(line);
    let path = socket(&spec.id)?;
    if UnixStream::connect(&path).is_ok() {
        return Err("that session is already open here".into());
    }
    let _ = std::fs::remove_file(&path);
    let door = UnixListener::bind(&path).map_err(io)?;
    let (pty, mut child) = spawn(&spec).inspect_err(|_| drop(std::fs::remove_file(&path)))?;
    let mut reader = pty.try_clone_reader().map_err(crate::live::err)?;
    let writer = Arc::new(Mutex::new(pty.take_writer().map_err(crate::live::err)?));
    let hello = Hello { id: spec.id.clone(), pid: child.process_id().unwrap_or(0), at: chrono::Utc::now().timestamp_millis() };
    let hello = Arc::new(serde_json::to_vec(&hello).map_err(|e| e.to_string())?);
    let pty = Arc::new(Mutex::new(pty));
    let killer = Arc::new(Mutex::new(child.clone_killer()));
    let state = Arc::new(Mutex::new(Keeper { past: Past::default(), to: None, cols: spec.cols, rows: spec.rows }));
    // the attached one again, to cut it off while a write to it waits
    let now: Arc<Mutex<Option<UnixStream>>> = Arc::default();
    ready();

    let (s, here) = (state.clone(), path.clone());
    std::thread::Builder::new().name("term-door".into()).stack_size(128 << 10).spawn(move || {
        for c in door.incoming().flatten() {
            let (here, hello, state, now, writer, pty, killer) = (here.clone(), hello.clone(), s.clone(), now.clone(), writer.clone(), pty.clone(), killer.clone());
            let _ = std::thread::Builder::new().name("term-window".into()).stack_size(128 << 10).spawn(move || -> Option<()> {
                send(&c, b'H', &hello).ok()?;
                while let Ok((kind, bytes)) = receive(&c) {
                    match kind {
                        b'A' => {
                            if let Some(old) = now.lock().ok()?.replace(c.try_clone().ok()?) {
                                let _ = old.shutdown(std::net::Shutdown::Both);
                            }
                            let mut s = state.lock().ok()?;
                            let all = s.past.whole();
                            let replay = Replay { cols: s.cols, rows: s.rows, bytes: all.len() };
                            send(&c, b'R', &serde_json::to_vec(&replay).ok()?).ok()?;
                            send(&c, b'O', &all).ok()?;
                            s.to = Some(c.try_clone().ok()?);
                        }
                        b'I' => {
                            let mut w = writer.lock().ok()?;
                            let _ = w.write_all(&bytes).and_then(|_| w.flush());
                        }
                        b'S' if bytes.len() >= 4 => {
                            let (cols, rows) = (u16::from_be_bytes([bytes[0], bytes[1]]), u16::from_be_bytes([bytes[2], bytes[3]]));
                            let _ = pty.lock().ok()?.resize(size(cols, rows));
                            if let Ok(mut s) = state.lock() {
                                (s.cols, s.rows) = (cols, rows);
                            }
                        }
                        b'K' => {
                            let _ = killer.lock().ok()?.kill(); // a hang-up, as a closed terminal gives
                            // when all of it goes, so does this process (below); else the
                            // pty closes with us, and what is left gets its own hang-up
                            std::thread::sleep(Duration::from_secs(1));
                            hard_kill(serde_json::from_slice::<Hello>(&hello).ok()?.pid);
                            let _ = std::fs::remove_file(&here);
                            std::process::exit(0);
                        }
                        _ => {}
                    }
                }
                None
            });
        }
    }).map_err(io)?;

    let mut buf = [0u8; 16 << 10];
    loop {
        let n = reader.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        let Ok(mut s) = state.lock() else { break };
        s.past.add(&buf[..n]);
        // a window that went away: it goes on without one
        if s.to.as_ref().is_some_and(|to| send(to, b'O', &buf[..n]).is_err()) {
            s.to = None;
        }
    }
    // its output ends a moment before it does
    let mut well = false;
    for _ in 0..50 {
        if let Ok(Some(status)) = child.try_wait() {
            well = status.success();
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = std::fs::remove_file(&path);
    if let Ok(s) = state.lock() {
        if let Some(to) = &s.to {
            let _ = send(to, b'E', &[u8::from(well)]);
        }
    }
    Ok(())
}

/// Still there after the hang-up.
fn hard_kill(pid: u32) {
    if pid > 0 {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).stderr(Stdio::null()).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_let_go_leaves_its_modes() {
        let mut p = Past::default();
        p.add(b"\x1b[?2004h\x1b[?1000;1006h\x1b[?2026h\x1b[?25l");
        for i in 0..200_000 {
            p.add(format!("line {i}\r\n").as_bytes());
        }
        p.add(b"\x1b[?25h");
        assert!(p.bytes.len() < 2 * KEPT);
        assert!(p.bytes.starts_with(b"line "));
        let all = p.whole();
        assert!(all.starts_with(b"\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[?2004hline "));
        assert!(all.ends_with(b"line 199999\r\n\x1b[?25h"));
    }

    #[test]
    fn only_an_id_names_a_socket() {
        assert!(socket("../x").is_err());
        assert!(socket("").is_err());
    }
}
