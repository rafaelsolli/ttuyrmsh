//! Your calendar: the events of a range, answering an invitation and
//! deleting through Outlook web's own API (owa.rs, the Outlook token), as
//! mail; a new event through Microsoft Graph (it makes a meeting's Teams
//! link). Events keep Graph's JSON shape in the cache:
//! Outlook web's are written in it (`graph_shape`).

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, Utc};
use reqwest::Client;
use serde_json::{json, Value};

use crate::owa;

/// The resource of the token for reading, answering and deleting events
/// (a new event wants Graph's).
pub const RESOURCE: &str = crate::mail::OUTLOOK_RESOURCE;

const GRAPH: &str = "https://graph.microsoft.com/v1.0";

/// Your answer to an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Response {
    /// yours
    Organizer,
    Accepted,
    Tentative,
    Declined,
    /// not answered yet
    None,
}

impl Response {
    fn of(s: &str) -> Response {
        match s {
            "organizer" => Response::Organizer,
            "accepted" => Response::Accepted,
            "tentativelyAccepted" => Response::Tentative,
            "declined" => Response::Declined,
            _ => Response::None,
        }
    }

    /// The agenda's mark: ✓ ? ✗, or · while unanswered.
    pub fn mark(self) -> &'static str {
        match self {
            Response::Organizer | Response::Accepted => "✓",
            Response::Tentative => "?",
            Response::Declined => "✗",
            Response::None => "·",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Response::Organizer => "organizer",
            Response::Accepted => "accepted",
            Response::Tentative => "tentative",
            Response::Declined => "declined",
            Response::None => "not answered",
        }
    }
}

/// One event, as the agenda shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub subject: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub all_day: bool,
    pub cancelled: bool,
    /// "busy", "tentative", "free", "oof", "workingElsewhere"
    pub show_as: String,
    pub response: Response,
    pub organizer: String,
    pub location: String,
    pub join_url: Option<String>,
    /// the meeting's chat, from its join link
    pub chat: Option<String>,
    /// minutes before the start; `None` when off
    pub reminder: Option<i64>,
    pub web_link: Option<String>,
    pub attendees: usize,
    /// the attendees' names, as the invitation has them
    pub people: Vec<String>,
    /// each attendee: name, address, and their answer ("accepted",
    /// "tentativelyAccepted", "declined", "none"…)
    pub guests: Vec<Guest>,
    /// one occurrence of a series
    pub recurring: bool,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Guest {
    pub name: String,
    pub email: String,
    pub response: String,
}

impl Event {
    pub fn from_graph(v: &Value) -> Option<Event> {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let time = |k: &str| -> Option<DateTime<Utc>> {
            // asked in UTC ("Prefer: outlook.timezone"): no offset in the text
            let t = v[k]["dateTime"].as_str()?;
            let t = t.split('.').next()?;
            chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S").ok().map(|n| n.and_utc())
        };
        let join_url = v["onlineMeeting"]["joinUrl"].as_str().filter(|u| u.starts_with("https://")).map(str::to_string);
        Some(Event {
            id: s("id"),
            subject: Some(s("subject")).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "(no title)".into()),
            start: time("start")?,
            end: time("end")?,
            all_day: v["isAllDay"].as_bool().unwrap_or(false),
            cancelled: v["isCancelled"].as_bool().unwrap_or(false),
            show_as: s("showAs"),
            response: if v["isOrganizer"].as_bool() == Some(true) {
                Response::Organizer
            } else {
                Response::of(v["responseStatus"]["response"].as_str().unwrap_or(""))
            },
            organizer: v["organizer"]["emailAddress"]["name"].as_str().unwrap_or("").to_string(),
            location: v["location"]["displayName"].as_str().unwrap_or("").to_string(),
            chat: join_url.as_deref().and_then(meeting_chat),
            join_url,
            reminder: if v["isReminderOn"].as_bool() == Some(true) { v["reminderMinutesBeforeStart"].as_i64() } else { None },
            web_link: v["webLink"].as_str().map(str::to_string),
            attendees: v["attendees"].as_array().map_or(0, Vec::len),
            people: v["attendees"].as_array().into_iter().flatten().filter_map(|a| a["emailAddress"]["name"].as_str()).filter(|n| !n.is_empty()).map(str::to_string).collect(),
            guests: v["attendees"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| Guest {
                    name: a["emailAddress"]["name"].as_str().unwrap_or("").to_string(),
                    email: a["emailAddress"]["address"].as_str().unwrap_or("").to_string(),
                    response: a["status"]["response"].as_str().unwrap_or("none").to_string(),
                })
                .collect(),
            recurring: matches!(v["type"].as_str(), Some("occurrence" | "exception" | "seriesMaster")),
            preview: s("bodyPreview"),
        })
    }

    /// The day it is on, here: an all-day event's own date (it has no
    /// time zone: midnight UTC would be the day before in Brazil).
    pub fn day(&self) -> chrono::NaiveDate {
        if self.all_day {
            self.start.date_naive()
        } else {
            self.start.with_timezone(&chrono::Local).date_naive()
        }
    }

    /// Whether it is on `day` (an all-day event of several days is on each).
    pub fn on(&self, day: chrono::NaiveDate) -> bool {
        if self.all_day {
            self.start.date_naive() <= day && day < self.end.date_naive().max(self.start.date_naive().succ_opt().unwrap_or(day))
        } else {
            self.day() == day
        }
    }

    /// Busy time: not cancelled, not declined, not "free".
    pub fn counts(&self) -> bool {
        !self.cancelled && self.response != Response::Declined && self.show_as != "free"
    }
}

/// The chat of a Teams meeting, from its join link
/// (`…/meetup-join/19%3ameeting_…%40thread.v2/0?context=…`).
pub fn meeting_chat(join_url: &str) -> Option<String> {
    let rest = join_url.split("/meetup-join/").nth(1)?;
    let id = rest.split('/').next()?;
    let id = url::form_urlencoded::parse(format!("i={id}").as_bytes()).next()?.1.into_owned();
    id.starts_with("19:").then_some(id)
}

/// The events of `[from, to)`, each with its JSON in Graph's shape (to
/// keep in the cache), by start. Recurring meetings come as their
/// occurrences. Outlook web's calendar view, then each event's people and
/// Teams link (from the invitation), fifty at a time.
pub async fn events(http: &Client, token: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<(Event, Value)>> {
    let items = view(http, token, from, to).await?;
    with_people(http, token, &items).await
}

/// The events of `[from, to)` whose subject, place or organizer has
/// `words` (case and accents aside), by start: the calendar view a quarter
/// at a time, and the people of those found only.
pub async fn find(http: &Client, token: &str, words: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<(Event, Value)>> {
    let want = fold(words.trim());
    if want.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let mut at = from;
    while at < to {
        let end = (at + chrono::Duration::days(91)).min(to);
        for i in view(http, token, at, end).await? {
            let has = |v: &Value| v.as_str().is_some_and(|s| fold(s).contains(&want));
            if has(&i["Subject"]) || has(&i["Location"]["DisplayName"]) || has(&i["Organizer"]["Mailbox"]["Name"]) {
                found.push(i);
            }
        }
        at = end;
    }
    // an occurrence seen in two quarters (one that runs across): once
    let mut seen = std::collections::HashSet::new();
    found.retain(|i| seen.insert(i["ItemId"]["Id"].as_str().unwrap_or("").to_string()));
    with_people(http, token, &found).await
}

/// Lower case without accents, for finding ("Reunião" ~ "reuniao").
fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Outlook web's calendar view of `[from, to)`: its items as they come.
async fn view(http: &Client, token: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<Value>> {
    let fmt = |t: DateTime<Utc>| t.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let body = owa::call(
        http,
        token,
        "GetCalendarView",
        json!({
            "__type": "GetCalendarViewRequest:#Exchange",
            "CalendarId": owa::target("calendar"),
            "RangeStart": fmt(from),
            "RangeEnd": fmt(to),
        }),
    )
    .await
    .context("reading the calendar")?;
    Ok(owa::first(&body, "reading the calendar")?["Items"].as_array().cloned().unwrap_or_default())
}

/// Calendar items as events, each with its people and Teams link (from the
/// invitation, fifty at a time), by start.
async fn with_people(http: &Client, token: &str, items: &[Value]) -> Result<Vec<(Event, Value)>> {
    // each one's people and Teams link
    let mut more: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    for chunk in items.chunks(50) {
        let ids: Vec<Value> = chunk.iter().filter_map(|i| i["ItemId"]["Id"].as_str()).map(|id| json!({ "__type": "ItemId:#Exchange", "Id": id })).collect();
        let shape = json!({
            "__type": "ItemResponseShape:#Exchange", "BaseShape": "IdOnly", "BodyType": "HTML",
            "AdditionalProperties": [owa::prop("RequiredAttendees"), owa::prop("OptionalAttendees"), owa::prop("Body")],
        });
        let body = owa::call(http, token, "GetItem", json!({ "__type": "GetItemRequest:#Exchange", "ItemShape": shape, "ItemIds": ids })).await.context("reading the calendar")?;
        for a in body["ResponseMessages"]["Items"].as_array().into_iter().flatten() {
            if let Some(it) = a["Items"].get(0) {
                if let Some(id) = it["ItemId"]["Id"].as_str() {
                    more.insert(id.to_string(), it.clone());
                }
            }
        }
    }
    let mut out: Vec<(Event, Value)> = items
        .iter()
        .filter_map(|i| {
            let g = graph_shape(i, more.get(i["ItemId"]["Id"].as_str().unwrap_or("")).unwrap_or(&Value::Null));
            Event::from_graph(&g).map(|e| (e, g))
        })
        .collect();
    out.sort_by_key(|(e, _)| e.start);
    Ok(out)
}

/// The Teams link in an invitation (its HTML: the "join" link's address;
/// the new short `…/meet/` link only when there is no other).
fn join_link(html: &str) -> Option<String> {
    let at = html.find("https://teams.microsoft.com/l/meetup-join/").or_else(|| html.find("https://teams.microsoft.com/meet/"))?;
    let end = html[at..].find(|c: char| c.is_whitespace() || matches!(c, '>' | '<' | '"' | '\'' | ']')).map_or(html.len(), |n| at + n);
    Some(html[at..end].replace("&amp;", "&"))
}

/// An event of Outlook web (`item`, and `more`: its people and text) in
/// Graph's shape, as the agenda and the cache read events.
fn graph_shape(item: &Value, more: &Value) -> Value {
    let s = |k: &str| item[k].as_str().unwrap_or("");
    let all_day = item["IsAllDayEvent"].as_bool().unwrap_or(false);
    // in UTC without an offset, as Graph with outlook.timezone="UTC"; a
    // whole day keeps its own date
    let time = |k: &str| {
        let t = s(k);
        if all_day {
            return json!({ "dateTime": format!("{}T00:00:00", t.get(..10).unwrap_or("")), "timeZone": "UTC" });
        }
        let utc = DateTime::parse_from_rfc3339(t).map(|d| d.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%S").to_string()).unwrap_or_default();
        json!({ "dateTime": utc, "timeZone": "UTC" })
    };
    let response = match s("ResponseType") {
        "Organizer" => "organizer",
        "Accept" => "accepted",
        "Tentative" => "tentativelyAccepted",
        "Decline" => "declined",
        _ => "none",
    };
    let show_as = match s("FreeBusyType") {
        "Free" => "free",
        "Tentative" => "tentative",
        "OOF" => "oof",
        "WorkingElsewhere" => "workingElsewhere",
        _ => "busy",
    };
    let kind = match s("CalendarItemType") {
        "Occurrence" => "occurrence",
        "Exception" => "exception",
        "RecurringMaster" => "seriesMaster",
        _ => "singleInstance",
    };
    let person = |m: &Value| json!({ "name": m["Name"].as_str().unwrap_or(""), "address": m["EmailAddress"].as_str().unwrap_or("") });
    let answer = |r: &str| match r {
        "Accept" => "accepted",
        "Tentative" => "tentativelyAccepted",
        "Decline" => "declined",
        "Organizer" => "organizer",
        _ => "none",
    };
    let attendees: Vec<Value> = [("RequiredAttendees", "required"), ("OptionalAttendees", "optional")]
        .iter()
        .flat_map(|(k, kind)| {
            more[*k].as_array().cloned().unwrap_or_default().into_iter().map(move |a| json!({ "emailAddress": person(&a["Mailbox"]), "status": { "response": answer(a["ResponseType"].as_str().unwrap_or("")) }, "type": kind }))
        })
        .collect();
    let join = more["Body"]["Value"].as_str().and_then(join_link);
    let online = join.is_some();
    let id = crate::mail::graph_id(s_id(item));
    json!({
        "id": id,
        "subject": s("Subject"),
        "start": time("Start"),
        "end": time("End"),
        "isAllDay": all_day,
        "isCancelled": item["IsCancelled"].as_bool().unwrap_or(false),
        "showAs": show_as,
        "responseStatus": { "response": response },
        "organizer": { "emailAddress": person(&item["Organizer"]["Mailbox"]) },
        "isOrganizer": item["IsOrganizer"].as_bool().unwrap_or(response == "organizer"),
        "location": { "displayName": item["Location"]["DisplayName"].as_str().unwrap_or("") },
        "onlineMeeting": join.map(|u| json!({ "joinUrl": u })),
        "isOnlineMeeting": online,
        "isReminderOn": item["ReminderIsSet"].as_bool().unwrap_or(false),
        "reminderMinutesBeforeStart": item["ReminderMinutesBeforeStart"].as_i64().unwrap_or(15),
        "webLink": format!("https://outlook.office.com/calendar/item/{}", enc(s_id(item))),
        "type": kind,
        "seriesMasterId": item["SeriesMasterItemId"]["Id"].as_str().map(crate::mail::graph_id),
        "attendees": attendees,
        "responseRequested": item["IsResponseRequested"].as_bool().unwrap_or(false),
        "bodyPreview": s("Preview"),
    })
}

fn s_id(item: &Value) -> &str {
    item["ItemId"]["Id"].as_str().unwrap_or("")
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Accepts, tentatively accepts or declines an invitation; the organizer
/// is told (with the comment, when there is one).
pub async fn respond(http: &Client, token: &str, id: &str, r: Response, comment: Option<&str>) -> Result<()> {
    let kind = match r {
        Response::Accepted => "AcceptItem",
        Response::Tentative => "TentativelyAcceptItem",
        Response::Declined => "DeclineItem",
        _ => bail!("not an answer"),
    };
    // an answer names the event with its current version (ChangeKey)
    let body = owa::call(http, token, "GetItem", json!({ "__type": "GetItemRequest:#Exchange", "ItemShape": { "__type": "ItemResponseShape:#Exchange", "BaseShape": "IdOnly" }, "ItemIds": [owa::item_ref(id)] }))
        .await
        .context("answering")?;
    let mut reference = owa::first(&body, "answering")?["Items"][0]["ItemId"].clone();
    reference["__type"] = json!("ItemId:#Exchange");
    let mut item = json!({ "__type": format!("{kind}:#Exchange"), "ReferenceItemId": reference });
    if let Some(c) = comment.map(str::trim).filter(|c| !c.is_empty()) {
        item["Body"] = json!({ "__type": "BodyContentType:#Exchange", "BodyType": "Text", "Value": c });
    }
    let body = owa::call(http, token, "CreateItem", json!({ "__type": "CreateItemRequest:#Exchange", "Items": [item], "MessageDisposition": "SendAndSaveCopy" })).await.context("answering")?;
    owa::first(&body, "answering")?;
    Ok(())
}

/// A new event, as the window's form and the MCP tool fill it. Times are
/// this computer's: `2026-12-30T14:00` (or with an offset, brought here);
/// a day alone for whole-day events.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NewEvent {
    pub subject: String,
    pub start: String,
    /// when it ends (of a whole-day event, its last day)
    pub end: Option<String>,
    /// or how long it takes; 30 when neither is said
    pub minutes: Option<i64>,
    pub all_day: bool,
    /// addresses: they get the invitation
    pub attendees: Vec<String>,
    pub optional: Vec<String>,
    pub location: String,
    /// Markdown
    pub description: String,
    /// with a Teams link
    pub teams: bool,
    pub repeat: Option<Repeat>,
    /// free, tentative, busy, oof, workingElsewhere; busy when not said
    /// (free, for a whole day)
    pub show_as: Option<String>,
    /// minutes before; below zero, none; Outlook's own when not said
    pub reminder: Option<i64>,
    pub private: bool,
}

/// How an event repeats.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Repeat {
    /// day, weekday (Monday to Friday), week, month, year
    pub every: String,
    /// every `interval` of them; 1 when not said
    pub interval: Option<u32>,
    /// of a week: monday, tuesday… (the start's own when empty)
    pub days: Vec<String>,
    /// its last day (`2027-03-31`); for ever when not said
    pub until: Option<String>,
}

const SHOW_AS: [&str; 5] = ["free", "tentative", "busy", "oof", "workingElsewhere"];
const WEEK: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

/// "2026-12-30T14:00", with seconds, a space for the T, or an offset
/// (brought to this computer's time); a day alone is its midnight.
fn local_time(s: &str) -> Result<NaiveDateTime> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.with_timezone(&Local).naive_local());
    }
    for f in ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(s, f) {
            return Ok(t);
        }
    }
    Ok(day_of(s)?.and_time(chrono::NaiveTime::MIN))
}

fn day_of(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map_err(|_| anyhow!("{s:?} is not a time: like 2026-12-30T14:00, or 2026-12-30 for a day"))
}

impl NewEvent {
    /// The body Graph wants; `zone`: this computer's time zone (IANA). The
    /// times go in it, not in UTC: a series repeats on the weekday and at
    /// the hour of here, and a whole day is a day of here.
    fn body(&self, zone: &str) -> Result<Value> {
        let subject = self.subject.trim();
        if subject.is_empty() {
            bail!("the event needs a title");
        }
        let mut start = local_time(&self.start)?;
        let mut end = match (&self.end, self.minutes) {
            (Some(e), _) => local_time(e)?,
            (None, Some(m)) if (1..=60 * 24 * 60).contains(&m) => start + Duration::minutes(m),
            (None, Some(_)) => bail!("minutes: from 1 to 60 days"),
            (None, None) if self.all_day => start,
            (None, None) => start + Duration::minutes(30),
        };
        if self.all_day {
            // Graph's end is the midnight after the last day
            start = start.date().and_time(chrono::NaiveTime::MIN);
            end = end.date().and_time(chrono::NaiveTime::MIN) + Duration::days(1);
        }
        if end <= start {
            bail!("the event has to end after it starts");
        }
        let show_as = match self.show_as.as_deref() {
            Some(s) => *SHOW_AS.iter().find(|k| k.eq_ignore_ascii_case(s)).ok_or_else(|| anyhow!("show_as is one of {}", SHOW_AS.join(", ")))?,
            None if self.all_day => "free",
            None => "busy",
        };
        let t = |d: NaiveDateTime| json!({ "dateTime": d.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": zone });
        let mut people = Vec::new();
        for (list, kind) in [(&self.attendees, "required"), (&self.optional, "optional")] {
            for a in list {
                if !a.contains('@') {
                    bail!("{a:?} is not an e-mail address");
                }
                people.push(json!({ "emailAddress": { "address": a.trim() }, "type": kind }));
            }
        }
        let mut b = json!({
            "subject": subject,
            "start": t(start),
            "end": t(end),
            "isAllDay": self.all_day,
            "attendees": people,
            "showAs": show_as,
            "sensitivity": if self.private { "private" } else { "normal" },
        });
        if !self.location.trim().is_empty() {
            b["location"] = json!({ "displayName": self.location.trim() });
        }
        if !self.description.trim().is_empty() {
            b["body"] = json!({ "contentType": "html", "content": crate::html::from_markdown(self.description.trim()) });
        }
        if self.teams {
            b["isOnlineMeeting"] = json!(true);
            b["onlineMeetingProvider"] = json!("teamsForBusiness");
        }
        if let Some(m) = self.reminder {
            b["isReminderOn"] = json!(m >= 0);
            if m >= 0 {
                b["reminderMinutesBeforeStart"] = json!(m);
            }
        }
        if let Some(r) = &self.repeat {
            b["recurrence"] = r.body(start.date(), zone)?;
        }
        Ok(b)
    }
}

impl Repeat {
    fn body(&self, start: NaiveDate, zone: &str) -> Result<Value> {
        let interval = self.interval.unwrap_or(1).clamp(1, 99);
        if !self.days.is_empty() && self.every != "week" {
            bail!("days go with every: week");
        }
        let mut pattern = match self.every.as_str() {
            "day" => json!({ "type": "daily" }),
            "weekday" if interval > 1 => bail!("weekday takes no interval"),
            "weekday" => json!({ "type": "weekly", "daysOfWeek": WEEK[..5] }),
            "week" => {
                let mut days = Vec::new();
                for d in &self.days {
                    days.push(*WEEK.iter().find(|w| w.eq_ignore_ascii_case(d)).ok_or_else(|| anyhow!("{d:?} is not a day: {}", WEEK.join(", ")))?);
                }
                if days.is_empty() {
                    days.push(WEEK[start.weekday().num_days_from_monday() as usize]);
                }
                json!({ "type": "weekly", "daysOfWeek": days })
            }
            "month" => json!({ "type": "absoluteMonthly", "dayOfMonth": start.day() }),
            "year" => json!({ "type": "absoluteYearly", "dayOfMonth": start.day(), "month": start.month() }),
            other => bail!("repeat every {other:?}: day, weekday, week, month or year"),
        };
        pattern["interval"] = json!(interval);
        let mut range = json!({ "type": "noEnd", "startDate": start.to_string(), "recurrenceTimeZone": zone });
        if let Some(u) = &self.until {
            let until = day_of(u)?;
            if until < start {
                bail!("the series ends before it starts");
            }
            range["type"] = json!("endDate");
            range["endDate"] = json!(until.to_string());
        }
        Ok(json!({ "pattern": pattern, "range": range }))
    }
}

/// An id Graph gave, as the rest of ttuyrmsh writes ids. Graph's `-` is
/// base64's `/` and its `_` is `+`; ours (`mail::graph_id`, kept in the
/// caches) are the other way round, so an event just made could not be
/// found again (to delete it) when its id had one of them.
fn our_id(graph: &str) -> String {
    crate::mail::graph_id(&graph.replace('-', "/").replace('_', "+"))
}

/// Graph gives a new event back in the time zone it was written in (this
/// computer's), whatever "Prefer" asks: its times brought to UTC, as every
/// other event's. A whole day keeps its date.
fn in_utc(v: &mut Value) {
    if v["isAllDay"].as_bool() == Some(true) {
        return;
    }
    for k in ["start", "end"] {
        if v[k]["timeZone"] == "UTC" {
            continue;
        }
        let here = v[k]["dateTime"].as_str().and_then(|t| local_time(t.split('.').next()?).ok()).and_then(|t| t.and_local_timezone(Local).earliest());
        if let Some(t) = here {
            v[k] = json!({ "dateTime": t.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC" });
        }
    }
}

/// Makes an event in your calendar; the people in it get the invitation.
/// Through Graph: only it makes the Teams link.
pub async fn create(http: &Client, token: &str, new: &NewEvent) -> Result<(Event, Value)> {
    let zone = iana_time_zone::get_timezone().context("this computer's time zone")?;
    let body = new.body(&zone)?;
    let resp = crate::graph::send(http.post(format!("{GRAPH}/me/events")).bearer_auth(token).header("Prefer", "outlook.timezone=\"UTC\"").json(&body)).await.context("making the event")?;
    let status = resp.status();
    let mut v: Value = resp.json().await.context("making the event")?;
    if !status.is_success() {
        bail!("making the event: {status} {}", v["error"]["message"].as_str().unwrap_or(""));
    }
    in_utc(&mut v);
    v["id"] = json!(our_id(v["id"].as_str().unwrap_or("")));
    let e = Event::from_graph(&v).ok_or_else(|| anyhow!("the new event came back unreadable"))?;
    Ok((e, v))
}

/// Deletes an event of yours (a meeting you organize is cancelled for
/// everyone in it).
pub async fn delete(http: &Client, token: &str, id: &str) -> Result<()> {
    let body = owa::call(
        http,
        token,
        "DeleteItem",
        json!({
            "__type": "DeleteItemRequest:#Exchange",
            "ItemIds": [owa::item_ref(id)],
            "DeleteType": "MoveToDeletedItems",
            "SendMeetingCancellations": "SendToAllAndSaveCopy",
            "AffectedTaskOccurrences": "SpecifiedOccurrenceOnly",
        }),
    )
    .await
    .context("deleting the event")?;
    owa::first(&body, "deleting the event")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph() -> Value {
        json!({
            "id": "AAMk1", "subject": "Daily",
            "start": { "dateTime": "2026-12-15T13:00:00.0000000", "timeZone": "UTC" },
            "end": { "dateTime": "2026-12-15T13:15:00.0000000", "timeZone": "UTC" },
            "isAllDay": false, "isCancelled": false, "showAs": "busy", "isOrganizer": false,
            "responseStatus": { "response": "tentativelyAccepted" },
            "organizer": { "emailAddress": { "name": "Ana", "address": "ana@example.com" } },
            "location": { "displayName": "Microsoft Teams Meeting" },
            "onlineMeeting": { "joinUrl": "https://teams.microsoft.com/l/meetup-join/19%3ameeting_abc%40thread.v2/0?context=%7b%7d" },
            "isReminderOn": true, "reminderMinutesBeforeStart": 15,
            "attendees": [{}, {}], "bodyPreview": "pauta",
        })
    }

    #[test]
    fn an_event_as_graph_sends_it() {
        let e = Event::from_graph(&graph()).unwrap();
        assert_eq!(e.start.to_rfc3339(), "2026-12-15T13:00:00+00:00");
        assert_eq!((e.end - e.start).num_minutes(), 15);
        assert_eq!((e.response, e.response.mark(), e.reminder, e.attendees), (Response::Tentative, "?", Some(15), 2));
        assert_eq!(e.chat.as_deref(), Some("19:meeting_abc@thread.v2"));
        assert!(e.counts());
        let mut v = graph();
        v["isOrganizer"] = json!(true);
        v["isReminderOn"] = json!(false);
        let e = Event::from_graph(&v).unwrap();
        assert_eq!((e.response, e.reminder), (Response::Organizer, None));
        v["responseStatus"]["response"] = json!("declined");
        v["isOrganizer"] = json!(false);
        assert!(!Event::from_graph(&v).unwrap().counts());
    }

    const ZONE: &str = "America/Sao_Paulo";

    fn new_event(v: Value) -> Result<Value> {
        serde_json::from_value::<NewEvent>(v)?.body(ZONE)
    }

    #[test]
    fn new_events_as_graph_wants_them() {
        let b = new_event(json!({ "subject": " Review ", "start": "2026-12-15T13:00", "teams": true, "attendees": ["bia@example.com"], "optional": ["caio@example.com"],
            "location": "Sala 3", "description": "**pauta**", "reminder": 5, "private": true, "show_as": "OOF" })).unwrap();
        assert_eq!((b["subject"].as_str(), &b["end"]), (Some("Review"), &json!({ "dateTime": "2026-12-15T13:30:00", "timeZone": ZONE })));
        assert_eq!((b["attendees"][0]["type"].as_str(), b["attendees"][1]["emailAddress"]["address"].as_str(), b["attendees"][1]["type"].as_str()), (Some("required"), Some("caio@example.com"), Some("optional")));
        assert_eq!((b["isOnlineMeeting"].as_bool(), b["onlineMeetingProvider"].as_str()), (Some(true), Some("teamsForBusiness")));
        assert_eq!((b["showAs"].as_str(), b["sensitivity"].as_str(), b["reminderMinutesBeforeStart"].as_i64()), (Some("oof"), Some("private"), Some(5)));
        assert!(b["body"]["content"].as_str().unwrap().contains("<strong>pauta</strong>") || b["body"]["content"].as_str().unwrap().contains("<b>pauta</b>"), "{b}");
        // a plain one asks for no Teams link, and leaves the reminder to Outlook
        let b = new_event(json!({ "subject": "x", "start": "2026-12-15 13:00", "end": "2026-12-15T14:00" })).unwrap();
        assert!(b.get("isOnlineMeeting").is_none() && b.get("isReminderOn").is_none() && b.get("recurrence").is_none());
        assert_eq!(new_event(json!({ "subject": "x", "start": "2026-12-15T13:00", "reminder": -1 })).unwrap()["isReminderOn"], false);
    }

    #[test]
    fn whole_days_end_at_the_midnight_after() {
        let b = new_event(json!({ "subject": "Férias", "start": "2026-12-30", "end": "2027-01-02", "all_day": true })).unwrap();
        assert_eq!((b["start"]["dateTime"].as_str(), b["end"]["dateTime"].as_str(), b["showAs"].as_str()), (Some("2026-12-30T00:00:00"), Some("2027-01-03T00:00:00"), Some("free")));
        let b = new_event(json!({ "subject": "Folga", "start": "2026-12-30", "all_day": true })).unwrap();
        assert_eq!(b["end"]["dateTime"], "2026-12-31T00:00:00");
    }

    #[test]
    fn series_repeat_on_the_days_of_here() {
        let r = |rep: Value| new_event(json!({ "subject": "x", "start": "2026-12-29T22:30", "repeat": rep })).map(|b| b["recurrence"].clone());
        let w = r(json!({ "every": "week", "interval": 2, "until": "2027-03-31" })).unwrap();
        // a Tuesday here, Wednesday already in UTC
        assert_eq!(w["pattern"], json!({ "type": "weekly", "interval": 2, "daysOfWeek": ["tuesday"] }));
        assert_eq!(w["range"], json!({ "type": "endDate", "startDate": "2026-12-29", "endDate": "2027-03-31", "recurrenceTimeZone": ZONE }));
        assert_eq!(r(json!({ "every": "weekday" })).unwrap()["pattern"]["daysOfWeek"].as_array().unwrap().len(), 5);
        assert_eq!(r(json!({ "every": "month" })).unwrap()["pattern"], json!({ "type": "absoluteMonthly", "interval": 1, "dayOfMonth": 29 }));
        assert_eq!(r(json!({ "every": "year" })).unwrap()["pattern"]["month"], 12);
        assert_eq!(r(json!({ "every": "day" })).unwrap()["range"]["type"], "noEnd");
        assert!(r(json!({ "every": "fortnight" })).is_err() && r(json!({ "every": "day", "until": "2026-12-01" })).is_err() && r(json!({ "every": "week", "days": ["terça"] })).is_err());
    }

    #[test]
    fn a_new_events_id_is_the_one_outlook_web_knows() {
        assert_eq!(crate::mail::owa_id(&our_id("AALLKN-A_A=")), "AALLKN/A+A=");
    }

    #[test]
    fn a_new_event_comes_back_in_utc() {
        let here = Local::now().naive_local().date().and_hms_opt(12, 0, 0).unwrap();
        let mut v = json!({ "start": { "dateTime": format!("{}.0000000", here.format("%Y-%m-%dT%H:%M:%S")), "timeZone": ZONE }, "end": { "dateTime": "2026-12-15T13:00:00.0000000", "timeZone": "UTC" } });
        in_utc(&mut v);
        let utc = here.and_local_timezone(Local).unwrap().with_timezone(&Utc);
        assert_eq!(v["start"], json!({ "dateTime": utc.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC" }));
        assert_eq!(v["end"]["dateTime"], "2026-12-15T13:00:00.0000000");
        let day = json!({ "isAllDay": true, "start": { "dateTime": "2026-12-30T00:00:00.0000000", "timeZone": ZONE } });
        let mut same = day.clone();
        in_utc(&mut same);
        assert_eq!(same, day);
    }

    #[test]
    fn a_bad_new_event_is_said() {
        for v in [
            json!({ "subject": "", "start": "2026-12-15T13:00" }),
            json!({ "subject": "x", "start": "amanhã" }),
            json!({ "subject": "x", "start": "2026-12-15T13:00", "end": "2026-12-15T12:00" }),
            json!({ "subject": "x", "start": "2026-12-15T13:00", "attendees": ["Bia"] }),
            json!({ "subject": "x", "start": "2026-12-15T13:00", "show_as": "away" }),
            json!({ "subject": "x", "start": "2026-12-15T13:00", "color": "red" }),
        ] {
            assert!(new_event(v.clone()).is_err(), "{v}");
        }
    }

    #[test]
    fn an_outlook_web_event_in_graphs_shape() {
        let item = json!({
            "ItemId": { "Id": "AA+b/=" }, "Subject": "Daily", "Start": "2026-12-15T10:00:00-03:00", "End": "2026-12-15T10:15:00-03:00",
            "IsAllDayEvent": false, "ResponseType": "Tentative", "FreeBusyType": "Busy", "CalendarItemType": "Occurrence",
            "Organizer": { "Mailbox": { "Name": "Ana", "EmailAddress": "ana@example.com" } }, "ReminderIsSet": true, "ReminderMinutesBeforeStart": 5,
        });
        let more = json!({
            "RequiredAttendees": [{ "Mailbox": { "Name": "Bia", "EmailAddress": "bia@example.com" }, "ResponseType": "Accept" }],
            "Body": { "Value": "<a href=\"https://teams.microsoft.com/meet/123?p=x\">x</a> <a href=\"https://teams.microsoft.com/l/meetup-join/19%3ameeting_abc%40thread.v2/0?context=%7b%7d&amp;x=1\">Ingressar</a>" },
        });
        let e = Event::from_graph(&graph_shape(&item, &more)).unwrap();
        assert_eq!(e.start.to_rfc3339(), "2026-12-15T13:00:00+00:00");
        assert_eq!((e.id.as_str(), e.response, e.reminder, e.recurring), ("AA-b_=", Response::Tentative, Some(5), true));
        assert_eq!(e.chat.as_deref(), Some("19:meeting_abc@thread.v2"));
        assert!(e.join_url.as_deref().unwrap().ends_with("%7d&x=1"));
        assert_eq!((e.guests[0].email.as_str(), e.guests[0].response.as_str()), ("bia@example.com", "accepted"));
        let day = json!({ "ItemId": { "Id": "x" }, "Subject": "Férias", "Start": "2026-12-23T00:00:00-03:00", "End": "2026-12-24T00:00:00-03:00", "IsAllDayEvent": true });
        let e = Event::from_graph(&graph_shape(&day, &Value::Null)).unwrap();
        assert_eq!(e.day().to_string(), "2026-12-23");
    }

    #[test]
    fn finding_ignores_case_and_accents() {
        assert_eq!(super::fold("Reunião DAYOFF Ação"), "reuniao dayoff acao");
    }
}
