//! The accounts your lists are read with: Jira's (as many as you have, one
//! per site and e-mail) and GitHub's (tokens, or the gh program's logins),
//! kept in the cache's own values (the file only you can read).

use anyhow::{bail, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use ttuyrmsh_core::cache::{Cache, ACCOUNT};

use crate::{github, jira};

/// A Jira account: its site, your e-mail, an API token.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Jira {
    pub site: String,
    pub email: String,
    pub token: String,
}

impl Jira {
    pub fn auth(&self) -> jira::Auth<'_> {
        jira::Auth { site: &self.site, email: &self.email, token: &self.token }
    }
}

/// Jira's accounts with their tokens, by key.
pub fn jiras(cache: &Cache) -> Vec<(String, Jira)> {
    // the one account of before: under its own key now
    if let Some(old) = cache.own_json::<Jira>(ACCOUNT, "jira") {
        let host = old.site.rsplit('/').next().unwrap_or(&old.site).to_lowercase();
        let key = format!("jira:{host}:{}", old.email.to_lowercase());
        if !old.token.is_empty() && cache.set_own_json(ACCOUNT, &key, Some(&old)).is_ok() {
            let _ = cache.set_own_json::<Jira>(ACCOUNT, "jira", None);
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
    ttuyrmsh_core::system::no_window(&mut cmd);
    let out = cmd.output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// Account `login`'s token (empty: the first account's): the one pasted,
/// else gh's for that login.
pub fn github(cache: &Cache, login: &str) -> Option<String> {
    let login = if login.is_empty() { github_accounts(cache).into_iter().next()?.0 } else { login.to_string() };
    cache.own_json::<String>(ACCOUNT, &format!("github:{login}")).filter(|t| !t.is_empty()).or_else(|| gh(&["auth", "token", "--user", &login]))
}

/// A Jira account added: its site, your e-mail and an API token, checked
/// with Jira; its key.
pub async fn add_jira(http: &Client, cache: &Cache, site: &str, email: &str, token: &str) -> Result<String> {
    let site = site.trim().trim_end_matches('/');
    let site = if site.starts_with("http") { site.to_string() } else { format!("https://{site}") };
    let j = Jira { site, email: email.trim().to_string(), token: token.trim().to_string() };
    if j.site.len() <= "https://".len() || j.email.is_empty() || j.token.is_empty() {
        bail!("the site, your e-mail and the token");
    }
    jira::check(http, &j.auth()).await?;
    let host = j.site.rsplit('/').next().unwrap_or(&j.site).to_lowercase();
    let key = format!("jira:{host}:{}", j.email.to_lowercase());
    cache.set_own_json(ACCOUNT, &key, Some(&j))?;
    Ok(key)
}

pub fn remove_jira(cache: &Cache, key: &str) -> Result<()> {
    if !key.starts_with("jira:") {
        bail!("not a Jira account");
    }
    cache.set_own_json::<Jira>(ACCOUNT, key, None)
}

/// A GitHub account by its token: kept under its login, which it returns.
pub async fn add_github(http: &Client, cache: &Cache, token: &str) -> Result<String> {
    let token = token.trim().to_string();
    if token.is_empty() {
        bail!("paste the token");
    }
    let login = github::login(http, &token).await?;
    cache.set_own_json(ACCOUNT, &format!("github:{login}"), Some(&token))?;
    Ok(login)
}

pub fn remove_github(cache: &Cache, login: &str) -> Result<()> {
    cache.set_own_json::<String>(ACCOUNT, &format!("github:{login}"), None)
}

/// The repositories of GitHub account `login` (empty: the first), the
/// latest pushed first.
pub async fn github_repos(http: &Client, cache: &Cache, login: &str) -> Result<Vec<String>> {
    let token = github(cache, login).context("set your GitHub token first")?;
    github::repos(http, &token).await
}
