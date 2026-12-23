//! Your lists of Jira issues and GitHub issues and pull requests (each a
//! section of the chat list, in the GUI and the TUI), and the accounts
//! that read them: kept in the cache's own values (the file only you can
//! read), so a list made in one front-end shows in the other.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::cache::Cache;
use crate::reqwest::Client;
use crate::work::{self, Detail, Item, Source};

pub const LIST: &str = "worklist";
pub const ACCOUNT: &str = "workaccount";

/// One list: a section of its own.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WorkList {
    pub id: String,
    pub name: String,
    /// "jira" or "github"
    pub source: String,
    /// as pasted: a filter or a page's address
    pub filter: String,
    /// GitHub's: the repo it is about ("owner/repo"), if the filter doesn't say
    #[serde(default)]
    pub repo: String,
    /// GitHub's: whose account reads it (a login); empty: the first
    #[serde(default)]
    pub account: String,
    /// read again every this many minutes; 0: only by hand
    #[serde(default = "five")]
    pub every: u32,
}

fn five() -> u32 {
    5
}

impl WorkList {
    /// The filter as searched: GitHub's with its repo.
    pub fn text(&self) -> String {
        let repo = repo_name(&self.repo);
        if self.source != "github" || repo.is_empty() || self.filter.contains("repo:") || self.filter.trim_start().starts_with("http") {
            return self.filter.clone();
        }
        let filter = if self.filter.trim().is_empty() { "is:open" } else { self.filter.trim() };
        work::with_repo(filter, &repo)
    }
}

/// "owner/repo" from that or GitHub's address of it.
pub fn repo_name(s: &str) -> String {
    let s = s.trim().trim_end_matches('/').trim_end_matches(".git");
    let s = s.strip_prefix("https://github.com/").or_else(|| s.strip_prefix("github.com/")).unwrap_or(s);
    s.split('/').take(2).collect::<Vec<_>>().join("/")
}

/// A Jira account: its site, your e-mail, an API token.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Jira {
    pub site: String,
    pub email: String,
    pub token: String,
}

pub fn get<T: for<'a> Deserialize<'a>>(cache: &Cache, kind: &str, key: &str) -> Option<T> {
    let all = cache.own(kind).ok()?;
    all.into_iter().find(|(k, _)| k == key).and_then(|(_, v)| serde_json::from_str(&v).ok())
}

pub fn put<T: Serialize>(cache: &Cache, kind: &str, key: &str, v: Option<&T>) -> Result<()> {
    let values: Vec<String> = v.map(|v| serde_json::to_string(v).unwrap_or_default()).into_iter().collect();
    cache.set_own(kind, key, &values)
}

/// Your lists, by name.
pub fn lists(cache: &Cache) -> Vec<WorkList> {
    let mut lists: Vec<WorkList> = cache.own(LIST).unwrap_or_default().into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    lists.sort_by_key(|l| l.name.to_lowercase());
    lists
}

/// Jira's accounts with their tokens, by key.
pub fn jiras(cache: &Cache) -> Vec<(String, Jira)> {
    // the one account of before: under its own key now
    if let Some(old) = get::<Jira>(cache, ACCOUNT, "jira") {
        let host = old.site.rsplit('/').next().unwrap_or(&old.site).to_lowercase();
        let key = format!("jira:{host}:{}", old.email.to_lowercase());
        if !old.token.is_empty() && put(cache, ACCOUNT, &key, Some(&old)).is_ok() {
            let _ = put::<Jira>(cache, ACCOUNT, "jira", None);
        }
    }
    cache
        .own(ACCOUNT)
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, _)| k.starts_with("jira:"))
        .filter_map(|(k, v)| Some((k, serde_json::from_str::<Jira>(&v).ok()?)))
        .filter(|(_, j)| !j.token.is_empty())
        .collect()
}

/// A list's Jira account: the one it names, else the one for its site,
/// else the first.
pub fn jira(cache: &Cache, key: &str, site: Option<&str>) -> Option<Jira> {
    let all = jiras(cache);
    let host = |s: &str| s.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_lowercase();
    let at = all.iter().position(|(k, _)| k == key).or_else(|| site.and_then(|s| all.iter().position(|(_, j)| host(&j.site) == host(s)))).unwrap_or(0);
    all.into_iter().nth(at).map(|(_, j)| j)
}

/// GitHub's accounts: (login, "token") for the tokens pasted in Settings,
/// then (login, "gh") for the gh program's logins without one.
pub fn github_accounts(cache: &Cache) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = cache.own(ACCOUNT).unwrap_or_default().into_iter().filter_map(|(k, _)| k.strip_prefix("github:").map(|l| (l.to_string(), "token"))).collect();
    let listed: serde_json::Value = gh(&["auth", "status", "--json", "hosts"]).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    for a in listed["hosts"]["github.com"].as_array().into_iter().flatten() {
        if let Some(login) = a["login"].as_str() {
            if !out.iter().any(|(x, _)| x.eq_ignore_ascii_case(login)) {
                out.push((login.to_string(), "gh"));
            }
        }
    }
    out
}

/// The gh program, as you'd run it: its own logins, not a token the
/// environment gives it.
fn gh(args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new("gh");
    cmd.args(args).env_remove("GH_TOKEN").env_remove("GITHUB_TOKEN").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    crate::system::no_window(&mut cmd);
    let out = cmd.output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// Account `login`'s token (empty: the first account's): the one pasted,
/// else gh's for that login.
pub fn github(cache: &Cache, login: &str) -> Option<String> {
    let login = if login.is_empty() { github_accounts(cache).into_iter().next()?.0 } else { login.to_string() };
    get::<String>(cache, ACCOUNT, &format!("github:{login}")).filter(|t| !t.is_empty()).or_else(|| gh(&["auth", "token", "--user", &login]))
}

/// List `id`'s first `max` issues or pull requests now, and where the same
/// list is on the web.
pub async fn items(http: &Client, cache: &Cache, id: &str, max: usize) -> Result<(Vec<Item>, Option<String>)> {
    let list = get::<WorkList>(cache, LIST, id).context("that list is gone")?;
    let src = Source::parse(&list.source).context("a list is of Jira or GitHub")?;
    let q = work::query(src, &list.text())?;
    let j = if src == Source::Jira { jira(cache, &list.account, q.site.as_deref()) } else { None };
    let gh = if src == Source::Github { github(cache, &list.account) } else { None };
    let auth = j.as_ref().map(|j| work::JiraAuth { site: &j.site, email: &j.email, token: &j.token });
    let items = work::items(http, &q, auth, gh.as_deref(), max).await?;
    Ok((items, work::web_page(&q, j.as_ref().map(|j| j.site.as_str()))))
}

/// One issue or pull request of list `id` in full, and the address its
/// HTML's links are relative to.
pub async fn item(http: &Client, cache: &Cache, id: &str, key: &str) -> Result<(Detail, String)> {
    let list = get::<WorkList>(cache, LIST, id).context("that list is gone")?;
    let src = Source::parse(&list.source).context("a list is of Jira or GitHub")?;
    let q = work::query(src, &list.text())?;
    if src == Source::Jira {
        let j = jira(cache, &list.account, q.site.as_deref()).context("set your Jira account first")?;
        let auth = work::JiraAuth { site: &j.site, email: &j.email, token: &j.token };
        let site = q.site.clone().unwrap_or_else(|| j.site.clone());
        Ok((work::jira_detail(http, auth, Some(&site), key).await?, site))
    } else {
        let token = github(cache, &list.account).context("set your GitHub token first")?;
        Ok((work::github_detail(http, &token, key).await?, "https://github.com".to_string()))
    }
}

/// List `which` by its id or its name (case ignored).
pub fn find(cache: &Cache, which: &str) -> Option<WorkList> {
    let all = lists(cache);
    all.iter().find(|l| l.id == which).or_else(|| all.iter().find(|l| l.name.eq_ignore_ascii_case(which.trim()))).cloned()
}

/// Where a list's item is read and changed: Jira's account and site, or
/// GitHub's token.
enum Reach {
    Jira(Jira, String),
    Github(String),
}

fn reach(cache: &Cache, id: &str) -> Result<Reach> {
    let list = get::<WorkList>(cache, LIST, id).context("that list is gone")?;
    let src = Source::parse(&list.source).context("a list is of Jira or GitHub")?;
    let q = work::query(src, &list.text())?;
    if src == Source::Jira {
        let j = jira(cache, &list.account, q.site.as_deref()).context("set your Jira account first")?;
        let site = q.site.clone().unwrap_or_else(|| j.site.clone());
        Ok(Reach::Jira(j, site))
    } else {
        Ok(Reach::Github(github(cache, &list.account).context("set your GitHub token first")?))
    }
}

/// The moves list `id`'s item `key` can make now: Jira's transitions,
/// GitHub's close or reopen.
pub async fn moves(http: &Client, cache: &Cache, id: &str, key: &str) -> Result<Vec<work::Move>> {
    match reach(cache, id)? {
        Reach::Jira(j, site) => work::jira_moves(http, work::JiraAuth { site: &j.site, email: &j.email, token: &j.token }, Some(&site), key).await,
        Reach::Github(token) => Ok(work::github_moves(work::github_is_open(http, &token, key).await?)),
    }
}

/// Does `act` to list `id`'s item `key` (seen by the people on it).
pub async fn act(http: &Client, cache: &Cache, id: &str, key: &str, act: &work::Act) -> Result<()> {
    match reach(cache, id)? {
        Reach::Jira(j, site) => work::jira_act(http, work::JiraAuth { site: &j.site, email: &j.email, token: &j.token }, Some(&site), key, act).await,
        Reach::Github(token) => work::github_act(http, &token, key, act).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_list_searches_its_repo() {
        let l = |filter: &str, repo: &str| WorkList { id: "x".into(), name: "x".into(), source: "github".into(), filter: filter.into(), repo: repo_name(repo), account: String::new(), every: 5 };
        assert_eq!(l("is:pr is:open", "https://github.com/acme/app").text(), "is:pr is:open repo:acme/app");
        assert_eq!(l("", "acme/app").text(), "is:open repo:acme/app");
        assert_eq!(l("is:pr repo:acme/web", "acme/app").text(), "is:pr repo:acme/web");
        assert_eq!(l("is:pr", "").text(), "is:pr");
    }
}
