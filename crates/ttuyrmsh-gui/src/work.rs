//! Lists of your own of Jira issues and GitHub issues and pull requests,
//! each a section of the chat list (`ui/work.js`), from a filter you paste
//! (`ttuyrmsh_work`, which keeps the lists and the accounts).

use base64::Engine as _;
use serde::Serialize;
use tauri::{AppHandle, Manager};
use ttuyrmsh_work::lists::{self, WorkList};
use ttuyrmsh_work::{accounts, Act, Detail, Move};

use crate::live::err;
use crate::{http, App};

/// rows a list shows
const MAX: usize = 50;

/// Your accounts, without their tokens: what Settings shows.
#[derive(Serialize, Default)]
pub struct Accounts {
    /// Jira's accounts, one per site and e-mail
    jira: Vec<JiraAccount>,
    /// GitHub's accounts, each a token
    github: Vec<GithubAccount>,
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

#[tauri::command]
pub fn work_lists(h: AppHandle) -> Vec<WorkList> {
    lists::lists(&h.state::<App>().cache)
}

/// A list made or changed (no id: a new one); its id.
#[tauri::command]
pub fn work_save_list(h: AppHandle, id: Option<String>, name: String, source: String, filter: String, repo: Option<String>, account: Option<String>, every: Option<u32>) -> Result<String, String> {
    let list = WorkList { id: String::new(), name, source, filter, repo: repo.unwrap_or_default(), account: account.unwrap_or_default(), every: every.unwrap_or(5) };
    lists::save(&h.state::<App>().cache, id, list).map_err(err)
}

#[tauri::command]
pub fn work_remove_list(h: AppHandle, id: String) -> Result<(), String> {
    lists::remove(&h.state::<App>().cache, &id).map_err(err)
}

/// A row of a list.
#[derive(Serialize)]
pub struct ItemRow {
    key: String,
    title: String,
    url: String,
    status: String,
    state: String,
    yours: bool,
    who: String,
    author: String,
    /// `who`'s picture, through the app; empty: none
    face: String,
    ms: i64,
    kind: String,
}

/// List `id`'s issues or pull requests now, and where the same list is on
/// the web.
#[tauri::command]
pub async fn work_items(h: AppHandle, id: String) -> Result<(Vec<ItemRow>, Option<String>), String> {
    let app = h.state::<App>();
    let (items, page) = lists::items(http(), &app.cache, &id, MAX).await.map_err(err)?;
    let rows = items
        .into_iter()
        .map(|i| ItemRow { key: i.key, title: i.title, url: i.url, status: i.status, state: i.state, yours: i.yours, who: i.who, author: i.author, face: if i.face.is_empty() { i.face } else { through_app(&i.face) }, ms: i.updated.timestamp_millis(), kind: i.kind })
        .collect();
    Ok((rows, page))
}

/// A picture's address, for the page to have it from the app.
fn through_app(url: &str) -> String {
    format!("media://localhost/{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(url.as_bytes()))
}

/// One issue or pull request of list `id` in full, its HTML cleaned:
/// opened in the app instead of the web.
#[tauri::command]
pub async fn work_item(h: AppHandle, id: String, key: String) -> Result<Detail, String> {
    let app = h.state::<App>();
    let (mut d, base) = lists::item(http(), &app.cache, &id, &key).await.map_err(err)?;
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
        *url = through_app(url);
    }
    Ok(d)
}

/// The moves list `id`'s item `key` can make now (Jira's transitions,
/// GitHub's close or reopen).
#[tauri::command]
pub async fn work_moves(h: AppHandle, id: String, key: String) -> Result<Vec<Move>, String> {
    lists::moves(http(), &h.state::<App>().cache, &id, &key).await.map_err(err)
}

/// Does to list `id`'s item `key`: "comment" (text), "move" (arg: the
/// move's id) or "review" (arg: APPROVE, REQUEST_CHANGES or COMMENT; text).
#[tauri::command]
pub async fn work_act(h: AppHandle, id: String, key: String, what: String, arg: Option<String>, text: Option<String>) -> Result<(), String> {
    let (arg, text) = (arg.unwrap_or_default(), text.unwrap_or_default());
    let act = match what.as_str() {
        "comment" => Act::Comment(text),
        "move" => Act::Move(arg),
        "review" => Act::Review(arg, text),
        _ => return Err("comment, move or review".into()),
    };
    lists::act(http(), &h.state::<App>().cache, &id, &key, &act).await.map_err(err)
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
    accounts::github_repos(http(), &h.state::<App>().cache, account.as_deref().unwrap_or("")).await.map_err(err)
}

#[tauri::command(async)]
pub fn work_accounts(h: AppHandle) -> Accounts {
    let app = h.state::<App>();
    Accounts {
        jira: accounts::jiras(&app.cache).into_iter().map(|(key, j)| JiraAccount { key, site: j.site, email: j.email }).collect(),
        github: accounts::github_accounts(&app.cache).into_iter().map(|(login, from)| GithubAccount { login, from }).collect(),
    }
}

/// A Jira account: its site, your e-mail and an API token, checked with
/// Jira; its key.
#[tauri::command]
pub async fn work_add_jira(h: AppHandle, site: String, email: String, token: String) -> Result<String, String> {
    accounts::add_jira(http(), &h.state::<App>().cache, &site, &email, &token).await.map_err(err)
}

#[tauri::command]
pub fn work_remove_jira(h: AppHandle, key: String) -> Result<(), String> {
    accounts::remove_jira(&h.state::<App>().cache, &key).map_err(err)
}

/// A GitHub account by its token: kept under its login, which it returns.
#[tauri::command]
pub async fn work_add_github(h: AppHandle, token: String) -> Result<String, String> {
    accounts::add_github(http(), &h.state::<App>().cache, &token).await.map_err(err)
}

/// A GitHub account's token, forgotten.
#[tauri::command]
pub fn work_remove_github(h: AppHandle, login: String) -> Result<(), String> {
    accounts::remove_github(&h.state::<App>().cache, &login).map_err(err)
}
