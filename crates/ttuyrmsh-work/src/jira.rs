//! Jira Cloud, with an API token (Basic, e-mail and token):
//! `GET {site}/rest/api/3/search/jql` for a list, `/issue/{key}` for one in
//! full, its transitions and comments.

use anyhow::{bail, Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde_json::Value;
use url::Url;

use crate::{Act, Comment, Detail, Event, Item, Link, Move, Query, Source};

/// The JQL and its site from what was pasted: `url`, the page's address, or
/// `text` as it is.
pub(crate) fn query(url: Option<Url>, text: &str) -> Result<Query> {
    let source = Source::Jira;
    let Some(u) = url else { return Ok(Query { source, site: None, filter: text.to_string(), sort: None }) };
    let param = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());
    let site = format!("{}://{}", u.scheme(), u.host_str().context("an address without its site")?);
    // a saved filter (`?filter=10042`) is one in JQL too
    let filter = param("jql").filter(|j| !j.trim().is_empty()).or_else(|| param("filter").filter(|f| f.chars().all(|c| c.is_ascii_digit())).map(|f| format!("filter = {f}")));
    let filter = filter.context("that page has no filter in its address (?jql= or ?filter=)")?;
    Ok(Query { source, site: Some(site), filter, sort: None })
}

/// Jira's account: the e-mail and an API token (id.atlassian.com).
pub struct Auth<'a> {
    pub site: &'a str,
    pub email: &'a str,
    pub token: &'a str,
}

/// At most `max` of the list, Jira's order.
pub async fn items(http: &Client, q: &Query, auth: Auth<'_>, max: usize) -> Result<Vec<Item>> {
    let site = q.site.as_deref().unwrap_or(auth.site).trim_end_matches('/');
    if site.is_empty() {
        bail!("which Jira? Paste the page's address, or set the site with your account");
    }
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", auth.email, auth.token));
    let r = http
        .get(format!("{site}/rest/api/3/search/jql"))
        .query(&[("jql", q.filter.as_str()), ("maxResults", &max.to_string()), ("fields", "summary,status,assignee,reporter,creator,updated,issuetype")])
        .header("Authorization", format!("Basic {basic}"))
        .header("Accept", "application/json")
        .send()
        .await
        .context("asking Jira")?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!("Jira: HTTP {}: {}", status.as_u16(), error(&body));
    }
    Ok(body["issues"].as_array().into_iter().flatten().filter_map(|i| item(i, site)).collect())
}

fn error(body: &Value) -> String {
    let msgs: Vec<&str> = body["errorMessages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if msgs.is_empty() {
        body["message"].as_str().unwrap_or("").to_string()
    } else {
        msgs.join("; ")
    }
}

fn item(i: &Value, site: &str) -> Option<Item> {
    let f = &i["fields"];
    let key = i["key"].as_str()?.to_string();
    let author = if f["reporter"].is_object() { &f["reporter"] } else { &f["creator"] };
    // "2026-01-02T10:00:00.000-0300"
    let updated = f["updated"].as_str().and_then(|t| DateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.3f%z").ok()).map(|t| t.with_timezone(&Utc)).unwrap_or_default();
    Some(Item {
        url: format!("{site}/browse/{key}"),
        title: f["summary"].as_str().unwrap_or("").to_string(),
        status: f["status"]["name"].as_str().unwrap_or("").to_string(),
        state: match f["status"]["statusCategory"]["key"].as_str() {
            Some("done") => "done",
            Some("indeterminate") => "doing",
            _ => "todo",
        }
        .into(),
        yours: false,
        who: f["assignee"]["displayName"].as_str().unwrap_or("").to_string(),
        author: author["displayName"].as_str().unwrap_or("").to_string(),
        face: f["assignee"]["avatarUrls"]["48x48"].as_str().filter(|u| u.starts_with("https://")).unwrap_or("").to_string(),
        updated,
        kind: f["issuetype"]["name"].as_str().unwrap_or("").to_string(),
        key,
    })
}

fn time(t: &Value) -> i64 {
    t.as_str().and_then(|t| DateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.3f%z").ok()).map_or(0, |t| t.timestamp_millis())
}

fn state(status: &Value) -> String {
    match status["statusCategory"]["key"].as_str() {
        Some("done") => "done",
        Some("indeterminate") => "doing",
        _ => "todo",
    }
    .into()
}

/// A Jira issue in full: `GET /rest/api/3/issue/{key}` with its fields
/// rendered as HTML.
pub async fn detail(http: &Client, auth: Auth<'_>, site: Option<&str>, key: &str) -> Result<Detail> {
    let site = site.unwrap_or(auth.site).trim_end_matches('/');
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", auth.email, auth.token));
    let r = http
        .get(format!("{site}/rest/api/3/issue/{key}"))
        .query(&[("expand", "renderedFields,changelog"), ("fields", "summary,status,issuetype,priority,assignee,reporter,creator,created,updated,duedate,labels,components,description,comment,subtasks,issuelinks,parent")])
        .header("Authorization", format!("Basic {basic}"))
        .header("Accept", "application/json")
        .send()
        .await
        .context("asking Jira")?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!("Jira: HTTP {}: {}", status.as_u16(), error(&body));
    }
    Ok(detail_of(&body, site))
}

fn detail_of(i: &Value, site: &str) -> Detail {
    let (f, rf) = (&i["fields"], &i["renderedFields"]);
    let key = i["key"].as_str().unwrap_or("").to_string();
    let name = |v: &Value| v["displayName"].as_str().or(v["name"].as_str()).unwrap_or("").to_string();
    let mut facts = vec![
        ("type".to_string(), name(&f["issuetype"])),
        ("priority".into(), name(&f["priority"])),
        ("assignee".into(), name(&f["assignee"])),
        ("reporter".into(), name(&f["reporter"])),
        ("created".into(), time(&f["created"]).to_string()),
        ("updated".into(), time(&f["updated"]).to_string()),
        ("due".into(), f["duedate"].as_str().unwrap_or("").to_string()),
        ("labels".into(), f["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
        ("components".into(), f["components"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str()).collect::<Vec<_>>().join(", ")),
    ];
    facts.retain(|(_, v)| !v.is_empty() && v != "0");
    // pictures of everyone on it
    let mut avatars: Vec<(String, String)> = Vec::new();
    let mut face = |v: &Value| {
        let (n, url) = (name(v), v["avatarUrls"]["48x48"].as_str().unwrap_or(""));
        if !n.is_empty() && url.starts_with("https://") && !avatars.iter().any(|(x, _)| *x == n) {
            avatars.push((n, url.to_string()));
        }
    };
    for who in [&f["assignee"], &f["reporter"], &f["creator"]] {
        face(who);
    }
    for c in f["comment"]["comments"].as_array().into_iter().flatten() {
        face(&c["author"]);
    }
    // its history, oldest first, as Jira's History tab: one line a change
    let mut events = Vec::new();
    if f["creator"].is_object() || f["reporter"].is_object() {
        let who = if f["creator"].is_object() { &f["creator"] } else { &f["reporter"] };
        events.push(Event { kind: "created".into(), who: name(who), ms: time(&f["created"]), ..Event::default() });
    }
    let mut histories: Vec<&Value> = i["changelog"]["histories"].as_array().into_iter().flatten().collect();
    histories.sort_by_key(|h| time(&h["created"]));
    for h in histories {
        face(&h["author"]);
        let who = if h["author"].is_object() { name(&h["author"]) } else { "Jira".into() };
        for it in h["items"].as_array().into_iter().flatten() {
            let text = |k: &str| it[k].as_str().unwrap_or("").to_string();
            events.push(Event { kind: "changed".into(), who: who.clone(), ms: time(&h["created"]), extra: vec![text("field"), text("fromString"), text("toString")], ..Event::default() });
        }
    }
    let labels = f["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|l| (l.to_string(), String::new())).collect();
    let link = |how: &str, x: &Value| Link {
        how: how.to_string(),
        key: x["key"].as_str().unwrap_or("").to_string(),
        title: x["fields"]["summary"].as_str().unwrap_or("").to_string(),
        state: state(&x["fields"]["status"]),
        url: format!("{site}/browse/{}", x["key"].as_str().unwrap_or("")),
    };
    let mut links = Vec::new();
    if f["parent"].is_object() {
        links.push(link("parent", &f["parent"]));
    }
    links.extend(f["subtasks"].as_array().into_iter().flatten().map(|x| link("subtask", x)));
    for l in f["issuelinks"].as_array().into_iter().flatten() {
        if l["outwardIssue"].is_object() {
            links.push(link(l["type"]["outward"].as_str().unwrap_or("relates to"), &l["outwardIssue"]));
        } else if l["inwardIssue"].is_object() {
            links.push(link(l["type"]["inward"].as_str().unwrap_or("relates to"), &l["inwardIssue"]));
        }
    }
    let raw = f["comment"]["comments"].as_array().cloned().unwrap_or_default();
    let rendered = rf["comment"]["comments"].as_array().cloned().unwrap_or_default();
    let comments = raw
        .iter()
        .enumerate()
        .map(|(n, c)| Comment { who: name(&c["author"]), ms: time(&c["created"]), html: rendered.get(n).and_then(|r| r["body"].as_str()).unwrap_or("").to_string() })
        .collect();
    Detail {
        url: format!("{site}/browse/{key}"),
        title: f["summary"].as_str().unwrap_or("").to_string(),
        status: f["status"]["name"].as_str().unwrap_or("").to_string(),
        state: state(&f["status"]),
        kind: name(&f["issuetype"]),
        facts,
        body_html: rf["description"].as_str().unwrap_or("").to_string(),
        comments,
        links,
        key,
        avatars,
        labels,
        events,
        ..Detail::default()
    }
}

fn basic(auth: &Auth<'_>) -> String {
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", auth.email, auth.token)))
}

async fn send(http: &Client, auth: &Auth<'_>, site: Option<&str>, path: &str, body: Option<Value>) -> Result<Value> {
    let site = site.unwrap_or(auth.site).trim_end_matches('/');
    let url = format!("{site}{path}");
    let req = match &body {
        Some(b) => http.post(url).json(b),
        None => http.get(url),
    };
    // Jira turns down a write from a browser's User-Agent (its XSRF check)
    let r = req
        .header("Authorization", basic(auth))
        .header("Accept", "application/json")
        .header("User-Agent", "ttuyrmsh")
        .header("X-Atlassian-Token", "no-check")
        .send()
        .await
        .context("asking Jira")?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!("Jira: HTTP {}: {}", status.as_u16(), error(&body));
    }
    Ok(body)
}

/// A Jira issue's transitions now.
pub async fn moves(http: &Client, auth: Auth<'_>, site: Option<&str>, key: &str) -> Result<Vec<Move>> {
    let body = send(http, &auth, site, &format!("/rest/api/3/issue/{key}/transitions"), None).await?;
    Ok(moves_of(&body))
}

fn moves_of(body: &Value) -> Vec<Move> {
    body["transitions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Some(Move { id: t["id"].as_str()?.to_string(), name: t["name"].as_str().unwrap_or("").to_string(), to: t["to"]["name"].as_str().unwrap_or("").to_string() }))
        .collect()
}

/// Does `act` to Jira issue `key`.
pub async fn act(http: &Client, auth: Auth<'_>, site: Option<&str>, key: &str, act: &Act) -> Result<()> {
    let (path, body) = request(key, act)?;
    send(http, &auth, site, &path, Some(body)).await.map(|_| ())
}

fn request(key: &str, act: &Act) -> Result<(String, Value)> {
    match act {
        // v2 takes the text as it is (wiki markup), v3 only its document format
        Act::Comment(text) if !text.trim().is_empty() => Ok((format!("/rest/api/2/issue/{key}/comment"), serde_json::json!({ "body": text }))),
        Act::Comment(_) => bail!("an empty comment"),
        Act::Move(id) => Ok((format!("/rest/api/3/issue/{key}/transitions"), serde_json::json!({ "transition": { "id": id } }))),
        Act::Review(..) => bail!("a Jira issue has no review: comment or move it"),
    }
}

/// Whether Jira takes the account.
pub async fn check(http: &Client, auth: &Auth<'_>) -> Result<()> {
    let r = http
        .get(format!("{}/rest/api/3/myself", auth.site))
        .header("Authorization", basic(auth))
        .header("Accept", "application/json")
        .send()
        .await
        .context("asking Jira")?;
    if !r.status().is_success() {
        bail!("Jira didn't take it (HTTP {}): check the site, the e-mail and the token", r.status().as_u16());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_jira_page_gives_its_site_and_filter() {
        let q = crate::query(Source::Jira, "https://acme.atlassian.net/issues/?jql=assignee%20%3D%20currentUser()%20ORDER%20BY%20updated").unwrap();
        assert_eq!((q.site.as_deref(), q.filter.as_str()), (Some("https://acme.atlassian.net"), "assignee = currentUser() ORDER BY updated"));
        let q = crate::query(Source::Jira, "https://acme.atlassian.net/issues/?filter=10042").unwrap();
        assert_eq!(q.filter, "filter = 10042");
        let q = crate::query(Source::Jira, "project = ABC AND status != Done").unwrap();
        assert_eq!((q.site, q.filter.as_str()), (None, "project = ABC AND status != Done"));
        assert!(crate::query(Source::Jira, "https://acme.atlassian.net/browse/ABC-1").is_err());
    }

    #[test]
    fn an_item_as_jira_has_it() {
        let j = json!({ "key": "ABC-7", "fields": { "summary": "Corrigir login", "status": { "name": "Em andamento", "statusCategory": { "key": "indeterminate" } }, "assignee": { "displayName": "Ana Souza", "avatarUrls": { "48x48": "https://example.com/ana.png" } }, "reporter": { "displayName": "Bia Rocha", "avatarUrls": { "48x48": "https://example.com/bia.png" } }, "updated": "2026-01-02T10:00:00.000-0300", "issuetype": { "name": "Bug" } } });
        let i = item(&j, "https://acme.atlassian.net").unwrap();
        assert_eq!((i.who.as_str(), i.author.as_str(), i.face.as_str()), ("Ana Souza", "Bia Rocha", "https://example.com/ana.png"));
        assert_eq!((i.url.as_str(), i.state.as_str(), i.updated.to_rfc3339().as_str()), ("https://acme.atlassian.net/browse/ABC-7", "doing", "2026-01-02T13:00:00+00:00"));
        let nobody = json!({ "key": "ABC-8", "fields": { "assignee": null, "reporter": { "displayName": "Bia Rocha", "avatarUrls": { "48x48": "https://example.com/bia.png" } } } });
        let i = item(&nobody, "https://acme.atlassian.net").unwrap();
        assert_eq!((i.who.as_str(), i.face.as_str()), ("", ""));
    }

    #[test]
    fn a_jira_issue_in_full() {
        let j = json!({ "key": "ABC-7", "fields": {
            "summary": "Corrigir login", "status": { "name": "Em andamento", "statusCategory": { "key": "indeterminate" } },
            "issuetype": { "name": "Bug" }, "priority": { "name": "Alta" }, "assignee": { "displayName": "Ana Souza" }, "reporter": { "displayName": "Bia Rocha" },
            "created": "2026-01-02T10:00:00.000-0300", "labels": ["login"],
            "parent": { "key": "ABC-1", "fields": { "summary": "Épico", "status": { "statusCategory": { "key": "new" } } } },
            "subtasks": [{ "key": "ABC-8", "fields": { "summary": "Teste", "status": { "statusCategory": { "key": "done" } } } }],
            "issuelinks": [{ "type": { "outward": "blocks", "inward": "is blocked by" }, "inwardIssue": { "key": "ABC-9", "fields": { "summary": "API", "status": { "statusCategory": { "key": "new" } } } } }],
            "comment": { "comments": [{ "author": { "displayName": "Caio Lima" }, "created": "2026-01-03T10:00:00.000-0300" }] } },
            "renderedFields": { "description": "<p>Some quando…</p>", "comment": { "comments": [{ "body": "<p>Vejo hoje.</p>" }] } } });
        let d = detail_of(&j, "https://acme.atlassian.net");
        assert_eq!((d.state.as_str(), d.kind.as_str(), d.body_html.as_str()), ("doing", "Bug", "<p>Some quando…</p>"));
        assert!(d.facts.contains(&("priority".into(), "Alta".into())) && d.facts.contains(&("reporter".into(), "Bia Rocha".into())));
        assert_eq!(d.links.iter().map(|l| (l.how.as_str(), l.key.as_str(), l.state.as_str())).collect::<Vec<_>>(), [("parent", "ABC-1", "todo"), ("subtask", "ABC-8", "done"), ("is blocked by", "ABC-9", "todo")]);
        assert_eq!((d.comments[0].who.as_str(), d.comments[0].html.as_str()), ("Caio Lima", "<p>Vejo hoje.</p>"));
    }

    #[test]
    fn what_each_act_asks() {
        let (path, body) = request("ABC-1", &Act::Comment("done *here*".into())).unwrap();
        assert_eq!(path, "/rest/api/2/issue/ABC-1/comment");
        assert_eq!(body["body"], "done *here*");
        let (path, body) = request("ABC-1", &Act::Move("31".into())).unwrap();
        assert_eq!(path, "/rest/api/3/issue/ABC-1/transitions");
        assert_eq!(body["transition"]["id"], "31");
        assert!(request("ABC-1", &Act::Comment("  ".into())).is_err());
        assert!(request("ABC-1", &Act::Review("APPROVE".into(), String::new())).is_err());
    }

    #[test]
    fn transitions_read() {
        let body = serde_json::json!({ "transitions": [{ "id": "21", "name": "Start", "to": { "name": "In progress" } }] });
        assert_eq!(moves_of(&body), vec![Move { id: "21".into(), name: "Start".into(), to: "In progress".into() }]);
    }
}
