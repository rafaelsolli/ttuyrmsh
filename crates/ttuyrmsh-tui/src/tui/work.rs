//! Your task lists in the chat list, as the GUI has them (the same lists:
//! `ttuyrmsh_core::worklists`, made in the GUI's Settings): each a section
//! after the e-mail's, its Jira issues or GitHub issues and pull requests
//! under it. One opens in the conversation's place: its facts, text,
//! links, checks, reviews and comments; o opens it on the web.

use super::*;
use chrono::{Local, Utc};
use std::time::Instant;
use ttuyrmsh_core::work::{Act, Detail, Item, Move};
use ttuyrmsh_core::worklists::{self, WorkList};

pub(super) const WORK_PREFIX: &str = "work:";
/// rows a list shows
const MAX: usize = 50;

#[derive(Default)]
pub(super) struct WorkState {
    pub(super) lists: Vec<WorkList>,
    items: HashMap<String, Vec<Item>>,
    errors: HashMap<String, String>,
    loading: HashSet<String>,
    read_at: HashMap<String, Instant>,
    asked: bool,
    /// the open one: (list, key), and it once read
    open: Option<(String, String)>,
    detail: Option<std::result::Result<Detail, String>>,
    scroll: u16,
    /// writing at the panel's foot: a comment, or what a review asks
    typing: Option<(Typing, String)>,
    /// the moves offered (m), picked by their number
    moves: Option<Vec<ttuyrmsh_core::work::Move>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Typing {
    Comment,
    RequestChanges,
}

/// "work:<list>|<key>"
fn open_id(list: &str, key: &str) -> String {
    format!("{WORK_PREFIX}{list}|{key}")
}

fn state_color(state: &str) -> Color {
    match state {
        "done" | "merged" => Color::Rgb(150, 120, 220),
        "doing" => Color::Rgb(90, 160, 230),
        "open" => Color::Rgb(110, 190, 120),
        "closed" => Color::Rgb(200, 100, 100),
        _ => Color::Rgb(140, 140, 150),
    }
}

/// A fact's word, as shown.
fn fact_name(what: &str) -> String {
    let mut s = what.replace('_', " ");
    if let Some(c) = s.get(..1) {
        s = c.to_uppercase() + &s[1..];
    }
    s
}

fn day(ms: i64) -> String {
    chrono::DateTime::<Utc>::from_timestamp_millis(ms).map(|d| d.with_timezone(&Local).format("%d/%m %H:%M").to_string()).unwrap_or_default()
}

impl App {
    /// Your lists (read from the cache) and their items, the first time.
    pub(super) fn load_work(&mut self) {
        let Some(cache) = self.backend.cache.clone() else { return };
        self.work.asked = true;
        let lists = worklists::lists(&cache);
        for l in &lists {
            // shut at first: a list can be long
            if !self.work.lists.iter().any(|x| x.id == l.id) {
                self.collapsed.insert(format!("{WORK_PREFIX}{}", l.id));
            }
        }
        self.work.lists = lists;
        for id in self.work.lists.iter().map(|l| l.id.clone()).collect::<Vec<_>>() {
            self.load_work_items(&id);
        }
    }

    fn load_work_items(&mut self, id: &str) {
        let Some(cache) = self.backend.cache.clone() else { return };
        if !self.work.loading.insert(id.to_string()) {
            return;
        }
        self.work.read_at.insert(id.to_string(), Instant::now());
        let (http, tx, id) = (self.backend.http.clone(), self.tx.clone(), id.to_string());
        tokio::spawn(async move {
            let res = worklists::items(&http, &cache, &id, MAX).await.map(|(items, _)| items);
            let _ = tx.send(Msg::WorkItems(id, res));
        });
    }

    pub(super) fn on_work_items(&mut self, id: String, res: Result<Vec<Item>>) {
        self.work.loading.remove(&id);
        let keep = self.selected_id();
        match res {
            Ok(items) => {
                self.work.errors.remove(&id);
                self.work.items.insert(id, items);
            }
            Err(e) => {
                self.work.errors.insert(id, format!("{e:#}"));
            }
        }
        self.select_id(keep.as_deref());
    }

    /// Every minute: each list read again when its time (its "every") came.
    pub(super) fn work_tick(&mut self) {
        if !self.work.asked {
            return self.load_work();
        }
        let due: Vec<String> = self
            .work
            .lists
            .iter()
            .filter(|l| l.every > 0 && self.work.read_at.get(&l.id).is_none_or(|t| t.elapsed() >= Duration::from_secs(l.every as u64 * 60)))
            .map(|l| l.id.clone())
            .collect();
        for id in due {
            self.load_work_items(&id);
        }
    }

    pub(super) fn work_rows(&self) -> Vec<ListRow> {
        let mut rows = Vec::new();
        for (i, l) in self.work.lists.iter().enumerate() {
            rows.push(ListRow::WorkHeader(i));
            if self.collapsed.contains(&format!("{WORK_PREFIX}{}", l.id)) {
                continue;
            }
            match self.work.items.get(&l.id) {
                Some(items) if items.is_empty() => rows.push(ListRow::MailNothing),
                Some(items) => rows.extend((0..items.len()).map(|t| ListRow::Work(i, t))),
                None => {}
            }
        }
        rows
    }

    pub(super) fn work_row_id(&self, li: usize, ti: usize) -> Option<String> {
        let l = self.work.lists.get(li)?;
        let it = self.work.items.get(&l.id)?.get(ti)?;
        Some(open_id(&l.id, &it.key))
    }

    pub(super) fn toggle_work_list(&mut self, li: usize) {
        let Some(l) = self.work.lists.get(li) else { return };
        let (key, id) = (format!("{WORK_PREFIX}{}", l.id), l.id.clone());
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        } else if let Some(e) = self.work.errors.get(&id) {
            // couldn't be read: why, and once more
            self.status = format!("couldn't read the list: {e}");
            self.load_work_items(&id);
        }
    }

    /// An issue or pull request, in the conversation's place.
    pub(super) fn open_work(&mut self, li: usize, ti: usize) {
        let Some(id) = self.work_row_id(li, ti) else { return };
        let list = self.work.lists[li].id.clone();
        let key = self.work.items[&list][ti].key.clone();
        if self.editing.take().is_some() {
            self.clear_input();
        }
        if self.open.as_deref() != Some(id.as_str()) {
            self.swap_draft(&id);
            self.work.scroll = 0;
            self.work.typing = None;
            self.work.moves = None;
        }
        self.open = Some(id);
        self.focus = Focus::Messages;
        self.selected_msg = None;
        self.reply_to = None;
        self.load_work_detail(list, key);
    }

    fn load_work_detail(&mut self, list: String, key: String) {
        let Some(cache) = self.backend.cache.clone() else { return };
        if self.work.open.as_ref() != Some(&(list.clone(), key.clone())) {
            self.work.detail = None;
        }
        self.work.open = Some((list.clone(), key.clone()));
        let (http, tx) = (self.backend.http.clone(), self.tx.clone());
        tokio::spawn(async move {
            let res = worklists::item(&http, &cache, &list, &key).await.map(|(d, _)| d);
            let _ = tx.send(Msg::WorkDetail(list, key, res));
        });
    }

    pub(super) fn on_work_detail(&mut self, list: String, key: String, res: Result<Detail>) {
        if self.work.open.as_ref() == Some(&(list, key)) {
            self.work.detail = Some(res.map_err(|e| format!("{e:#}")));
        }
    }

    /// The open item's lines, wrapped by the Paragraph.
    fn work_lines(&self) -> Vec<Line<'static>> {
        let dim = Style::new().fg(Color::Rgb(130, 130, 140));
        let head = Style::new().fg(Color::Rgb(150, 190, 230)).add_modifier(Modifier::BOLD);
        let d = match &self.work.detail {
            None => return vec![Line::styled(" reading…", dim)],
            Some(Err(e)) => return vec![Line::styled(format!(" couldn't read it: {e}"), Style::new().fg(Color::LightRed))],
            Some(Ok(d)) => d,
        };
        let mut out: Vec<Line> = Vec::new();
        let text = |out: &mut Vec<Line<'static>>, html: &str| {
            for l in html::to_plain(html).trim().lines() {
                out.push(Line::raw(format!(" {l}")));
            }
        };
        out.push(Line::styled(format!(" {}", d.title), Style::new().add_modifier(Modifier::BOLD)));
        out.push(Line::from(vec![
            Span::styled(format!(" ● {}", d.status), Style::new().fg(state_color(&d.state))),
            Span::styled(format!(" · {} · {}", d.kind, d.key), dim),
        ]));
        for (what, value) in &d.facts {
            out.push(Line::from(vec![Span::styled(format!(" {}: ", fact_name(what)), dim), Span::raw(value.clone())]));
        }
        out.push(Line::styled(format!(" {}", d.url), Style::new().fg(Color::Rgb(90, 150, 220))));
        if !d.body_html.trim().is_empty() {
            out.push(Line::raw(""));
            text(&mut out, &d.body_html);
        }
        if !d.links.is_empty() {
            out.push(Line::raw(""));
            out.push(Line::styled(" Links", head));
            for l in &d.links {
                out.push(Line::from(vec![Span::styled(format!("  {} ", l.how), dim), Span::styled(format!("{} ", l.key), Style::new().fg(state_color(&l.state))), Span::raw(l.title.clone())]));
            }
        }
        if !d.checks.is_empty() {
            out.push(Line::raw(""));
            out.push(Line::styled(" Checks", head));
            for c in &d.checks {
                let (mark, color) = match c.state.as_str() {
                    "success" => ("✓", Color::LightGreen),
                    "failure" | "cancelled" => ("✗", Color::LightRed),
                    "pending" => ("…", Color::Yellow),
                    _ => ("·", Color::DarkGray),
                };
                out.push(Line::from(vec![Span::styled(format!("  {mark} "), Style::new().fg(color)), Span::raw(c.name.clone())]));
            }
        }
        if !d.files.is_empty() {
            out.push(Line::raw(""));
            out.push(Line::styled(format!(" Files ({})", d.files.len()), head));
            for f in d.files.iter().take(30) {
                out.push(Line::from(vec![Span::raw(format!("  {} ", f.name)), Span::styled(format!("+{}", f.added), Style::new().fg(Color::LightGreen)), Span::styled(format!(" -{}", f.removed), Style::new().fg(Color::LightRed))]));
            }
        }
        for r in &d.reviews {
            out.push(Line::raw(""));
            out.push(Line::from(vec![Span::styled(format!(" {} ", r.who), head), Span::styled(format!("{} · {}", r.state.to_lowercase().replace('_', " "), day(r.ms)), dim)]));
            text(&mut out, &r.html);
        }
        if !d.comments.is_empty() {
            out.push(Line::raw(""));
            out.push(Line::styled(format!(" Comments ({})", d.comments.len()), head));
            for c in &d.comments {
                out.push(Line::from(vec![Span::styled(format!(" {} ", c.who), Style::new().add_modifier(Modifier::BOLD)), Span::styled(day(c.ms), dim)]));
                text(&mut out, &c.html);
                out.push(Line::raw(""));
            }
        }
        out
    }

    pub(super) fn draw_work(&mut self, f: &mut Frame, area: Rect) {
        let focused = self.focus == Focus::Messages;
        let key = self.work.open.as_ref().map(|(_, k)| k.clone()).unwrap_or_default();
        let block = Block::bordered().title(format!(" ⚑ {key} ")).border_style(self.border(focused));
        let inner = block.inner(area);
        f.render_widget(block, area);
        self.chat_area = inner;
        let lines = self.work_lines();
        // rows once wrapped, about (for the end of the scroll)
        let w = inner.width.max(1) as usize;
        let total = lines.iter().map(|l| l.width().div_ceil(w).max(1)).sum::<usize>() as u16;
        // the foot: what is being written, or the moves to pick from
        let foot = self.work_foot(inner.width as usize);
        let [text_area, foot_area] = Layout::vertical([Constraint::Min(1), Constraint::Length(foot.len() as u16)]).areas(inner);
        let p = Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false });
        self.work.scroll = self.work.scroll.min(total.saturating_sub(text_area.height));
        f.render_widget(p.scroll((self.work.scroll, 0)), text_area);
        if !foot.is_empty() {
            f.render_widget(Paragraph::new(foot).style(Style::new().bg(Color::Rgb(30, 32, 40))), foot_area);
        }
    }

    fn work_foot(&self, width: usize) -> Vec<Line<'static>> {
        let dim = Style::new().fg(Color::Rgb(130, 130, 140));
        if let Some((kind, text)) = &self.work.typing {
            let what = match kind {
                Typing::Comment => "comment",
                Typing::RequestChanges => "what to change",
            };
            let mut out = vec![Line::styled(format!(" ✎ {what} · Enter sends · Alt+Enter new line · Esc cancels"), dim)];
            let lines: Vec<&str> = text.split('\n').collect();
            let n = lines.len();
            for (i, l) in lines.into_iter().enumerate() {
                let cursor = if i + 1 == n { "▏" } else { "" };
                out.push(Line::raw(fit(&format!(" {l}{cursor}"), width)));
            }
            return out;
        }
        if let Some(moves) = &self.work.moves {
            let mut out = vec![Line::styled(" move to · its number · Esc cancels", dim)];
            for (i, m) in moves.iter().enumerate().take(9) {
                let to = if m.to.is_empty() || m.to == m.name { String::new() } else { format!(" → {}", m.to) };
                out.push(Line::from(vec![Span::styled(format!(" {} ", i + 1), Style::new().fg(Color::Black).bg(Color::Rgb(200, 170, 110))), Span::raw(fit(&format!(" {}{to}", m.name), width.saturating_sub(4)))]));
            }
            return out;
        }
        Vec::new()
    }

    fn work_act(&mut self, act: Act, done: String) {
        let (Some(cache), Some((list, key))) = (self.backend.cache.clone(), self.work.open.clone()) else { return };
        self.status = "sending…".into();
        let (http, tx) = (self.backend.http.clone(), self.tx.clone());
        tokio::spawn(async move {
            let res = worklists::act(&http, &cache, &list, &key, &act).await;
            let _ = tx.send(Msg::WorkActed(list, key, res.map(|_| done)));
        });
    }

    pub(super) fn on_work_acted(&mut self, list: String, key: String, res: Result<String>) {
        match res {
            Ok(done) => {
                self.status = done;
                if self.work.open.as_ref() == Some(&(list.clone(), key.clone())) {
                    self.load_work_detail(list.clone(), key);
                }
                self.load_work_items(&list);
            }
            Err(e) => self.status = format!("couldn't do it: {e:#}"),
        }
    }

    fn ask_moves(&mut self) {
        let (Some(cache), Some((list, key))) = (self.backend.cache.clone(), self.work.open.clone()) else { return };
        self.status = "reading where it can go…".into();
        let (http, tx) = (self.backend.http.clone(), self.tx.clone());
        tokio::spawn(async move {
            let res = worklists::moves(&http, &cache, &list, &key).await;
            let _ = tx.send(Msg::WorkMoves(list, key, res));
        });
    }

    pub(super) fn on_work_moves(&mut self, list: String, key: String, res: Result<Vec<Move>>) {
        if self.work.open.as_ref() != Some(&(list, key)) {
            return;
        }
        match res {
            Ok(m) if m.is_empty() => self.status = "no moves from here".into(),
            Ok(m) => {
                self.status.clear();
                self.work.moves = Some(m);
            }
            Err(e) => self.status = format!("couldn't read the moves: {e:#}"),
        }
    }

    fn is_open_pr(&self) -> bool {
        matches!(&self.work.detail, Some(Ok(d)) if d.kind == "pr" && d.state != "merged" && d.state != "closed")
    }

    pub(super) fn scroll_work(&mut self, up: bool) {
        self.work.scroll = if up { self.work.scroll.saturating_sub(3) } else { self.work.scroll + 3 };
    }

    pub(super) fn work_hint(&self) -> &'static str {
        if self.work.typing.is_some() || self.work.moves.is_some() {
            return "the panel's foot says how";
        }
        if self.is_open_pr() {
            "c comment · m move (close) · a approve · x request changes · ↑↓ PgUp/PgDn scroll · o open on the web · r read again · Esc the tasks"
        } else {
            "c comment · m move · ↑↓ PgUp/PgDn scroll · o or Enter open on the web · r read again · Esc the tasks"
        }
    }

    pub(super) fn key_work(&mut self, k: KeyEvent) {
        if let Some((kind, mut text)) = self.work.typing.take() {
            match k.code {
                KeyCode::Esc => {}
                KeyCode::Enter if k.modifiers.contains(KeyModifiers::ALT) || k.modifiers.contains(KeyModifiers::SHIFT) => {
                    text.push('\n');
                    self.work.typing = Some((kind, text));
                }
                KeyCode::Enter if text.trim().is_empty() => self.work.typing = Some((kind, text)),
                KeyCode::Enter => match kind {
                    Typing::Comment => self.work_act(Act::Comment(text), "commented".into()),
                    Typing::RequestChanges => self.work_act(Act::Review("REQUEST_CHANGES".into(), text), "changes requested".into()),
                },
                KeyCode::Backspace => {
                    text.pop();
                    self.work.typing = Some((kind, text));
                }
                KeyCode::Char(c) => {
                    text.push(c);
                    self.work.typing = Some((kind, text));
                }
                _ => self.work.typing = Some((kind, text)),
            }
            return;
        }
        if let Some(moves) = self.work.moves.take() {
            if let KeyCode::Char(c @ '1'..='9') = k.code {
                if let Some(m) = moves.get(c as usize - '1' as usize) {
                    let to = if m.to.is_empty() { m.name.clone() } else { m.to.clone() };
                    self.work_act(Act::Move(m.id.clone()), format!("moved to {to}"));
                    return;
                }
            }
            if k.code != KeyCode::Esc {
                self.work.moves = Some(moves);
            }
            return;
        }
        let page = self.chat_area.height.saturating_sub(2).max(1);
        match k.code {
            KeyCode::Char('c') if matches!(self.work.detail, Some(Ok(_))) => self.work.typing = Some((Typing::Comment, String::new())),
            KeyCode::Char('m') if matches!(self.work.detail, Some(Ok(_))) => self.ask_moves(),
            KeyCode::Char('a') if self.is_open_pr() => self.work_act(Act::Review("APPROVE".into(), String::new()), "approved".into()),
            KeyCode::Char('x') if self.is_open_pr() => self.work.typing = Some((Typing::RequestChanges, String::new())),
            KeyCode::Up | KeyCode::Char('k') => self.work.scroll = self.work.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.work.scroll += 1,
            KeyCode::PageUp => self.work.scroll = self.work.scroll.saturating_sub(page),
            KeyCode::PageDown | KeyCode::Char(' ') => self.work.scroll += page,
            KeyCode::Home | KeyCode::Char('g') => self.work.scroll = 0,
            KeyCode::End | KeyCode::Char('G') => self.work.scroll = u16::MAX,
            KeyCode::Enter | KeyCode::Char('o') => {
                if let Some(Ok(d)) = &self.work.detail {
                    open_url(&d.url);
                    self.status = format!("opened {} on the web", d.key);
                }
            }
            KeyCode::Char('r') => {
                if let Some((list, key)) = self.work.open.clone() {
                    self.status = "reading again…".into();
                    self.load_work_detail(list, key);
                }
            }
            KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') => self.focus_board(boards::Which::Tasks),
            _ => {}
        }
    }

    pub(super) fn work_header_item(&self, li: usize, inner: usize) -> ListItem<'static> {
        let Some(l) = self.work.lists.get(li) else { return ListItem::new("") };
        let dim = Style::new().fg(Color::DarkGray);
        let open = !self.collapsed.contains(&format!("{WORK_PREFIX}{}", l.id));
        let mut spans = vec![
            Span::styled(if open { "▾ " } else { "▸ " }, dim),
            Span::styled(fit(&format!("⚑ {}", l.name), inner.saturating_sub(10)).trim_end().to_string(), Style::new().fg(Color::Rgb(200, 170, 110)).add_modifier(Modifier::BOLD)),
        ];
        if self.work.errors.contains_key(&l.id) {
            spans.push(Span::styled("  ⚠", Style::new().fg(Color::LightRed)));
        } else if let Some(items) = self.work.items.get(&l.id).filter(|i| !i.is_empty()) {
            spans.push(Span::styled(format!("  {}", items.len()), dim));
        } else if self.work.loading.contains(&l.id) {
            spans.push(Span::styled("  …", dim));
        }
        ListItem::new(Line::from(spans))
    }

    pub(super) fn work_item(&self, li: usize, ti: usize, inner: usize) -> ListItem<'static> {
        let Some(it) = self.work.lists.get(li).and_then(|l| self.work.items.get(&l.id)).and_then(|i| i.get(ti)) else {
            return ListItem::new("");
        };
        let time = compact_time(Some(&it.updated.to_rfc3339()));
        let short = it.key.rsplit('/').next().unwrap_or(&it.key).to_string();
        let name_w = inner.saturating_sub(4 + 6 + width_of(&short) + 1);
        ListItem::new(Line::from(vec![
            Span::styled("  ● ", Style::new().fg(state_color(&it.state))),
            Span::styled(format!("{short} "), Style::new().fg(Color::DarkGray)),
            Span::raw(fit(&it.title, name_w)),
            Span::styled(format!(" {time:>5}"), Style::new().fg(Color::DarkGray)),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fact_as_shown() {
        assert_eq!(fact_name("assignee"), "Assignee");
        assert_eq!(fact_name("fix_versions"), "Fix versions");
        assert_eq!(open_id("l1", "acme/app#3"), "work:l1|acme/app#3");
    }
}
