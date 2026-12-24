//! F5: ttuyrmsh's version and its updates; Teams' and Outlook's own settings, as the app's settings show them
//! (docs/settings-sync.md): read from each, and a change written to it
//! (so it holds in Teams and Outlook too). Only what is on or off, or a
//! choice of a few; the rest (automatic replies, rules, the sender lists)
//! stays in the app. And your Outlook signatures: which goes on new mail
//! and on answers, a new one from a card, one deleted.

use super::*;
use ttuyrmsh_core::outlook_settings::{self as os, OutlookSettings};
use ttuyrmsh_core::mail::Sign;
use ttuyrmsh_core::signatures::{self as sg, Card, Signatures};
use ttuyrmsh_core::teams_settings::TeamsSettings;

/// ttuyrmsh's own rows, at the top.
const OWN: &str = "ttuyrmsh";

/// Where a setting is kept: Teams' key, or Outlook's part and field.
#[derive(Clone, PartialEq, Debug)]
enum Where {
    Teams(&'static str),
    Outlook(&'static str, &'static str),
    /// which signature goes on new mail, or on answers
    SigDefault(Sign),
    /// make one from a card
    SigNew,
    /// one of yours (d deletes it)
    Sig(String),
    /// ttuyrmsh's own version: ask, or install the new one
    Version,
    /// ask for new versions once a day
    VersionAuto,
}

/// A setting's value: on or off, or one of its choices (value, words).
#[derive(Clone, PartialEq, Debug)]
enum Val {
    On(bool),
    Pick(String, &'static [(&'static str, &'static str)]),
    /// one of these names, or none
    Names(Option<String>, Vec<String>),
    /// a thing to do: what the key does, shown at the right
    Act(&'static str),
}

#[derive(Clone, Debug)]
struct Row {
    group: &'static str,
    label: String,
    at: Where,
    val: Val,
}

pub(super) struct Settings {
    rows: Vec<Row>,
    sel: usize,
    loading: bool,
    errors: Vec<String>,
    /// the card a new signature is made from, open over the list
    card: Option<CardForm>,
    /// d once on a signature: d again deletes it
    confirm: Option<String>,
}

/// The fields of a new signature's card, one picked, maybe being typed.
struct CardForm {
    values: Vec<String>,
    sel: usize,
    typing: bool,
}

/// The card's fields: what each says, then the Save row after them.
const CARD: [&str; 9] = ["Signature name", "Your name", "Job title", "Company", "Phone", "E-mail", "Website", "Other line", "Colour of the name (#rrggbb)"];

impl CardForm {
    fn card(&self) -> Card {
        let v = |i: usize| self.values[i].clone();
        Card { name: v(1), role: v(2), company: v(3), phone: v(4), email: v(5), site: v(6), extra: v(7), color: v(8), logo: String::new() }
    }
}

const NOTIFY: &[(&str, &str)] = &[("banner", "banner and activity"), ("feed", "only in activity"), ("off", "off")];
const MARK_READ: &[(&str, &str)] = &[("shown", "when shown"), ("selection", "when you move on"), ("never", "never")];
const RECEIPTS: &[(&str, &str)] = &[("ask", "ask me"), ("always", "always send"), ("never", "never send")];
const AFTER_MOVE: &[(&str, &str)] = &[("next", "the next one"), ("previous", "the previous one"), ("list", "back to the list")];

fn rows(teams: Option<&TeamsSettings>, o: &OutlookSettings, sigs: Option<&Signatures>) -> Vec<Row> {
    let mut v = Vec::new();
    if let Some(s) = sigs {
        let g = "Outlook · signatures";
        v.push(Row { group: g, label: "On new e-mails".into(), at: Where::SigDefault(Sign::New), val: Val::Names(s.new.clone(), s.names.clone()) });
        v.push(Row { group: g, label: "On replies and forwards".into(), at: Where::SigDefault(Sign::Reply), val: Val::Names(s.reply.clone(), s.names.clone()) });
        for n in &s.names {
            v.push(Row { group: g, label: format!("“{n}”"), at: Where::Sig(n.clone()), val: Val::Act("d delete") });
        }
        v.push(Row { group: g, label: "New signature, from a card".into(), at: Where::SigNew, val: Val::Act("Enter") });
    }
    let mut on = |group, label: &str, at, b: bool| v.push(Row { group, label: label.into(), at, val: Val::On(b) });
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
    let mut pick = |group, label: &str, at, now: &str, of| {
        let at_end = v.iter().rposition(|r| r.group == group).map_or(v.len(), |i| i + 1);
        v.insert(at_end, Row { group, label: label.into(), at, val: Val::Pick(now.to_string(), of) });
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
        self.settings = Some(Settings { rows: self.version_rows(), sel: 0, loading: true, errors: Vec::new(), card: None, confirm: None });
        self.load_settings();
    }

    fn load_settings(&self) {
        let (b, tx) = (self.backend.clone(), self.tx.clone());
        tokio::spawn(async move {
            let teams = match b.client().await {
                Ok(c) => c.teams_settings().await,
                Err(e) => Err(e),
            };
            let (outlook, sigs) = match Self::mail_token(&b).await {
                Ok(t) => {
                    let (mut o, s) = tokio::join!(os::read(&b.http, &t), sg::list(&b.http, &t));
                    if let Err(e) = &s {
                        o.errors.push(format!("Signatures: {e:#}"));
                    }
                    (o, s.ok())
                }
                Err(e) => (OutlookSettings { errors: vec![format!("Outlook: {e:#}")], ..Default::default() }, None),
            };
            let _ = tx.send(Msg::Settings(teams, Box::new(outlook), sigs));
        });
    }

    fn version_rows(&self) -> Vec<Row> {
        let u = &self.update;
        let now = u.current;
        let (label, act) = match (&self.updated, &self.updating, &u.new) {
            (Some(v), ..) => (format!("Version {v} is installed: quit and open it again"), ""),
            (_, Some(how), _) => (how.clone(), ""),
            (_, _, Some(r)) => (format!("Version {now} · {} is out", r.version), if u.installs { "Enter installs it" } else { "Enter opens the page" }),
            _ if u.checked_ms > 0 => (format!("Version {now} · the latest"), "Enter looks again"),
            _ => (format!("Version {now}"), "Enter looks for a new one"),
        };
        vec![
            Row { group: OWN, label, at: Where::Version, val: Val::Act(act) },
            Row { group: OWN, label: "Look for new versions once a day".into(), at: Where::VersionAuto, val: Val::On(u.auto) },
        ]
    }

    /// ttuyrmsh's own rows drawn again, the open settings' others kept.
    pub(super) fn own_settings(&mut self) {
        let own = self.version_rows();
        if let Some(s) = self.settings.as_mut() {
            s.rows.splice(..s.rows.iter().take_while(|r| r.group == OWN).count(), own);
        }
    }

    /// Enter on the version: the new one installed, or asked for.
    fn version_key(&mut self) {
        if self.updating.is_some() || self.updated.is_some() {
            return;
        }
        let tx = self.tx.clone();
        let Some(r) = self.update.new.clone() else {
            self.status = "asking GitHub for a new version…".into();
            tokio::spawn(async move {
                let said = match update::check().await {
                    Ok(s) => {
                        let said = s.new.as_ref().map_or_else(|| "this is the latest version".to_string(), |r| format!("ttuyrmsh {} is out", r.version));
                        let _ = tx.send(Msg::Update(s));
                        said
                    }
                    Err(e) => format!("could not look for a new version: {e:#}"),
                };
                let _ = tx.send(Msg::Status(said));
            });
            return;
        };
        if !self.update.installs {
            self.status = match ttuyrmsh_core::system::open_url(update::PAGE) {
                Ok(()) => "this copy was not installed from a download: the page is in your browser".into(),
                Err(_) => format!("get it at {}", update::PAGE),
            };
            return;
        }
        self.updating = Some("Downloading…".into());
        self.own_settings();
        tokio::spawn(async move {
            let t = tx.clone();
            let say = move |p: u8| {
                let _ = t.send(Msg::Updating(if p < 100 { format!("Downloading… {p}%") } else { "Installing…".into() }));
            };
            // never sudo here: the terminal is ours, it can't ask in it
            let res = update::install(&r, update::Ask::Desktop, false, say).await.map(|_| r.version);
            let _ = tx.send(Msg::Updated(res));
        });
    }

    pub(super) fn on_settings(&mut self, teams: Result<TeamsSettings>, outlook: OutlookSettings, sigs: Option<Signatures>) {
        let Some(s) = self.settings.as_mut() else { return };
        let mut errors = outlook.errors.clone();
        if let Err(e) = &teams {
            errors.insert(0, format!("Teams: {e:#}"));
        }
        let label = s.rows.get(s.sel).map(|r| r.label.clone());
        s.rows.retain(|r| r.group == OWN);
        s.rows.extend(rows(teams.as_ref().ok(), &outlook, sigs.as_ref()));
        s.sel = label.and_then(|l| s.rows.iter().position(|r| r.label == l)).unwrap_or(0);
        s.loading = false;
        s.errors = errors;
    }

    pub(super) fn key_settings(&mut self, k: KeyEvent) {
        let Some(s) = self.settings.as_mut() else { return };
        if s.card.is_some() {
            return self.key_sig_card(k);
        }
        let n = s.rows.len();
        let on = s.rows.get(s.sel).map(|r| r.at.clone());
        if k.code != KeyCode::Char('d') {
            s.confirm = None;
        }
        match (k.code, on) {
            (KeyCode::Enter | KeyCode::Char(' '), Some(Where::Version)) => return self.version_key(),
            (KeyCode::Enter, Some(Where::SigNew)) => {
                let mut values = vec![String::new(); CARD.len()];
                values[8] = "#0a66c2".into();
                s.card = Some(CardForm { values, sel: 0, typing: true });
                return;
            }
            (KeyCode::Char('d'), Some(Where::Sig(name))) => {
                if s.confirm.as_deref() != Some(&name) {
                    s.confirm = Some(name.clone());
                    self.status = format!("d again deletes the signature “{name}” in Outlook");
                    return;
                }
                s.confirm = None;
                self.status = format!("deleting “{name}”…");
                let (b, tx) = (self.backend.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let res = async { sg::delete(&b.http, &Self::mail_token(&b).await?, &name).await }.await;
                    let _ = tx.send(Msg::Status(match res {
                        Ok(()) => format!("“{name}” deleted in Outlook"),
                        Err(e) => format!("Outlook did not delete it: {e:#}"),
                    }));
                    let _ = tx.send(Msg::SettingsReload);
                });
                return;
            }
            (KeyCode::Enter | KeyCode::Char(' '), Some(Where::Sig(_))) => {
                self.status = "d deletes it; which goes on your e-mails is chosen above".into();
                return;
            }
            _ => {}
        }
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
        if let (Val::Names(now, names), Where::SigDefault(kind)) = (&mut row.val, row.at.clone()) {
            // none, then each name, round
            let all: Vec<Option<String>> = std::iter::once(None).chain(names.iter().cloned().map(Some)).collect();
            let i = all.iter().position(|x| x == now).unwrap_or(0);
            let next = if forward { (i + 1) % all.len() } else { (i + all.len() - 1) % all.len() };
            *now = all[next].clone();
            let (to, label) = (now.clone(), row.label.clone());
            self.status = format!("{label}: saving…");
            let (b, tx) = (self.backend.clone(), self.tx.clone());
            tokio::spawn(async move {
                let res = async { sg::set_default(&b.http, &Self::mail_token(&b).await?, kind, to.as_deref()).await }.await;
                if let Err(e) = res {
                    let _ = tx.send(Msg::Status(format!("{label}: Outlook did not take it: {e:#}")));
                    let _ = tx.send(Msg::SettingsReload);
                } else {
                    let _ = tx.send(Msg::Status(format!("{label}: saved in Outlook")));
                }
            });
            return;
        }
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
            Val::Names(..) | Val::Act(_) => return,
        };
        if let (Where::VersionAuto, Some(on)) = (&row.at, value.as_bool()) {
            self.update.auto = on;
            if let Err(e) = update::set_auto(on) {
                self.status = format!("not saved: {e:#}");
            }
            return;
        }
        let (at, label) = (row.at.clone(), row.label.clone());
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
                    _ => Ok(()),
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

    /// The card: ↑↓ a field, Enter types it (Enter again keeps it), on Save
    /// it goes to Outlook; Esc back to the list.
    fn key_sig_card(&mut self, k: KeyEvent) {
        let Some(c) = self.settings.as_mut().and_then(|s| s.card.as_mut()) else { return };
        let save_row = CARD.len();
        if c.typing {
            let v = &mut c.values[c.sel];
            match k.code {
                KeyCode::Enter | KeyCode::Tab => {
                    c.typing = false;
                    c.sel = (c.sel + 1).min(save_row);
                    if c.sel < save_row {
                        c.typing = true;
                    }
                }
                KeyCode::Esc => c.typing = false,
                KeyCode::Backspace => {
                    v.pop();
                }
                KeyCode::Char(ch) if !k.modifiers.contains(KeyModifiers::CONTROL) => v.push(ch),
                _ => {}
            }
            return;
        }
        match k.code {
            KeyCode::Esc => {
                if let Some(s) = self.settings.as_mut() {
                    s.card = None;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => c.sel = c.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => c.sel = (c.sel + 1).min(save_row),
            KeyCode::Enter if c.sel < save_row => c.typing = true,
            KeyCode::Enter => {
                let name = c.values[0].trim().to_string();
                if name.is_empty() {
                    c.sel = 0;
                    c.typing = true;
                    self.status = "give the signature a name".into();
                    return;
                }
                let html = sg::from_card(&c.card());
                if html::to_plain(&html).trim().is_empty() {
                    self.status = "fill in the card first".into();
                    return;
                }
                let fresh = self.settings.as_ref().is_some_and(|s| !s.rows.iter().any(|r| matches!(&r.val, Val::Names(Some(_), _))));
                if let Some(s) = self.settings.as_mut() {
                    s.card = None;
                }
                self.status = format!("saving “{name}” in Outlook…");
                let (b, tx) = (self.backend.clone(), self.tx.clone());
                tokio::spawn(async move {
                    let res = async {
                        let t = Self::mail_token(&b).await?;
                        sg::save(&b.http, &t, &name, &html).await?;
                        // your first: on new mail and on answers
                        if fresh {
                            sg::set_default(&b.http, &t, Sign::New, Some(&name)).await?;
                            sg::set_default(&b.http, &t, Sign::Reply, Some(&name)).await?;
                        }
                        anyhow::Ok(())
                    }
                    .await;
                    let _ = tx.send(Msg::Status(match res {
                        Ok(()) if fresh => format!("“{name}” saved in Outlook, on new e-mails and replies"),
                        Ok(()) => format!("“{name}” saved in Outlook; choose above where it goes"),
                        Err(e) => format!("Outlook did not take it: {e:#}"),
                    }));
                    let _ = tx.send(Msg::SettingsReload);
                });
            }
            _ => {}
        }
    }

    fn draw_sig_card(&self, f: &mut Frame, r: Rect, c: &CardForm) {
        let dim = Style::new().fg(Color::Rgb(120, 120, 130));
        let sel_st = Style::new().bg(Color::Rgb(70, 66, 130)).fg(Color::White);
        let inner = r.width.saturating_sub(4) as usize;
        let mut lines: Vec<Line> = vec![Line::styled("Fill in what your signature says; empty fields are left out.", dim), Line::raw("")];
        for (i, label) in CARD.iter().enumerate() {
            let typing = c.typing && i == c.sel;
            let v = format!("{}{}", c.values[i], if typing { "▏" } else { "" });
            let st = if i == c.sel { sel_st } else { Style::new() };
            let head = format!("  {label:<30}");
            lines.push(Line::from(vec![Span::styled(head.clone(), if i == c.sel { st } else { dim }), Span::styled(fit(&v, inner.saturating_sub(head.len())), st)]));
        }
        lines.push(Line::raw(""));
        let save_st = if c.sel == CARD.len() { sel_st } else { Style::new().add_modifier(Modifier::BOLD) };
        lines.push(Line::styled("  [ Save in Outlook ]", save_st));
        lines.push(Line::raw(""));
        lines.push(Line::styled("As it goes on your e-mails:", dim));
        let color = {
            let h = c.values[8].trim_start_matches('#');
            let p = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok());
            match (h.len(), p(0), p(2), p(4)) {
                (6, Some(r), Some(g), Some(b)) => Color::Rgb(r, g, b),
                _ => Color::Rgb(140, 180, 230),
            }
        };
        let plain = html::to_plain(&sg::from_card(&c.card()));
        for (i, l) in plain.lines().filter(|l| !l.trim().is_empty()).enumerate() {
            let st = if i == 0 { Style::new().fg(color).add_modifier(Modifier::BOLD) } else { Style::new() };
            lines.push(Line::styled(format!("  {}", fit(l.trim(), inner.saturating_sub(2))), st));
        }
        let block = Block::bordered()
            .title(" New signature · saved in Outlook ")
            .title_bottom(Line::styled(if c.typing { " type · Enter next field · Esc stop typing " } else { " ↑↓ move · Enter type / save · Esc back " }, dim));
        f.render_widget(Clear, r);
        f.render_widget(Paragraph::new(lines).block(block), r);
    }

    pub(super) fn draw_settings(&mut self, f: &mut Frame) {
        let Some(s) = &self.settings else { return };
        let screen = f.area();
        let w = 72.min(screen.width.saturating_sub(2));
        let h = screen.height.saturating_sub(4).min(40);
        let r = Rect::new(screen.x + (screen.width - w) / 2, screen.y + (screen.height - h) / 2, w, h);
        if let Some(c) = &s.card {
            return self.draw_sig_card(f, r, c);
        }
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
                Val::Names(now, _) => format!("‹ {} ›", now.as_deref().unwrap_or("none")),
                Val::Act(k) => k.to_string(),
            };
            let pad = inner.saturating_sub(2 + width_of(&row.label) + width_of(&value));
            let st = if i == s.sel { sel_st } else { Style::new() };
            if i == s.sel {
                at_sel = lines.len();
            }
            let vst = match row.val {
                Val::On(true) => st.fg(Color::Rgb(120, 200, 140)),
                Val::Act(_) if i != s.sel => dim,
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
            .title(" Settings · Teams' and Outlook's are saved there too ")
            .title_bottom(Line::styled(" ↑↓ move · Space/Enter switch · ←→ choose · Esc close ", dim));
        f.render_widget(Clear, r);
        f.render_widget(Paragraph::new(lines.into_iter().skip(top).collect::<Vec<_>>()).block(block), r.inner(ratatui::layout::Margin { horizontal: 0, vertical: 0 }));
    }
}
