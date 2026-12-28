//! 📞 A meeting in the terminal, in the agenda's place: everyone as tiles
//! (their cameras and screens, in images or colored blocks), the cameras
//! (nine at most) in a grid or one of them big, the lobby, and the call's buttons. The call itself is the program's
//! own `ttuyrmsh call --meeting <link> --events` (`--to` a person, `--ring`
//! for one that calls us: sound only), a process of its own, as
//! in the GUI: the media stack is loaded only while a call runs. Its news
//! come as JSON lines; the asks go back as words (mute, camera, screen,
//! admit, look, hangup). Its input closing (the TUI quitting) hangs up.

use super::*;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};
use std::io::{BufRead, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// Least time between two decodes of one line's pictures (they come at 8/s).
const PICTURE_EVERY: Duration = Duration::from_millis(150);

pub(super) struct Meeting {
    title: String,
    input: ChildStdin,
    /// set once in the meeting
    since: Option<Instant>,
    /// joining: where it is
    step: String,
    muted: bool,
    camera: bool,
    sharing: bool,
    lobby: Vec<String>,
    people: Vec<Person>,
    /// a 1:1 call: sound only
    one: bool,
    /// the tile picked to be big (its key), if any
    focus: Option<String>,
    /// whose camera the call was last asked to bring sharp
    looked: Option<String>,
    /// line -> its last picture
    pictures: HashMap<String, Picture>,
    picker: Picker,
    /// the call's tick and reader stop with it
    running: Arc<AtomicBool>,
    /// your name, for your tile's initials
    me: String,
    /// over the whole terminal (f): more cells, a sharper picture
    pub(super) full: bool,
    pub(super) area: Rect,
    buttons: Vec<(Rect, Ask)>,
    tiles: Vec<(Rect, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Person {
    mri: String,
    name: String,
    /// their camera is on (past nine of them, with no line)
    camera: bool,
    /// their camera's picture line, when it sends
    line: Option<String>,
    /// their screen's, when they share
    screen: Option<String>,
}

#[derive(Default)]
struct Picture {
    jpeg: Vec<u8>,
    /// drawn at (cols, rows)
    shown: Option<(u16, u16, Protocol)>,
    /// a decode under way
    busy: bool,
    at: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ask {
    Mute,
    Camera,
    Screen,
    Admit,
    Leave,
}

impl Ask {
    fn word(self) -> &'static str {
        match self {
            Ask::Mute => "mute",
            Ask::Camera => "camera",
            Ask::Screen => "screen",
            Ask::Admit => "admit",
            Ask::Leave => "hangup",
        }
    }
}

/// A tile: its key, its name, its picture line, whether a screen.
struct Tile {
    key: String,
    name: String,
    line: Option<String>,
    screen: bool,
}

/// The program that runs calls: this one (TTUYRMSH_CALL_EXE: another,
/// such as bench/fakecall.py's made-up call).
fn call_exe() -> Option<std::path::PathBuf> {
    std::env::var_os("TTUYRMSH_CALL_EXE").map(Into::into).or_else(|| std::env::current_exe().ok())
}

/// Whether this program can run calls (built with them).
pub(super) fn calls_available() -> bool {
    static CAN: OnceLock<bool> = OnceLock::new();
    *CAN.get_or_init(|| {
        let Some(exe) = call_exe() else { return false };
        Command::new(exe)
            .args(["call", "--help"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("--ring"))
    })
}

/// The people of a `people` event.
fn people_of(v: &serde_json::Value) -> Vec<Person> {
    let text = |p: &serde_json::Value, k: &str| p.get(k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    v.get("people")
        .and_then(|p| p.as_array())
        .map(|a| {
            a.iter()
                .map(|p| Person { mri: text(p, "mri").unwrap_or_default(), name: text(p, "name").unwrap_or_default(), camera: p["camera"].as_bool().unwrap_or(false), line: text(p, "line"), screen: text(p, "screen") })
                .collect()
        })
        .unwrap_or_default()
}

/// "0:43", "1:02:03".
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Rows for `cols` columns of a 16:9 picture, cells `font` pixels big.
fn rows_for(cols: u16, font: (u16, u16)) -> u16 {
    ((cols as u32 * 9 * font.0 as u32) / (16 * font.1.max(1) as u32)).max(2) as u16
}

/// The grid that shows `n` 16:9 tiles biggest in `w`×`h` cells, one empty
/// cell between them: (columns, a tile's width, its height).
fn grid(n: u16, w: u16, h: u16, font: (u16, u16)) -> (u16, u16, u16) {
    let mut best = (1, 0, 0);
    for cols in 1..=n.max(1) {
        let rows = n.max(1).div_ceil(cols);
        let tw = (w.saturating_sub(cols - 1)) / cols;
        let th = (h.saturating_sub(rows - 1)) / rows;
        let fit = rows_for(tw.max(1), font).min(th);
        // as wide as its height allows: the picture, not empty sides
        let tw = tw.min((fit as u32 * 16 * font.1.max(1) as u32 / (9 * font.0.max(1) as u32)) as u16 + 1);
        if tw as u32 * fit as u32 > best.1 as u32 * best.2 as u32 {
            best = (cols, tw, fit);
        }
    }
    best
}

/// `size` in the middle of `rect`.
fn centered(rect: Rect, size: ratatui::layout::Size) -> Rect {
    let (w, h) = (size.width.min(rect.width), size.height.min(rect.height));
    Rect::new(rect.x + (rect.width - w) / 2, rect.y + (rect.height - h) / 2, w, h)
}

impl Meeting {
    fn tiles(&self) -> Vec<Tile> {
        let mut all = vec![Tile { key: "me".into(), name: "You".into(), line: self.camera.then(|| "me".to_string()), screen: false }];
        if self.sharing {
            all.push(Tile { key: "screen:me".into(), name: "Your screen".into(), line: Some("screen".into()), screen: true });
        }
        for p in &self.people {
            let name = if p.name.is_empty() { "A guest".to_string() } else { p.name.clone() };
            if let Some(s) = &p.screen {
                all.insert(0, Tile { key: format!("screen:{}", p.mri), name: format!("{name}'s screen"), line: Some(s.clone()), screen: true });
            }
            all.push(Tile { key: p.mri.clone(), name, line: p.line.clone(), screen: false });
        }
        all
    }

    /// The big tile: the one picked, else a screen, else someone else's
    /// camera, else someone else, else you.
    fn big(&self, tiles: &[Tile]) -> usize {
        let pick = |f: &dyn Fn(&Tile) -> bool| tiles.iter().position(f);
        self.focus
            .as_ref()
            .and_then(|k| pick(&|t| &t.key == k))
            .or_else(|| pick(&|t| t.screen && t.key != "screen:me"))
            .or_else(|| pick(&|t| t.key != "me" && !t.screen && t.line.is_some()))
            .or_else(|| pick(&|t| t.key != "me" && !t.screen))
            .unwrap_or(0)
    }

    /// The tiles of the grid, when it is what shows: nobody picked, no
    /// screen shared, two cameras or more (yours last, when on).
    fn in_grid(&self, tiles: &[Tile]) -> Option<Vec<usize>> {
        if self.focus.is_some() || tiles.iter().any(|t| t.screen && t.key != "screen:me") {
            return None;
        }
        let mut cams: Vec<usize> = (0..tiles.len()).filter(|&i| tiles[i].key != "me" && !tiles[i].screen && tiles[i].line.is_some()).collect();
        if cams.len() < 2 {
            return None;
        }
        cams.extend(tiles.iter().position(|t| t.key == "me" && t.line.is_some()));
        Some(cams)
    }

    /// Tells the call whose camera is big: it comes sharper, and past nine
    /// cameras it always has a line.
    fn look(&mut self) {
        let who = self.focus.clone().filter(|k| self.people.iter().any(|p| &p.mri == k));
        if who == self.looked || self.since.is_none() {
            return;
        }
        let word = who.as_ref().map_or("look".to_string(), |w| format!("look {w}"));
        if writeln!(self.input, "{word}").and_then(|_| self.input.flush()).is_ok() {
            self.looked = who;
        }
    }

    fn send(&mut self, ask: Ask) -> std::io::Result<()> {
        writeln!(self.input, "{}", ask.word())?;
        self.input.flush()
    }
}

impl Drop for Meeting {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// A call that rings here, held by its process.
pub(super) struct Ring {
    id: u64,
    input: ChildStdin,
    /// answered: its news are the call's from then on
    taken: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    mri: String,
    name: String,
}

impl Ring {
    pub(super) fn line(&self) -> String {
        format!(" 📞 {} is calling you · Alt+J answer · Alt+N decline ", self.name)
    }
}

/// Starts `ttuyrmsh call <args> --events` and passes its news on. `whose`:
/// a ring's (its number) or the call's (none inside); nobody's any more
/// once its pane is gone.
fn spawn_call(args: &[&str], tx: tokio::sync::mpsc::UnboundedSender<Msg>, whose: impl Fn() -> Option<Option<u64>> + Send + 'static) -> Result<ChildStdin> {
    let mut cmd = Command::new(call_exe().context("no program to run it")?);
    cmd.arg("call").args(args).arg("--events");
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let (Some(input), Some(out)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        anyhow::bail!("no pipes to it");
    };
    std::thread::spawn(move || {
        use base64::Engine;
        let pass = |v: serde_json::Value| {
            let msg = match whose() {
                None => return,
                Some(Some(ring)) => Msg::RingNews(ring, v),
                Some(None) if v["type"] == "picture" => {
                    let Some(jpeg) = v["jpeg"].as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()) else { return };
                    Msg::CallPicture(v["line"].as_str().unwrap_or_default().to_string(), jpeg)
                }
                Some(None) => Msg::Call(v),
            };
            let _ = tx.send(msg);
        };
        for line in std::io::BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if let Ok(v) = serde_json::from_str(&line) {
                pass(v);
            }
        }
        let code = child.wait().ok().and_then(|s| s.code());
        pass(serde_json::json!({ "type": "exit", "code": code }));
    });
    Ok(input)
}

/// How a 1:1 ended, in words; none when only "call ended" says it.
fn one_ended(why: &str) -> Option<&'static str> {
    Some(match why {
        "declined" => "they declined the call",
        "no answer" => "no answer",
        "not available" => "they aren't available now",
        "they hung up" | "cancelled" => "the call ended",
        "answered elsewhere" => "answered on another device",
        "forwarded" => "the call was forwarded",
        _ => return None,
    })
}

impl App {
    /// Joins `url` here when this program runs calls; false when it can't.
    pub(super) fn join_here(&mut self, url: &str, title: &str) -> bool {
        if self.meeting.is_some() {
            self.status = "you are in a call already · F3 shows it".into();
            return true;
        }
        if !calls_available() {
            return false;
        }
        // the others' cameras in, ours ready and off until asked; the
        // microphone off until asked (m)
        self.start_call(&["--meeting", url, "--video", "--camera", "--camera-off"], title, None)
    }

    /// Calls the other one of the 1:1 chat `conv`: it rings there at once.
    pub(super) fn call_person(&mut self, conv: &str, name: &str, mri: String) {
        if self.meeting.is_some() {
            self.status = "you are in a call already · F3 shows it".into();
            return;
        }
        self.start_call(&["--to", conv, "--video", "--camera", "--camera-off"], name, Some((mri, name.to_string())));
    }

    /// Runs `ttuyrmsh call <args>` and shows it; `person`: a 1:1's other one.
    fn start_call(&mut self, args: &[&str], title: &str, person: Option<(String, String)>) -> bool {
        let running = Arc::new(AtomicBool::new(true));
        let on = running.clone();
        match spawn_call(args, self.tx.clone(), move || on.load(Ordering::Relaxed).then_some(None)) {
            Ok(input) => self.show_call(input, running, title, person),
            Err(e) => self.status = format!("couldn't start the call: {e}"),
        }
        true
    }

    /// Someone calls us: a process takes hold of the ring, so it can be
    /// answered here and we know when it stops. False when it can't.
    pub(super) fn take_ring(&mut self, call: &ttuyrmsh_core::trouter::IncomingCall, name: &str) -> bool {
        if !calls_available() {
            return false;
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (taken, running) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(true)));
        let (ours, on) = (taken.clone(), running.clone());
        // its news are the ring's till we answer, then the call's
        let whose = move || if ours.load(Ordering::SeqCst) { on.load(Ordering::Relaxed).then_some(None) } else { Some(Some(id)) };
        let Ok(mut input) = spawn_call(&["--ring", "--video", "--camera", "--camera-off"], self.tx.clone(), whose) else { return false };
        if writeln!(input, "{}", call.payload).and_then(|_| input.flush()).is_err() {
            return false;
        }
        self.rings.push(Ring { id, input, taken, running, mri: call.from.clone(), name: name.to_string() });
        true
    }

    /// Alt+J while it rings: takes the last call, leaving the one we are in.
    pub(super) fn answer_ring(&mut self) {
        let Some(mut ring) = self.rings.pop() else { return };
        // its input closing hangs it up
        self.meeting = None;
        ring.taken.store(true, Ordering::SeqCst);
        if let Err(e) = writeln!(ring.input, "answer").and_then(|_| ring.input.flush()) {
            self.status = format!("couldn't answer: {e}");
            return;
        }
        let name = ring.name.clone();
        self.show_call(ring.input, ring.running, &name, Some((ring.mri, ring.name)));
    }

    /// Alt+N while it rings: it stops ringing everywhere.
    pub(super) fn decline_ring(&mut self) {
        let Some(ring) = self.rings.last_mut() else { return };
        self.status = match writeln!(ring.input, "decline").and_then(|_| ring.input.flush()) {
            Ok(()) => format!("declining {}'s call…", ring.name),
            Err(e) => format!("couldn't decline: {e}"),
        };
    }

    /// News of a call that rings: only its end matters.
    pub(super) fn on_ring_news(&mut self, id: u64, v: serde_json::Value) {
        if !matches!(v["type"].as_str(), Some("ended" | "exit")) {
            return;
        }
        let Some(at) = self.rings.iter().position(|r| r.id == id) else { return };
        let ring = self.rings.remove(at);
        self.status = match v["why"].as_str().unwrap_or_default() {
            "declined" => format!("you declined {}'s call", ring.name),
            "answered elsewhere" => format!("{}'s call was answered on another device", ring.name),
            "cancelled" | "no answer" | "they hung up" | "hung up" | "" => format!("{} stopped calling", ring.name),
            // it still rings in Teams
            _ => {
                self.ringing = Some((ttuyrmsh_core::chatsvc::one_on_one_id(&self.me, &ring.mri), Instant::now()));
                format!("📞 {} is calling, but it couldn't be taken here · Alt+J answer in the browser", ring.name)
            }
        };
    }

    fn show_call(&mut self, input: ChildStdin, running: Arc<AtomicBool>, title: &str, person: Option<(String, String)>) {
        // the clock moves even with no pictures coming
        let (tx, tick) = (self.tx.clone(), running.clone());
        tokio::spawn(async move {
            while tick.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if tx.send(Msg::CallTick).is_err() {
                    break;
                }
            }
        });
        self.meeting = Some(Meeting {
            title: title.to_string(),
            input,
            since: None,
            step: if person.is_some() { "calling…".into() } else { "joining…".into() },
            // a 1:1 starts with it on; a meeting, off
            muted: person.is_none(),
            camera: false,
            sharing: false,
            lobby: Vec::new(),
            one: person.is_some(),
            people: person.into_iter().map(|(mri, name)| Person { mri, name, camera: false, line: None, screen: None }).collect(),
            focus: None,
            looked: None,
            pictures: HashMap::new(),
            me: self.names.get(&self.me).map(|n| n.to_string()).unwrap_or_default(),
            full: false,
            picker: self.previews.picker_or_blocks(),
            running,
            area: Rect::default(),
            buttons: Vec::new(),
            tiles: Vec::new(),
        });
        self.agenda.hidden = false;
        self.focus = Focus::Agenda;
        let verb = if self.meeting.as_ref().is_some_and(|m| m.one) { "in a call with" } else { "joining" };
        self.status = format!("{verb} {}…", fit(title, 40).trim_end());
    }

    pub(super) fn on_call(&mut self, v: serde_json::Value) {
        let Some(m) = self.meeting.as_mut() else { return };
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        let on = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        match v.get("type").and_then(|t| t.as_str()).unwrap_or_default() {
            "step" => {
                let s = text("text");
                if s == "in the call" {
                    m.since = Some(Instant::now());
                    m.step.clear();
                    self.status = format!("in a call with {} · m microphone · h hang up", m.title);
                } else if s == "in the meeting" {
                    m.since = Some(Instant::now());
                    m.step.clear();
                    self.status = "in the meeting · m microphone · c camera · s share your screen · ←→ one big, g all · h leave".into();
                } else if s.starts_with("letting ") || s.starts_with("could not let") || s.starts_with("the camera: ") || (s.starts_with("the screen: ") && s != "the screen: cancelled") {
                    self.status = s;
                } else if m.since.is_none() {
                    m.step = s;
                }
            }
            "muted" => m.muted = on("muted"),
            "camera" => m.camera = on("on"),
            "screen" => m.sharing = on("on"),
            "lobby" => {
                let list = |k: &str| v.get(k).and_then(|n| n.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
                let mris = list("mris");
                m.lobby = list("names").into_iter().enumerate().map(|(i, name)| mris.get(i).and_then(|mri| self.names.nick(mri)).map_or(name, str::to_string)).collect();
            }
            "people" => {
                let had: HashSet<String> = m.people.iter().filter(|p| p.screen.is_some()).map(|p| p.mri.clone()).collect();
                let owners = |people: &[Person]| -> HashMap<String, String> { people.iter().flat_map(|p| [&p.line, &p.screen].into_iter().flatten().map(|l| (l.clone(), p.mri.clone()))).collect() };
                let before = owners(&m.people);
                m.people = people_of(&v);
                // your nicknames, as in the chats
                for p in &mut m.people {
                    if let Some(n) = self.names.nick(&p.mri) {
                        p.name = n.to_string();
                    }
                }
                // a line that changed hands: not the last person's picture on the next one
                for (line, who) in owners(&m.people) {
                    if before.get(&line).is_some_and(|w| *w != who) {
                        m.pictures.remove(&line);
                    }
                }
                let keys: HashSet<String> = m.tiles().into_iter().map(|t| t.key).collect();
                if m.focus.as_ref().is_some_and(|k| !keys.contains(k)) {
                    m.focus = None;
                }
                // a screen just shared goes big, as in Teams
                if let Some(p) = m.people.iter().find(|p| p.screen.is_some() && !had.contains(&p.mri)) {
                    m.focus = Some(format!("screen:{}", p.mri));
                }
                // the pictures of lines no longer sent go
                let lines: HashSet<String> = m.tiles().into_iter().filter_map(|t| t.line).collect();
                m.pictures.retain(|l, _| lines.contains(l));
                m.look();
            }
            kind @ ("ended" | "exit") => {
                let why = text("why");
                self.status = if let Some(words) = one_ended(&why) { words.into() } else if kind == "ended" && !why.is_empty() && why != "hung up" && why != "done" { format!("call ended: {why}") } else { "you left the call".into() };
                self.meeting = None;
                if self.focus == Focus::Agenda {
                    self.focus = Focus::List;
                }
            }
            _ => {}
        }
    }

    pub(super) fn on_call_picture(&mut self, line: String, jpeg: Vec<u8>) {
        let Some(m) = self.meeting.as_mut() else { return };
        let p = m.pictures.entry(line.clone()).or_default();
        p.jpeg = jpeg;
        let size = p.shown.as_ref().map(|(c, r, _)| (*c, *r));
        if let Some((c, r)) = size {
            self.decode_picture(&line, c, r);
        }
    }

    /// One line's last picture made for (cols, rows), off the draw.
    fn decode_picture(&mut self, line: &str, cols: u16, rows: u16) {
        let Some(m) = self.meeting.as_mut() else { return };
        let picker = m.picker.clone();
        let Some(p) = m.pictures.get_mut(line) else { return };
        if p.busy || p.jpeg.is_empty() || p.at.is_some_and(|at| at.elapsed() < PICTURE_EVERY) {
            return;
        }
        p.busy = true;
        p.at = Some(Instant::now());
        let (jpeg, line, tx) = (p.jpeg.clone(), line.to_string(), self.tx.clone());
        tokio::task::spawn_blocking(move || {
            let res = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
                .map_err(anyhow::Error::from)
                // scaled up or down to fill the tile (Fit only shrinks)
                .and_then(|img| Ok(picker.new_protocol(img, ratatui::layout::Size::new(cols, rows), Resize::Scale(Some(image::imageops::FilterType::Triangle)))?));
            let _ = tx.send(Msg::CallDecoded(line, cols, rows, res));
        });
    }

    pub(super) fn on_call_decoded(&mut self, line: String, cols: u16, rows: u16, res: Result<Protocol>) {
        let Some(p) = self.meeting.as_mut().and_then(|m| m.pictures.get_mut(&line)) else { return };
        p.busy = false;
        if let Ok(proto) = res {
            p.shown = Some((cols, rows, proto));
        }
    }

    pub(super) fn key_meeting(&mut self, k: KeyEvent) {
        let Some(m) = self.meeting.as_mut() else { return };
        let ask = match k.code {
            KeyCode::Char('m') => Some(Ask::Mute),
            KeyCode::Char('c') => Some(Ask::Camera),
            KeyCode::Char('s') if !m.one => Some(Ask::Screen),
            KeyCode::Char('a') if !m.lobby.is_empty() => Some(Ask::Admit),
            KeyCode::Char('h') => Some(Ask::Leave),
            KeyCode::Char('f') => {
                m.full = !m.full;
                None
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down | KeyCode::Char('j' | 'k') => {
                let tiles = m.tiles();
                let at = m.big(&tiles) as isize;
                let step = if matches!(k.code, KeyCode::Left | KeyCode::Up | KeyCode::Char('k')) { -1 } else { 1 };
                let next = (at + step).rem_euclid(tiles.len() as isize) as usize;
                m.focus = Some(tiles[next].key.clone());
                m.look();
                None
            }
            // back to everyone's cameras side by side
            KeyCode::Char('g') => {
                m.focus = None;
                m.look();
                None
            }
            KeyCode::Esc if m.full => {
                m.full = false;
                None
            }
            KeyCode::Esc | KeyCode::Tab => {
                m.full = false;
                self.focus = Focus::List;
                None
            }
            _ => None,
        };
        if let Some(ask) = ask {
            self.ask_call(ask);
        }
    }

    fn ask_call(&mut self, ask: Ask) {
        let Some(m) = self.meeting.as_mut() else { return };
        if let Err(e) = m.send(ask) {
            self.status = format!("the call didn't take it: {e}");
        } else if ask == Ask::Screen && !m.sharing {
            self.status = "pick what to share in the system's window".into();
        }
    }

    pub(super) fn click_meeting(&mut self, x: u16, y: u16) {
        self.focus = Focus::Agenda;
        let Some(m) = self.meeting.as_mut() else { return };
        let hit = |r: &Rect| x >= r.x && x < r.right() && y >= r.y && y < r.bottom();
        if let Some(&(_, ask)) = m.buttons.iter().find(|(r, _)| hit(r)) {
            return self.ask_call(ask);
        }
        if let Some((_, key)) = m.tiles.iter().find(|(r, _)| hit(r)) {
            // the big one again: back with the others
            m.focus = (m.focus.as_ref() != Some(key)).then(|| key.clone());
            m.look();
        }
    }

    /// One line for a narrow terminal, above the chat.
    pub(super) fn meeting_strip(&self) -> Option<Line<'static>> {
        let m = self.meeting.as_ref()?;
        let when = m.since.map(|s| clock(s.elapsed())).unwrap_or_else(|| m.step.clone());
        let mut spans = vec![
            Span::styled(" 📞 ", Style::new().fg(Color::LightGreen)),
            Span::styled(fit(&m.title, 30).trim_end().to_string(), Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(format!(" · {when} · {} in it", m.people.len() + 1)),
            Span::styled(if m.muted { " · 🎤 off" } else { " · 🎤 on" }, Style::new().fg(if m.muted { Color::LightRed } else { Color::LightGreen })),
        ];
        if !m.lobby.is_empty() {
            spans.push(Span::styled(format!(" · ⏳ {} waiting", m.lobby.len()), Style::new().fg(Color::Yellow)));
        }
        spans.push(Span::styled(" · F3 the call", Style::new().fg(Color::DarkGray)));
        Some(Line::from(spans))
    }

    pub(super) fn draw_meeting(&mut self, f: &mut Frame, area: Rect) {
        let focused = self.focus == Focus::Agenda;
        let border = self.border(focused);
        let Some(m) = self.meeting.as_mut() else { return };
        let when = m.since.map(|s| clock(s.elapsed())).unwrap_or_default();
        let title = format!(" 📞 {} {when} ", fit(&m.title, (area.width as usize).saturating_sub(12)).trim_end());
        let block = Block::bordered().title(title).border_style(border);
        let inner = block.inner(area);
        f.render_widget(Clear, area);
        f.render_widget(block, area);
        m.area = area;
        m.buttons.clear();
        m.tiles.clear();
        if inner.width < 10 || inner.height < 6 {
            return;
        }
        let dim = Style::new().fg(Color::Rgb(130, 130, 140));
        let mut y = inner.y;
        let bottom = inner.bottom() - 1; // the buttons' row
        if m.since.is_none() {
            f.render_widget(Paragraph::new(Line::styled(fit(&format!(" {}", m.step), inner.width as usize), dim)), Rect::new(inner.x, y, inner.width, 1));
            y += 1;
        }
        if !m.lobby.is_empty() {
            let who = if m.lobby.len() == 1 { format!("{} is waiting", m.lobby[0]) } else { format!("{} are waiting", m.lobby.len()) };
            let row = Rect::new(inner.x, y, inner.width, 1);
            let label = " let in (a) ";
            let lw = label.chars().count() as u16;
            f.render_widget(Paragraph::new(Line::styled(fit(&format!(" ⏳ {who}"), (inner.width.saturating_sub(lw)) as usize), Style::new().fg(Color::Yellow))), row);
            let b = Rect::new(inner.right().saturating_sub(lw), y, lw.min(inner.width), 1);
            f.render_widget(Paragraph::new(label).style(Style::new().fg(Color::Black).bg(Color::Yellow)), b);
            m.buttons.push((b, Ask::Admit));
            y += 2;
        }
        let tiles = m.tiles();
        // the cameras side by side, everyone else by name below
        let cams = m.in_grid(&tiles);
        // or the big tile, then the rest two by two, as many as fit
        let big = m.big(&tiles);
        let room = bottom.saturating_sub(y + 1);
        let font = { let f = m.picker.font_size(); (f.width, f.height) };
        let rest: Vec<usize> = (0..tiles.len()).filter(|&i| i != big).collect();
        // the others in rows of tiles about 34 columns wide (2 in the pane,
        // more full screen); the big one leaves room for one row of them
        let mut places: Vec<(Rect, usize)> = Vec::new();
        let mut unseen: Vec<usize> = Vec::new();
        if let Some(cams) = &cams {
            unseen = (0..tiles.len()).filter(|i| !cams.contains(i)).collect();
            let high = bottom.saturating_sub(y + 1 + u16::from(!unseen.is_empty()));
            let (cols, tw, th) = grid(cams.len() as u16, inner.width, high, font);
            let left = inner.x + inner.width.saturating_sub(cols * tw + cols - 1) / 2;
            for (n, &i) in cams.iter().enumerate() {
                let (c, r) = (n as u16 % cols, n as u16 / cols);
                places.push((Rect::new(left + c * (tw + 1), y + r * (th + 1), tw, th), i));
            }
            y += (cams.len() as u16).div_ceil(cols) * (th + 1);
        } else {
            let across = (inner.width / 34).clamp(2, 6);
            let small_w = inner.width.saturating_sub(across - 1) / across;
            let small_rows = rows_for(small_w, font).clamp(3, 12);
            let keep = if rest.is_empty() { 0 } else { small_rows + 2 };
            let big_rows = rows_for(inner.width, font).min(room.saturating_sub(keep).max(room / 2)).max(3);
            places.push((Rect::new(inner.x, y, inner.width, big_rows), big));
            y += big_rows + 1;
            for (n, row) in rest.chunks(across as usize).enumerate() {
                if y + small_rows > bottom.saturating_sub(1) {
                    unseen = rest[n * across as usize..].to_vec();
                    break;
                }
                for (k, &i) in row.iter().enumerate() {
                    places.push((Rect::new(inner.x + k as u16 * (small_w + 1), y, small_w, small_rows), i));
                }
                y += small_rows + 1;
            }
        }
        if !unseen.is_empty() && y < bottom {
            // 📷: a camera on past the nine shown (picking them brings it)
            let on = |key: &str| m.people.iter().any(|p| p.mri == key && p.camera && p.line.is_none());
            let names: Vec<String> = unseen.iter().map(|&i| if on(&tiles[i].key) { format!("{} 📷", tiles[i].name) } else { tiles[i].name.clone() }).collect();
            f.render_widget(Paragraph::new(Line::styled(fit(&format!(" +{}: {}", unseen.len(), names.join(", ")), inner.width as usize), dim)), Rect::new(inner.x, y, inner.width, 1));
        }
        let mut wanted: Vec<(String, u16, u16)> = Vec::new();
        for (rect, i) in places {
            let t = &tiles[i];
            m.tiles.push((rect, t.key.clone()));
            let picked = i == big && m.focus.is_some();
            let bg = if t.screen { Color::Rgb(20, 20, 26) } else { Color::Rgb(34, 34, 44) };
            f.render_widget(Block::new().style(Style::new().bg(bg)), rect);
            let pic = t.line.as_ref().and_then(|l| m.pictures.get(l).map(|p| (l, p)));
            match pic {
                Some((l, p)) => {
                    match &p.shown {
                        // in the middle; the old size's till the new one is made
                        Some((_, _, proto)) if proto.size().width <= rect.width && proto.size().height <= rect.height => f.render_widget(Image::new(proto), centered(rect, proto.size())),
                        _ => {}
                    }
                    if p.shown.as_ref().is_none_or(|(c, r, _)| (*c, *r) != (rect.width, rect.height)) {
                        wanted.push((l.clone(), rect.width, rect.height));
                    }
                }
                None => {
                    // no picture: their initials in the middle
                    let name = if t.key == "me" && !m.me.is_empty() { &m.me } else { &t.name };
                    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase();
                    let mid = Rect::new(rect.x, rect.y + rect.height.saturating_sub(1) / 2, rect.width, 1);
                    f.render_widget(Paragraph::new(Line::styled(initials, Style::new().fg(Color::Rgb(180, 180, 200)).add_modifier(Modifier::BOLD))).alignment(Alignment::Center).style(Style::new().bg(bg)), mid);
                }
            }
            // the name on the tile's last row
            let icon = if t.screen { "🖥 " } else { "" };
            let label = fit(&format!(" {icon}{} ", t.name), rect.width as usize);
            let label = label.trim_end().to_string() + " ";
            let st = if picked { Style::new().fg(Color::Black).bg(Color::Cyan) } else { Style::new().fg(Color::White).bg(Color::Rgb(20, 20, 20)) };
            let lw = (unicode_width::UnicodeWidthStr::width(label.as_str()) as u16).min(rect.width);
            f.render_widget(Paragraph::new(Line::styled(label, st)), Rect::new(rect.x, rect.bottom() - 1, lw, 1));
        }
        // the buttons
        let buttons: [(String, Style, Ask); 4] = [
            (if m.camera { " 📷 c ".into() } else { " 📷 off c ".into() }, if m.camera { Style::new().fg(Color::Black).bg(Color::Rgb(160, 160, 240)) } else { Style::new().fg(Color::White).bg(Color::Rgb(60, 60, 70)) }, Ask::Camera),
            (if m.sharing { " 🖥 sharing s ".into() } else { " 🖥 s ".into() }, if m.sharing { Style::new().fg(Color::Black).bg(Color::Rgb(160, 160, 240)) } else { Style::new().fg(Color::White).bg(Color::Rgb(60, 60, 70)) }, Ask::Screen),
            (if m.muted { " 🎤 off m ".into() } else { " 🎤 m ".into() }, if m.muted { Style::new().fg(Color::White).bg(Color::Rgb(60, 60, 70)) } else { Style::new().fg(Color::Black).bg(Color::LightGreen) }, Ask::Mute),
            (" 📞 leave h ".into(), Style::new().fg(Color::White).bg(Color::Rgb(196, 49, 75)), Ask::Leave),
        ];
        // a 1:1 shares no screen
        let buttons: Vec<_> = buttons.into_iter().filter(|(_, _, ask)| !m.one || matches!(ask, Ask::Mute | Ask::Camera | Ask::Leave)).collect();
        let total: u16 = buttons.iter().map(|(l, _, _)| unicode_width::UnicodeWidthStr::width(l.as_str()) as u16 + 1).sum();
        let mut x = inner.x + inner.width.saturating_sub(total) / 2;
        for (label, st, ask) in buttons {
            let w = unicode_width::UnicodeWidthStr::width(label.as_str()) as u16;
            if x + w > inner.right() {
                break;
            }
            let r = Rect::new(x, bottom, w, 1);
            f.render_widget(Paragraph::new(label).style(st), r);
            m.buttons.push((r, ask));
            x += w + 1;
        }
        for (line, c, r) in wanted {
            self.decode_picture(&line, c, r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_a_call_to_someone_ended() {
        assert_eq!(one_ended("declined"), Some("they declined the call"));
        assert_eq!(one_ended("hung up"), None);
    }

    #[test]
    fn the_clock() {
        assert_eq!(clock(Duration::from_secs(43)), "0:43");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }

    #[test]
    fn nine_tiles_fill_the_pane() {
        // cells 10x20: full screen three by three, a narrow pane fewer columns
        let (cols, w, h) = grid(9, 150, 40, (10, 20));
        assert_eq!(cols, 3);
        assert!(3 * w + 2 <= 150 && 3 * h + 2 <= 40);
        let (cols, w, h) = grid(9, 44, 40, (10, 20));
        assert_eq!(cols, 2);
        assert!(2 * w < 44 && 5 * h + 4 <= 40);
        // no room: no panic
        grid(9, 3, 2, (10, 20));
        grid(0, 10, 10, (10, 20));
    }

    #[test]
    fn people_from_an_event() {
        let v = serde_json::json!({ "type": "people", "people": [
            { "mri": "8:orgid:a", "name": "Ana", "camera": true, "line": "3", "screen": null },
            { "mri": "8:orgid:b", "name": "", "line": null, "screen": "7" },
        ] });
        let p = people_of(&v);
        assert_eq!(p[0], Person { mri: "8:orgid:a".into(), name: "Ana".into(), camera: true, line: Some("3".into()), screen: None });
        assert_eq!(p[1].screen.as_deref(), Some("7"));
        assert_eq!(p[1].line, None);
    }
}
