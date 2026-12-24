//! Lists of Jira issues and GitHub issues and pull requests, each from a
//! filter the user pastes: Jira's JQL or GitHub's issues filter, or the
//! address of the page that shows them (it carries the site or the repo).
//!
//! Jira Cloud: `GET {site}/rest/api/3/search/jql` with an API token
//! (Basic, e-mail and token). GitHub: `GET /search/issues` with a token.

use anyhow::{bail, Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Jira,
    Github,
}

impl Source {
    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "jira" => Some(Source::Jira),
            "github" => Some(Source::Github),
            _ => None,
        }
    }
}

/// A list's filter, read: Jira's site (from its address, else the one set)
/// and its JQL; GitHub's search.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub source: Source,
    /// Jira's address ("https://acme.atlassian.net"); none for GitHub
    pub site: Option<String>,
    /// the JQL, or GitHub's search (with the repo of the page it came from)
    pub filter: String,
    /// GitHub's order ("updated", "created", "comments"), and descending
    pub sort: Option<(String, bool)>,
}

/// `text` as pasted: a filter, or the address of the page with it.
pub fn query(source: Source, text: &str) -> Result<Query> {
    let text = text.trim();
    if text.is_empty() {
        bail!("paste a filter or the address of the page");
    }
    let url = url::Url::parse(text).ok().filter(|u| u.scheme().starts_with("http"));
    match source {
        Source::Jira => {
            let Some(u) = url else { return Ok(Query { source, site: None, filter: text.to_string(), sort: None }) };
            let param = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());
            let site = format!("{}://{}", u.scheme(), u.host_str().context("an address without its site")?);
            // a saved filter (`?filter=10042`) is one in JQL too
            let filter = param("jql").filter(|j| !j.trim().is_empty()).or_else(|| param("filter").filter(|f| f.chars().all(|c| c.is_ascii_digit())).map(|f| format!("filter = {f}")));
            let filter = filter.context("that page has no filter in its address (?jql= or ?filter=)")?;
            Ok(Query { source, site: Some(site), filter, sort: None })
        }
        Source::Github => {
            let (q, repo, kind) = match &url {
                Some(u) => {
                    let q = u.query_pairs().find(|(n, _)| n == "q").map(|(_, v)| v.to_string());
                    let parts: Vec<&str> = u.path_segments().map(|s| s.filter(|p| !p.is_empty()).collect()).unwrap_or_default();
                    match parts.as_slice() {
                        // github.com/issues, github.com/pulls: yours, anywhere
                        [kind] if *kind == "issues" || *kind == "pulls" => (q, None, Some(*kind)),
                        [owner, repo, kind, ..] if *kind == "issues" || *kind == "pulls" => (q, Some(format!("{owner}/{repo}")), Some(*kind)),
                        [owner, repo] => (q, Some(format!("{owner}/{repo}")), None),
                        _ => bail!("that isn't a GitHub page of issues or pull requests"),
                    }
                }
                None => (Some(text.to_string()), None, None),
            };
            // a page without a filter shows the open ones
            let mut q = q.filter(|q| !q.trim().is_empty()).unwrap_or_else(|| if kind == Some("pulls") { "is:pr is:open".into() } else { "is:issue is:open".into() });
            if let Some(repo) = repo {
                q = with_repo(&q, &repo);
            }
            // the page's order is a parameter of the search, not a word in it
            let mut sort = None;
            let words: Vec<&str> = q
                .split_whitespace()
                .filter(|w| match w.strip_prefix("sort:") {
                    Some(s) => {
                        let (by, desc) = s.rsplit_once('-').map_or((s, true), |(by, o)| (by, o != "asc"));
                        sort = Some((by.to_string(), desc));
                        false
                    }
                    None => true,
                })
                .collect();
            Ok(Query { source, site: None, filter: words.join(" "), sort })
        }
    }
}

/// GitHub's search `q` in `repo`, unless it names one: an OR wrapped
/// first, or the repo would bind to its last side only.
pub fn with_repo(q: &str, repo: &str) -> String {
    let q = q.trim();
    if repo.is_empty() || q.split_whitespace().any(|w| w.starts_with("repo:")) {
        return q.to_string();
    }
    // its order stays a word of its own, after
    let (sorts, rest): (Vec<&str>, Vec<&str>) = q.split_whitespace().partition(|w| w.starts_with("sort:"));
    let rest = rest.join(" ");
    let q = if rest.split_whitespace().any(|w| w == "OR") { format!("({rest}) repo:{repo}") } else { format!("{rest} repo:{repo}") };
    sorts.iter().fold(q, |q, s| format!("{q} {s}"))
}

/// Where the user sees the same list: Jira's or GitHub's page.
pub fn web_page(q: &Query, site: Option<&str>) -> Option<String> {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    match q.source {
        Source::Jira => Some(format!("{}/issues/?jql={}", q.site.as_deref().or(site)?.trim_end_matches('/'), enc(&q.filter))),
        Source::Github => Some(format!("https://github.com/issues?q={}", enc(&q.filter))),
    }
}

/// One issue or pull request, as a list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// "ABC-12", "owner/repo#34"
    pub key: String,
    pub title: String,
    pub url: String,
    /// its status's name ("Em andamento"), "open", "merged"…
    pub status: String,
    /// what kind of status: "todo", "doing", "done", "open", "draft", "merged", "closed"
    pub state: String,
    /// who has it (Jira's assignee) or opened it (GitHub)
    pub who: String,
    pub updated: DateTime<Utc>,
    /// Jira's issue type ("Bug") or "pr", "issue"
    pub kind: String,
}

/// Jira's account: the e-mail and an API token (id.atlassian.com).
pub struct JiraAuth<'a> {
    pub site: &'a str,
    pub email: &'a str,
    pub token: &'a str,
}

/// At most `max` of the list, the service's order.
pub async fn items(http: &Client, q: &Query, jira: Option<JiraAuth<'_>>, github: Option<&str>, max: usize) -> Result<Vec<Item>> {
    match q.source {
        Source::Jira => {
            let auth = jira.context("set your Jira account first")?;
            let site = q.site.as_deref().unwrap_or(auth.site).trim_end_matches('/');
            if site.is_empty() {
                bail!("which Jira? Paste the page's address, or set the site with your account");
            }
            let basic = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", auth.email, auth.token));
            let r = http
                .get(format!("{site}/rest/api/3/search/jql"))
                .query(&[("jql", q.filter.as_str()), ("maxResults", &max.to_string()), ("fields", "summary,status,assignee,updated,issuetype")])
                .header("Authorization", format!("Basic {basic}"))
                .header("Accept", "application/json")
                .send()
                .await
                .context("asking Jira")?;
            let status = r.status();
            let body: Value = r.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                bail!("Jira: HTTP {}: {}", status.as_u16(), jira_error(&body));
            }
            Ok(body["issues"].as_array().into_iter().flatten().filter_map(|i| jira_item(i, site)).collect())
        }
        Source::Github => {
            let token = github.context("set your GitHub token first")?;
            // the advanced search, as GitHub's own page: AND, OR and parentheses
            let mut query = vec![("q", q.filter.clone()), ("per_page", max.min(100).to_string()), ("advanced_search", "true".into())];
            if let Some((by, desc)) = &q.sort {
                query.push(("sort", by.clone()));
                query.push(("order", if *desc { "desc" } else { "asc" }.into()));
            }
            let r = http
                .get("https://api.github.com/search/issues")
                .query(&query)
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "ttuyrmsh")
                .send()
                .await
                .context("asking GitHub")?;
            let status = r.status();
            let body: Value = r.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                // what it didn't take, in its words ("The listed users cannot be searched…")
                let why = body["errors"].as_array().into_iter().flatten().filter_map(|e| e["message"].as_str()).collect::<Vec<_>>().join("; ");
                bail!("GitHub: HTTP {}: {}{}", status.as_u16(), body["message"].as_str().unwrap_or(""), if why.is_empty() { String::new() } else { format!(": {why}") });
            }
            Ok(body["items"].as_array().into_iter().flatten().filter_map(github_item).collect())
        }
    }
}

fn jira_error(body: &Value) -> String {
    let msgs: Vec<&str> = body["errorMessages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if msgs.is_empty() {
        body["message"].as_str().unwrap_or("").to_string()
    } else {
        msgs.join("; ")
    }
}

fn jira_item(i: &Value, site: &str) -> Option<Item> {
    let f = &i["fields"];
    let key = i["key"].as_str()?.to_string();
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
        who: f["assignee"]["displayName"].as_str().unwrap_or("").to_string(),
        updated,
        kind: f["issuetype"]["name"].as_str().unwrap_or("").to_string(),
        key,
    })
}

fn github_item(i: &Value) -> Option<Item> {
    let repo = i["repository_url"].as_str()?.rsplitn(3, '/').take(2).collect::<Vec<_>>();
    let repo = format!("{}/{}", repo.get(1)?, repo.first()?);
    let pr = i["pull_request"].is_object();
    let state = match (i["state"].as_str(), pr) {
        (Some("open"), true) if i["draft"].as_bool() == Some(true) => "draft",
        (Some("open"), _) => "open",
        (_, true) if i["pull_request"]["merged_at"].is_string() => "merged",
        _ => "closed",
    };
    Some(Item {
        key: format!("{repo}#{}", i["number"].as_u64()?),
        title: i["title"].as_str().unwrap_or("").to_string(),
        url: i["html_url"].as_str()?.to_string(),
        status: state.to_string(),
        state: state.to_string(),
        who: i["user"]["login"].as_str().unwrap_or("").to_string(),
        updated: i["updated_at"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc)).unwrap_or_default(),
        kind: if pr { "pr" } else { "issue" }.into(),
    })
}

/// One issue or pull request in full, as its page shows it: the facts
/// (who, when, priority…), the description and comments as the service's
/// own HTML (to be cleaned before showing), its children and, for a pull
/// request, its checks, reviews and files.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Detail {
    pub key: String,
    pub title: String,
    pub url: String,
    pub status: String,
    pub state: String,
    pub kind: String,
    /// (what, value): what is a word the app translates ("assignee",
    /// "reporter", "priority", "created", "updated", "labels", "branch"…)
    pub facts: Vec<(String, String)>,
    pub body_html: String,
    pub comments: Vec<Comment>,
    /// subtasks, linked issues, the parent: (how, key, title, state, url)
    pub links: Vec<Link>,
    pub checks: Vec<Check>,
    pub reviews: Vec<Review>,
    pub files: Vec<File>,
    /// people's pictures: (name as shown, the picture's address)
    pub avatars: Vec<(String, String)>,
    /// labels with their colour: (name, "rrggbb"; empty for Jira's)
    pub labels: Vec<(String, String)>,
    /// what happened, oldest first: GitHub's timeline (comments, reviews,
    /// commits, labels, reviewers asked…), Jira's history (field changes)
    pub events: Vec<Event>,
    /// a pull request's commits
    pub commits: Vec<Commit>,
}

/// One thing in an item's timeline or history.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Event {
    /// GitHub's event ("commented", "reviewed", "committed", "labeled",
    /// "assigned", "review_requested", "closed", "merged", "renamed",
    /// "cross-referenced"…); Jira's "changed" or "created"
    pub kind: String,
    pub who: String,
    pub ms: i64,
    /// a comment's or review's HTML
    pub html: String,
    /// a review's state
    pub state: String,
    /// what it is about, by kind: a label (name, colour); a person; a
    /// commit (sha, message); a rename (from, to); Jira's (field, from, to);
    /// a reference (title, key, state, "pr"|"issue")
    pub extra: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Commit {
    pub sha: String,
    pub message: String,
    pub who: String,
    pub ms: i64,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Comment {
    pub who: String,
    pub ms: i64,
    pub html: String,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Link {
    /// "parent", "subtask", or Jira's link phrase ("blocks", "is blocked by")
    pub how: String,
    pub key: String,
    pub title: String,
    pub state: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Check {
    pub name: String,
    /// "success", "failure", "pending", "skipped", "neutral", "cancelled"
    pub state: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Review {
    pub who: String,
    /// "approved", "changes_requested", "commented", "pending" (asked, not yet)
    pub state: String,
    pub ms: i64,
    pub html: String,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct File {
    pub name: String,
    /// "added", "modified", "removed", "renamed"
    pub status: String,
    pub added: u64,
    pub removed: u64,
    /// its diff (unified, without the file headers), when GitHub gives it
    pub patch: String,
}

fn jira_time(t: &Value) -> i64 {
    t.as_str().and_then(|t| DateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.3f%z").ok()).map_or(0, |t| t.timestamp_millis())
}

fn gh_time(t: &Value) -> i64 {
    t.as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map_or(0, |t| t.timestamp_millis())
}

fn jira_state(status: &Value) -> String {
    match status["statusCategory"]["key"].as_str() {
        Some("done") => "done",
        Some("indeterminate") => "doing",
        _ => "todo",
    }
    .into()
}

/// A Jira issue in full: `GET /rest/api/3/issue/{key}` with its fields
/// rendered as HTML.
pub async fn jira_detail(http: &Client, auth: JiraAuth<'_>, site: Option<&str>, key: &str) -> Result<Detail> {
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
        bail!("Jira: HTTP {}: {}", status.as_u16(), jira_error(&body));
    }
    Ok(jira_detail_of(&body, site))
}

fn jira_detail_of(i: &Value, site: &str) -> Detail {
    let (f, rf) = (&i["fields"], &i["renderedFields"]);
    let key = i["key"].as_str().unwrap_or("").to_string();
    let name = |v: &Value| v["displayName"].as_str().or(v["name"].as_str()).unwrap_or("").to_string();
    let mut facts = vec![
        ("type".to_string(), name(&f["issuetype"])),
        ("priority".into(), name(&f["priority"])),
        ("assignee".into(), name(&f["assignee"])),
        ("reporter".into(), name(&f["reporter"])),
        ("created".into(), jira_time(&f["created"]).to_string()),
        ("updated".into(), jira_time(&f["updated"]).to_string()),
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
        events.push(Event { kind: "created".into(), who: name(who), ms: jira_time(&f["created"]), ..Event::default() });
    }
    let mut histories: Vec<&Value> = i["changelog"]["histories"].as_array().into_iter().flatten().collect();
    histories.sort_by_key(|h| jira_time(&h["created"]));
    for h in histories {
        face(&h["author"]);
        let who = if h["author"].is_object() { name(&h["author"]) } else { "Jira".into() };
        for it in h["items"].as_array().into_iter().flatten() {
            let text = |k: &str| it[k].as_str().unwrap_or("").to_string();
            events.push(Event { kind: "changed".into(), who: who.clone(), ms: jira_time(&h["created"]), extra: vec![text("field"), text("fromString"), text("toString")], ..Event::default() });
        }
    }
    let labels = f["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|l| (l.to_string(), String::new())).collect();
    let link = |how: &str, x: &Value| Link {
        how: how.to_string(),
        key: x["key"].as_str().unwrap_or("").to_string(),
        title: x["fields"]["summary"].as_str().unwrap_or("").to_string(),
        state: jira_state(&x["fields"]["status"]),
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
        .map(|(n, c)| Comment { who: name(&c["author"]), ms: jira_time(&c["created"]), html: rendered.get(n).and_then(|r| r["body"].as_str()).unwrap_or("").to_string() })
        .collect();
    Detail {
        url: format!("{site}/browse/{key}"),
        title: f["summary"].as_str().unwrap_or("").to_string(),
        status: f["status"]["name"].as_str().unwrap_or("").to_string(),
        state: jira_state(&f["status"]),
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

async fn gh_get(http: &Client, token: &str, path: String) -> Result<Value> {
    let r = http
        .get(format!("https://api.github.com{path}"))
        .bearer_auth(token)
        // the bodies rendered too (body_html), as GitHub shows them
        .header("Accept", "application/vnd.github.full+json")
        .header("User-Agent", "ttuyrmsh")
        .send()
        .await
        .context("asking GitHub")?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!("GitHub: HTTP {}: {}", status.as_u16(), body["message"].as_str().unwrap_or(""));
    }
    Ok(body)
}

/// A GitHub issue or pull request in full ("owner/repo#12"): its page's
/// parts, read together.
pub async fn github_detail(http: &Client, token: &str, key: &str) -> Result<Detail> {
    let (repo, n) = key.rsplit_once('#').context("not owner/repo#number")?;
    let issue = gh_get(http, token, format!("/repos/{repo}/issues/{n}")).await?;
    let pr = issue["pull_request"].is_object();
    let comments = gh_get(http, token, format!("/repos/{repo}/issues/{n}/comments?per_page=100"));
    let timeline = gh_get(http, token, format!("/repos/{repo}/issues/{n}/timeline?per_page=100"));
    if !pr {
        let (comments, timeline) = tokio::join!(comments, timeline);
        let mut d = github_detail_of(key, &issue, None, &comments?, &Value::Null, &Value::Null, &Value::Null);
        github_timeline(&mut d, &timeline.unwrap_or(Value::Null), &Value::Null);
        return Ok(d);
    }
    let pull = gh_get(http, token, format!("/repos/{repo}/pulls/{n}")).await?;
    let sha = pull["head"]["sha"].as_str().unwrap_or("").to_string();
    let (comments, reviews, files, checks, timeline, commits) = tokio::join!(
        comments,
        gh_get(http, token, format!("/repos/{repo}/pulls/{n}/reviews?per_page=100")),
        gh_get(http, token, format!("/repos/{repo}/pulls/{n}/files?per_page=100")),
        gh_get(http, token, format!("/repos/{repo}/commits/{sha}/check-runs?per_page=100")),
        timeline,
        gh_get(http, token, format!("/repos/{repo}/pulls/{n}/commits?per_page=100")),
    );
    // checks and files may be out of a token's reach: the rest still shows
    let mut d = github_detail_of(key, &issue, Some(&pull), &comments?, &reviews.unwrap_or(Value::Null), &files.unwrap_or(Value::Null), &checks.unwrap_or(Value::Null));
    github_timeline(&mut d, &timeline.unwrap_or(Value::Null), &commits.unwrap_or(Value::Null));
    Ok(d)
}

/// GitHub's timeline as the page's: comments, reviews, commits, labels,
/// people and reviewers asked, closing and merging…; and a pull request's
/// commits. The pictures of everyone in it.
fn github_timeline(d: &mut Detail, timeline: &Value, commits: &Value) {
    let login = |v: &Value| v["login"].as_str().unwrap_or("").to_string();
    let face = |v: &Value, avatars: &mut Vec<(String, String)>| {
        let (n, url) = (login(v), v["avatar_url"].as_str().unwrap_or(""));
        if !n.is_empty() && url.starts_with("https://") && !avatars.iter().any(|(x, _)| *x == n) {
            avatars.push((n, url.to_string()));
        }
    };
    let mut avatars = std::mem::take(&mut d.avatars);
    for e in timeline.as_array().into_iter().flatten() {
        let kind = e["event"].as_str().unwrap_or("").to_string();
        let actor = if e["actor"].is_object() { &e["actor"] } else { &e["user"] };
        face(actor, &mut avatars);
        let mut ev = Event { kind: kind.clone(), who: login(actor), ms: gh_time(&e["created_at"]), ..Event::default() };
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        match kind.as_str() {
            "commented" => ev.html = s(&e["body_html"]),
            "reviewed" => {
                ev.who = login(&e["user"]);
                ev.state = s(&e["state"]).to_ascii_lowercase();
                ev.html = s(&e["body_html"]);
                ev.ms = gh_time(&e["submitted_at"]);
            }
            "committed" => {
                ev.who = s(&e["author"]["name"]);
                ev.ms = gh_time(&e["author"]["date"]);
                let sha = s(&e["sha"]);
                ev.extra = vec![sha.chars().take(7).collect(), s(&e["message"]).lines().next().unwrap_or("").to_string()];
            }
            "labeled" | "unlabeled" => ev.extra = vec![s(&e["label"]["name"]), s(&e["label"]["color"])],
            "assigned" | "unassigned" => {
                face(&e["assignee"], &mut avatars);
                ev.extra = vec![login(&e["assignee"])]
            }
            "review_requested" | "review_request_removed" => {
                face(&e["requested_reviewer"], &mut avatars);
                ev.extra = vec![if e["requested_reviewer"].is_object() { login(&e["requested_reviewer"]) } else { s(&e["requested_team"]["name"]) }]
            }
            "renamed" => ev.extra = vec![s(&e["rename"]["from"]), s(&e["rename"]["to"])],
            "milestoned" | "demilestoned" => ev.extra = vec![s(&e["milestone"]["title"])],
            "cross-referenced" => {
                let src = &e["source"]["issue"];
                let repo = s(&src["repository"]["full_name"]);
                ev.extra = vec![s(&src["title"]), format!("{repo}#{}", src["number"]), s(&src["state"]), if src["pull_request"].is_object() { "pr".into() } else { "issue".into() }];
            }
            "closed" | "reopened" | "merged" | "ready_for_review" | "convert_to_draft" | "head_ref_force_pushed" | "head_ref_deleted" | "head_ref_restored" | "locked" | "unlocked" => {}
            _ => continue,
        }
        d.events.push(ev);
    }
    d.events.sort_by_key(|e| e.ms);
    d.commits = commits
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            face(&c["author"], &mut avatars);
            Commit {
                sha: c["sha"].as_str().unwrap_or("").chars().take(7).collect(),
                message: c["commit"]["message"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string(),
                who: c["author"]["login"].as_str().map(str::to_string).unwrap_or_else(|| c["commit"]["author"]["name"].as_str().unwrap_or("").to_string()),
                ms: gh_time(&c["commit"]["author"]["date"]),
            }
        })
        .collect();
    d.avatars = avatars;
}

fn github_detail_of(key: &str, issue: &Value, pull: Option<&Value>, comments: &Value, reviews: &Value, files: &Value, checks: &Value) -> Detail {
    let item = github_item(&{
        let mut i = issue.clone();
        if i["repository_url"].is_null() {
            i["repository_url"] = Value::String(format!("https://api.github.com/repos/{}", key.rsplit_once('#').map_or("", |(r, _)| r)));
        }
        if let Some(p) = pull {
            i["pull_request"]["merged_at"] = p["merged_at"].clone();
            i["draft"] = p["draft"].clone();
        }
        i
    })
    .unwrap_or(Item { key: key.into(), title: String::new(), url: String::new(), status: String::new(), state: String::new(), who: String::new(), updated: Utc::now(), kind: String::new() });
    let login = |v: &Value| v["login"].as_str().unwrap_or("").to_string();
    let mut facts = vec![
        ("author".to_string(), login(&issue["user"])),
        ("assignee".into(), issue["assignees"].as_array().into_iter().flatten().map(login).collect::<Vec<_>>().join(", ")),
        ("created".into(), gh_time(&issue["created_at"]).to_string()),
        ("updated".into(), gh_time(&issue["updated_at"]).to_string()),
        ("labels".into(), issue["labels"].as_array().into_iter().flatten().filter_map(|l| l["name"].as_str()).collect::<Vec<_>>().join(", ")),
        ("milestone".into(), issue["milestone"]["title"].as_str().unwrap_or("").to_string()),
    ];
    let labels = issue["labels"].as_array().into_iter().flatten().map(|l| (l["name"].as_str().unwrap_or("").to_string(), l["color"].as_str().unwrap_or("").to_string())).collect();
    let mut avatars: Vec<(String, String)> = Vec::new();
    for u in std::iter::once(&issue["user"]).chain(issue["assignees"].as_array().into_iter().flatten()).chain(pull.and_then(|p| p["requested_reviewers"].as_array()).into_iter().flatten()) {
        if let (Some(n), Some(url)) = (u["login"].as_str(), u["avatar_url"].as_str()) {
            if !avatars.iter().any(|(x, _)| x == n) {
                avatars.push((n.to_string(), url.to_string()));
            }
        }
    }
    let mut reviews_out: Vec<Review> = Vec::new();
    if let Some(p) = pull {
        facts.push(("branch".into(), format!("{} → {}", p["head"]["ref"].as_str().unwrap_or(""), p["base"]["ref"].as_str().unwrap_or(""))));
        facts.push(("changes".into(), format!("+{} −{}", p["additions"].as_u64().unwrap_or(0), p["deletions"].as_u64().unwrap_or(0))));
        facts.push(("files".into(), p["changed_files"].as_u64().unwrap_or(0).to_string()));
        facts.push(("commits".into(), p["commits"].as_u64().unwrap_or(0).to_string()));
        // asked and not answered yet
        for r in p["requested_reviewers"].as_array().into_iter().flatten() {
            reviews_out.push(Review { who: login(r), state: "pending".into(), ..Review::default() });
        }
    }
    facts.retain(|(_, v)| !v.is_empty() && v != "0");
    // a review per person: the latest that says something (COMMENTED ones only add words)
    for r in reviews.as_array().into_iter().flatten() {
        let state = r["state"].as_str().unwrap_or("").to_ascii_lowercase();
        if state == "pending" || state == "dismissed" {
            continue;
        }
        let who = login(&r["user"]);
        let html = r["body_html"].as_str().unwrap_or("").to_string();
        if let Some(had) = reviews_out.iter_mut().find(|x| x.who == who) {
            if state != "commented" || had.state == "pending" {
                had.state = state.clone();
                had.ms = gh_time(&r["submitted_at"]);
            }
            if !html.is_empty() {
                had.html = html;
            }
        } else {
            reviews_out.push(Review { who, state, ms: gh_time(&r["submitted_at"]), html });
        }
    }
    let checks_out = checks["check_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| Check {
            name: c["name"].as_str().unwrap_or("").to_string(),
            state: match (c["status"].as_str(), c["conclusion"].as_str()) {
                (Some("completed"), Some(done)) => done.replace("timed_out", "failure").replace("action_required", "failure"),
                _ => "pending".into(),
            },
            url: c["html_url"].as_str().unwrap_or("").to_string(),
        })
        .collect();
    let files_out = files
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| File {
            name: f["filename"].as_str().unwrap_or("").to_string(),
            status: f["status"].as_str().unwrap_or("").to_string(),
            added: f["additions"].as_u64().unwrap_or(0),
            removed: f["deletions"].as_u64().unwrap_or(0),
            patch: f["patch"].as_str().unwrap_or("").to_string(),
        })
        .collect();
    let comments_out = comments
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| Comment { who: login(&c["user"]), ms: gh_time(&c["created_at"]), html: c["body_html"].as_str().unwrap_or("").to_string() })
        .collect();
    Detail {
        key: item.key,
        title: item.title,
        url: item.url,
        status: item.status,
        state: item.state,
        kind: item.kind,
        facts,
        body_html: issue["body_html"].as_str().unwrap_or("").to_string(),
        comments: comments_out,
        checks: checks_out,
        reviews: reviews_out,
        files: files_out,
        labels,
        avatars,
        ..Detail::default()
    }
}

/// Something to do to an issue or pull request.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// a comment (plain text; Jira reads its wiki markup, GitHub Markdown)
    Comment(String),
    /// a move: Jira's transition (its id), GitHub's "close" or "reopen"
    Move(String),
    /// a pull request's review: "APPROVE", "REQUEST_CHANGES" or "COMMENT", with its text
    Review(String, String),
}

/// A move it can make now: (id, name, where it goes).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Move {
    pub id: String,
    pub name: String,
    pub to: String,
}

fn jira_basic(auth: &JiraAuth<'_>) -> String {
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", auth.email, auth.token)))
}

async fn jira_send(http: &Client, auth: &JiraAuth<'_>, site: Option<&str>, path: &str, body: Option<Value>) -> Result<Value> {
    let site = site.unwrap_or(auth.site).trim_end_matches('/');
    let url = format!("{site}{path}");
    let req = match &body {
        Some(b) => http.post(url).json(b),
        None => http.get(url),
    };
    // Jira turns down a write from a browser's User-Agent (its XSRF check)
    let r = req
        .header("Authorization", jira_basic(auth))
        .header("Accept", "application/json")
        .header("User-Agent", "ttuyrmsh")
        .header("X-Atlassian-Token", "no-check")
        .send()
        .await
        .context("asking Jira")?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!("Jira: HTTP {}: {}", status.as_u16(), jira_error(&body));
    }
    Ok(body)
}

async fn gh_send(http: &Client, token: &str, patch: bool, path: String, body: Value) -> Result<Value> {
    let url = format!("https://api.github.com{path}");
    let req = if patch { http.patch(url) } else { http.post(url) };
    let r = req.json(&body).bearer_auth(token).header("Accept", "application/vnd.github+json").header("User-Agent", "ttuyrmsh").send().await.context("asking GitHub")?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let why = body["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().or(e["message"].as_str())).collect::<Vec<_>>().join("; ");
        bail!("GitHub: HTTP {}: {}{}", status.as_u16(), body["message"].as_str().unwrap_or(""), if why.is_empty() { String::new() } else { format!(": {why}") });
    }
    Ok(body)
}

/// A Jira issue's transitions now.
pub async fn jira_moves(http: &Client, auth: JiraAuth<'_>, site: Option<&str>, key: &str) -> Result<Vec<Move>> {
    let body = jira_send(http, &auth, site, &format!("/rest/api/3/issue/{key}/transitions"), None).await?;
    Ok(jira_moves_of(&body))
}

fn jira_moves_of(body: &Value) -> Vec<Move> {
    body["transitions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Some(Move { id: t["id"].as_str()?.to_string(), name: t["name"].as_str().unwrap_or("").to_string(), to: t["to"]["name"].as_str().unwrap_or("").to_string() }))
        .collect()
}

/// Does `act` to Jira issue `key`.
pub async fn jira_act(http: &Client, auth: JiraAuth<'_>, site: Option<&str>, key: &str, act: &Act) -> Result<()> {
    let (path, body) = jira_request(key, act)?;
    jira_send(http, &auth, site, &path, Some(body)).await.map(|_| ())
}

fn jira_request(key: &str, act: &Act) -> Result<(String, Value)> {
    match act {
        // v2 takes the text as it is (wiki markup), v3 only its document format
        Act::Comment(text) if !text.trim().is_empty() => Ok((format!("/rest/api/2/issue/{key}/comment"), serde_json::json!({ "body": text }))),
        Act::Comment(_) => bail!("an empty comment"),
        Act::Move(id) => Ok((format!("/rest/api/3/issue/{key}/transitions"), serde_json::json!({ "transition": { "id": id } }))),
        Act::Review(..) => bail!("a Jira issue has no review: comment or move it"),
    }
}

/// GitHub's moves for an issue or pull request now open (or not).
pub fn github_moves(open: bool) -> Vec<Move> {
    if open {
        vec![Move { id: "close".into(), name: "Close".into(), to: "closed".into() }]
    } else {
        vec![Move { id: "reopen".into(), name: "Reopen".into(), to: "open".into() }]
    }
}

/// Whether GitHub's "owner/repo#12" is open.
pub async fn github_is_open(http: &Client, token: &str, key: &str) -> Result<bool> {
    let (repo, n) = key.rsplit_once('#').context("not owner/repo#number")?;
    Ok(gh_get(http, token, format!("/repos/{repo}/issues/{n}")).await?["state"] == "open")
}

/// Does `act` to GitHub's "owner/repo#12".
pub async fn github_act(http: &Client, token: &str, key: &str, act: &Act) -> Result<()> {
    let (patch, path, body) = github_request(key, act)?;
    gh_send(http, token, patch, path, body).await.map(|_| ())
}

fn github_request(key: &str, act: &Act) -> Result<(bool, String, Value)> {
    let (repo, n) = key.rsplit_once('#').context("not owner/repo#number")?;
    match act {
        Act::Comment(text) if !text.trim().is_empty() => Ok((false, format!("/repos/{repo}/issues/{n}/comments"), serde_json::json!({ "body": text }))),
        Act::Comment(_) => bail!("an empty comment"),
        Act::Move(m) if m == "close" || m == "reopen" => Ok((true, format!("/repos/{repo}/issues/{n}"), serde_json::json!({ "state": if m == "close" { "closed" } else { "open" } }))),
        Act::Move(m) => bail!("GitHub moves are close and reopen, not {m}"),
        Act::Review(event, text) => {
            let event = event.to_uppercase();
            if !["APPROVE", "REQUEST_CHANGES", "COMMENT"].contains(&event.as_str()) {
                bail!("a review approves, requests changes or comments");
            }
            if event != "APPROVE" && text.trim().is_empty() {
                bail!("say what, for that review");
            }
            let mut body = serde_json::json!({ "event": event });
            if !text.trim().is_empty() {
                body["body"] = Value::String(text.clone());
            }
            Ok((false, format!("/repos/{repo}/pulls/{n}/reviews"), body))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_each_act_asks() {
        let (path, body) = jira_request("ABC-1", &Act::Comment("done *here*".into())).unwrap();
        assert_eq!(path, "/rest/api/2/issue/ABC-1/comment");
        assert_eq!(body["body"], "done *here*");
        let (path, body) = jira_request("ABC-1", &Act::Move("31".into())).unwrap();
        assert_eq!(path, "/rest/api/3/issue/ABC-1/transitions");
        assert_eq!(body["transition"]["id"], "31");
        assert!(jira_request("ABC-1", &Act::Comment("  ".into())).is_err());
        assert!(jira_request("ABC-1", &Act::Review("APPROVE".into(), String::new())).is_err());

        let (patch, path, body) = github_request("acme/app#7", &Act::Move("close".into())).unwrap();
        assert!(patch);
        assert_eq!(path, "/repos/acme/app/issues/7");
        assert_eq!(body["state"], "closed");
        let (patch, path, body) = github_request("acme/app#7", &Act::Review("approve".into(), String::new())).unwrap();
        assert!(!patch);
        assert_eq!(path, "/repos/acme/app/pulls/7/reviews");
        assert_eq!(body, serde_json::json!({ "event": "APPROVE" }));
        assert!(github_request("acme/app#7", &Act::Review("REQUEST_CHANGES".into(), String::new())).is_err());
        let (_, path, _) = github_request("acme/app#7", &Act::Comment("ok".into())).unwrap();
        assert_eq!(path, "/repos/acme/app/issues/7/comments");
    }

    #[test]
    fn jira_transitions_read() {
        let body = serde_json::json!({ "transitions": [{ "id": "21", "name": "Start", "to": { "name": "In progress" } }] });
        assert_eq!(jira_moves_of(&body), vec![Move { id: "21".into(), name: "Start".into(), to: "In progress".into() }]);
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn a_jira_page_gives_its_site_and_filter() {
        let q = query(Source::Jira, "https://acme.atlassian.net/issues/?jql=assignee%20%3D%20currentUser()%20ORDER%20BY%20updated").unwrap();
        assert_eq!((q.site.as_deref(), q.filter.as_str()), (Some("https://acme.atlassian.net"), "assignee = currentUser() ORDER BY updated"));
        let q = query(Source::Jira, "https://acme.atlassian.net/issues/?filter=10042").unwrap();
        assert_eq!(q.filter, "filter = 10042");
        let q = query(Source::Jira, "project = ABC AND status != Done").unwrap();
        assert_eq!((q.site, q.filter.as_str()), (None, "project = ABC AND status != Done"));
        assert!(query(Source::Jira, "https://acme.atlassian.net/browse/ABC-1").is_err());
    }

    #[test]
    fn a_github_page_gives_its_search_with_its_repo() {
        let q = query(Source::Github, "https://github.com/acme/app/issues?q=is%3Aissue+state%3Aopen+label%3Abug+sort%3Aupdated-desc").unwrap();
        assert_eq!(q.filter, "is:issue state:open label:bug repo:acme/app");
        assert_eq!(q.sort, Some(("updated".into(), true)));
        assert_eq!(query(Source::Github, "https://github.com/acme/app/pulls").unwrap().filter, "is:pr is:open repo:acme/app");
        assert_eq!(query(Source::Github, "https://github.com/pulls?q=is%3Aopen+is%3Apr+review-requested%3A%40me").unwrap().filter, "is:open is:pr review-requested:@me");
        assert_eq!(query(Source::Github, "is:pr author:@me").unwrap().filter, "is:pr author:@me");
        let q = query(Source::Github, "https://github.com/acme/app/issues?q=is%3Apr+(label%3A%22%E2%8F%B3+Aguardando%22+OR+author%3A%40me)+sort%3Aupdated-asc").unwrap();
        assert_eq!(q.filter, "(is:pr (label:\"⏳ Aguardando\" OR author:@me)) repo:acme/app");
        assert_eq!(q.sort, Some(("updated".into(), false)));
        assert_eq!(web_page(&query(Source::Github, "is:pr author:@me").unwrap(), None).unwrap(), "https://github.com/issues?q=is%3Apr+author%3A%40me");
    }

    #[test]
    fn items_as_each_service_has_them() {
        let j = json!({ "key": "ABC-7", "fields": { "summary": "Corrigir login", "status": { "name": "Em andamento", "statusCategory": { "key": "indeterminate" } }, "assignee": { "displayName": "Ana Souza" }, "updated": "2026-01-02T10:00:00.000-0300", "issuetype": { "name": "Bug" } } });
        let i = jira_item(&j, "https://acme.atlassian.net").unwrap();
        assert_eq!((i.url.as_str(), i.state.as_str(), i.updated.to_rfc3339().as_str()), ("https://acme.atlassian.net/browse/ABC-7", "doing", "2026-01-02T13:00:00+00:00"));
        let g = json!({ "number": 34, "title": "Nova tela", "html_url": "https://github.com/acme/app/pull/34", "state": "closed", "pull_request": { "merged_at": "2026-01-02T10:00:00Z" }, "user": { "login": "bia" }, "updated_at": "2026-01-02T10:00:00Z", "repository_url": "https://api.github.com/repos/acme/app" });
        let i = github_item(&g).unwrap();
        assert_eq!((i.key.as_str(), i.state.as_str(), i.kind.as_str()), ("acme/app#34", "merged", "pr"));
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
        let d = jira_detail_of(&j, "https://acme.atlassian.net");
        assert_eq!((d.state.as_str(), d.kind.as_str(), d.body_html.as_str()), ("doing", "Bug", "<p>Some quando…</p>"));
        assert!(d.facts.contains(&("priority".into(), "Alta".into())) && d.facts.contains(&("reporter".into(), "Bia Rocha".into())));
        assert_eq!(d.links.iter().map(|l| (l.how.as_str(), l.key.as_str(), l.state.as_str())).collect::<Vec<_>>(), [("parent", "ABC-1", "todo"), ("subtask", "ABC-8", "done"), ("is blocked by", "ABC-9", "todo")]);
        assert_eq!((d.comments[0].who.as_str(), d.comments[0].html.as_str()), ("Caio Lima", "<p>Vejo hoje.</p>"));
    }

    #[test]
    fn a_pull_request_in_full() {
        let issue = json!({ "number": 34, "title": "Nova tela", "html_url": "https://github.com/acme/app/pull/34", "state": "open", "pull_request": {}, "user": { "login": "bia" }, "created_at": "2026-01-02T10:00:00Z", "updated_at": "2026-01-02T11:00:00Z", "body_html": "<p>Oi</p>", "labels": [{ "name": "ui" }] });
        let pull = json!({ "draft": false, "merged_at": null, "head": { "ref": "tela", "sha": "abc" }, "base": { "ref": "main" }, "additions": 10, "deletions": 2, "changed_files": 3, "requested_reviewers": [{ "login": "caio" }] });
        let reviews = json!([{ "user": { "login": "ana" }, "state": "CHANGES_REQUESTED", "submitted_at": "2026-01-02T12:00:00Z", "body_html": "" }, { "user": { "login": "ana" }, "state": "APPROVED", "submitted_at": "2026-01-02T13:00:00Z", "body_html": "<p>Boa</p>" }, { "user": { "login": "ana" }, "state": "COMMENTED", "submitted_at": "2026-01-02T14:00:00Z", "body_html": "" }]);
        let checks = json!({ "check_runs": [{ "name": "test", "status": "completed", "conclusion": "success", "html_url": "u" }, { "name": "lint", "status": "in_progress", "conclusion": null }] });
        let files = json!([{ "filename": "a.rs", "status": "modified", "additions": 10, "deletions": 2 }]);
        let d = github_detail_of("acme/app#34", &issue, Some(&pull), &json!([]), &reviews, &files, &checks);
        assert_eq!((d.key.as_str(), d.state.as_str(), d.kind.as_str()), ("acme/app#34", "open", "pr"));
        assert!(d.facts.contains(&("branch".into(), "tela → main".into())));
        assert_eq!(d.reviews.iter().map(|r| (r.who.as_str(), r.state.as_str())).collect::<Vec<_>>(), [("caio", "pending"), ("ana", "approved")]);
        assert_eq!(d.checks.iter().map(|c| c.state.as_str()).collect::<Vec<_>>(), ["success", "pending"]);
        assert_eq!(d.files[0].added, 10);
    }
}
