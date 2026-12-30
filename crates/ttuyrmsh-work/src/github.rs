//! GitHub, with a token: `GET /search/issues` for a list, an issue's or a
//! pull request's parts for one in full, its comments, reviews, close and
//! reopen.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde_json::Value;
use url::Url;

use crate::{Act, Check, Comment, Commit, Detail, Event, File, Item, Move, Query, Review, Source};

/// The search from what was pasted: `url`, the page's address, or `text`
/// as it is.
pub(crate) fn query(url: Option<Url>, text: &str) -> Result<Query> {
    let source = Source::Github;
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

/// At most `max` of the list, in its order.
pub async fn items(http: &Client, q: &Query, token: &str, max: usize) -> Result<Vec<Item>> {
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
    let found: Vec<(Item, &str)> = body["items"].as_array().into_iter().flatten().filter_map(|i| Some((item(i)?, i["node_id"].as_str().unwrap_or("")))).collect();
    let ids: Vec<&str> = found.iter().filter(|(i, id)| i.kind == "pr" && i.state == "open" && !id.is_empty()).map(|(_, id)| *id).collect();
    // without it (a token that may not, GitHub busy) they stay just open
    let waits = waits(http, token, &ids).await.unwrap_or_default();
    Ok(found
        .into_iter()
        .map(|(mut i, id)| {
            if let Some((_, status, yours)) = waits.iter().find(|(x, ..)| x == id) {
                i.status = status.to_string();
                i.yours = *yours;
            }
            i
        })
        .collect())
}

/// What each open pull request (by its node's id) waits for, and whether
/// that is up to whose the token is. The search says none of it.
async fn waits(http: &Client, token: &str, ids: &[&str]) -> Result<Vec<(String, &'static str, bool)>> {
    const ASK: &str = "query($ids: [ID!]!) { viewer { login } nodes(ids: $ids) { ... on PullRequest {
        id viewerDidAuthor reviewDecision mergeable mergeStateStatus author { login }
        reviewRequests(first: 20) { nodes { requestedReviewer { ... on User { login } } } }
        viewerLatestReviewRequest { id }
        latestReviews(first: 30) { nodes { state submittedAt author { __typename login } } }
        commits(last: 1) { nodes { commit { committedDate statusCheckRollup { state } } } }
    } } }";
    let mut out = Vec::new();
    for ids in ids.chunks(50) {
        let r = http
            .post("https://api.github.com/graphql")
            .bearer_auth(token)
            .header("User-Agent", "ttuyrmsh")
            .timeout(std::time::Duration::from_secs(15))
            .json(&serde_json::json!({ "query": ASK, "variables": { "ids": ids } }))
            .send()
            .await
            .context("asking GitHub")?;
        let body: Value = r.error_for_status()?.json().await?;
        // what it couldn't tell of one doesn't take the others away
        let me = body["data"]["viewer"]["login"].as_str().unwrap_or("");
        for p in body["data"]["nodes"].as_array().into_iter().flatten() {
            if let Some(id) = p["id"].as_str() {
                let (status, yours) = waits_for(p, me);
                out.push((id.to_string(), status, yours));
            }
        }
    }
    Ok(out)
}

/// GitHub's own words where it has them. Its `reviewDecision` is empty in a
/// repository that asks no approval: there the reviews themselves tell.
fn waits_for(p: &Value, me: &str) -> (&'static str, bool) {
    let mine = p["viewerDidAuthor"].as_bool() == Some(true);
    let nodes = |v: &Value| v["nodes"].as_array().cloned().unwrap_or_default();
    let asked = p["viewerLatestReviewRequest"].is_object() || nodes(&p["reviewRequests"]).iter().any(|r| !me.is_empty() && r["requestedReviewer"]["login"].as_str() == Some(me));
    if asked && !mine {
        return ("your review requested", true);
    }
    let reviews = nodes(&p["latestReviews"]);
    let author = p["author"]["login"].as_str();
    let has = |state: &str| reviews.iter().any(|r| r["state"].as_str() == Some(state));
    let decision = p["reviewDecision"].as_str();
    let last = &p["commits"]["nodes"][0]["commit"];
    let checks = last["statusCheckRollup"]["state"].as_str();
    if decision == Some("CHANGES_REQUESTED") || (decision.is_none() && has("CHANGES_REQUESTED")) {
        return ("changes requested", mine);
    }
    // approved stays said, whatever else is in the way: it is further on
    let approved = decision == Some("APPROVED") || (decision.is_none() && has("APPROVED"));
    if p["mergeable"].as_str() == Some("CONFLICTING") {
        return (if approved { "approved, with conflicts" } else { "merge conflicts" }, mine);
    }
    if matches!(checks, Some("FAILURE" | "ERROR")) {
        return (if approved { "approved, checks failing" } else { "checks failing" }, mine);
    }
    if approved {
        return match (checks, p["mergeStateStatus"].as_str()) {
            (Some("PENDING" | "EXPECTED"), _) => ("approved, checks running", false),
            (_, Some("CLEAN" | "HAS_HOOKS" | "UNSTABLE")) => ("ready to merge", mine),
            (_, Some("BEHIND")) => ("approved, branch out of date", mine),
            _ => ("approved", mine),
        };
    }
    // a person's comments, until the author answers or sends more. A bot's
    // are no review
    let asks_again = !nodes(&p["reviewRequests"]).is_empty();
    let of_author = |r: &&Value| r["author"]["login"].as_str() == author;
    let said = reviews.iter().filter(|r| !of_author(r) && r["author"]["__typename"].as_str() != Some("Bot") && r["state"].as_str() == Some("COMMENTED")).map(|r| time(&r["submittedAt"])).max();
    let answered = reviews.iter().filter(of_author).map(|r| time(&r["submittedAt"])).max().unwrap_or(0).max(time(&last["committedDate"]));
    if !asks_again && said.is_some_and(|s| s > answered) {
        return ("review comments", mine);
    }
    ("awaiting review", false)
}

fn item(i: &Value) -> Option<Item> {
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
        yours: false,
        who: i["user"]["login"].as_str().unwrap_or("").to_string(),
        author: i["user"]["login"].as_str().unwrap_or("").to_string(),
        face: i["user"]["avatar_url"].as_str().filter(|u| u.starts_with("https://")).unwrap_or("").to_string(),
        updated: i["updated_at"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc)).unwrap_or_default(),
        kind: if pr { "pr" } else { "issue" }.into(),
    })
}

fn time(t: &Value) -> i64 {
    t.as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map_or(0, |t| t.timestamp_millis())
}

async fn get(http: &Client, token: &str, path: String) -> Result<Value> {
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
pub async fn detail(http: &Client, token: &str, key: &str) -> Result<Detail> {
    let (repo, n) = key.rsplit_once('#').context("not owner/repo#number")?;
    let issue = get(http, token, format!("/repos/{repo}/issues/{n}")).await?;
    let pr = issue["pull_request"].is_object();
    let comments = get(http, token, format!("/repos/{repo}/issues/{n}/comments?per_page=100"));
    let timeline = get(http, token, format!("/repos/{repo}/issues/{n}/timeline?per_page=100"));
    if !pr {
        let (comments, timeline) = tokio::join!(comments, timeline);
        let mut d = detail_of(key, &issue, None, &comments?, &Value::Null, &Value::Null, &Value::Null);
        add_timeline(&mut d, &timeline.unwrap_or(Value::Null), &Value::Null);
        return Ok(d);
    }
    let pull = get(http, token, format!("/repos/{repo}/pulls/{n}")).await?;
    let sha = pull["head"]["sha"].as_str().unwrap_or("").to_string();
    let (comments, reviews, files, checks, timeline, commits) = tokio::join!(
        comments,
        get(http, token, format!("/repos/{repo}/pulls/{n}/reviews?per_page=100")),
        get(http, token, format!("/repos/{repo}/pulls/{n}/files?per_page=100")),
        get(http, token, format!("/repos/{repo}/commits/{sha}/check-runs?per_page=100")),
        timeline,
        get(http, token, format!("/repos/{repo}/pulls/{n}/commits?per_page=100")),
    );
    // checks and files may be out of a token's reach: the rest still shows
    let mut d = detail_of(key, &issue, Some(&pull), &comments?, &reviews.unwrap_or(Value::Null), &files.unwrap_or(Value::Null), &checks.unwrap_or(Value::Null));
    add_timeline(&mut d, &timeline.unwrap_or(Value::Null), &commits.unwrap_or(Value::Null));
    Ok(d)
}

/// GitHub's timeline as the page's: comments, reviews, commits, labels,
/// people and reviewers asked, closing and merging…; and a pull request's
/// commits. The pictures of everyone in it.
fn add_timeline(d: &mut Detail, timeline: &Value, commits: &Value) {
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
        let mut ev = Event { kind: kind.clone(), who: login(actor), ms: time(&e["created_at"]), ..Event::default() };
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        match kind.as_str() {
            "commented" => ev.html = s(&e["body_html"]),
            "reviewed" => {
                ev.who = login(&e["user"]);
                ev.state = s(&e["state"]).to_ascii_lowercase();
                ev.html = s(&e["body_html"]);
                ev.ms = time(&e["submitted_at"]);
            }
            "committed" => {
                ev.who = s(&e["author"]["name"]);
                ev.ms = time(&e["author"]["date"]);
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
                ms: time(&c["commit"]["author"]["date"]),
            }
        })
        .collect();
    d.avatars = avatars;
}

fn detail_of(key: &str, issue: &Value, pull: Option<&Value>, comments: &Value, reviews: &Value, files: &Value, checks: &Value) -> Detail {
    let item = item(&{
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
    .unwrap_or(Item { key: key.into(), title: String::new(), url: String::new(), status: String::new(), state: String::new(), yours: false, who: String::new(), author: String::new(), face: String::new(), updated: Utc::now(), kind: String::new() });
    let login = |v: &Value| v["login"].as_str().unwrap_or("").to_string();
    let mut facts = vec![
        ("author".to_string(), login(&issue["user"])),
        ("assignee".into(), issue["assignees"].as_array().into_iter().flatten().map(login).collect::<Vec<_>>().join(", ")),
        ("created".into(), time(&issue["created_at"]).to_string()),
        ("updated".into(), time(&issue["updated_at"]).to_string()),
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
                had.ms = time(&r["submitted_at"]);
            }
            if !html.is_empty() {
                had.html = html;
            }
        } else {
            reviews_out.push(Review { who, state, ms: time(&r["submitted_at"]), html });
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
        .map(|c| Comment { who: login(&c["user"]), ms: time(&c["created_at"]), html: c["body_html"].as_str().unwrap_or("").to_string() })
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

async fn send(http: &Client, token: &str, patch: bool, path: String, body: Value) -> Result<Value> {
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

/// GitHub's moves for an issue or pull request now open (or not).
pub fn moves(open: bool) -> Vec<Move> {
    if open {
        vec![Move { id: "close".into(), name: "Close".into(), to: "closed".into() }]
    } else {
        vec![Move { id: "reopen".into(), name: "Reopen".into(), to: "open".into() }]
    }
}

/// Whether GitHub's "owner/repo#12" is open.
pub async fn is_open(http: &Client, token: &str, key: &str) -> Result<bool> {
    let (repo, n) = key.rsplit_once('#').context("not owner/repo#number")?;
    Ok(get(http, token, format!("/repos/{repo}/issues/{n}")).await?["state"] == "open")
}

/// Does `act` to GitHub's "owner/repo#12".
pub async fn act(http: &Client, token: &str, key: &str, act: &Act) -> Result<()> {
    let (patch, path, body) = request(key, act)?;
    send(http, token, patch, path, body).await.map(|_| ())
}

fn request(key: &str, act: &Act) -> Result<(bool, String, Value)> {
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

/// Whose the token is.
pub async fn login(http: &Client, token: &str) -> Result<String> {
    let me = get(http, token, "/user".into()).await?;
    Ok(me["login"].as_str().context("GitHub didn't say whose token that is")?.to_string())
}

/// The token's repositories ("owner/repo"), the latest pushed first.
pub async fn repos(http: &Client, token: &str) -> Result<Vec<String>> {
    let body = get(http, token, "/user/repos?per_page=100&sort=pushed".into()).await?;
    Ok(body.as_array().into_iter().flatten().filter_map(|r| r["full_name"].as_str().map(str::to_string)).collect())
}

/// "owner/repo" from that or GitHub's address of it.
pub fn repo_name(s: &str) -> String {
    let s = s.trim().trim_end_matches('/').trim_end_matches(".git");
    let s = s.strip_prefix("https://github.com/").or_else(|| s.strip_prefix("github.com/")).unwrap_or(s);
    s.split('/').take(2).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_github_page_gives_its_search_with_its_repo() {
        let q = crate::query(Source::Github, "https://github.com/acme/app/issues?q=is%3Aissue+state%3Aopen+label%3Abug+sort%3Aupdated-desc").unwrap();
        assert_eq!(q.filter, "is:issue state:open label:bug repo:acme/app");
        assert_eq!(q.sort, Some(("updated".into(), true)));
        assert_eq!(crate::query(Source::Github, "https://github.com/acme/app/pulls").unwrap().filter, "is:pr is:open repo:acme/app");
        assert_eq!(crate::query(Source::Github, "https://github.com/pulls?q=is%3Aopen+is%3Apr+review-requested%3A%40me").unwrap().filter, "is:open is:pr review-requested:@me");
        assert_eq!(crate::query(Source::Github, "is:pr author:@me").unwrap().filter, "is:pr author:@me");
        let q = crate::query(Source::Github, "https://github.com/acme/app/issues?q=is%3Apr+(label%3A%22%E2%8F%B3+Aguardando%22+OR+author%3A%40me)+sort%3Aupdated-asc").unwrap();
        assert_eq!(q.filter, "(is:pr (label:\"⏳ Aguardando\" OR author:@me)) repo:acme/app");
        assert_eq!(q.sort, Some(("updated".into(), false)));
        assert_eq!(crate::web_page(&crate::query(Source::Github, "is:pr author:@me").unwrap(), None).unwrap(), "https://github.com/issues?q=is%3Apr+author%3A%40me");
    }

    #[test]
    fn an_item_as_github_has_it() {
        let g = json!({ "number": 34, "title": "Nova tela", "html_url": "https://github.com/acme/app/pull/34", "state": "closed", "pull_request": { "merged_at": "2026-01-02T10:00:00Z" }, "user": { "login": "bia", "avatar_url": "https://example.com/bia.png" }, "updated_at": "2026-01-02T10:00:00Z", "repository_url": "https://api.github.com/repos/acme/app" });
        let i = item(&g).unwrap();
        assert_eq!((i.key.as_str(), i.state.as_str(), i.kind.as_str()), ("acme/app#34", "merged", "pr"));
        assert_eq!((i.author.as_str(), i.face.as_str()), ("bia", "https://example.com/bia.png"));
    }

    #[test]
    fn what_a_pull_request_waits_for_and_whose_turn_it_is() {
        let pr = |mine: bool, more: Value| {
            let mut p = json!({ "viewerDidAuthor": mine, "author": { "login": if mine { "eu" } else { "bia" } }, "reviewDecision": null, "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "viewerLatestReviewRequest": null,
                "reviewRequests": { "nodes": [] }, "latestReviews": { "nodes": [] }, "commits": { "nodes": [{ "commit": { "committedDate": "2026-01-02T10:00:00Z", "statusCheckRollup": { "state": "SUCCESS" } } }] } });
            for (k, v) in more.as_object().unwrap() {
                p[k] = v.clone();
            }
            waits_for(&p, "eu")
        };
        let review = |who: &str, kind: &str, state: &str, at: &str| json!({ "state": state, "submittedAt": format!("2026-01-02T{at}:00Z"), "author": { "__typename": kind, "login": who } });
        let checks = |state: &str| json!({ "nodes": [{ "commit": { "committedDate": "2026-01-02T10:00:00Z", "statusCheckRollup": { "state": state } } }] });
        assert_eq!(pr(true, json!({})), ("awaiting review", false));
        assert_eq!(pr(false, json!({ "reviewRequests": { "nodes": [{ "requestedReviewer": { "login": "eu" } }] }, "mergeable": "CONFLICTING" })), ("your review requested", true));
        assert_eq!(pr(true, json!({ "reviewRequests": { "nodes": [{ "requestedReviewer": { "login": "ana" } }] }, "latestReviews": { "nodes": [review("ana", "User", "COMMENTED", "11:00")] } })), ("awaiting review", false), "asked again");
        for mine in [true, false] {
            assert_eq!(pr(mine, json!({ "reviewDecision": "CHANGES_REQUESTED" })), ("changes requested", mine));
            assert_eq!(pr(mine, json!({ "latestReviews": { "nodes": [review("ana", "User", "CHANGES_REQUESTED", "11:00")] } })), ("changes requested", mine));
            assert_eq!(pr(mine, json!({ "mergeable": "CONFLICTING", "commits": checks("FAILURE") })), ("merge conflicts", mine));
            assert_eq!(pr(mine, json!({ "reviewDecision": "APPROVED", "commits": checks("FAILURE") })), ("approved, checks failing", mine));
            assert_eq!(pr(mine, json!({ "commits": checks("FAILURE") })), ("checks failing", mine));
            assert_eq!(pr(mine, json!({ "reviewDecision": "APPROVED", "mergeable": "CONFLICTING" })), ("approved, with conflicts", mine));
            assert_eq!(pr(mine, json!({ "latestReviews": { "nodes": [review("ana", "User", "APPROVED", "11:00")] } })), ("ready to merge", mine));
            assert_eq!(pr(mine, json!({ "latestReviews": { "nodes": [review("ana", "User", "COMMENTED", "11:00")] } })), ("review comments", mine));
        }
        assert_eq!(pr(true, json!({ "reviewDecision": "APPROVED", "mergeStateStatus": "BLOCKED" })), ("approved", true));
        assert_eq!(pr(true, json!({ "reviewDecision": "APPROVED", "mergeStateStatus": "BEHIND" })), ("approved, branch out of date", true));
        assert_eq!(pr(true, json!({ "reviewDecision": "APPROVED", "commits": checks("PENDING") })), ("approved, checks running", false));
        assert_eq!(pr(true, json!({ "reviewDecision": "REVIEW_REQUIRED", "latestReviews": { "nodes": [review("ana", "User", "APPROVED", "11:00")] } })), ("awaiting review", false), "one more is needed");
        // answered: by a commit after it, by the author's own words; a bot's never counts
        assert_eq!(pr(true, json!({ "latestReviews": { "nodes": [review("ana", "User", "COMMENTED", "09:00")] } })), ("awaiting review", false));
        assert_eq!(pr(true, json!({ "latestReviews": { "nodes": [review("ana", "User", "COMMENTED", "11:00"), review("eu", "User", "COMMENTED", "12:00")] } })), ("awaiting review", false));
        assert_eq!(pr(true, json!({ "latestReviews": { "nodes": [review("robo", "Bot", "COMMENTED", "11:00")] } })), ("awaiting review", false));
        assert_eq!(pr(true, json!({ "mergeable": "UNKNOWN", "commits": { "nodes": [] } })), ("awaiting review", false));
    }

    #[test]
    fn a_pull_request_in_full() {
        let issue = json!({ "number": 34, "title": "Nova tela", "html_url": "https://github.com/acme/app/pull/34", "state": "open", "pull_request": {}, "user": { "login": "bia" }, "created_at": "2026-01-02T10:00:00Z", "updated_at": "2026-01-02T11:00:00Z", "body_html": "<p>Oi</p>", "labels": [{ "name": "ui" }] });
        let pull = json!({ "draft": false, "merged_at": null, "head": { "ref": "tela", "sha": "abc" }, "base": { "ref": "main" }, "additions": 10, "deletions": 2, "changed_files": 3, "requested_reviewers": [{ "login": "caio" }] });
        let reviews = json!([{ "user": { "login": "ana" }, "state": "CHANGES_REQUESTED", "submitted_at": "2026-01-02T12:00:00Z", "body_html": "" }, { "user": { "login": "ana" }, "state": "APPROVED", "submitted_at": "2026-01-02T13:00:00Z", "body_html": "<p>Boa</p>" }, { "user": { "login": "ana" }, "state": "COMMENTED", "submitted_at": "2026-01-02T14:00:00Z", "body_html": "" }]);
        let checks = json!({ "check_runs": [{ "name": "test", "status": "completed", "conclusion": "success", "html_url": "u" }, { "name": "lint", "status": "in_progress", "conclusion": null }] });
        let files = json!([{ "filename": "a.rs", "status": "modified", "additions": 10, "deletions": 2 }]);
        let d = detail_of("acme/app#34", &issue, Some(&pull), &json!([]), &reviews, &files, &checks);
        assert_eq!((d.key.as_str(), d.state.as_str(), d.kind.as_str()), ("acme/app#34", "open", "pr"));
        assert!(d.facts.contains(&("branch".into(), "tela → main".into())));
        assert_eq!(d.reviews.iter().map(|r| (r.who.as_str(), r.state.as_str())).collect::<Vec<_>>(), [("caio", "pending"), ("ana", "approved")]);
        assert_eq!(d.checks.iter().map(|c| c.state.as_str()).collect::<Vec<_>>(), ["success", "pending"]);
        assert_eq!(d.files[0].added, 10);
    }

    #[test]
    fn what_each_act_asks() {
        let (patch, path, body) = request("acme/app#7", &Act::Move("close".into())).unwrap();
        assert!(patch);
        assert_eq!(path, "/repos/acme/app/issues/7");
        assert_eq!(body["state"], "closed");
        let (patch, path, body) = request("acme/app#7", &Act::Review("approve".into(), String::new())).unwrap();
        assert!(!patch);
        assert_eq!(path, "/repos/acme/app/pulls/7/reviews");
        assert_eq!(body, serde_json::json!({ "event": "APPROVE" }));
        assert!(request("acme/app#7", &Act::Review("REQUEST_CHANGES".into(), String::new())).is_err());
        let (_, path, _) = request("acme/app#7", &Act::Comment("ok".into())).unwrap();
        assert_eq!(path, "/repos/acme/app/issues/7/comments");
    }
}
