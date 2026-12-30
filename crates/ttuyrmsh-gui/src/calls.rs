//! Calls in the GUI: the TUI's program runs the call (`ttuyrmsh call
//! --meeting <link> --events`, or `--to`, or `--ring` for one that rings
//! here), a process of its own, so the media stack (WebRTC) is loaded only
//! while a call runs and never in the GUI. Its news come as JSON lines,
//! emitted to the page as `call`; the page's asks go back as words (mute,
//! camera, screen, admit, look, hangup, and the devices: call_send). The GUI closing closes its input:
//! the call hangs up (one still ringing goes on ringing elsewhere).

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager};

/// The running call's input, while one runs.
static RUNNING: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// Calls ringing here: each one's input, and whether we took it (its news
/// are then the running call's).
static RINGS: Mutex<BTreeMap<u64, (ChildStdin, Arc<AtomicBool>)>> = Mutex::new(BTreeMap::new());

/// The program that runs calls: the first one built with them (the one next
/// to us may not be, in a developer's build). Asked again until there is one.
fn exe() -> Option<PathBuf> {
    static FOUND: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut found = FOUND.lock().ok()?;
    if !found.as_ref().is_some_and(|p| p.is_file()) {
        *found = crate::claude::tui_exes().find(|p| {
            let mut cmd = Command::new(p);
            cmd.args(["call", "--help"]).stdin(Stdio::null()).stderr(Stdio::null());
            ttuyrmsh_core::system::no_window(&mut cmd);
            cmd.output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("--ring"))
        });
    }
    found.clone()
}

/// Where the last call's log is: one call only, on this computer only.
/// Times, events and codes; no names, addresses, links, sound or pictures.
const LAST_LOG: &str = "last-call.log";

fn log_path(name: &str) -> Option<PathBuf> {
    Some(ttuyrmsh_core::session::cache_dir().ok()?.join(name))
}

/// A log to start, empty and only ours to read; none when it can't be
/// written: the call goes on without it.
fn new_log(name: &str) -> Option<String> {
    let path = log_path(name)?;
    ttuyrmsh_core::session::write_private(&path, b"").ok()?;
    path.to_str().map(str::to_string)
}

/// A ring's own log: it becomes the last call's once answered, so one that
/// was not takes nothing away.
fn ring_log(id: u64) -> String {
    format!("ring-{id}.log")
}

#[tauri::command(async)]
pub fn call_available() -> bool {
    exe().is_some()
}

/// Starts `ttuyrmsh call <args> --events`: its input, and each of its news
/// to `news`; None once it ended.
fn start(args: &[&str], mut news: impl FnMut(Option<serde_json::Value>) + Send + 'static) -> Result<ChildStdin, String> {
    let exe = exe().ok_or("the ttuyrmsh program (it runs calls) isn't installed")?;
    let mut cmd = Command::new(exe);
    cmd.arg("call").args(args).arg("--events");
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    ttuyrmsh_core::system::no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("starting the call: {e}"))?;
    let input = child.stdin.take().ok_or("the call has no input")?;
    let out = child.stdout.take().ok_or("the call has no output")?;
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if let Ok(v) = serde_json::from_str(&line) {
                news(Some(v));
            }
        }
        let _ = child.wait();
        news(None);
    });
    Ok(input)
}

/// The running call's last news that name people, as the call told them.
static NAMED: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());

fn show(h: &AppHandle, mut v: serde_json::Value) {
    if let Ok(names) = h.state::<crate::App>().names.read() {
        nicknamed(&mut v, |mri| names.nick(mri).map(str::to_string));
    }
    let _ = h.emit("call", v);
}

/// People by your nicknames for them, as in the chats.
fn nicknamed(v: &mut serde_json::Value, nick: impl Fn(&str) -> Option<String>) {
    for p in v["people"].as_array_mut().into_iter().flatten() {
        if let Some(n) = p["mri"].as_str().and_then(&nick) {
            p["name"] = n.into();
        }
    }
    let mris: Vec<Option<String>> = v["mris"].as_array().into_iter().flatten().map(|m| m.as_str().and_then(&nick)).collect();
    for (name, n) in v["names"].as_array_mut().into_iter().flatten().zip(mris) {
        if let Some(n) = n {
            *name = n.into();
        }
    }
}

/// A nickname changed: the call's names again.
pub fn renamed(h: &AppHandle) {
    let last = NAMED.lock().map(|l| l.clone()).unwrap_or_default();
    for v in last {
        show(h, v);
    }
}

/// The last picture of each line, until the page takes it. Never a queue:
/// some seventy come in a second, and a page that fell behind would draw
/// old ones first, with your typing waiting its turn after them.
static PICTURES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
/// The page was told there are some, and has not come for them yet.
static TOLD: AtomicBool = AtomicBool::new(false);

fn no_pictures() {
    if let Ok(mut p) = PICTURES.lock() {
        p.clear();
    }
    TOLD.store(false, Ordering::Release);
}

/// The new pictures of `lines` (the ones in sight).
#[tauri::command]
pub fn call_pictures(lines: Vec<String>) -> BTreeMap<String, String> {
    TOLD.store(false, Ordering::Release);
    let Ok(mut p) = PICTURES.lock() else { return BTreeMap::new() };
    lines.into_iter().filter_map(|l| p.remove(&l).map(|jpeg| (l, jpeg))).collect()
}

/// The running call's news, to the page.
fn tell(h: &AppHandle, v: Option<serde_json::Value>) {
    if let Some(serde_json::Value::Object(o)) = &v {
        if let (Some("picture"), Some(line), Some(jpeg)) = (o["type"].as_str(), o.get("line").and_then(|l| l.as_str()), o.get("jpeg").and_then(|j| j.as_str())) {
            if let Ok(mut p) = PICTURES.lock() {
                p.insert(line.to_string(), jpeg.to_string());
            }
            if !TOLD.swap(true, Ordering::AcqRel) {
                let _ = h.emit_to("main", "call-pictures", ());
            }
            return;
        }
    }
    // a line may have changed hands, and a call ended has none
    if v.as_ref().is_none_or(|v| v["type"] == "people") {
        no_pictures();
    }
    let over = v.is_none();
    if let Ok(mut last) = NAMED.lock() {
        match &v {
            Some(v) if v["type"] == "people" || v["type"] == "lobby" => {
                last.retain(|had| had["type"] != v["type"]);
                last.push(v.clone());
            }
            None => last.clear(),
            _ => {}
        }
    }
    show(h, v.unwrap_or_else(|| serde_json::json!({ "type": "exit" })));
    // after its last word: the next call (one just answered) starts clean
    if over {
        if let Ok(mut r) = RUNNING.lock() {
            *r = None;
        }
    }
}

fn run(h: AppHandle, args: &[&str]) -> Result<(), String> {
    let mut running = RUNNING.lock().map_err(|e| e.to_string())?;
    if running.is_some() {
        return Err("you are in a call already".into());
    }
    no_pictures();
    let log = new_log(LAST_LOG);
    let mut args = args.to_vec();
    if let Some(l) = &log {
        args.extend(["--log", l.as_str()]);
    }
    *running = Some(start(&args, move |v| tell(&h, v))?);
    Ok(())
}

/// Video in (the others' cameras) and our camera ready, off until asked.
const VIDEO: [&str; 3] = ["--video", "--camera", "--camera-off"];

/// Joins the meeting of `url`, the microphone on if `mic`.
#[tauri::command]
pub fn call_join(h: AppHandle, url: String, mic: bool) -> Result<(), String> {
    let mut args = vec!["--meeting", url.as_str()];
    args.extend(VIDEO);
    if mic {
        args.push("--mic");
    }
    run(h, &args)
}

/// Calls the other one of the 1:1 chat `conv`: it rings there at once.
#[tauri::command]
pub fn call_person(h: AppHandle, conv: String) -> Result<(), String> {
    if ttuyrmsh_core::chatsvc::one_on_one_members(&conv).is_none() {
        return Err("only a 1:1 chat can be called".into());
    }
    let mut args = vec!["--to", conv.as_str()];
    args.extend(VIDEO);
    run(h, &args)
}

/// Someone calls us: a process takes hold of the ring, so it can be
/// answered here and we know when it stops (`ring-end`, with why). The
/// ring's number; none when calls don't run here.
pub fn ring(h: &AppHandle, payload: &serde_json::Value) -> Option<u64> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if !call_available() {
        return None;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let taken = Arc::new(AtomicBool::new(false));
    let (h, ours) = (h.clone(), taken.clone());
    let mut why = String::new();
    // held until it is kept: a call that ends at once is taken away after
    let mut rings = RINGS.lock().ok()?;
    let log = new_log(&ring_log(id));
    let mut args = vec!["--ring", VIDEO[0], VIDEO[1], VIDEO[2]];
    if let Some(l) = &log {
        args.extend(["--log", l.as_str()]);
    }
    let mut input = start(&args, move |v| {
        if ours.load(Ordering::SeqCst) {
            return tell(&h, v);
        }
        match v {
            Some(v) if v["type"] == "ended" => why = v["why"].as_str().unwrap_or_default().to_string(),
            Some(_) => {}
            None => {
                if let Ok(mut r) = RINGS.lock() {
                    r.remove(&id);
                }
                if let Some(p) = log_path(&ring_log(id)) {
                    let _ = std::fs::remove_file(p);
                }
                let _ = h.emit("ring-end", serde_json::json!({ "id": id, "why": why }));
            }
        }
    })
    .ok()?;
    writeln!(input, "{payload}").and_then(|_| input.flush()).ok()?;
    rings.insert(id, (input, taken));
    Some(id)
}

/// Takes the call that rings, leaving the one we are in first.
#[tauri::command(async)]
pub fn call_answer(ring: u64) -> Result<(), String> {
    let _ = call_send("hangup".into());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let mut running = RUNNING.lock().map_err(|e| e.to_string())?;
        if running.is_none() {
            let (mut input, taken) = RINGS.lock().map_err(|e| e.to_string())?.remove(&ring).ok_or("it stopped ringing")?;
            taken.store(true, Ordering::SeqCst);
            if let (Some(from), Some(to)) = (log_path(&ring_log(ring)), log_path(LAST_LOG)) {
                let _ = std::fs::rename(from, to);
            }
            writeln!(input, "answer").and_then(|_| input.flush()).map_err(|e| e.to_string())?;
            *running = Some(input);
            return Ok(());
        }
        drop(running);
        if std::time::Instant::now() > until {
            return Err("the other call did not end".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Refuses it: it stops ringing everywhere.
#[tauri::command]
pub fn call_decline(ring: u64) -> Result<(), String> {
    let mut rings = RINGS.lock().map_err(|e| e.to_string())?;
    let (input, _) = rings.get_mut(&ring).ok_or("it stopped ringing")?;
    writeln!(input, "decline").and_then(|_| input.flush()).map_err(|e| e.to_string())
}

/// An ask of the running call: "mute", "camera", "screen" (on/off), "admit",
/// "look <mri>" (whose camera is shown big; alone, nobody's), "sound" (heard
/// here or not), "hand" (up or down), "react <name>", "mute-person <mri>", "hangup";
/// "sizes <line>=<width> ..." (the pictures in sight, and how wide);
/// "devices" (what there is to call with, told as `devices`), and the picks:
/// "microphone <id>", "speaker <id>", "webcam <id>", "share screen|window <id>";
/// "show" and "play" stop what clips::clip_play started.
#[tauri::command]
pub fn call_send(what: String) -> Result<(), String> {
    let word = what.split(' ').next().unwrap_or_default();
    let says_what = ["look", "microphone", "speaker", "webcam", "share", "mute-person", "react", "light", "sizes"].contains(&word) && !what.contains(['\n', '\r']);
    if !says_what && !["mute", "sound", "hand", "camera", "screen", "devices", "admit", "hangup", "show", "play"].contains(&what.as_str()) {
        return Err("not an ask of a call".into());
    }
    say(|input| writeln!(input, "{what}"))
}

/// A line to the running call.
pub fn say(line: impl FnOnce(&mut ChildStdin) -> std::io::Result<()>) -> Result<(), String> {
    let mut running = RUNNING.lock().map_err(|e| e.to_string())?;
    let input = running.as_mut().ok_or("no call runs")?;
    line(input).and_then(|_| input.flush()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn people_by_their_nicknames() {
        let nick = |mri: &str| (mri == "8:orgid:ana").then(|| "Aninha".to_string());
        let mut v = serde_json::json!({ "type": "people", "people": [{ "mri": "8:orgid:ana", "name": "Ana Souza" }, { "mri": "8:orgid:bia", "name": "Bia Lima" }] });
        super::nicknamed(&mut v, nick);
        assert_eq!((&v["people"][0]["name"], &v["people"][1]["name"]), (&"Aninha".into(), &"Bia Lima".into()));
        let mut v = serde_json::json!({ "type": "lobby", "names": ["Bia Lima", "Ana Souza"], "mris": ["8:orgid:bia", "8:orgid:ana"] });
        super::nicknamed(&mut v, nick);
        assert_eq!(v["names"], serde_json::json!(["Bia Lima", "Aninha"]));
        let mut v = serde_json::json!({ "type": "muted", "muted": true });
        super::nicknamed(&mut v, nick);
        assert_eq!(v["muted"], true);
    }
}
