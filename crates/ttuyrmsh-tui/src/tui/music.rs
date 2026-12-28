//! Spotify (`ttuyrmsh_core::music`), once connected (the GUI's Settings, or
//! `ttuyrmsh spotify login`): a line with the media buttons at the foot of
//! the right side (F7 back, F8 play or pause, F9 next, or a click), and
//! your library over the conversation (F6): what comes next, your
//! playlists, a search.

use super::*;
use ttuyrmsh_core::music;
use ttuyrmsh_core::spotify::{Act, Entry, Playing};

/// nobody at the keyboard for this long: asked once a minute at most
const AWAY: Duration = Duration::from_secs(600);
/// songs a page of a playlist has (`Api::songs`)
const PAGE: usize = 50;

#[derive(Default)]
pub(super) struct MusicState {
    /// an account is connected
    on: bool,
    now: Option<Playing>,
    error: String,
    /// ask what plays now, without waiting for its time
    poke: Arc<Notify>,
    /// the line's buttons in the last frame: (x0, x1, y, what)
    hits: Vec<(u16, u16, u16, Button)>,
    pub(super) panel: Option<Panel>,
    /// each list asked for: a late one doesn't replace the next
    asked: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Button {
    Previous,
    Toggle,
    Next,
    Library,
}

/// What the library shows.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum View {
    Queue,
    Playlists,
    /// a playlist, an album, or the songs you like: (uri, name)
    Songs(String, String),
    Found(String),
}

pub(super) struct Panel {
    view: View,
    /// `None` while Spotify is asked
    items: Option<std::result::Result<Vec<Entry>, String>>,
    /// more songs than these in the list shown
    more: bool,
    sel: usize,
    top: usize,
    typing: Option<String>,
    hits: Vec<(u16, usize)>,
    area: Rect,
}

fn liked() -> Entry {
    Entry { uri: "liked".into(), kind: "liked".into(), name: "Liked Songs".into(), ..Default::default() }
}

fn time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

fn mark(kind: &str) -> &'static str {
    match kind {
        "liked" => " ♥ ",
        "playlist" | "album" => " ▤ ",
        "artist" => " ☺ ",
        _ => " ♪ ",
    }
}

/// The line, and where its buttons are: (from, to, what), in cells.
fn line(p: Option<&Playing>, error: &str, width: usize) -> (Line<'static>, Vec<(u16, u16, Button)>) {
    let on = Style::new().fg(Color::Rgb(30, 215, 96));
    let dim = Style::new().fg(Color::Rgb(150, 150, 160));
    let toggle = if p.is_some_and(|p| p.playing) { " ❚❚ " } else { " ▶  " };
    let mut spans = Vec::new();
    let mut hits = Vec::new();
    let mut x = 0;
    for (s, st, b) in [(" ◀◀ ", dim, Button::Previous), (toggle, on, Button::Toggle), (" ▶▶ ", dim, Button::Next)] {
        let w = width_of(s) as u16;
        hits.push((x, x + w, b));
        x += w;
        spans.push(Span::styled(s, st));
    }
    let what = match p.and_then(|p| p.item.as_ref()) {
        Some(i) if i.by.is_empty() => i.name.clone(),
        Some(i) => format!("{} · {}", i.name, i.by),
        None if !error.is_empty() => error.to_string(),
        None => "Spotify (F6)".into(),
    };
    let left = width.saturating_sub(x as usize + 1);
    hits.push((x, width as u16, Button::Library));
    spans.push(Span::styled(format!(" {}", fit(&what, left)), dim));
    (Line::from(spans), hits)
}

impl App {
    /// Asks what plays for as long as the app runs, while there is an account.
    pub(super) fn start_music(&mut self) {
        // the previews' made-up song (bench/tuishot.py)
        if std::env::var_os("TTUYRMSH_FAKE_MUSIC").is_some() {
            self.music.on = true;
            self.music.now = Some(Playing { playing: true, item: Some(Entry { kind: "track".into(), name: "Manhã de segunda".into(), by: "Ana e os Outros".into(), ms: 201_000, ..Default::default() }), ..Default::default() });
            return;
        }
        let Some(cache) = self.backend.cache.clone() else { return };
        self.music.on = music::account(&cache).is_some();
        let (b, tx, poke) = (self.backend.clone(), self.tx.clone(), self.music.poke.clone());
        tokio::spawn(async move {
            loop {
                let connected = music::account(&cache).is_some();
                let res = if connected { Some(music::playing(&b.http, &cache).await) } else { None };
                let mut next = match &res {
                    Some(Ok(p)) => music::next_ask(p.as_ref()),
                    Some(Err(_)) => Duration::from_secs(30),
                    None => Duration::from_secs(60),
                };
                let seen = b.last_input_ms.load(std::sync::atomic::Ordering::Relaxed);
                if (chrono::Utc::now().timestamp_millis() as u64).saturating_sub(seen) > AWAY.as_millis() as u64 {
                    next = next.max(Duration::from_secs(60));
                }
                if tx.send(Msg::Music(res)).is_err() {
                    return;
                }
                tokio::select! {
                    _ = tokio::time::sleep(next) => {}
                    // Spotify takes a moment to say what it just did
                    _ = poke.notified() => tokio::time::sleep(Duration::from_millis(600)).await,
                }
            }
        });
    }

    pub(super) fn on_music(&mut self, res: Option<Result<Option<Playing>>>) {
        self.music.on = res.is_some();
        match res {
            Some(Ok(p)) => {
                let song = |p: &Option<Playing>| p.as_ref().and_then(|p| p.item.as_ref()).map(|i| i.uri.clone());
                let changed = song(&p) != song(&self.music.now);
                self.music.now = p;
                self.music.error.clear();
                if changed && self.music.panel.as_ref().is_some_and(|p| p.view == View::Queue && p.typing.is_none()) {
                    self.read_music(View::Queue, true);
                }
            }
            Some(Err(e)) => self.music.error = format!("{e:#}"),
            None => {
                self.music.now = None;
                self.music.panel = None;
            }
        }
    }

    fn music_act(&mut self, act: Act, said: Option<String>) {
        let Some(cache) = self.backend.cache.clone() else { return };
        // shown at once; what Spotify says next puts it right
        if let (Some(p), Act::Play | Act::Pause) = (self.music.now.as_mut(), &act) {
            p.playing = act == Act::Play;
        }
        let (b, tx, poke) = (self.backend.clone(), self.tx.clone(), self.music.poke.clone());
        tokio::spawn(async move {
            let res = music::act(&b.http, &cache, &act).await;
            poke.notify_one();
            let _ = tx.send(Msg::MusicDone(res.map(|_| said)));
        });
    }

    pub(super) fn on_music_done(&mut self, res: Result<Option<String>>) {
        match res {
            Ok(Some(s)) => self.status = s,
            Ok(None) => {}
            Err(e) => self.status = format!("Spotify: {e:#}"),
        }
    }

    fn music_button(&mut self, b: Button) {
        match b {
            Button::Previous => self.music_act(Act::Previous, None),
            Button::Next => self.music_act(Act::Next, None),
            Button::Toggle => {
                let playing = self.music.now.as_ref().is_some_and(|p| p.playing);
                self.music_act(if playing { Act::Pause } else { Act::Play }, None);
            }
            Button::Library if self.music.panel.is_some() => self.music.panel = None,
            Button::Library => {
                self.shared = None;
                self.read_music(View::Queue, false);
            }
        }
    }

    /// F6 to F9; false when the key isn't one of them.
    pub(super) fn key_music(&mut self, k: KeyCode) -> bool {
        let b = match k {
            KeyCode::F(6) => Button::Library,
            KeyCode::F(7) => Button::Previous,
            KeyCode::F(8) => Button::Toggle,
            KeyCode::F(9) => Button::Next,
            _ => return false,
        };
        if self.music.on {
            self.music_button(b);
        } else {
            self.status = "connect Spotify first: the GUI's Settings, or ttuyrmsh spotify login".into();
        }
        true
    }

    /// A click on the line; false when it was elsewhere.
    pub(super) fn click_music(&mut self, x: u16, y: u16) -> bool {
        let Some(b) = self.music.hits.iter().find(|h| h.2 == y && (h.0..h.1).contains(&x)).map(|h| h.3) else { return false };
        self.music_button(b);
        true
    }

    // ---------- the library ----------

    fn read_music(&mut self, view: View, keep: bool) {
        let Some(cache) = self.backend.cache.clone() else { return };
        self.music.asked += 1;
        let n = self.music.asked;
        match self.music.panel.as_mut().filter(|_| keep) {
            Some(p) => p.view = view.clone(),
            None => self.music.panel = Some(Panel { view: view.clone(), items: None, more: false, sel: 0, top: 0, typing: None, hits: Vec::new(), area: Rect::default() }),
        }
        let (b, tx) = (self.backend.clone(), self.tx.clone());
        tokio::spawn(async move {
            let res = match &view {
                View::Queue => music::queue(&b.http, &cache).await.map(|v| (v, false)),
                View::Playlists => music::playlists(&b.http, &cache).await.map(|v| (std::iter::once(liked()).chain(v).collect(), false)),
                View::Songs(uri, _) => music::songs(&b.http, &cache, uri, 0).await.map(|(v, total)| (v, total > PAGE)),
                View::Found(words) => music::search(&b.http, &cache, words).await.map(|v| (v, false)),
            };
            let _ = tx.send(Msg::MusicList(n, res));
        });
    }

    pub(super) fn on_music_list(&mut self, n: u64, res: Result<(Vec<Entry>, bool)>) {
        if n != self.music.asked {
            return;
        }
        let Some(p) = self.music.panel.as_mut() else { return };
        p.more = res.as_ref().is_ok_and(|r| r.1);
        p.items = Some(res.map(|r| r.0).map_err(|e| format!("{e:#}")));
    }

    pub(super) fn key_music_panel(&mut self, k: KeyEvent) {
        let Some(p) = self.music.panel.as_mut() else { return };
        if let Some(words) = p.typing.as_mut() {
            match k.code {
                KeyCode::Esc => p.typing = None,
                KeyCode::Backspace => {
                    words.pop();
                }
                KeyCode::Char(c) => words.push(c),
                KeyCode::Enter => {
                    let words = p.typing.take().unwrap_or_default().trim().to_string();
                    if !words.is_empty() {
                        self.read_music(View::Found(words), false);
                    }
                }
                _ => {}
            }
            return;
        }
        let items: &[Entry] = p.items.as_ref().and_then(|i| i.as_deref().ok()).unwrap_or_default();
        let last = items.len().saturating_sub(1);
        let at = items.get(p.sel.min(last)).cloned();
        let view = p.view.clone();
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => p.sel = p.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => p.sel = (p.sel + 1).min(last),
            KeyCode::PageUp => p.sel = p.sel.saturating_sub(10),
            KeyCode::PageDown => p.sel = (p.sel + 10).min(last),
            KeyCode::Home => p.sel = 0,
            KeyCode::End => p.sel = last,
            KeyCode::Char('/') => p.typing = Some(String::new()),
            KeyCode::Tab | KeyCode::BackTab => self.read_music(if view == View::Queue { View::Playlists } else { View::Queue }, false),
            KeyCode::Esc | KeyCode::Char('q') => match view {
                View::Songs(..) => self.read_music(View::Playlists, false),
                _ => self.music.panel = None,
            },
            KeyCode::Char('a') => {
                if let Some(e) = at.filter(|e| matches!(e.kind.as_str(), "track" | "episode")) {
                    self.music_act(Act::Queue { uri: e.uri }, Some(format!("in the queue: {}", e.name)));
                }
            }
            KeyCode::Char('p') => {
                if let Some(e) = at.filter(|e| e.kind != "liked") {
                    self.music_act(Act::Start { uri: e.uri, context: None }, None);
                }
            }
            KeyCode::Enter => self.music_enter(),
            _ => {}
        }
    }

    /// Enter: a song plays (where it is, so that the rest follows), a
    /// playlist or an album opens, an artist plays.
    fn music_enter(&mut self) {
        let Some(p) = &self.music.panel else { return };
        let Some(Ok(items)) = &p.items else { return };
        let Some(e) = items.get(p.sel) else { return };
        let act = match (e.kind.as_str(), &p.view) {
            ("playlist" | "album" | "liked", _) => return self.read_music(View::Songs(e.uri.clone(), e.name.clone()), false),
            // the songs you like are no playlist to Spotify: this one and those after it
            (_, View::Songs(of, _)) if of == "liked" => Act::Songs { uris: items[p.sel..].iter().map(|e| e.uri.clone()).collect() },
            (_, View::Songs(of, _)) => Act::Start { uri: e.uri.clone(), context: Some(of.clone()) },
            (_, View::Queue) => Act::Start { uri: e.uri.clone(), context: self.music.now.as_ref().and_then(|n| n.context.clone()) },
            _ => Act::Start { uri: e.uri.clone(), context: None },
        };
        self.music_act(act, None);
    }

    /// A click on a row picks it, a second one is Enter; outside it closes.
    pub(super) fn click_music_panel(&mut self, x: u16, y: u16) {
        let Some(p) = self.music.panel.as_mut() else { return };
        if !p.area.contains(ratatui::layout::Position { x, y }) {
            self.music.panel = None;
            return;
        }
        let Some(&(_, n)) = p.hits.iter().find(|(row, _)| *row == y) else { return };
        if p.sel == n {
            self.music_enter();
        } else {
            p.sel = n;
        }
    }

    pub(super) fn scroll_music(&mut self, up: bool) {
        if let Some(p) = self.music.panel.as_mut() {
            let last = p.items.as_ref().and_then(|i| i.as_ref().ok()).map_or(0, |v| v.len().saturating_sub(1));
            p.sel = if up { p.sel.saturating_sub(3) } else { (p.sel + 3).min(last) };
        }
    }

    // ---------- drawing ----------

    /// The line at the foot of `area`; what is left of it.
    pub(super) fn draw_music_line(&mut self, f: &mut Frame, area: Rect) -> Rect {
        self.music.hits.clear();
        if !self.music.on || area.height < 12 || area.width < 20 {
            return area;
        }
        let [rest, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
        let (l, hits) = line(self.music.now.as_ref(), &self.music.error, foot.width as usize);
        self.music.hits = hits.into_iter().map(|(a, b, what)| (foot.x + a, foot.x + b, foot.y, what)).collect();
        f.render_widget(Paragraph::new(l), foot);
        rest
    }

    pub(super) fn draw_music_panel(&mut self, f: &mut Frame) {
        let area = self.chat_area;
        let playing = self.music.now.as_ref().and_then(|p| p.item.as_ref()).map(|i| i.uri.clone());
        let Some(p) = self.music.panel.as_mut() else { return };
        if area.height < 5 || area.width < 20 {
            return;
        }
        let on = Style::new().fg(Color::White).bg(Color::Rgb(70, 66, 130)).add_modifier(Modifier::BOLD);
        let off = Style::new().fg(Color::Rgb(150, 150, 150));
        let dim = Style::new().fg(Color::Rgb(120, 120, 130));
        let mut head = vec![Span::styled(" Next ", if p.view == View::Queue { on } else { off }), Span::raw(" "), Span::styled(" Library ", if p.view == View::Queue { off } else { on })];
        match (&p.typing, &p.view) {
            (Some(w), _) => head.push(Span::styled(format!("  search: {w}▏"), Style::new().fg(Color::Yellow))),
            (_, View::Songs(_, name)) => head.push(Span::raw(format!("  {name}"))),
            (_, View::Found(w)) => head.push(Span::raw(format!("  “{w}”"))),
            _ => {}
        }
        let mut lines = vec![Line::from(head), Line::from("")];
        let rows = area.height as usize - 4;
        let width = area.width as usize;
        p.hits.clear();
        p.area = area;
        match &p.items {
            None => lines.push(Line::styled(" asking Spotify…", dim)),
            Some(Err(e)) => lines.push(Line::styled(format!(" {e}"), Style::new().fg(Color::Yellow))),
            Some(Ok(v)) if v.is_empty() => lines.push(Line::styled(" Nothing here.", dim)),
            Some(Ok(v)) => {
                p.sel = p.sel.min(v.len() - 1);
                p.top = if p.sel < p.top { p.sel } else if p.sel >= p.top + rows { p.sel + 1 - rows } else { p.top };
                for (n, e) in v.iter().enumerate().skip(p.top).take(rows) {
                    let mut st = if n == p.sel { Style::new().bg(Color::Rgb(40, 44, 52)).add_modifier(Modifier::BOLD) } else { Style::new() };
                    if playing.as_ref() == Some(&e.uri) {
                        st = st.fg(Color::Rgb(30, 215, 96));
                    }
                    let tail = if e.ms > 0 { format!(" {} ", time(e.ms)) } else { " ".into() };
                    let by = fit(&e.by, (width / 3).max(8));
                    let name = fit(&e.name, width.saturating_sub(4 + width_of(&by) + width_of(&tail)));
                    let gap = width.saturating_sub(3 + width_of(&name) + 1 + width_of(&by) + width_of(&tail));
                    p.hits.push((area.y + lines.len() as u16, n));
                    lines.push(Line::from(vec![Span::styled(mark(&e.kind), st), Span::styled(name, st), Span::styled(" ".repeat(gap + 1), st), Span::styled(by, if n == p.sel { st } else { dim }), Span::styled(tail, if n == p.sel { st } else { dim })]));
                }
            }
        }
        while lines.len() < area.height as usize - 1 {
            lines.push(Line::from(""));
        }
        let more = if p.more { format!("the first {PAGE} · ") } else { String::new() };
        lines.push(Line::styled(fit(&format!(" {more}Enter play or open · p play it all · a to the queue · / search · Tab next/library · F7 F8 F9 back, pause, next · Esc back"), width), dim));
        f.render_widget(Clear, area);
        f.render_widget(Paragraph::new(lines), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(l: &Line) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn the_line_fits_and_its_buttons_are_where_they_show() {
        let p = Playing { playing: true, item: Some(Entry { name: "Um título bem comprido".into(), by: "Ana e os Outros".into(), ..Default::default() }), ..Default::default() };
        let (l, hits) = line(Some(&p), "", 36);
        assert!(width_of(&said(&l)) <= 36, "{:?}", said(&l));
        assert!(said(&l).contains("Um título"));
        // side by side, from the first cell to the last
        assert_eq!((hits[0].0, hits.last().unwrap().1), (0, 36));
        assert!(hits.windows(2).all(|w| w[0].1 == w[1].0));
        assert_eq!(hits.iter().map(|h| h.2).collect::<Vec<_>>(), [Button::Previous, Button::Toggle, Button::Next, Button::Library]);
        // the button's place doesn't move when it pauses
        assert_eq!(line(None, "", 36).1, hits);
        assert!(said(&line(None, "", 36).0).contains("Spotify"));
        assert!(said(&line(None, "offline", 36).0).contains("offline"));
    }

    #[test]
    fn a_songs_time() {
        assert_eq!((time(201_000), time(5_000)), ("3:21".into(), "0:05".into()));
    }
}
