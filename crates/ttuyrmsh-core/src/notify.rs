//! Desktop notifications (both front-ends): on Linux through `notify-send`
//! (or, in the grouped-with-recent-messages mode, through the notification
//! service's D-Bus interface directly, falling back to `notify-send` when
//! there is no session bus, over SSH for one), toasts on Windows, the
//! Notification Center on macOS.
//!
//! Messages can be grouped: while they keep coming, one notification is
//! *replaced* with "N new messages" and the latest ones, instead of
//! stacking one card per message in the notification list; one such
//! card per conversation, as Teams has one per chat. How they are shown
//! is configurable ([`Mode`]): grouped with the latest messages (through
//! D-Bus on Linux), grouped with only the newest message, or one card per
//! message. The last two avoid D-Bus and its memory.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How messages are shown in the desktop's notification list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// One card per conversation, replaced as messages arrive, listing the
    /// latest ones (on Linux, through the notification service's D-Bus
    /// interface: it can expand the card and hears when it is dismissed).
    #[default]
    Grouped = 0,
    /// One card per conversation, replaced with only its newest message.
    Latest = 1,
    /// A separate notification for every message.
    Separate = 2,
}

impl Mode {
    /// The setting name used by the front-ends ("grouped", "latest",
    /// "separate").
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "grouped" => Some(Mode::Grouped),
            "latest" => Some(Mode::Latest),
            "separate" => Some(Mode::Separate),
            _ => None,
        }
    }
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Grouped as u8);

/// The notification style in use.
pub fn mode() -> Mode {
    match MODE.load(Ordering::Relaxed) {
        1 => Mode::Latest,
        2 => Mode::Separate,
        _ => Mode::Grouped,
    }
}

/// Changes the notification style. Groups from the previous style are
/// dropped, so a card is never replaced through another service.
pub fn set_mode(new: Mode) {
    if MODE.swap(new as u8, Ordering::Relaxed) != new as u8 {
        groups().clear();
    }
}

/// Whether the cards make their sound (Teams' "Play sounds with
/// notifications"): off asks the notification service for silence.
static SOUND: AtomicBool = AtomicBool::new(true);

pub fn set_sound(on: bool) {
    SOUND.store(on, Ordering::Relaxed);
}

/// How long after the last message a new one still joins the same group.
const GROUP_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Lines of the latest messages kept in the grouped body.
const GROUP_LINES: usize = 4;
/// Longest a message may be inside the grouped body, so one long message
/// does not push the others out of sight.
const ITEM_CHARS: usize = 60;
/// Between the messages of the grouped body: a break. A plain "\n" does not
/// work in GNOME's shell, which turns it into a space (and shows "&#10;"
/// literally, and U+2028 as a white box). U+2029, the Unicode PARAGRAPH
/// SEPARATOR, goes through and is drawn as a break (the card collapsed shows
/// the first message, expanded all of them). Everywhere else "\n" is what
/// servers honour; Windows toasts take it too.
fn sep() -> &'static str {
    static SEP: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    SEP.get_or_init(|| {
        let gnome = cfg!(not(windows)) && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("gnome")));
        if gnome { "\u{2029}" } else { "\n" }
    })
}

/// One message ("who: text") of the group on one line: whitespace (and line breaks) made
/// single spaces, cut with "…" when long.
fn item(who: &str, text: &str) -> String {
    let line = if who.is_empty() { text.to_string() } else { format!("{who}: {text}") };
    let flat = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= ITEM_CHARS {
        flat
    } else {
        format!("{}…", flat.chars().take(ITEM_CHARS - 1).collect::<String>().trim_end())
    }
}

struct Group {
    count: usize,
    lines: Vec<String>,
    last: Instant,
    /// The notification service's id of the card showing the group (0: none
    /// known yet), to replace it by.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    id: u32,
}

fn groups() -> std::sync::MutexGuard<'static, Vec<(String, Group)>> {
    GROUPS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What to do when the user clicks a notification (or its "Open" button),
/// given what it is about (its key: a conversation's id, "" for none): e.g.
/// bring the window forward. Linux only; set it once, early.
pub fn set_on_activate(f: impl Fn(&str) + Send + Sync + 'static) {
    let _ = ON_ACTIVATE.set(Box::new(f));
}

type OnActivate = Box<dyn Fn(&str) + Send + Sync>;
static ON_ACTIVATE: std::sync::OnceLock<OnActivate> = std::sync::OnceLock::new();

/// The cards showing (as far as we know) and what each is about, to take
/// them away once that is read. Linux only.
static CARDS: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());
/// Most cards remembered (the oldest is forgotten first).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const MAX_CARDS: usize = 200;

fn cards() -> std::sync::MutexGuard<'static, Vec<(String, u32)>> {
    CARDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A card is up: its id joins the ones about `key`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn card_up(cards: &mut Vec<(String, u32)>, key: &str, id: u32) {
    cards.retain(|(_, i)| *i != id);
    if cards.len() >= MAX_CARDS {
        cards.remove(0);
    }
    cards.push((key.to_string(), id));
}

/// The ids of the cards about `key`, which are no longer up.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn cards_down(cards: &mut Vec<(String, u32)>, key: &str) -> Vec<u32> {
    let ids = cards.iter().filter(|(k, _)| k == key).map(|(_, i)| *i).collect();
    cards.retain(|(k, _)| k != key);
    ids
}

/// What `key` is about was read: its cards leave the desktop's list, and the
/// next message starts a new one. On Windows and macOS they stay.
pub fn desktop_close(key: &str) {
    groups().retain(|(k, _)| k != key);
    #[cfg(target_os = "linux")]
    if mode() == Mode::Grouped {
        dbus::close(key);
    } else {
        send::close(key);
    }
}

/// The count on the app's icon in the dock (Ubuntu's, KDE's…), on Linux:
/// the dock finds the icon by its launcher's file name. 0 takes it away.
#[cfg(target_os = "linux")]
pub fn launcher_count(n: i64) {
    dbus::count(n);
}

/// One group per conversation, as Teams has one card per chat. Few at a
/// time: they leave when their window passes.
static GROUPS: Mutex<Vec<(String, Group)>> = Mutex::new(Vec::new());
/// Most conversations kept at once (the quietest goes first).
const MAX_GROUPS: usize = 20;

/// Adds a message to its conversation's group at `now`: how many there are
/// now and the body listing the latest.
fn add(groups: &mut Vec<(String, Group)>, chat: &str, who: &str, text: &str, now: Instant) -> (usize, String) {
    groups.retain(|(_, g)| now.saturating_duration_since(g.last) <= GROUP_WINDOW);
    let at = match groups.iter().position(|(k, _)| k == chat) {
        Some(i) => i,
        None => {
            if groups.len() >= MAX_GROUPS {
                if let Some(old) = (0..groups.len()).min_by_key(|&i| groups[i].1.last) {
                    groups.remove(old);
                }
            }
            groups.push((chat.to_string(), Group { count: 0, lines: Vec::new(), last: now, id: 0 }));
            groups.len() - 1
        }
    };
    let g = &mut groups[at].1;
    g.last = now;
    g.count += 1;
    g.lines.push(item(who, text));
    if g.lines.len() > GROUP_LINES {
        g.lines.remove(0);
    }
    let more = g.count.saturating_sub(GROUP_LINES);
    // the newest first: a collapsed card shows only the start of the body
    let mut lines: Vec<&str> = g.lines.iter().rev().map(String::as_str).collect();
    if more > 0 {
        let rest = format!("… +{more}");
        lines.push(&rest);
        return (g.count, lines.join(sep()));
    }
    (g.count, lines.join(sep()))
}

/// A message of the conversation `chat` (its id), titled `title`, from
/// `who`; never waits for it. Several from one conversation in a row
/// collapse into one notification, updated in place; each conversation
/// has its own. With [`Mode::Separate`], every message gets its own card.
pub fn desktop_notify(chat: &str, title: &str, who: &str, text: &str) {
    let mode = mode();
    let summary = if who == title || who.is_empty() { title.to_string() } else { format!("{who} — {title}") };
    if mode == Mode::Separate {
        show(summary, text.to_string(), Card::Alone { key: chat.to_string() }, false);
        return;
    }
    let (count, grouped) = add(&mut groups(), chat, who, text, Instant::now());
    if count == 1 {
        show(summary, text.to_string(), Card::Group { chat: chat.to_string(), replace: false }, mode == Mode::Grouped);
    } else {
        let body = if mode == Mode::Grouped { grouped } else { item(who, text) };
        show(format!("{count} new messages — {title}"), body, Card::Group { chat: chat.to_string(), replace: true }, mode == Mode::Grouped);
    }
}

/// For what must not be folded into the group (an incoming call).
pub fn desktop_alert(title: &str, text: &str) {
    desktop_card("", title, text);
}

/// A card of its own about `key`: a click gives it to the hook
/// ([`set_on_activate`]), and [`desktop_close`] takes the card away.
pub fn desktop_card(key: &str, title: &str, text: &str) {
    show(title.to_string(), text.to_string(), Card::Alone { key: key.to_string() }, mode() == Mode::Grouped);
}

/// Which card a notification is for.
enum Card {
    /// Its own card, about `key`.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Alone { key: String },
    /// The conversation's group card: `replace` it when one is showing,
    /// else start it.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Group { chat: String, replace: bool },
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Card {
    /// The id of the card to replace (0: none).
    fn replaces(&self) -> u32 {
        match self {
            Card::Group { chat, replace: true } => groups().iter().find(|(k, _)| k == chat).map_or(0, |(_, g)| g.id),
            _ => 0,
        }
    }

    /// It is up, as `id`.
    fn is_up(&self, id: u32) {
        let key = match self {
            Card::Group { chat, .. } => {
                if let Some((_, g)) = groups().iter_mut().find(|(k, _)| k == chat) {
                    g.id = id;
                }
                chat
            }
            Card::Alone { key } => key,
        };
        card_up(&mut cards(), key, id);
    }
}

#[cfg(target_os = "linux")]
fn show(summary: String, text: String, card: Card, rich: bool) {
    if rich {
        dbus::send(summary, text, card);
    } else {
        send::send(summary, text, card);
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn show(summary: String, text: String, card: Card, _rich: bool) {
    send::send(summary, text, card);
}

/// `notify-send` run one at a time on a worker thread, started at the first
/// notification (the caller never waits, and an app that never notifies pays
/// nothing). A group's card is replaced by the id `notify-send --print-id`
/// gave for it: the shell's own replace-by-id, which GNOME honours (the
/// `x-canonical-private-synchronous` hint, which it does not).
#[cfg(not(any(windows, target_os = "macos")))]
mod send {
    use super::{cards, cards_down, Card};
    use std::process::{Command, Stdio};
    use std::sync::{mpsc, OnceLock};

    enum Job {
        Show { summary: String, text: String, card: Card },
        Close(String),
    }

    static TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

    /// Nothing went out yet: nothing to take away.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn close(key: &str) {
        if let Some(tx) = TX.get() {
            let _ = tx.send(Job::Close(key.to_string()));
        }
    }

    pub fn send(summary: String, text: String, card: Card) {
        let tx = TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || worker(rx));
            tx
        });
        let _ = tx.send(Job::Show { summary, text, card });
    }

    fn worker(rx: mpsc::Receiver<Job>) {
        for job in rx {
            match job {
                Job::Show { summary, text, card } => {
                    if let Some(id) = run(&summary, &text, card.replaces()) {
                        card.is_up(id);
                    }
                }
                Job::Close(key) => {
                    let ids = cards_down(&mut cards(), &key);
                    ids.into_iter().for_each(close_id);
                }
            }
        }
    }

    /// `notify-send` has no way to close one: `gdbus` does it.
    fn close_id(id: u32) {
        let _ = Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications"])
            .args(["--method", "org.freedesktop.Notifications.CloseNotification", &id.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// The card's id, when this `notify-send` can tell it (libnotify 0.8+);
    /// older ones get a plain notification, one card each.
    pub fn run(summary: &str, text: &str, replaces: u32) -> Option<u32> {
        let mut cmd = Command::new("notify-send");
        cmd.args(["--app-name=ttuyrmsh", "--icon=mail-message-new", "--print-id"]);
        if !super::SOUND.load(super::Ordering::Relaxed) {
            cmd.arg("--hint=boolean:suppress-sound:true");
        }
        if replaces > 0 {
            cmd.arg(format!("--replace-id={replaces}"));
        }
        let out = cmd.arg(summary).arg(text).stdin(Stdio::null()).stderr(Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().parse().ok(),
            _ => {
                let _ = Command::new("notify-send")
                    .args(["--app-name=ttuyrmsh", "--icon=mail-message-new"])
                    .arg(summary)
                    .arg(text)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                None
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod dbus {
    use super::{cards, cards_down, groups, Card, ON_ACTIVATE};
    use std::collections::HashMap;
    use std::sync::{mpsc, OnceLock};
    use zbus::blocking::{Connection, MessageIterator};
    use zbus::zvariant::Value;
    use zbus::MatchRule;

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";

    enum Job {
        Show { summary: String, text: String, card: Card },
        Close(String),
        Count(i64),
        /// a dock came up: it has not heard the count
        CountAgain,
    }

    static TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

    /// Hands the job to a worker thread, started on first use: the caller
    /// (a UI loop) never waits for the bus, and an app that never notifies
    /// pays nothing.
    fn job(job: Job) {
        let tx = TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || worker(rx));
            tx
        });
        let _ = tx.send(job);
    }

    pub fn send(summary: String, text: String, card: Card) {
        job(Job::Show { summary, text, card });
    }

    /// Nothing went out yet: nothing to take away.
    pub fn close(key: &str) {
        if TX.get().is_some() {
            job(Job::Close(key.to_string()));
        }
    }

    pub fn count(n: i64) {
        if n > 0 || TX.get().is_some() {
            job(Job::Count(n));
        }
    }

    fn worker(rx: mpsc::Receiver<Job>) {
        // no session bus (SSH, a container): notify-send, as before
        let conn = Connection::session().ok();
        if let Some(c) = &conn {
            let c = c.clone();
            std::thread::spawn(move || listen(c));
        }
        let mut counted: Option<i64> = None;
        for job in rx {
            match job {
                Job::Show { summary, text, card } => {
                    let replaces = card.replaces();
                    let again = matches!(card, Card::Group { replace: true, .. });
                    let id = conn
                        .as_ref()
                        .and_then(|c| notify(c, &summary, &text, again, replaces).ok())
                        .or_else(|| super::send::run(&summary, &text, replaces));
                    if let Some(id) = id {
                        card.is_up(id);
                    }
                }
                Job::Close(key) => {
                    let ids = cards_down(&mut cards(), &key);
                    if let Some(c) = &conn {
                        for id in ids {
                            // already gone: an error, and that is fine
                            let _ = c.call_method(Some(SERVICE), PATH, Some(SERVICE), "CloseNotification", &id);
                        }
                    }
                }
                Job::Count(n) => {
                    if let Some(c) = &conn {
                        if counted.is_none() {
                            let c = c.clone();
                            std::thread::spawn(move || docks(c));
                        }
                        tell_docks(c, n);
                        counted = Some(n);
                    }
                }
                Job::CountAgain => {
                    if let (Some(c), Some(n)) = (&conn, counted) {
                        tell_docks(c, n);
                    }
                }
            }
        }
    }

    /// The launchers this app can be the icon of: the one it was opened by,
    /// else the package's and the one a build from source has.
    fn launchers() -> Vec<String> {
        let var = |k: &str| std::env::var(k).ok();
        // a terminal passes its own on to what it starts: only when ours
        let ours = var("GIO_LAUNCHED_DESKTOP_FILE_PID").is_some_and(|p| p == std::process::id().to_string());
        let file = var("GIO_LAUNCHED_DESKTOP_FILE").filter(|_| ours).and_then(|f| Some(std::path::Path::new(&f).file_name()?.to_str()?.to_string()));
        file.map_or_else(|| vec!["ttuyrmsh.desktop".into(), "ttuyrmsh-gui.desktop".into()], |f| vec![f])
    }

    /// Unity's launcher signal, which Ubuntu's dock, Dash to Dock and KDE's
    /// taskbar all hear.
    fn tell_docks(c: &Connection, n: i64) {
        for file in launchers() {
            let what: HashMap<&str, Value> = HashMap::from([("count", Value::from(n)), ("count-visible", Value::from(n > 0))]);
            let _ = c.emit_signal(None::<&str>, "/com/canonical/unity/launcherentry/ttuyrmsh", "com.canonical.Unity.LauncherEntry", "Update", &(format!("application://{file}"), what));
        }
    }

    /// Ubuntu's dock comes and goes with the lock screen, and forgets the
    /// counts: told again when it takes its name on the bus.
    fn docks(c: Connection) {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus")
            .and_then(|b| b.member("NameOwnerChanged"))
            .and_then(|b| b.arg(0, "com.canonical.Unity"))
            .map(|b| b.build());
        let Ok(rule) = rule else { return };
        let Ok(signals) = MessageIterator::for_match_rule(rule, &c, None) else { return };
        for msg in signals.flatten() {
            if msg.body().deserialize::<(String, String, String)>().is_ok_and(|(name, _, new)| name == "com.canonical.Unity" && !new.is_empty()) {
                job(Job::CountAgain);
            }
        }
    }

    fn notify(c: &Connection, summary: &str, text: &str, again: bool, replaces: u32) -> zbus::Result<u32> {
        let mut hints: HashMap<&str, Value> = HashMap::from([("category", Value::from("im.received"))]);
        if !super::SOUND.load(super::Ordering::Relaxed) {
            hints.insert("suppress-sound", Value::from(true));
        }
        // "default" is the click on the card; "open" is a button, which also
        // makes GNOME show the expand arrow on a group whose messages are
        // short (it shows one only when the text is cut or there is a button)
        let mut actions = vec!["default", "Open"];
        if again {
            actions.extend(["open", "Open"]);
        }
        let reply = c.call_method(Some(SERVICE), PATH, Some(SERVICE), "Notify", &("ttuyrmsh", replaces, "mail-message-new", summary, text, actions, hints, -1i32))?;
        Ok(reply.body().deserialize::<u32>()?)
    }

    /// The service's signals about the cards: dismissed by the user (reason
    /// 2) or closed by a call (3) ends that conversation's group; a click
    /// (or the "Open" button) runs the hook. A banner that merely timed out
    /// (1) stays in the list, and the group goes on replacing it.
    fn listen(c: Connection) {
        let Ok(rule) = MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(SERVICE).and_then(|b| b.path(PATH)).map(|b| b.build()) else {
            return;
        };
        let Ok(signals) = MessageIterator::for_match_rule(rule, &c, None) else { return };
        for msg in signals.flatten() {
            let header = msg.header();
            match header.member().map(|m| m.as_str()) {
                Some("NotificationClosed") => {
                    if let Ok((id, reason)) = msg.body().deserialize::<(u32, u32)>() {
                        if id != 0 && (reason == 2 || reason == 3) {
                            groups().retain(|(_, g)| g.id != id);
                            cards().retain(|(_, i)| *i != id);
                        }
                    }
                }
                Some("ActionInvoked") => {
                    if let Ok((id, action)) = msg.body().deserialize::<(u32, String)>() {
                        // every app's come here: only ours
                        let key = cards().iter().find(|(_, i)| *i == id).map(|(k, _)| k.clone());
                        if let (true, Some(key), Some(f)) = (matches!(action.as_str(), "default" | "open"), key, ON_ACTIVATE.get()) {
                            f(&key);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Windows shows toasts only of apps it knows (a Start menu shortcut with
/// an id): until there is an installer, they go out as PowerShell's.
#[cfg(windows)]
fn show(summary: String, text: String, _card: Card, _rich: bool) {
    use tauri_winrt_notification::Toast;
    std::thread::spawn(move || {
        let _ = Toast::new(Toast::POWERSHELL_APP_ID).title(&summary).text1(&text).show();
    });
}

/// macOS shows them as the app's (its name and icon; a click brings it
/// forward) when ttuyrmsh.app is installed; the terminal app alone goes
/// through AppleScript. One card per message: neither replaces one.
#[cfg(target_os = "macos")]
fn show(summary: String, text: String, _card: Card, _rich: bool) {
    use std::sync::{mpsc, OnceLock};
    static TX: OnceLock<mpsc::Sender<(String, String)>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, String)>();
        std::thread::spawn(move || {
            let ours = mac_notification_sys::set_application("dev.ttuyrmsh.gui").is_ok();
            for (summary, text) in rx {
                let sound = SOUND.load(Ordering::Relaxed);
                let mut card = mac_notification_sys::Notification::new();
                card.title(&summary).message(&text).asynchronous(true);
                if sound {
                    card.default_sound();
                }
                if !ours || card.send().is_err() {
                    // the texts as arguments: nothing in them is read as a script
                    let script = format!("on run a\ndisplay notification (item 2 of a) with title (item 1 of a){}\nend run", if sound { " sound name \"default\"" } else { "" });
                    let _ = std::process::Command::new("osascript").args(["-e", &script, "--", &summary, &text]).stdin(std::process::Stdio::null()).output();
                }
            }
        });
        tx
    });
    let _ = tx.send((summary, text));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_names_parse() {
        assert_eq!(Mode::parse("grouped"), Some(Mode::Grouped));
        assert_eq!(Mode::parse("latest"), Some(Mode::Latest));
        assert_eq!(Mode::parse("separate"), Some(Mode::Separate));
        assert_eq!(Mode::parse("dbus"), None);
    }

    #[test]
    fn a_message_is_one_line_and_short() {
        assert_eq!(item("Ana", "oi\n\n  tudo   bem?"), "Ana: oi tudo bem?");
        assert_eq!(item("", "só o texto"), "só o texto");
        // a break inside a message must not be mistaken for the separator between messages
        assert_eq!(item("Ana", "a\u{2029}b\rc"), "Ana: a b c");
        let long = item("Bia", &"palavra ".repeat(30));
        assert!(long.chars().count() <= ITEM_CHARS && long.ends_with('…') && !long.contains('\n'));
    }

    #[test]
    fn each_conversation_has_its_own_group() {
        let (mut g, t) = (Vec::new(), Instant::now());
        assert_eq!(add(&mut g, "19:a", "Ana", "primeira", t), (1, "Ana: primeira".into()));
        assert_eq!(add(&mut g, "19:b", "Caio", "outra conversa", t), (1, "Caio: outra conversa".into()));
        assert_eq!(add(&mut g, "19:a", "Bia", "segunda", t), (2, format!("Bia: segunda{}Ana: primeira", sep())));
    }

    #[test]
    fn a_group_keeps_the_latest_and_counts_the_rest() {
        let (mut g, t) = (Vec::new(), Instant::now());
        let mut last = (0, String::new());
        for i in 1..=6 {
            last = add(&mut g, "19:a", "Ana", &format!("m{i}"), t);
        }
        assert_eq!(last, (6, ["Ana: m6", "Ana: m5", "Ana: m4", "Ana: m3", "… +2"].join(sep())));
    }

    #[test]
    fn what_was_read_takes_its_cards_away() {
        let mut c = Vec::new();
        card_up(&mut c, "19:a", 1);
        card_up(&mut c, "19:b", 2);
        // one card per message has several about the same chat; a group's is replaced
        card_up(&mut c, "19:a", 3);
        card_up(&mut c, "19:b", 2);
        assert_eq!(cards_down(&mut c, "19:a"), [1, 3]);
        assert_eq!(c, [("19:b".to_string(), 2)]);
        assert!(cards_down(&mut c, "19:a").is_empty());
    }

    #[test]
    fn a_quiet_conversation_starts_over() {
        let (mut g, t) = (Vec::new(), Instant::now());
        add(&mut g, "19:a", "Ana", "velha", t);
        let (n, body) = add(&mut g, "19:a", "Ana", "nova", t + GROUP_WINDOW + Duration::from_secs(1));
        assert_eq!((n, body.as_str()), (1, "Ana: nova"));
    }

    #[test]
    fn the_quietest_goes_when_there_are_too_many() {
        let (mut g, t) = (Vec::new(), Instant::now());
        for i in 0..=MAX_GROUPS {
            add(&mut g, &format!("19:{i}"), "Ana", "x", t + Duration::from_secs(i as u64));
        }
        assert_eq!(g.len(), MAX_GROUPS);
        assert!(g.iter().all(|(k, _)| k != "19:0"));
    }
}
