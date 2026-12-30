//! Lists of Jira issues and GitHub issues and pull requests, each from a
//! filter the user pastes: Jira's JQL or GitHub's issues filter, or the
//! address of the page that shows them (it carries the site or the repo).
//!
//! - [`jira`]: Jira Cloud's requests, with an API token (Basic, e-mail and
//!   token).
//! - [`github`]: GitHub's, with a token.
//! - [`accounts`]: whose they are, kept in ttuyrmsh-core's cache.
//! - [`lists`]: your lists, and what a front-end asks of one, whichever
//!   service it is of.
//!
//! What both services answer with (an item, one in full, a move) is here.

pub mod accounts;
pub mod github;
pub mod jira;
pub mod lists;

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};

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
        Source::Jira => jira::query(url, text),
        Source::Github => github::query(url, text),
    }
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
    /// its status's name ("Em andamento"), "open", "merged"…; an open pull
    /// request's says what it waits for ("awaiting review", github.rs)
    pub status: String,
    /// what kind of status: "todo", "doing", "done", "open", "draft", "merged", "closed"
    pub state: String,
    /// a pull request whose next step is yours
    pub yours: bool,
    /// who has it (Jira's assignee) or opened it (GitHub)
    pub who: String,
    /// who wrote it (Jira's reporter, GitHub's opener)
    pub author: String,
    /// the picture's address of who the row shows: Jira's assignee, GitHub's opener
    pub face: String,
    pub updated: DateTime<Utc>,
    /// Jira's issue type ("Bug") or "pr", "issue"
    pub kind: String,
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
