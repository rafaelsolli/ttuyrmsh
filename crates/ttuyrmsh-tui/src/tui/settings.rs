//! F5: Teams' and Outlook's own settings, as the app's settings show them
//! (docs/settings-sync.md): read from each, and a change written to it
//! (so it holds in Teams and Outlook too). Only what is on or off, or a
//! choice of a few; the rest (automatic replies, rules, the sender lists)
//! stays in the app.

use super::*;
use ttuyrmsh_core::outlook_settings::{self as os, OutlookSettings};
use ttuyrmsh_core::teams_settings::TeamsSettings;

/// Where a setting is kept: Teams' key, or Outlook's part and field.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Where {
    Teams(&'static str),
    Outlook(&'static str, &'static str),
}

/// A setting's value: on or off, or one of its choices (value, words).
#[derive(Clone, PartialEq, Debug)]
enum Val {
    On(bool),
    Pick(String, &'static [(&'static str, &'static str)]),
}

#[derive(Clone, Debug)]
struct Row {
    group: &'static str,
    label: &'static str,
    at: Where,
    val: Val,
}

pub(super) struct Settings {
    rows: Vec<Row>,
    sel: usize,
    loading: bool,
    errors: Vec<String>,
}

const NOTIFY: &[(&str, &str)] = &[("banner", "banner and activity"), ("feed", "only in activity"), ("off", "off")];
const MARK_READ: &[(&str, &str)] = &[("shown", "when shown"), ("selection", "when you move on"), ("never", "never")];
const RECEIPTS: &[(&str, &str)] = &[("ask", "ask me"), ("always", "always send"), ("never", "never send")];
const AFTER_MOVE: &[(&str, &str)] = &[("next", "the next one"), ("previous", "the previous one"), ("list", "back to the list")];

fn rows(teams: Option<&TeamsSettings>, o: &OutlookSettings) -> Vec<Row> {
    let mut v = Vec::new();
    let mut on = |group, label, at, b: bool| v.push(Row { group, label, at, val: Val::On(b) });
    if let Some(t) = teams {
        use Where::Teams as T;
        let g = "Teams · chats";
        on(g, "Read receipts", T("read_receipts"), t.read_receipts);
        on(g, "Message previews in the chat list", T("previews"), t.previews);
        on(g, "Compact messages (in Teams)", T("compact"), t.compact);
        on(g, "Unread chats open at the first unread", T("last_read"), t.last_read);
        let g = "Teams · notifications";
        on(g, "Mute all (but calls and meetings)", T("mute_all"), t.mute_all);
        on(g, "Urgent messages notify even so", T("urgent"), t.urgent);
        on(g, "Sounds", T("sounds"), t.sounds);
        on(g, "The message's text in the notification", T("notify_preview"), t.notify_preview);
        on(g, "Notify in calls and meetings", T("in_meetings"), t.in_meetings);
        on(g, "Chat messages", T("chat"), t.chat);
    }
    if let Some(m) = &o.mail {
        use Where::Outlook as O;
        let g = "Outlook · mail";
        on(g, "Focused Inbox", O("mail", "focused_inbox"), m.focused_inbox);
        on(g, "Newest on top", O("mail", "newest_on_top"), m.newest_on_top);
        on(g, "Empty Deleted Items on sign-out", O("mail", "empty_deleted_on_exit"), m.empty_deleted_on_exit);
    }
    if let Some(c) = &o.calendar {
        use Where::Outlook as O;
        let g = "Outlook · calendar";
        on(g, "Reminders", O("calendar", "reminders"), c.reminders);
        on(g, "A Teams meeting in every event", O("calendar", "online_meeting_always"), c.online_meeting_always);
        on(g, "Week numbers", O("calendar", "show_week_numbers"), c.show_week_numbers);
        on(g, "Events from e-mail", O("calendar", "events_from_email"), c.events_from_email);
        on(g, "Invitations: gone once answered", O("calendar", "delete_answered"), c.delete_answered);
        on(g, "Invitations: declined when busy", O("calendar", "decline_when_busy"), c.decline_when_busy);
        on(g, "Invitations: declined ones kept", O("calendar", "keep_declined"), c.keep_declined);
    }
    if let Some(j) = &o.junk {
        on("Outlook · junk", "Junk filter", Where::Outlook("junk", "enabled"), j.enabled);
    }
    // the choices after the switches of their group
    let mut pick = |group, label, at, now: &str, of| {
        let at_end = v.iter().rposition(|r| r.group == group).map_or(v.len(), |i| i + 1);
        v.insert(at_end, Row { group, label, at, val: Val::Pick(now.to_string(), of) });
    };
    if let Some(t) = teams {
        pick("Teams · notifications", "@mentions of you", Where::Teams("mentions"), &t.mentions, NOTIFY);
        pick("Teams · notifications", "Likes and reactions", Where::Teams("reactions"), &t.reactions, NOTIFY);
    }
    if let Some(m) = &o.mail {
        pick("Outlook · mail", "Mark as read", Where::Outlook("mail", "mark_read"), m.mark_read, MARK_READ);
        pick("Outlook · mail", "Read receipts asked of you", Where::Outlook("mail", "read_receipts"), m.read_receipts, RECEIPTS);
        pick("Outlook · mail", "After moving or deleting, go to", Where::Outlook("mail", "after_move"), m.after_move, AFTER_MOVE);
    }
    v
}

impl App {
    /// F5: the settings, read from Teams and Outlook.
    pub(super) fn open_settings(&mut self) {
        self.settings = Some(Settings { rows: Vec::new(), sel: 0, loading: true, errors: Vec::new() });
        self.load_settings();
    }

    fn load_settings(&self) {
        let (b, tx) = (self.backend.clone(), self.tx.clone());
        tokio::spawn(async move {
            let teams = match b.client().await {
                Ok(c) => c.teams_settings().await,
                Err(e) => Err(e),
            };
            let outlook = match Self::mail_token(&b).await {
                Ok(t) => os::read(&b.http, &t).await,
                Err(e) => OutlookSettings { errors: vec![format!("Outlook: {e:#}")], ..Default::default() },
            };
            let _ = tx.send(Msg::Settings(teams, Box::new(outlook)));
        });
    }

    pub(super) fn on_settings(&mut self, teams: Result<TeamsSettings>, outlook: OutlookSettings) {
        let Some(s) = self.settings.as_mut() else { return };
        let mut errors = outlook.errors.clone();
        if let Err(e) = &teams {
            errors.insert(0, format!("Teams: {e:#}"));
        }
        let label = s.rows.get(s.sel).map(|r| r.label);
        s.rows = rows(teams.as_ref().ok(), &outlook);
        s.sel = label.and_then(|l| s.rows.iter().position(|r| r.label == l)).unwrap_or(0);
        s.loading = false;
        s.errors = errors;
    }

    pub(super) fn key_settings(&mut self, k: KeyEvent) {
        let Some(s) = self.settings.as_mut() else { return };
        let n = s.rows.len();
        match k.code {
            KeyCode::Esc | KeyCode::F(5) | KeyCode::Char('q') => self.settings = None,
            KeyCode::Up | KeyCode::Char('k') if n > 0 => s.sel = (s.sel + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab if n > 0 => s.sel = (s.sel + 1) % n,
            KeyCode::Home | KeyCode::Char('g') => s.sel = 0,
            KeyCode::End | KeyCode::Char('G') => s.sel = n.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right | KeyCode::Char('l') => self.change_setting(true),
            KeyCode::Left | KeyCode::Char('h') => self.change_setting(false),
            _ => {}
        }
    }

    /// The selected one switched, or its next (or previous) choice: here at
    /// once, then in Teams or Outlook; read again if it did not take.
    fn change_setting(&mut self, forward: bool) {
        let Some(s) = self.settings.as_mut() else { return };
        let Some(row) = s.rows.get_mut(s.sel) else { return };
        let value = match &mut row.val {
            Val::On(b) => {
                *b = !*b;
                serde_json::Value::Bool(*b)
            }
            Val::Pick(now, of) => {
                let i = of.iter().position(|(v, _)| v == now).unwrap_or(0);
                let next = if forward { (i + 1) % of.len() } else { (i + of.len() - 1) % of.len() };
                *now = of[next].0.to_string();
                serde_json::Value::String(now.clone())
            }
        };
        let (at, label) = (row.at, row.label);
        self.status = format!("{label}: saving…");
        let (b, tx) = (self.backend.clone(), self.tx.clone());
        tokio::spawn(async move {
            let res = async {
                match at {
                    Where::Teams(key) => {
                        let c = b.client().await?;
                        match &value {
                            serde_json::Value::Bool(on) => c.set_teams_setting(key, *on).await,
                            v => c.set_teams_choice(key, v.as_str().unwrap_or_default()).await,
                        }
                    }
                    Where::Outlook(part, field) => {
                        let t = Self::mail_token(&b).await?;
                        let mut changes = serde_json::Map::new();
                        changes.insert(field.into(), value);
                        os::set(&b.http, &t, part, &changes).await
                    }
                }
            }
            .await;
            let place = if matches!(at, Where::Teams(_)) { "Teams" } else { "Outlook" };
            match res {
                Ok(()) => {
                    let _ = tx.send(Msg::Status(format!("{label}: saved in {place}")));
                }
                Err(e) => {
                    let _ = tx.send(Msg::Status(format!("{label}: {place} did not take it: {e:#}")));
                    let _ = tx.send(Msg::SettingsReload);
                }
            }
        });
    }

    pub(super) fn reload_settings(&mut self) {
        if self.settings.is_some() {
            self.load_settings();
        }
    }

    pub(super) fn draw_settings(&mut self, f: &mut Frame) {
        let Some(s) = &self.settings else { return };
        let screen = f.area();
        let w = 72.min(screen.width.saturating_sub(2));
        let h = screen.height.saturating_sub(4).min(40);
        let r = Rect::new(screen.x + (screen.width - w) / 2, screen.y + (screen.height - h) / 2, w, h);
        let inner = w.saturating_sub(4) as usize;
        let dim = Style::new().fg(Color::Rgb(120, 120, 130));
        let head = Style::new().fg(Color::Rgb(140, 180, 230)).add_modifier(Modifier::BOLD);
        let sel_st = Style::new().bg(Color::Rgb(70, 66, 130)).fg(Color::White);
        let mut lines: Vec<Line> = Vec::new();
        let mut at_sel = 0;
        if s.loading {
            lines.push(Line::styled("reading Teams and Outlook…", dim));
        }
        let mut group = "";
        for (i, row) in s.rows.iter().enumerate() {
            if row.group != group {
                if !group.is_empty() {
                    lines.push(Line::raw(""));
                }
                group = row.group;
                lines.push(Line::styled(group, head));
            }
            let value = match &row.val {
                Val::On(true) => "● on ".to_string(),
                Val::On(false) => "○ off".to_string(),
                Val::Pick(now, of) => format!("‹ {} ›", of.iter().find(|(v, _)| v == now).map_or(now.as_str(), |(_, w)| w)),
            };
            let pad = inner.saturating_sub(2 + width_of(row.label) + width_of(&value));
            let st = if i == s.sel { sel_st } else { Style::new() };
            if i == s.sel {
                at_sel = lines.len();
            }
            let vst = match row.val {
                Val::On(true) => st.fg(Color::Rgb(120, 200, 140)),
                _ => st,
            };
            lines.push(Line::from(vec![Span::styled(format!("  {}{}", row.label, " ".repeat(pad)), st), Span::styled(value, vst)]));
        }
        for e in &s.errors {
            lines.push(Line::styled(fit(e, inner), Style::new().fg(Color::Rgb(220, 120, 120))));
        }
        let body = h.saturating_sub(3) as usize;
        let top = at_sel.saturating_sub(body.saturating_sub(3)).min(lines.len().saturating_sub(body));
        let block = Block::bordered()
            .title(" Settings · Teams and Outlook (saved there too) ")
            .title_bottom(Line::styled(" ↑↓ move · Space/Enter switch · ←→ choose · Esc close ", dim));
        f.render_widget(Clear, r);
        f.render_widget(Paragraph::new(lines.into_iter().skip(top).collect::<Vec<_>>()).block(block), r.inner(ratatui::layout::Margin { horizontal: 0, vertical: 0 }));
    }
}
