//! Claude Code itself, in a terminal of the app (`ui/term.js`, xterm.js):
//! each session on a pty of ours. What runs there is `agents.rs`' matter.
//!
//! What it writes goes to the page in batches, one per screen refresh, and
//! waits while the page is behind: a flood fills the pty, not the memory.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use tauri::ipc::{Channel, InvokeResponseBody};
use ttuyrmsh_core::ai;

use crate::live::err;

/// a batch waits this long for more
const GATHER: Duration = Duration::from_millis(12);
/// most of it held here, and most sent that the page has not drawn yet
const HELD: usize = 256 << 10;

#[derive(Default)]
struct Flow {
    held: Vec<u8>,
    /// sent, not yet drawn
    ahead: usize,
    ended: bool,
}

struct Term {
    at: std::time::Instant,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    flow: Arc<(Mutex<Flow>, Condvar)>,
}

static TERMS: Mutex<Option<HashMap<String, Term>>> = Mutex::new(None);

fn with<T>(id: &str, f: impl FnOnce(&mut Term) -> Result<T, String>) -> Result<T, String> {
    let mut terms = TERMS.lock().map_err(|_| "terminals")?;
    f(terms.as_mut().and_then(|t| t.get_mut(id)).ok_or("that terminal is closed")?)
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.clamp(2, 500), cols: cols.clamp(10, 1000), pixel_width: 0, pixel_height: 0 }
}

/// Runs `line` in folder `dir`, as terminal `id`. `out` gets what it
/// writes; an empty batch is its end. `config`: the Claude Code folder (the
/// account) it must use, when it isn't your shell's to choose.
pub fn open(id: &str, line: Vec<std::ffi::OsString>, dir: &Path, config: Option<&Path>, cols: u16, rows: u16, out: Channel<InvokeResponseBody>) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("no folder {}", dir.display()));
    }
    // the measurements run something else
    let line = match std::env::var("TTUYRMSH_GUI_TERM_RUN") {
        Ok(run) => vec!["sh".into(), "-c".into(), run.into()],
        Err(_) => line,
    };
    let mut cmd = CommandBuilder::from_argv(line);
    cmd.cwd(dir);
    for (k, _) in std::env::vars_os() {
        if ai::not_ours(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    if let Some(config) = config {
        cmd.env("CLAUDE_CONFIG_DIR", config);
    }
    if let Some(key) = ai::api_key() {
        cmd.env("ANTHROPIC_API_KEY", key);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");

    let pty = native_pty_system().openpty(size(cols, rows)).map_err(err)?;
    let child = pty.slave.spawn_command(cmd).map_err(err)?;
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().map_err(err)?;
    let writer = pty.master.take_writer().map_err(err)?;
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
    thread("term-send").spawn(move || loop {
        {
            let Ok(mut s) = f.0.lock() else { return };
            while !s.ended && (s.held.is_empty() || s.ahead >= HELD) {
                s = match f.1.wait(s) { Ok(s) => s, Err(_) => return };
            }
        }
        std::thread::sleep(GATHER);
        let (batch, ended) = {
            let Ok(mut s) = f.0.lock() else { return };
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

    TERMS.lock().map_err(|_| "terminals")?.get_or_insert_default().insert(id.to_string(), Term { at: std::time::Instant::now(), master: pty.master, writer, child, flow });
    Ok(())
}

/// The terminals still running: id, its process, and since when.
pub fn running() -> Vec<(String, Option<u32>, Duration)> {
    let Ok(terms) = TERMS.lock() else { return Vec::new() };
    let on = |t: &Term| t.flow.0.lock().is_ok_and(|s| !s.ended);
    terms.iter().flatten().filter(|(_, t)| on(t)).map(|(id, t)| (id.clone(), t.child.process_id(), t.at.elapsed())).collect()
}

/// What you type there.
#[tauri::command(async)]
pub fn term_write(id: String, text: String) -> Result<(), String> {
    with(&id, |t| t.writer.write_all(text.as_bytes()).and_then(|_| t.writer.flush()).map_err(io))
}

#[tauri::command]
pub fn term_size(id: String, cols: u16, rows: u16) -> Result<(), String> {
    with(&id, |t| t.master.resize(size(cols, rows)).map_err(err))
}

/// The page drew `n` more bytes.
#[tauri::command]
pub fn term_ack(id: String, n: usize) -> Result<(), String> {
    with(&id, |t| {
        let mut s = t.flow.0.lock().map_err(|_| "terminal")?;
        s.ahead = s.ahead.saturating_sub(n);
        t.flow.1.notify_all();
        Ok(())
    })
}

/// Closed: Claude gets the hang-up a closed terminal gives. The
/// conversation stays, for `claude --resume`. True when it had ended by
/// itself and well: an error's last words are worth keeping on screen.
#[tauri::command(async)]
pub fn term_close(id: String) -> Result<bool, String> {
    let gone = TERMS.lock().map_err(|_| "terminals")?.as_mut().and_then(|t| t.remove(&id));
    let Some(mut t) = gone else { return Ok(false) };
    let mut over = false;
    if let Ok(mut s) = t.flow.0.lock() {
        over = std::mem::replace(&mut s.ended, true);
        t.flow.1.notify_all();
    }
    // its output ends a moment before it does
    let mut well = false;
    for _ in 0..if over { 50 } else { 0 } {
        if let Ok(Some(status)) = t.child.try_wait() {
            well = status.success();
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = t.child.kill();
    drop((t.master, t.writer));
    let _ = t.child.wait();
    Ok(well)
}
