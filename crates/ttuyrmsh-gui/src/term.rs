//! Claude Code itself, in a terminal of the app (`ui/term.js`, xterm.js):
//! each session on a pty of ours, held by a process of its own so that it
//! outlives the window (`term_host.rs`; on Windows, by this one). What runs
//! there is `agents.rs`' matter.
//!
//! What it writes goes to the page in batches, one per screen refresh (two a
//! second for a terminal out of sight, which nobody sees drawn), and
//! waits while the page is behind: a flood fills the pty, not the memory.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, InvokeResponseBody};
use ttuyrmsh_core::ai;

use crate::live::err;
#[cfg(unix)]
use crate::term_host as host;

/// between a batch and the next: the first after a pause, as a key's letter,
/// goes at once
const GATHER: Duration = Duration::from_millis(12);
/// the same, for a terminal out of sight, unless this much waits
const GATHER_UNSEEN: Duration = Duration::from_millis(500);
const UNSEEN_HELD: usize = 64 << 10;
/// most of it held here, and most sent that the page has not drawn yet
const HELD: usize = 256 << 10;

#[derive(Default)]
struct Flow {
    held: Vec<u8>,
    /// sent, not yet drawn
    ahead: usize,
    ended: bool,
    /// its terminal is not on screen
    unseen: bool,
}

/// Who holds the pty.
#[cfg_attr(unix, allow(dead_code))] // `Here` is Windows'
enum Side {
    /// this process: it ends with the window
    Here { master: Box<dyn MasterPty + Send>, writer: Box<dyn Write + Send>, child: Box<dyn Child + Send + Sync> },
    /// a process of its own, which goes on without it (`term_host.rs`)
    #[cfg(unix)]
    Host(host::Link),
}

struct Term {
    at: SystemTime,
    pid: Option<u32>,
    side: Side,
    /// None: left by an earlier window, not shown in this one yet
    flow: Option<Arc<(Mutex<Flow>, Condvar)>>,
}

type Terms = HashMap<String, Term>;
static TERMS: Mutex<Option<Terms>> = Mutex::new(None);

/// The terminals, with the ones an earlier window left.
fn terms<T>(f: impl FnOnce(&mut Terms) -> T) -> Result<T, String> {
    let mut all = TERMS.lock().map_err(|_| "terminals")?;
    Ok(f(all.get_or_insert_with(|| {
        #[cfg(unix)]
        return host::found().into_iter().map(|l| (l.hello.id.clone(), Term::kept(l, None))).collect();
        #[cfg(not(unix))]
        Terms::new()
    })))
}

impl Term {
    #[cfg(unix)]
    fn kept(l: host::Link, flow: Option<Arc<(Mutex<Flow>, Condvar)>>) -> Term {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(l.hello.at.max(0) as u64);
        Term { at, pid: Some(l.hello.pid).filter(|p| *p > 0), side: Side::Host(l), flow }
    }

    fn on(&self) -> bool {
        match (&self.flow, &self.side) {
            (Some(f), _) => f.0.lock().is_ok_and(|s| !s.ended),
            #[cfg(unix)]
            (None, Side::Host(l)) => l.alive(),
            _ => false,
        }
    }
}

fn with<T>(id: &str, f: impl FnOnce(&mut Term) -> Result<T, String>) -> Result<T, String> {
    terms(|t| f(t.get_mut(id).ok_or("that terminal is closed")?))?
}

pub(crate) fn io(e: std::io::Error) -> String {
    e.to_string()
}

pub(crate) fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.clamp(2, 500), cols: cols.clamp(10, 1000), pixel_width: 0, pixel_height: 0 }
}

/// What runs in a terminal.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Spec {
    pub id: String,
    line: Vec<OsString>,
    dir: PathBuf,
    /// of our environment: what it does not get, and what it gets besides
    without: Vec<OsString>,
    with: Vec<(String, OsString)>,
    pub cols: u16,
    pub rows: u16,
}

pub(crate) fn spawn(spec: &Spec) -> Result<(Box<dyn MasterPty + Send>, Box<dyn Child + Send + Sync>), String> {
    let mut cmd = CommandBuilder::from_argv(spec.line.clone());
    cmd.cwd(&spec.dir);
    spec.without.iter().for_each(|k| cmd.env_remove(k));
    spec.with.iter().for_each(|(k, v)| cmd.env(k, v));
    let pty = native_pty_system().openpty(size(spec.cols, spec.rows)).map_err(err)?;
    let child = pty.slave.spawn_command(cmd).map_err(err)?;
    Ok((pty.master, child))
}

/// Runs `line` in folder `dir`, as terminal `id`. `out` gets what it
/// writes; an empty batch is its end. `config`: the Claude Code folder (the
/// account) it must use, when it isn't your shell's to choose.
pub fn open(id: &str, line: Vec<OsString>, dir: &Path, config: Option<&Path>, cols: u16, rows: u16, out: Channel<InvokeResponseBody>) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("no folder {}", dir.display()));
    }
    // the measurements run something else
    let line = match std::env::var("TTUYRMSH_GUI_TERM_RUN") {
        Ok(run) => vec!["sh".into(), "-c".into(), run.into()],
        Err(_) => line,
    };
    let without = std::env::vars_os().map(|(k, _)| k).filter(|k| ai::not_ours(&k.to_string_lossy())).collect();
    let mut with: Vec<(String, OsString)> = vec![("TERM".into(), "xterm-256color".into()), ("COLORTERM".into(), "truecolor".into())];
    with.extend(config.map(|c| ("CLAUDE_CONFIG_DIR".into(), c.into())));
    with.extend(ai::api_key().map(|k| ("ANTHROPIC_API_KEY".into(), k.into())));
    let spec = Spec { id: id.into(), line, dir: dir.into(), without, with, cols, rows };

    #[cfg(unix)]
    {
        let link = host::start(&spec)?;
        let (_, output) = link.attach()?;
        let flow = follow(output, out)?;
        terms(|t| t.insert(id.to_string(), Term::kept(link, Some(flow))))?;
    }
    #[cfg(not(unix))]
    {
        let (master, child) = spawn(&spec)?;
        let reader = master.try_clone_reader().map_err(err)?;
        let writer = master.take_writer().map_err(err)?;
        let flow = follow(reader, out)?;
        let (at, pid) = (SystemTime::now(), child.process_id());
        terms(|t| t.insert(id.to_string(), Term { at, pid, side: Side::Here { master, writer, child }, flow: Some(flow) }))?;
    }
    Ok(())
}

/// A terminal's size, and how many bytes of what `out` gets first were
/// written before: the page draws them, and answers nothing they ask.
#[derive(Serialize)]
pub struct Again {
    id: String,
    cols: u16,
    rows: u16,
    bytes: usize,
}

/// Terminal `id`, running since before this window, shown in it.
#[tauri::command(async)]
pub fn term_attach(id: String, out: Channel<InvokeResponseBody>) -> Result<Again, String> {
    #[cfg(unix)]
    {
        let link = host::find(&id)?;
        let (r, output) = link.attach()?;
        let flow = follow(output, out)?;
        let had = terms(|t| t.insert(id.clone(), Term::kept(link, Some(flow))))?;
        drop(had);
        Ok(Again { id, cols: r.cols, rows: r.rows, bytes: r.bytes })
    }
    #[cfg(not(unix))]
    {
        let _ = (id, out);
        Err("that terminal is closed".into())
    }
}

/// Reads a terminal and sends it to the page.
fn follow(mut reader: impl Read + Send + 'static, out: Channel<InvokeResponseBody>) -> Result<Arc<(Mutex<Flow>, Condvar)>, String> {
    let flow = Arc::new((Mutex::new(Flow::default()), Condvar::new()));

    let f = flow.clone();
    let thread = |name: &str| std::thread::Builder::new().name(name.into()).stack_size(128 << 10);
    thread("term-read").spawn(move || {
        let mut buf = [0u8; 16 << 10];
        loop {
            let n = reader.read(&mut buf).unwrap_or(0);
            let Ok(mut s) = f.0.lock() else { return };
            while n > 0 && s.held.len() >= HELD && !s.ended {
                s = match f.1.wait(s) { Ok(s) => s, Err(_) => return };
            }
            if n == 0 || s.ended {
                s.ended = true;
                f.1.notify_all();
                return;
            }
            s.held.extend_from_slice(&buf[..n]);
            f.1.notify_all();
        }
    }).map_err(io)?;

    let f = flow.clone();
    let mut last = Instant::now();
    thread("term-send").spawn(move || loop {
        let (batch, ended) = {
            let Ok(mut s) = f.0.lock() else { return };
            loop {
                if s.ended {
                    break;
                }
                if s.held.is_empty() || s.ahead >= HELD {
                    s = match f.1.wait(s) { Ok(s) => s, Err(_) => return };
                    continue;
                }
                let gap = if s.unseen && s.held.len() < UNSEEN_HELD { GATHER_UNSEEN } else { GATHER };
                let left = gap.saturating_sub(last.elapsed());
                if left.is_zero() {
                    break;
                }
                s = match f.1.wait_timeout(s, left) { Ok(s) => s.0, Err(_) => return };
            }
            last = Instant::now();
            let b = std::mem::take(&mut s.held);
            s.ahead += b.len();
            f.1.notify_all();
            (b, s.ended)
        };
        if !batch.is_empty() && out.send(InvokeResponseBody::Raw(batch)).is_err() {
            return;
        }
        if ended {
            let _ = out.send(InvokeResponseBody::Raw(Vec::new()));
            return;
        }
    }).map_err(io)?;

    Ok(flow)
}

/// The terminals still running: id, its process, and since when.
pub fn running() -> Vec<(String, Option<u32>, Duration)> {
    terms(|all| {
        all.retain(|_, t| t.flow.is_some() || t.on());
        all.iter().filter(|(_, t)| t.on()).map(|(id, t)| (id.clone(), t.pid, t.at.elapsed().unwrap_or_default())).collect()
    })
    .unwrap_or_default()
}

/// Whether terminal `id` ends with the window.
pub fn ends_with_us(id: &str) -> bool {
    terms(|t| t.get(id).is_some_and(|t| matches!(t.side, Side::Here { .. }))).unwrap_or(false)
}

/// What you type there.
#[tauri::command(async)]
pub fn term_write(id: String, text: String) -> Result<(), String> {
    with(&id, |t| match &mut t.side {
        Side::Here { writer, .. } => writer.write_all(text.as_bytes()).and_then(|_| writer.flush()).map_err(io),
        #[cfg(unix)]
        Side::Host(l) => l.write(text.as_bytes()),
    })
}

#[tauri::command]
pub fn term_size(id: String, cols: u16, rows: u16) -> Result<(), String> {
    with(&id, |t| match &t.side {
        Side::Here { master, .. } => master.resize(size(cols, rows)).map_err(err),
        #[cfg(unix)]
        Side::Host(l) => l.resize(cols, rows),
    })
}

/// Terminal `id` came on screen, or left it.
#[tauri::command]
pub fn term_seen(id: String, seen: bool) -> Result<(), String> {
    with(&id, |t| {
        let Some(flow) = &t.flow else { return Ok(()) };
        flow.0.lock().map_err(|_| "terminal")?.unseen = !seen;
        flow.1.notify_all();
        Ok(())
    })
}

/// The page drew `n` more bytes.
#[tauri::command]
pub fn term_ack(id: String, n: usize) -> Result<(), String> {
    with(&id, |t| {
        let Some(flow) = &t.flow else { return Ok(()) };
        let mut s = flow.0.lock().map_err(|_| "terminal")?;
        s.ahead = s.ahead.saturating_sub(n);
        flow.1.notify_all();
        Ok(())
    })
}

/// Closed: Claude gets the hang-up a closed terminal gives. The
/// conversation stays, for `claude --resume`. True when it had ended by
/// itself and well: an error's last words are worth keeping on screen.
#[tauri::command(async)]
pub fn term_close(id: String) -> Result<bool, String> {
    let Some(t) = terms(|t| t.remove(&id))? else { return Ok(false) };
    let mut over = false;
    if let Some(f) = &t.flow {
        if let Ok(mut s) = f.0.lock() {
            over = std::mem::replace(&mut s.ended, true);
            f.1.notify_all();
        }
    }
    match t.side {
        #[cfg(unix)]
        Side::Host(l) => {
            if !over {
                l.end();
            }
            Ok(over && l.well())
        }
        Side::Here { master, writer, mut child } => {
            // its output ends a moment before it does
            let mut well = false;
            for _ in 0..if over { 50 } else { 0 } {
                if let Ok(Some(status)) = child.try_wait() {
                    well = status.success();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            drop((master, writer));
            let _ = child.wait();
            Ok(well)
        }
    }
}
