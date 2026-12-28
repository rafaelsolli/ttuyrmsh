//! Your lists of Jira issues and GitHub issues and pull requests (each a
//! section of the chat list, in the GUI and the TUI): kept in the cache's
//! own values (the file only you can read), so a list made in one front-end
//! shows in the other. What one is asked goes to its service.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use reqwest::Client;
use ttuyrmsh_core::cache::Cache;

use crate::accounts::{self, Jira};
use crate::{github, jira, Act, Detail, Item, Move, Source};

pub const LIST: &str = "worklist";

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
        let repo = github::repo_name(&self.repo);
        if self.source != "github" || repo.is_empty() || self.filter.contains("repo:") || self.filter.trim_start().starts_with("http") {
            return self.filter.clone();
        }
        let filter = if self.filter.trim().is_empty() { "is:open" } else { self.filter.trim() };
        github::with_repo(filter, &repo)
    }
}

/// Your lists, by name.
pub fn lists(cache: &Cache) -> Vec<WorkList> {
    let mut lists: Vec<WorkList> = cache.own(LIST).unwrap_or_default().into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    lists.sort_by_key(|l| l.name.to_lowercase());
    lists
}

/// A list made or changed (no id: a new one); its id. A filter that can't
/// be read is said at once.
pub fn save(cache: &Cache, id: Option<String>, mut list: WorkList) -> Result<String> {
    let src = Source::parse(&list.source).context("a list is of Jira or GitHub")?;
    list.repo = github::repo_name(&list.repo);
    if !list.repo.is_empty() && !list.repo.contains('/') {
        bail!("the repository as owner/name");
    }
    list.name = list.name.trim().to_string();
    if list.name.is_empty() {
        bail!("name the list");
    }
    list.filter = list.filter.trim().to_string();
    list.every = list.every.min(24 * 60);
    list.id = id.unwrap_or_else(|| format!("{}-{}", list.source, chrono::Utc::now().timestamp_millis()));
    crate::query(src, &list.text())?;
    cache.set_own_json(LIST, &list.id, Some(&list))?;
    Ok(list.id)
}

pub fn remove(cache: &Cache, id: &str) -> Result<()> {
    cache.set_own_json::<WorkList>(LIST, id, None)
}

/// List `id`'s first `max` issues or pull requests now, and where the same
/// list is on the web.
pub async fn items(http: &Client, cache: &Cache, id: &str, max: usize) -> Result<(Vec<Item>, Option<String>)> {
    let list = cache.own_json::<WorkList>(LIST, id).context("that list is gone")?;
    let src = Source::parse(&list.source).context("a list is of Jira or GitHub")?;
    let q = crate::query(src, &list.text())?;
    match src {
        Source::Jira => {
            let j = accounts::jira(cache, &list.account, q.site.as_deref()).context("set your Jira account first")?;
            let items = jira::items(http, &q, j.auth(), max).await?;
            Ok((items, crate::web_page(&q, Some(&j.site))))
        }
        Source::Github => {
            let token = accounts::github(cache, &list.account).context("set your GitHub token first")?;
            Ok((github::items(http, &q, &token, max).await?, crate::web_page(&q, None)))
        }
    }
}

/// One issue or pull request of list `id` in full, and the address its
/// HTML's links are relative to.
pub async fn item(http: &Client, cache: &Cache, id: &str, key: &str) -> Result<(Detail, String)> {
    match reach(cache, id)? {
        Reach::Jira(j, site) => Ok((jira::detail(http, j.auth(), Some(&site), key).await?, site)),
        Reach::Github(token) => Ok((github::detail(http, &token, key).await?, "https://github.com".to_string())),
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
    let list = cache.own_json::<WorkList>(LIST, id).context("that list is gone")?;
    let src = Source::parse(&list.source).context("a list is of Jira or GitHub")?;
    let q = crate::query(src, &list.text())?;
    if src == Source::Jira {
        let j = accounts::jira(cache, &list.account, q.site.as_deref()).context("set your Jira account first")?;
        let site = q.site.clone().unwrap_or_else(|| j.site.clone());
        Ok(Reach::Jira(j, site))
    } else {
        Ok(Reach::Github(accounts::github(cache, &list.account).context("set your GitHub token first")?))
    }
}

/// The moves list `id`'s item `key` can make now: Jira's transitions,
/// GitHub's close or reopen.
pub async fn moves(http: &Client, cache: &Cache, id: &str, key: &str) -> Result<Vec<Move>> {
    match reach(cache, id)? {
        Reach::Jira(j, site) => jira::moves(http, j.auth(), Some(&site), key).await,
        Reach::Github(token) => Ok(github::moves(github::is_open(http, &token, key).await?)),
    }
}

/// Does `act` to list `id`'s item `key` (seen by the people on it).
pub async fn act(http: &Client, cache: &Cache, id: &str, key: &str, act: &Act) -> Result<()> {
    match reach(cache, id)? {
        Reach::Jira(j, site) => jira::act(http, j.auth(), Some(&site), key, act).await,
        Reach::Github(token) => github::act(http, &token, key, act).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_list_searches_its_repo() {
        let l = |filter: &str, repo: &str| WorkList { id: "x".into(), name: "x".into(), source: "github".into(), filter: filter.into(), repo: github::repo_name(repo), account: String::new(), every: 5 };
        assert_eq!(l("is:pr is:open", "https://github.com/acme/app").text(), "is:pr is:open repo:acme/app");
        assert_eq!(l("", "acme/app").text(), "is:open repo:acme/app");
        assert_eq!(l("is:pr repo:acme/web", "acme/app").text(), "is:pr repo:acme/web");
        assert_eq!(l("is:pr", "").text(), "is:pr");
    }
}
