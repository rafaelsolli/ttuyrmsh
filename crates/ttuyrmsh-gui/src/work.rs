//! Lists of your own of Jira issues and GitHub issues and pull requests,
//! each a section of the chat list (`ui/work.js`), from a filter you paste
//! (`ttuyrmsh_core::work`). The lists and the accounts are kept in the
//! cache's own values (the file only you can read).

use base64::Engine as _;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use ttuyrmsh_core::work::{self, Source};

use crate::live::err;
use crate::App;

use ttuyrmsh_core::worklists::{self, Jira, WorkList, ACCOUNT, LIST};

/// rows a list shows
const MAX: usize = 50;

pub(crate) fn http() -> &'static ttuyrmsh_core::reqwest::Client {
    static HTTP: OnceLock<ttuyrmsh_core::reqwest::Client> = OnceLock::new();
    HTTP.get_or_init(ttuyrmsh_core::chatsvc::http_client)
}

/// Your accounts, without their tokens: what Settings shows.
#[derive(Serialize, Default)]
pub struct Accounts {
    /// Jira's accounts, one per site and e-mail
    jira: Vec<JiraAccount>,
    /// GitHub's accounts, each a token
    github: Vec<GithubAccount>,
    /// Claude: an API key set, and whether the claude program is there
    claude_key: bool,
    claude_found: bool,
    /// the command line Claude runs with ("" : claude)
    claude_command: String,
}

#[derive(Serialize, Clone)]
pub struct GithubAccount {
    login: String,
    /// "token" (pasted in Settings) or "gh" (the gh program's login, when
    /// that login has no token here)
    from: &'static str,
}

#[derive(Serialize, Clone)]
pub struct JiraAccount {
    /// how a list names it
    key: String,
    site: String,
    email: String,
}

fn get<T: for<'a> Deserialize<'a>>(app: &App, kind: &str, key: &str) -> Option<T> {
    worklists::get(&app.cache, kind, key)
}

fn put<T: Serialize>(app: &App, kind: &str, key: &str, v: Option<&T>) -> Result<(), String> {
    worklists::put(&app.cache, kind, key, v).map_err(err)
}

fn github(app: &App, login: &str) -> Option<String> {
    worklists::github(&app.cache, login)
}

async fn github_get(token: &str, path: &str, query: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let r = http()
        .get(format!("https://api.github.com{path}"))
        .query(query)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "ttuyrmsh")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = r.status();
    let body: serde_json::Value = r.json().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("GitHub: HTTP {}: {}", status.as_u16(), body["message"].as_str().unwrap_or("")));
    }
    Ok(body)
}

#[tauri::command]
pub fn work_lists(h: AppHandle) -> Vec<WorkList> {
    worklists::lists(&h.state::<App>().cache)
}

/// A list made or changed (no id: a new one); its id.
#[tauri::command]
pub fn work_save_list(h: AppHandle, id: Option<String>, name: String, source: String, filter: String, repo: Option<String>, account: Option<String>, every: Option<u32>) -> Result<String, String> {
    let src = Source::parse(&source).ok_or("a list is of Jira or GitHub")?;
    let repo = repo.map(|r| worklists::repo_name(&r)).unwrap_or_default();
    if !repo.is_empty() && !repo.contains('/') {
        return Err("the repository as owner/name".into());
    }
    let name = name.trim();
    if name.is_empty() {
        return Err("name the list".into());
    }
    let id = id.unwrap_or_else(|| format!("{source}-{}", chrono::Utc::now().timestamp_millis()));
    let list = WorkList { id: id.clone(), name: name.to_string(), source, filter: filter.trim().to_string(), repo, account: account.unwrap_or_default(), every: every.unwrap_or(5).min(24 * 60) };
    // read now: a filter that can't be read is said at once
    work::query(src, &list.text()).map_err(err)?;
    put(&h.state::<App>(), LIST, &id, Some(&list))?;
    Ok(id)
}

#[tauri::command]
pub fn work_remove_list(h: AppHandle, id: String) -> Result<(), String> {
    put::<WorkList>(&h.state::<App>(), LIST, &id, None)
}

/// A row of a list.
#[derive(Serialize)]
pub struct ItemRow {
    key: String,
    title: String,
    url: String,
    status: String,
    state: String,
    who: String,
    ms: i64,
    kind: String,
}

/// List `id`'s issues or pull requests now, and where the same list is on
/// the web.
#[tauri::command]
pub async fn work_items(h: AppHandle, id: String) -> Result<(Vec<ItemRow>, Option<String>), String> {
    let app = h.state::<App>();
    let (items, page) = worklists::items(http(), &app.cache, &id, MAX).await.map_err(err)?;
    let rows = items
        .into_iter()
        .map(|i| ItemRow { key: i.key, title: i.title, url: i.url, status: i.status, state: i.state, who: i.who, ms: i.updated.timestamp_millis(), kind: i.kind })
        .collect();
    Ok((rows, page))
}

/// One issue or pull request of list `id` in full, its HTML cleaned:
/// opened in the app instead of the web.
#[tauri::command]
pub async fn work_item(h: AppHandle, id: String, key: String) -> Result<work::Detail, String> {
    let app = h.state::<App>();
    let (mut d, base) = worklists::item(http(), &app.cache, &id, &key).await.map_err(err)?;
    d.body_html = clean_html(&d.body_html, &base);
    for c in &mut d.comments {
        c.html = clean_html(&c.html, &base);
    }
    for r in &mut d.reviews {
        r.html = clean_html(&r.html, &base);
    }
    for e in &mut d.events {
        e.html = clean_html(&e.html, &base);
    }
    // pictures through the app (it fetches them; the page fetches nothing)
    for (_, url) in &mut d.avatars {
        *url = format!("media://localhost/{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(url.as_bytes()));
    }
    Ok(d)
}

/// The moves list `id`'s item `key` can make now (Jira's transitions,
/// GitHub's close or reopen).
#[tauri::command]
pub async fn work_moves(h: AppHandle, id: String, key: String) -> Result<Vec<work::Move>, String> {
    worklists::moves(http(), &h.state::<App>().cache, &id, &key).await.map_err(err)
}

/// Does to list `id`'s item `key`: "comment" (text), "move" (arg: the
/// move's id) or "review" (arg: APPROVE, REQUEST_CHANGES or COMMENT; text).
#[tauri::command]
pub async fn work_act(h: AppHandle, id: String, key: String, what: String, arg: Option<String>, text: Option<String>) -> Result<(), String> {
    let (arg, text) = (arg.unwrap_or_default(), text.unwrap_or_default());
    let act = match what.as_str() {
        "comment" => work::Act::Comment(text),
        "move" => work::Act::Move(arg),
        "review" => work::Act::Review(arg, text),
        _ => return Err("comment, move or review".into()),
    };
    worklists::act(http(), &h.state::<App>().cache, &id, &key, &act).await.map_err(err)
}

/// A service's HTML, safe to show: no images (the page allows only its
/// own), links made whole and opening outside.
fn clean_html(html: &str, base: &str) -> String {
    let tags: std::collections::HashSet<&str> = [
        "a", "b", "strong", "i", "em", "u", "s", "del", "p", "br", "div", "span", "ul", "ol", "li", "blockquote", "pre", "code", "h1", "h2", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tr", "td", "th", "hr", "details", "summary", "kbd", "sup", "sub",
    ]
    .into_iter()
    .collect();
    let mut b = ammonia::Builder::default();
    b.tags(tags).url_schemes(["http", "https", "mailto"].into_iter().collect()).link_rel(Some("noopener noreferrer"));
    if let Ok(url) = ammonia::Url::parse(&format!("{}/", base.trim_end_matches('/'))) {
        b.url_relative(ammonia::UrlRelative::RewriteWithBase(url));
    }
    b.clean(html).to_string()
}

/// Your GitHub repositories ("owner/repo"), the latest pushed first: to
/// pick a list's.
#[tauri::command]
pub async fn work_github_repos(h: AppHandle, account: Option<String>) -> Result<Vec<String>, String> {
    let token = github(&h.state::<App>(), account.as_deref().unwrap_or("")).ok_or("set your GitHub token first")?;
    let body = github_get(&token, "/user/repos", &[("per_page", "100"), ("sort", "pushed")]).await?;
    Ok(body.as_array().into_iter().flatten().filter_map(|r| r["full_name"].as_str().map(str::to_string)).collect())
}

#[tauri::command(async)]
pub fn work_accounts(h: AppHandle) -> Accounts {
    let app = h.state::<App>();
    let jira = worklists::jiras(&app.cache).into_iter().map(|(key, j)| JiraAccount { key, site: j.site, email: j.email }).collect();
    let claude_key = get::<String>(&app, ACCOUNT, "claude").is_some_and(|k| !k.is_empty());
    let claude_command = ttuyrmsh_core::ai::configured_command().unwrap_or_default();
    // its program, as your shell finds it (a function or an alias too)
    let program = claude_command.split_whitespace().next().unwrap_or("claude").to_string();
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".into());
    let claude_found = std::process::Command::new(shell).args(["-l", "-i", "-c", "command -v \"$1\" >/dev/null", "sh", &program]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().is_ok_and(|o| o.status.success());
    Accounts { jira, github: worklists::github_accounts(&app.cache).into_iter().map(|(login, from)| GithubAccount { login, from }).collect(), claude_key, claude_found, claude_command }
}

/// A Jira account: its site, your e-mail and an API token, checked with
/// Jira; its key.
#[tauri::command]
pub async fn work_add_jira(h: AppHandle, site: String, email: String, token: String) -> Result<String, String> {
    let site = site.trim().trim_end_matches('/');
    let site = if site.starts_with("http") { site.to_string() } else { format!("https://{site}") };
    let (email, token) = (email.trim().to_string(), token.trim().to_string());
    if site.len() <= "https://".len() || email.is_empty() || token.is_empty() {
        return Err("the site, your e-mail and the token".into());
    }
    let basic = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("{email}:{token}"));
    let r = http()
        .get(format!("{site}/rest/api/3/myself"))
        .header("Authorization", format!("Basic {basic}"))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("Jira didn't take it (HTTP {}): check the site, the e-mail and the token", r.status().as_u16()));
    }
    let host = site.rsplit('/').next().unwrap_or(&site).to_lowercase();
    let key = format!("jira:{host}:{}", email.to_lowercase());
    put(&h.state::<App>(), ACCOUNT, &key, Some(&Jira { site, email, token }))?;
    Ok(key)
}

#[tauri::command]
pub fn work_remove_jira(h: AppHandle, key: String) -> Result<(), String> {
    if !key.starts_with("jira:") {
        return Err("not a Jira account".into());
    }
    put::<Jira>(&h.state::<App>(), ACCOUNT, &key, None)
}

/// A GitHub account by its token: kept under its login, which it returns.
#[tauri::command]
pub async fn work_add_github(h: AppHandle, token: String) -> Result<String, String> {
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err("paste the token".into());
    }
    let me = github_get(&token, "/user", &[]).await?;
    let login = me["login"].as_str().ok_or("GitHub didn't say whose token that is")?.to_string();
    put(&h.state::<App>(), ACCOUNT, &format!("github:{login}"), Some(&token))?;
    Ok(login)
}

/// Claude's Anthropic API key (console.anthropic.com); empty: the claude
/// program's own login again.
#[tauri::command]
pub fn work_set_claude(h: AppHandle, key: String) -> Result<(), String> {
    let key = key.trim().to_string();
    if !key.is_empty() && !key.starts_with("sk-ant-") {
        return Err("that isn't an Anthropic API key (sk-ant-…)".into());
    }
    put(&h.state::<App>(), ACCOUNT, "claude", (!key.is_empty()).then_some(&key))?;
    ttuyrmsh_core::ai::set_api_key((!key.is_empty()).then_some(key));
    Ok(())
}

/// The command line Claude runs with (another program, a model, an
/// effort…), through your shell; empty: claude.
#[tauri::command]
pub fn work_set_claude_command(h: AppHandle, line: String) -> Result<(), String> {
    ttuyrmsh_core::ai::set_command(&h.state::<App>().cache, &line).map_err(err)
}

/// At start: Claude runs with the key set, if one is.
pub(crate) fn load_claude_key(app: &App) {
    ttuyrmsh_core::ai::set_api_key(get::<String>(app, ACCOUNT, "claude"));
}

/// A GitHub account's token, forgotten.
#[tauri::command]
pub fn work_remove_github(h: AppHandle, login: String) -> Result<(), String> {
    put::<String>(&h.state::<App>(), ACCOUNT, &format!("github:{login}"), None)
}
