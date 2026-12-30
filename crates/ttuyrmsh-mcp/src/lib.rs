//! ttuyrmsh-mcp: `ttuyrmsh mcp`, an MCP server over stdio (JSON-RPC 2.0, one message a
//! line) for Claude Code and other agents. Chats, messages, search, sending,
//! reactions, attachments and the agenda, with your own login; it shares
//! the disk cache (WAL: many readers) and `session.json` (renewed by one
//! process at a time).

#![recursion_limit = "256"] // the tools' json! is long

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use ttuyrmsh_core::chatsvc::{new_client_message_id, ChatClient, Conversation, ConversationKind, Message, NOTES_ID};
use ttuyrmsh_core::profiles::Names;
use ttuyrmsh_core::reqwest::Client;
use ttuyrmsh_core::session::Session;
use ttuyrmsh_core::{calendar, html, mail, media, outlook_settings, reactions, search, share, signatures};
use ttuyrmsh_work::{self as work, lists};

/// The protocol version answered when the client asks for none we know.
const PROTOCOL: &str = "2025-06-18";

struct Server {
    http: Client,
    session: Session,
    cache: Option<std::sync::Arc<ttuyrmsh_core::cache::Cache>>,
    names: Names,
}

pub async fn run(http: Client) -> Result<()> {
    let mut session = Session::load()?;
    session.ensure_fresh(&http).await?;
    let mut server = Server { http, session, cache: ttuyrmsh_core::cache::open_or_warn(), names: Names::load() };
    // stdin on a thread of its own: its lines come through a channel
    let (tx, mut lines) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    while let Some(line) = lines.recv().await {
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let mut answers = Vec::new();
                for msg in batch {
                    if let Some(a) = server.handle(msg).await {
                        answers.push(a);
                    }
                }
                (!answers.is_empty()).then(|| Value::Array(answers))
            }
            Ok(msg) => server.handle(msg).await,
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } })),
        };
        if let Some(a) = answer {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            writeln!(out, "{a}")?;
            out.flush()?;
        }
    }
    Ok(())
}

impl Server {
    /// One request: its answer (notifications get none).
    async fn handle(&mut self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned()?;
        let method = msg["method"].as_str().unwrap_or("");
        let params = &msg["params"];
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "ttuyrmsh", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Microsoft Teams and Outlook through the user's own login. Chats are named by id, by \"me\" (the user's own Notes chat) or by part of their title. Sending, replying and reacting are seen by the people in the chat. Mail actions and change_setting change the user's own Outlook and Teams.",
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                // a tool's failure is the tool's answer, not a protocol error
                Ok(match self.call(name, &args).await {
                    Ok(v) => json!({ "content": [{ "type": "text", "text": pretty(&v) }], "structuredContent": wrap(v), "isError": false }),
                    Err(e) => json!({ "content": [{ "type": "text", "text": format!("{e:#}") }], "isError": true }),
                })
            }
            _ => Err((-32601, format!("no method {method}"))),
        };
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        })
    }

    async fn client(&mut self) -> Result<ChatClient> {
        self.session.ensure_fresh(&self.http).await?;
        let c = ChatClient::new(self.http.clone(), &self.session);
        Ok(match &self.cache {
            Some(cache) => c.with_cache(cache.clone()),
            None => c,
        })
    }

    async fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        let s = |k: &str| args[k].as_str().map(str::trim).filter(|v| !v.is_empty());
        let n = |k: &str, default: u64, max: u64| args[k].as_u64().unwrap_or(default).clamp(1, max);
        match name {
            "list_chats" => self.list_chats(s("query"), n("limit", 30, 200) as usize).await,
            "read_chat" => {
                let chat = self.resolve(s("chat").ok_or_else(|| anyhow!("chat is required"))?).await?;
                self.read_chat(&chat, n("limit", 30, 200) as u32).await
            }
            "search_messages" => {
                let query = s("query").ok_or_else(|| anyhow!("query is required"))?;
                let chat = match s("chat") {
                    Some(c) => Some(self.resolve(c).await?),
                    None => None,
                };
                self.search(query, chat.as_deref(), n("limit", 20, 100) as u32, args["server"].as_bool().unwrap_or(false)).await
            }
            "send_message" => {
                let chat = self.resolve(s("chat").ok_or_else(|| anyhow!("chat is required"))?).await?;
                let text = s("text").ok_or_else(|| anyhow!("text is required"))?;
                self.send(&chat, text, s("reply_to")).await
            }
            "react" => {
                let chat = self.resolve(s("chat").ok_or_else(|| anyhow!("chat is required"))?).await?;
                let id = s("message_id").ok_or_else(|| anyhow!("message_id is required"))?;
                let reaction = s("reaction").unwrap_or("like");
                // a name such as "eyes" is not a key Teams knows: it would be a reaction nobody sees
                let key = reactions::key_of(reaction).ok_or_else(|| anyhow!("unknown reaction {reaction:?}: give an emoji or a Teams reaction name"))?;
                let remove = args["remove"].as_bool().unwrap_or(false);
                self.client().await?.react(&chat, id, &key, !remove).await?;
                Ok(json!({ "chat": chat, "message_id": id, "reaction": key, "added": !remove }))
            }
            "summarize_chat" => {
                let chat = self.resolve(s("chat").ok_or_else(|| anyhow!("chat is required"))?).await?;
                let span = match (args["hours"].as_u64(), args["messages"].as_u64()) {
                    (Some(h), _) => ttuyrmsh_core::ai::Span::Hours(h.clamp(1, 24 * 90) as u32),
                    (None, Some(n)) => ttuyrmsh_core::ai::Span::Messages((n as usize).clamp(1, ttuyrmsh_core::ai::SUMMARY_MAX)),
                    (None, None) => ttuyrmsh_core::ai::Span::Messages(ttuyrmsh_core::ai::SUMMARY_MESSAGES),
                };
                self.summarize(&chat, span).await
            }
            "save_draft" => {
                let chat = self.resolve(s("chat").ok_or_else(|| anyhow!("chat is required"))?).await?;
                let text = s("text").ok_or_else(|| anyhow!("text is required"))?;
                let cache = self.cache.as_ref().ok_or_else(|| anyhow!("drafts need the cache (~/.local/share/ttuyrmsh)"))?;
                let p = cache.add_private(&chat, "draft", text)?;
                Ok(json!({ "chat": chat, "draft": p.id, "sent": false, "note": "only the user sees it, in ttuyrmsh, and decides whether to send it" }))
            }
            "download_file" => {
                let chat = self.resolve(s("chat").ok_or_else(|| anyhow!("chat is required"))?).await?;
                let id = s("message_id").ok_or_else(|| anyhow!("message_id is required"))?;
                self.download(&chat, id, s("name")).await
            }
            "agenda" => self.agenda(args["days"].as_i64().unwrap_or(1).clamp(1, 31)).await,
            "create_event" => self.create_event(args).await,
            "event_action" => {
                let id = s("event_id").ok_or_else(|| anyhow!("event_id is required"))?;
                let action = s("action").ok_or_else(|| anyhow!("action is required"))?;
                let answer = match action {
                    "accept" => Some(calendar::Response::Accepted),
                    "tentative" => Some(calendar::Response::Tentative),
                    "decline" => Some(calendar::Response::Declined),
                    "delete" => None,
                    other => bail!("unknown action {other:?}"),
                };
                let t = self.outlook().await?;
                match answer {
                    Some(r) => calendar::respond(&self.http, &t, id, r, s("comment")).await?,
                    None if s("comment").is_some() => bail!("delete takes no comment"),
                    None => calendar::delete(&self.http, &t, id).await?,
                }
                Ok(json!({ "event_id": id, "done": action }))
            }
            "list_mail" => self.list_mail(s("folder"), args["unread_only"].as_bool().unwrap_or(false), n("limit", 20, 100) as usize).await,
            "read_mail" => self.read_mail(s("conversation").ok_or_else(|| anyhow!("conversation is required"))?).await,
            "search_mail" => {
                let t = self.outlook().await?;
                let found = mail::search(&self.http, &t, s("query").ok_or_else(|| anyhow!("query is required"))?, n("limit", 20, 50) as usize).await?;
                Ok(json!({ "mails": found.iter().map(mail_line).collect::<Vec<_>>() }))
            }
            "mail_action" => {
                let id = s("message_id").ok_or_else(|| anyhow!("message_id is required"))?.to_string();
                let action = s("action").ok_or_else(|| anyhow!("action is required"))?;
                let t = self.outlook().await?;
                let ids = [id.clone()];
                match action {
                    "read" | "unread" => mail::act(&self.http, &t, &ids, &mail::Act::Read(action == "read")).await?,
                    "flag" | "unflag" => mail::act(&self.http, &t, &ids, &mail::Act::Flag(action == "flag")).await?,
                    "archive" => mail::act(&self.http, &t, &ids, &mail::Act::Move("archive".into())).await?,
                    "delete" => mail::act(&self.http, &t, &ids, &mail::Act::Delete).await?,
                    "junk" | "not_junk" => mail::mark_junk(&self.http, &t, &id, action == "junk").await?,
                    "move" => {
                        let to = s("folder").ok_or_else(|| anyhow!("move needs folder"))?;
                        let f = self.folder(&t, to).await?;
                        mail::act(&self.http, &t, &ids, &mail::Act::Move(f.id)).await?
                    }
                    other => bail!("unknown action {other:?}"),
                }
                Ok(json!({ "message_id": id, "done": action }))
            }
            "list_tasks" => self.list_tasks(s("list"), n("limit", 30, 50) as usize).await,
            "read_task" => {
                let list = self.task_list(s("list").ok_or_else(|| anyhow!("list is required"))?)?;
                let key = s("key").ok_or_else(|| anyhow!("key is required"))?;
                self.read_task(&list, key).await
            }
            "task_action" => {
                let list = self.task_list(s("list").ok_or_else(|| anyhow!("list is required"))?)?;
                let key = s("key").ok_or_else(|| anyhow!("key is required"))?;
                let action = s("action").ok_or_else(|| anyhow!("action is required"))?;
                self.task_action(&list, key, action, s("text").unwrap_or(""), s("to")).await
            }
            "signatures" => {
                let t = self.outlook().await?;
                let l = signatures::list(&self.http, &t).await?;
                let mut all = Vec::new();
                for n in &l.names {
                    let html = signatures::html(&self.http, &t, n).await.ok().flatten().unwrap_or_default();
                    all.push(json!({ "name": n, "text": ttuyrmsh_core::tomd::to_markdown(&html).text.trim(), "pictures": html.matches("<img").count(), "new": l.new.as_ref() == Some(n), "reply": l.reply.as_ref() == Some(n) }));
                }
                Ok(json!({ "signatures": all, "new": l.new, "reply": l.reply }))
            }
            "signature_action" => {
                let action = s("action").ok_or_else(|| anyhow!("action is required"))?;
                let name = s("name").ok_or_else(|| anyhow!("name is required"))?.to_string();
                let t = self.outlook().await?;
                match action {
                    "save" => {
                        let html = match s("markdown") {
                            Some(md) if !md.trim().is_empty() => html::from_markdown(md),
                            _ => {
                                let card: signatures::Card = serde_json::from_value(args.get("card").cloned().unwrap_or(json!({})))?;
                                signatures::from_card(&card)
                            }
                        };
                        if html::to_plain(&html).trim().is_empty() {
                            bail!("give the signature's card or its markdown");
                        }
                        signatures::save(&self.http, &t, &name, &html).await?;
                        for (key, kind) in [("on_new", mail::Sign::New), ("on_reply", mail::Sign::Reply)] {
                            if args[key].as_bool() == Some(true) {
                                signatures::set_default(&self.http, &t, kind, Some(&name)).await?;
                            }
                        }
                    }
                    "delete" => signatures::delete(&self.http, &t, &name).await?,
                    "use_on_new" | "use_on_reply" => {
                        let kind = if action == "use_on_new" { mail::Sign::New } else { mail::Sign::Reply };
                        signatures::set_default(&self.http, &t, kind, (name != "none").then_some(name.as_str())).await?
                    }
                    other => bail!("unknown action {other:?}"),
                }
                Ok(json!({ "name": name, "done": action }))
            }
            "settings" => self.settings().await,
            "change_setting" => {
                let platform = s("platform").ok_or_else(|| anyhow!("platform is required"))?;
                let key = s("key").ok_or_else(|| anyhow!("key is required"))?;
                let value = args.get("value").cloned().ok_or_else(|| anyhow!("value is required"))?;
                self.change_setting(platform, key, value).await
            }
            "call_status" => call_status().await,
            "whoami" => {
                // what is known now; asked again (once a day) for the next time
                tokio::spawn(ttuyrmsh_core::update::check_daily());
                let u = ttuyrmsh_core::update::status();
                Ok(json!({
                    "name": self.session.display_name, "mri": self.session.me, "ttuyrmsh": u.current,
                    "new_version": u.new.map(|r| json!({ "version": r.version, "whats_new": r.page, "to_install": "the user runs: ttuyrmsh update" })),
                }))
            }
            _ => bail!("no tool {name}"),
        }
    }

    fn task_cache(&self) -> Result<std::sync::Arc<ttuyrmsh_core::cache::Cache>> {
        self.cache.clone().ok_or_else(|| anyhow!("task lists need the cache (~/.local/share/ttuyrmsh)"))
    }

    /// A task list by its name or id.
    fn task_list(&self, which: &str) -> Result<lists::WorkList> {
        let cache = self.task_cache()?;
        lists::find(&cache, which).ok_or_else(|| {
            let names: Vec<String> = lists::lists(&cache).into_iter().map(|l| l.name).collect();
            anyhow!("no task list called \"{which}\"; yours: {}", if names.is_empty() { "none (they are made in the GUI's Settings)".into() } else { names.join(", ") })
        })
    }

    /// Your task lists with their items, or one list's.
    async fn list_tasks(&mut self, list: Option<&str>, limit: usize) -> Result<Value> {
        let cache = self.task_cache()?;
        let lists = match list {
            Some(l) => vec![self.task_list(l)?],
            None => lists::lists(&cache),
        };
        let mut out = Vec::new();
        for l in lists {
            let items = match lists::items(&self.http, &cache, &l.id, limit).await {
                Ok((items, _)) => json!(items
                    .iter()
                    .map(|i| json!({ "key": i.key, "title": i.title, "status": i.status, "state": i.state, "who": i.who, "kind": i.kind, "updated": i.updated.to_rfc3339(), "url": i.url }))
                    .collect::<Vec<_>>()),
                Err(e) => json!({ "error": format!("{e:#}") }),
            };
            out.push(json!({ "list": l.name, "source": l.source, "items": items }));
        }
        Ok(json!({ "lists": out }))
    }

    /// One issue or pull request in full, its text as Markdown, and the
    /// moves it can make.
    async fn read_task(&mut self, list: &lists::WorkList, key: &str) -> Result<Value> {
        let cache = self.task_cache()?;
        let (d, _) = lists::item(&self.http, &cache, &list.id, key).await?;
        let md = |h: &str| ttuyrmsh_core::tomd::to_markdown(h).text.trim().to_string();
        let moves = lists::moves(&self.http, &cache, &list.id, key).await.unwrap_or_default();
        Ok(json!({
            "key": d.key, "title": d.title, "url": d.url, "status": d.status, "state": d.state, "kind": d.kind,
            "facts": d.facts.iter().map(|(k, v)| json!({ k: v })).collect::<Vec<_>>(),
            "text": md(&d.body_html),
            "links": d.links.iter().map(|l| json!({ "how": l.how, "key": l.key, "title": l.title, "state": l.state })).collect::<Vec<_>>(),
            "checks": d.checks.iter().map(|c| json!({ "name": c.name, "state": c.state })).collect::<Vec<_>>(),
            "reviews": d.reviews.iter().map(|r| json!({ "who": r.who, "state": r.state, "text": md(&r.html) })).collect::<Vec<_>>(),
            "files": d.files.iter().map(|f| json!({ "name": f.name, "status": f.status, "added": f.added, "removed": f.removed })).collect::<Vec<_>>(),
            "comments": d.comments.iter().map(|c| json!({ "who": c.who, "when": chrono::DateTime::<chrono::Utc>::from_timestamp_millis(c.ms).map(|t| t.to_rfc3339()), "text": md(&c.html) })).collect::<Vec<_>>(),
            // what happened to it besides the comments: labels, reviews asked, status changes...
            "history": d.events.iter().filter(|e| e.kind != "commented").map(|e| json!({ "what": e.kind, "who": e.who, "when": chrono::DateTime::<chrono::Utc>::from_timestamp_millis(e.ms).map(|t| t.to_rfc3339()), "details": e.extra })).collect::<Vec<_>>(),
            "commits": d.commits.iter().map(|c| json!({ "sha": c.sha, "message": c.message, "who": c.who })).collect::<Vec<_>>(),
            "moves": moves.iter().map(|m| json!({ "id": m.id, "name": m.name, "to": m.to })).collect::<Vec<_>>(),
        }))
    }

    /// comment, move (to: a move's id, name or where it goes), approve,
    /// request_changes, review (a review's comment).
    async fn task_action(&mut self, list: &lists::WorkList, key: &str, action: &str, text: &str, to: Option<&str>) -> Result<Value> {
        let cache = self.task_cache()?;
        let act = match action {
            "comment" => work::Act::Comment(text.to_string()),
            "approve" => work::Act::Review("APPROVE".into(), text.to_string()),
            "request_changes" => work::Act::Review("REQUEST_CHANGES".into(), text.to_string()),
            "review" => work::Act::Review("COMMENT".into(), text.to_string()),
            "move" => {
                let to = to.ok_or_else(|| anyhow!("move needs to: where (read_task lists the moves)"))?;
                let moves = lists::moves(&self.http, &cache, &list.id, key).await?;
                let want = fold(to);
                let m = moves
                    .iter()
                    .find(|m| m.id == to)
                    .or_else(|| moves.iter().find(|m| fold(&m.name) == want || fold(&m.to) == want))
                    .ok_or_else(|| anyhow!("no move \"{to}\" from here; these: {}", moves.iter().map(|m| format!("{} (→ {})", m.name, m.to)).collect::<Vec<_>>().join(", ")))?;
                work::Act::Move(m.id.clone())
            }
            other => bail!("unknown action {other:?}"),
        };
        lists::act(&self.http, &cache, &list.id, key, &act).await?;
        Ok(json!({ "list": list.name, "key": key, "done": action }))
    }

    /// An Outlook token, for mail and Outlook's settings.
    async fn outlook(&mut self) -> Result<String> {
        self.session.ensure_fresh(&self.http).await?;
        self.session.token_for(&self.http, mail::OUTLOOK_RESOURCE).await
    }

    /// A mail folder by Outlook's name for it ("inbox", "archive"…) or by
    /// its name, emoji and case aside (one match).
    async fn folder(&mut self, token: &str, name: &str) -> Result<mail::Folder> {
        let all = mail::folders(&self.http, token).await?;
        let want = fold(name.trim_start_matches(|c: char| !c.is_alphanumeric()));
        let plain = |f: &mail::Folder| fold(f.name.trim_start_matches(|c: char| !c.is_alphanumeric()).trim());
        if let Some(f) = all.iter().find(|f| f.well_known.as_deref() == Some(name)) {
            return Ok(f.clone());
        }
        // two of one name (Outlook's Archive and one of yours both "Arquivo
        // Morto"): the one with the mail
        if let Some(f) = all.iter().filter(|f| plain(f) == want).max_by_key(|f| f.total) {
            return Ok(f.clone());
        }
        let some: Vec<&mail::Folder> = all.iter().filter(|f| plain(f).contains(&want)).collect();
        match some.as_slice() {
            [f] => Ok((*f).clone()),
            [] => bail!("no mail folder called \"{name}\"; yours: {}", all.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")),
            many => bail!("\"{name}\" matches {} folders: {}", many.len(), many.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")),
        }
    }

    /// A folder's newest conversations (the inbox when none is said).
    async fn list_mail(&mut self, folder: Option<&str>, unread_only: bool, limit: usize) -> Result<Value> {
        let t = self.outlook().await?;
        let f = self.folder(&t, folder.unwrap_or("inbox")).await?;
        let me = mail::address(&t).unwrap_or_default();
        let mails = mail::messages(&self.http, &t, &f.id, (limit * 3).min(150), 0).await?;
        let threads: Vec<Value> = mail::threads(&mails, &me)
            .iter()
            .filter(|th| !unread_only || th.unread > 0)
            .take(limit)
            .map(|th| {
                json!({
                    "conversation": th.conversation, "subject": th.subject, "count": th.count, "unread": th.unread,
                    "people": th.people.iter().map(|p| if p.name.is_empty() { p.email.clone() } else { format!("{} <{}>", p.name, p.email) }).collect::<Vec<_>>(),
                    "last": mail_line(&th.last),
                })
            })
            .collect();
        Ok(json!({ "folder": f.name, "unread": f.unread, "total": f.total, "conversations": threads }))
    }

    /// A conversation's messages, oldest first, as Markdown: only what each
    /// added (the history it quotes left out). Reading does not mark it read.
    async fn read_mail(&mut self, conversation: &str) -> Result<Value> {
        let t = self.outlook().await?;
        let held = mail::thread(&self.http, &t, conversation).await?;
        let messages: Vec<Value> = held
            .iter()
            .map(|m| {
                let mut j = mail_line(m);
                j["to"] = json!(m.to.iter().map(|a| a.email.clone()).collect::<Vec<_>>());
                j["cc"] = json!(m.cc.iter().map(|a| a.email.clone()).collect::<Vec<_>>());
                j["text"] = json!(ttuyrmsh_core::tomd::to_markdown(&mail::without_tip(&m.html)).text.trim());
                j["files"] = json!(m.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
                j.as_object_mut().map(|o| o.remove("preview"));
                j
            })
            .collect();
        Ok(json!({ "conversation": conversation, "messages": messages }))
    }

    /// Teams' and Outlook's settings, as they are now.
    async fn settings(&mut self) -> Result<Value> {
        let teams = match self.client().await?.teams_settings().await {
            Ok(t) => serde_json::to_value(t)?,
            Err(e) => json!({ "error": format!("{e:#}") }),
        };
        let t = self.outlook().await?;
        let o = outlook_settings::read(&self.http, &t).await;
        Ok(json!({
            "teams": teams,
            "outlook": {
                "mail": o.mail, "calendar": o.calendar,
                "junk": o.junk.as_ref().map(|j| json!({ "enabled": j.enabled, "trusted_only": j.trusted_only, "contacts_trusted": j.contacts_trusted, "safe_senders": j.safe_senders.len(), "blocked_senders": j.blocked_senders.len() })),
                "auto_reply": o.auto_reply.as_ref().map(|a| json!({ "state": a.state, "outside": a.outside })),
                "rules": o.rules.as_ref().map(|r| r.iter().map(|x| json!({ "name": x.name, "on": x.enabled })).collect::<Vec<_>>()),
                "categories": o.categories.as_ref().map(|c| c.iter().map(|x| x.name.clone()).collect::<Vec<_>>()),
                "errors": o.errors,
            },
            "note": "change_setting changes one: Teams' by its key here (true/false, or for mentions and reactions banner, feed or off); Outlook's as part.field (mail.*, calendar.*, junk.enabled…)",
        }))
    }

    /// One setting, in Teams or Outlook itself.
    async fn change_setting(&mut self, platform: &str, key: &str, value: Value) -> Result<Value> {
        match platform {
            "teams" => {
                let c = self.client().await?;
                match &value {
                    Value::Bool(on) => c.set_teams_setting(key, *on).await?,
                    Value::String(choice) => c.set_teams_choice(key, choice).await?,
                    _ => bail!("a Teams setting is true/false, or a choice (banner, feed, off)"),
                }
            }
            "outlook" => {
                let (part, field) = key.split_once('.').ok_or_else(|| anyhow!("an Outlook key is part.field, as settings shows it (calendar.week_start)"))?;
                if part == "auto_reply" || field.ends_with("_senders") {
                    bail!("automatic replies and the sender lists are changed in the app, where their whole text and lists show");
                }
                let mut changes = serde_json::Map::new();
                changes.insert(field.to_string(), value.clone());
                let t = self.outlook().await?;
                outlook_settings::set(&self.http, &t, part, &changes).await?;
            }
            other => bail!("platform is teams or outlook, not {other:?}"),
        }
        Ok(json!({ "platform": platform, "key": key, "value": value, "changed": true }))
    }

    /// A chat by id, "me" / "notes", or part of its title (one match).
    async fn resolve(&mut self, chat: &str) -> Result<String> {
        if matches!(chat.to_lowercase().as_str(), "me" | "notes") {
            return Ok(NOTES_ID.to_string());
        }
        if chat.contains(':') {
            return Ok(chat.to_string());
        }
        let convs = self.conversations().await?;
        let want = fold(chat);
        let found: Vec<(String, String)> = convs.iter().map(|c| (c.id.clone(), self.title(c))).filter(|(_, t)| fold(t).contains(&want)).collect();
        match found.as_slice() {
            [(id, _)] => Ok(id.clone()),
            [] => bail!("no chat called \"{chat}\" (list_chats shows them)"),
            many => {
                // an exact title wins over partial ones
                if let Some((id, _)) = many.iter().find(|(_, t)| fold(t) == want) {
                    return Ok(id.clone());
                }
                let names: Vec<&str> = many.iter().take(8).map(|(_, t)| t.as_str()).collect();
                bail!("\"{chat}\" matches {} chats: {}; say which (or pass its id)", many.len(), names.join(", "))
            }
        }
    }

    async fn conversations(&mut self) -> Result<Vec<Conversation>> {
        let convs: Vec<Conversation> = self.client().await?.conversations().await?;
        let convs: Vec<Conversation> = convs.into_iter().filter(|c| !matches!(c.kind(), ConversationKind::System | ConversationKind::Channel)).collect();
        let me = self.session.me.clone();
        let wanted: Vec<String> = convs.iter().filter_map(|c| c.other_member(&me)).filter(|m| self.names.get(m).is_none()).collect();
        if !wanted.is_empty() {
            let _ = self.names.resolve(&self.http, &self.session, wanted.into_iter()).await;
        }
        let client = self.client().await?;
        let _ = self.names.resolve_groups(&self.http, &self.session, &client, &convs).await;
        Ok(convs)
    }

    async fn title_of(&mut self, chat: &str) -> Result<String> {
        let convs = self.conversations().await?;
        Ok(convs.iter().find(|c| c.id == chat).map(|c| self.title(c)).unwrap_or_default())
    }

    fn title(&self, c: &Conversation) -> String {
        c.title(&self.session.me, &self.names)
    }

    async fn list_chats(&mut self, query: Option<&str>, limit: usize) -> Result<Value> {
        let convs = self.conversations().await?;
        let want = query.map(fold);
        let me = self.session.me.clone();
        let list: Vec<Value> = convs
            .iter()
            .map(|c| (c, self.title(c)))
            .filter(|(_, t)| want.as_ref().is_none_or(|w| fold(t).contains(w)))
            .take(limit)
            .map(|(c, title)| {
                let last = c.last_message.as_ref().filter(|m| m.is_chat());
                json!({
                    "chat": c.id,
                    "title": title,
                    "kind": format!("{:?}", c.kind()).to_lowercase(),
                    "last_activity": c.last_activity(),
                    "last_message": last.map(|m| json!({
                        "from": if m.sender_mri() == Some(me.as_str()) { "me".to_string() } else { m.imdisplayname.clone().unwrap_or_default() },
                        "text": m.preview(),
                    })),
                })
            })
            .collect();
        Ok(json!(list))
    }

    fn message_json(&self, m: &Message) -> Value {
        let me = self.session.me.as_str();
        let content = m.card_html().or_else(|| m.content.clone()).unwrap_or_default();
        let (reply, body) = match html::split_reply(&content) {
            Some((q, rest)) => {
                // some clients write "Display Name": the person is in the MRI
                let from = match q.author_mri.as_deref() {
                    Some(mri) if html::placeholder_author(&q.author) && mri == me => "me".to_string(),
                    Some(mri) if html::placeholder_author(&q.author) => self.names.get(mri).unwrap_or("someone").to_string(),
                    _ => q.author,
                };
                (Some(json!({ "message_id": q.message_id, "from": from, "text": q.text })), rest)
            }
            None => (None, content),
        };
        json!({
            "id": m.id,
            "time": m.time(),
            "from": if m.sender_mri() == Some(me) { "me".to_string() } else { m.imdisplayname.clone().unwrap_or_default() },
            "from_mri": m.sender_mri(),
            "text": ttuyrmsh_core::tomd::to_markdown(&body).text.trim(),
            "reply_to": reply,
            "files": m.files().iter().map(|f| json!({ "name": f.name })).collect::<Vec<_>>(),
            "images": (1..=media::pictures(&body).len()).map(image_name).collect::<Vec<_>>(),
            "edited": m.is_edited(),
        })
    }

    async fn read_chat(&mut self, chat: &str, limit: u32) -> Result<Value> {
        let mut msgs = self.client().await?.messages(chat, limit).await?;
        msgs.retain(|m| m.is_chat());
        msgs.sort_by_key(|m| m.sort_key().0);
        Ok(json!({ "chat": chat, "messages": msgs.iter().map(|m| self.message_json(m)).collect::<Vec<_>>() }))
    }

    /// A chat's messages summarized by Claude Code (`claude -p`).
    async fn summarize(&mut self, chat: &str, span: ttuyrmsh_core::ai::Span) -> Result<Value> {
        // one page: the service gives at most 200
        let mut msgs = self.client().await?.messages(chat, 200).await?;
        msgs.retain(|m| m.is_chat());
        msgs.sort_by_key(|m| m.sort_key().0);
        let msgs = span.pick(&msgs, |m| m.time(), chrono::Utc::now());
        if msgs.is_empty() {
            return Ok(json!({ "chat": chat, "summary": "", "messages": 0 }));
        }
        let lines = msgs.iter().map(|m| {
            let j = self.message_json(m);
            (j["time"].as_str().unwrap_or("").to_string(), j["from"].as_str().unwrap_or("").to_string(), j["text"].as_str().unwrap_or("").to_string())
        });
        let transcript = ttuyrmsh_core::ai::transcript(lines);
        let title = self.title_of(chat).await.unwrap_or_default();
        let answer = ttuyrmsh_core::ai::ask(&ttuyrmsh_core::ai::summary_prompt(&title, &transcript), &ttuyrmsh_core::ai::Ask::default()).await?;
        Ok(json!({ "chat": chat, "summary": answer.text, "messages": msgs.len(), "covers": span.label(msgs.len()) }))
    }

    async fn search(&mut self, query: &str, chat: Option<&str>, limit: u32, server: bool) -> Result<Value> {
        let found: Vec<(String, Message)> = if server {
            self.session.ensure_fresh(&self.http).await?;
            search::messages(&self.http, &mut self.session, query, chat, 0, limit.min(25)).await?.messages
        } else {
            let cache = self.cache.clone().ok_or_else(|| anyhow!("no disk cache: pass server: true"))?;
            cache.search_in(query, chat, limit)?
        };
        Ok(json!(found.iter().map(|(c, m)| json!({ "chat": c, "message": self.message_json(m) })).collect::<Vec<_>>()))
    }

    async fn send(&mut self, chat: &str, text: &str, reply_to: Option<&str>) -> Result<Value> {
        let client = self.client().await?;
        let body = match reply_to {
            Some(id) => {
                let q = client.message(chat, id).await.context("the message to reply to")?;
                let quoted = q.content.clone().unwrap_or_default();
                let quoted = html::split_reply(&quoted).map_or(quoted.clone(), |(_, rest)| rest);
                html::reply_html(id, q.sender_mri().unwrap_or(""), q.imdisplayname.as_deref().unwrap_or(""), &quoted, text)
            }
            None => html::from_markdown(text),
        };
        let sent = client.send_with_properties(chat, &body, &self.session.display_name, &new_client_message_id(), json!({})).await?;
        Ok(json!({ "chat": chat, "message_id": sent }))
    }

    async fn download(&mut self, chat: &str, id: &str, name: Option<&str>) -> Result<Value> {
        let m = self.client().await?.message(chat, id).await?;
        let files = m.files();
        // a picture in the text: by the name message_json gives it, or when
        // there is nothing else
        let content = m.card_html().or_else(|| m.content.clone()).unwrap_or_default();
        let body = html::split_reply(&content).map_or(content, |(_, rest)| rest);
        let pictures = media::pictures(&body);
        let at = match name {
            Some(n) if files.iter().any(|f| f.name == n) => None,
            Some(n) => (0..pictures.len()).find(|i| image_name(i + 1) == n),
            None => (files.is_empty() && !pictures.is_empty()).then_some(0),
        };
        if let Some(i) = at {
            self.session.ensure_fresh(&self.http).await?;
            let kept = media::fetch_original(&self.http, &self.session, &pictures[i]).await?;
            let ext = kept.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
            let path = share::save(&share::downloads_dir()?, &format!("teams-{id}-{}.{ext}", i + 1), &std::fs::read(&kept)?)?;
            return Ok(json!({ "path": path.display().to_string(), "name": image_name(i + 1) }));
        }
        let f = match name {
            Some(n) => files.iter().find(|f| f.name == n),
            None => files.first(),
        }
        .ok_or_else(|| anyhow!("that message has no such file"))?;
        let url = f.url.clone().ok_or_else(|| anyhow!("{} has no address", f.name))?;
        let token = self.session.token_for(&self.http, share::GRAPH_RESOURCE).await?;
        let path = share::download(&self.http, &token, &url, &f.name, &share::downloads_dir()?).await?;
        Ok(json!({ "path": path.display().to_string(), "name": f.name }))
    }

    async fn agenda(&mut self, days: i64) -> Result<Value> {
        self.session.ensure_fresh(&self.http).await?;
        let token = self.session.token_for(&self.http, calendar::RESOURCE).await?;
        let now = chrono::Utc::now();
        let found = calendar::events(&self.http, &token, now - chrono::Duration::hours(12), now + chrono::Duration::days(days)).await?;
        let list: Vec<Value> = found
            .iter()
            .filter(|(e, _)| e.end > now && !e.cancelled)
            .map(|(e, raw)| {
                json!({
                    "event_id": e.id, "series_id": raw["seriesMasterId"], "subject": e.subject, "start": e.start.to_rfc3339(), "end": e.end.to_rfc3339(), "all_day": e.all_day,
                    "response": e.response.as_str(), "organizer": e.organizer, "location": e.location, "recurring": e.recurring,
                    "attendees": e.guests.iter().map(|g| json!({ "name": g.name, "email": g.email, "response": g.response })).collect::<Vec<_>>(),
                    "join_url": e.join_url, "chat": e.chat,
                })
            })
            .collect();
        Ok(json!(list))
    }

    /// A new event; people may be named, when only one person has the name.
    async fn create_event(&mut self, args: &Value) -> Result<Value> {
        let mut new: calendar::NewEvent = serde_json::from_value(args.clone()).context("the event")?;
        for list in [&mut new.attendees, &mut new.optional] {
            for who in list.iter_mut().filter(|w| !w.contains('@')) {
                *who = self.address_of(who).await?;
            }
        }
        self.session.ensure_fresh(&self.http).await?;
        let token = self.session.token_for(&self.http, share::GRAPH_RESOURCE).await?;
        let (e, _) = calendar::create(&self.http, &token, &new).await?;
        Ok(json!({
            "event_id": e.id, "subject": e.subject, "start": e.start.to_rfc3339(), "end": e.end.to_rfc3339(), "all_day": e.all_day, "recurring": e.recurring,
            "invited": e.guests.iter().map(|g| g.email.as_str()).collect::<Vec<_>>(), "location": e.location, "join_url": e.join_url, "chat": e.chat, "web_link": e.web_link,
        }))
    }

    /// The address of the one person with this name; never a guess, since
    /// an invitation goes to it.
    async fn address_of(&mut self, name: &str) -> Result<String> {
        let t = self.outlook().await?;
        let want = fold(name.trim());
        let found = mail::people(&self.http, &t, name.trim()).await?;
        let mut all: Vec<&mail::Address> = found.iter().filter(|a| fold(&a.name).contains(&want)).collect();
        if all.iter().any(|a| fold(&a.name) == want) {
            all.retain(|a| fold(&a.name) == want);
        }
        all.dedup_by(|a, b| a.email.eq_ignore_ascii_case(&b.email));
        match all.as_slice() {
            [a] => Ok(a.email.clone()),
            [] => bail!("no one called \"{name}\" found: give the e-mail address"),
            many => bail!("\"{name}\" may be {}: give the address", many.iter().map(|a| format!("{} <{}>", a.name, a.email)).collect::<Vec<_>>().join(", ")),
        }
    }
}

/// Lowercase, accents off: "Reunião" finds "reuniao".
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
            c => c,
        })
        .collect()
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// Structured content must be an object.
fn wrap(v: Value) -> Value {
    if v.is_object() { v } else { json!({ "result": v }) }
}

/// A message, short: for lists.
fn mail_line(m: &mail::Mail) -> Value {
    json!({
        "message_id": m.id, "conversation": m.conversation, "subject": m.subject,
        "from": if m.from.name.is_empty() { m.from.email.clone() } else { format!("{} <{}>", m.from.name, m.from.email) },
        "time": m.received.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string(),
        "read": m.read, "flagged": m.flagged, "attachments": m.attachments, "preview": m.preview,
    })
}

/// Asked of our own program (`call --check --json`), a process of its own:
/// the media stack never loads here. A build without calls has no `call`.
async fn call_status() -> Result<Value> {
    let exe = std::env::current_exe()?;
    let out = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(["call", "--check", "--json"]).stdin(std::process::Stdio::null());
        ttuyrmsh_core::system::no_window(&mut cmd).output()
    })
    .await??;
    let mut v: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| json!({ "calls": false, "why": String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or_default() }));
    v["running"] = ttuyrmsh_core::callstatus::read().map_or(Value::Null, |r| {
        json!({
            "in_since": r.since_ms.and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis).map(|t| t.to_rfc3339()),
            "joining": r.since_ms.is_none().then_some(r.step),
            "you": { "microphone": !r.muted, "camera": r.camera, "sharing_screen": r.sharing },
            "people": r.people.iter().map(|p| json!({ "name": p.name, "camera": p.camera, "camera_shown": p.shown, "sharing_screen": p.screen })).collect::<Vec<_>>(),
            "cameras_on": r.people.iter().filter(|p| p.camera).count(),
            "lobby": r.lobby,
        })
    });
    Ok(v)
}

/// What the `n`th picture in a message's text is called, from 1.
fn image_name(n: usize) -> String {
    format!("image-{n}")
}

fn tools() -> Value {
    let chat = json!({ "type": "string", "description": "a chat id, \"me\" for your own Notes chat, or part of the chat's title" });
    json!([
        { "name": "list_chats", "description": "Your Teams chats, most recent first: id, title, kind and the last message.",
          "inputSchema": { "type": "object", "properties": { "query": { "type": "string", "description": "only chats whose title has this" }, "limit": { "type": "integer", "default": 30 } } } },
        { "name": "read_chat", "description": "The latest messages of a chat, oldest first, as Markdown (with ids, senders, replies, and the names of files and images: download_file gets them).",
          "inputSchema": { "type": "object", "properties": { "chat": chat, "limit": { "type": "integer", "default": 30 } }, "required": ["chat"] } },
        { "name": "search_messages", "description": "Find messages by their words: in the local cache (fast), or with server: true in Teams' own search (also what was never downloaded).",
          "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "chat": chat, "limit": { "type": "integer", "default": 20 }, "server": { "type": "boolean", "default": false } }, "required": ["query"] } },
        { "name": "send_message", "description": "Send a message (Markdown) to a chat, optionally as a reply to one of its messages. The people in the chat see it.",
          "inputSchema": { "type": "object", "properties": { "chat": chat, "text": { "type": "string" }, "reply_to": { "type": "string", "description": "the id of the message to reply to" } }, "required": ["chat", "text"] } },
        { "name": "react", "description": "React to a message (like, heart, laugh, surprised, sad, angry, or any emoji); remove: true takes it back.",
          "inputSchema": { "type": "object", "properties": { "chat": chat, "message_id": { "type": "string" }, "reaction": { "type": "string", "default": "like" }, "remove": { "type": "boolean", "default": false } }, "required": ["chat", "message_id"] } },
        { "name": "summarize_chat", "description": "A summary of a chat by Claude: what was discussed and decided, what is open, what was asked of you. The last N messages (default 80) or the last N hours.",
          "inputSchema": { "type": "object", "properties": { "chat": chat, "messages": { "type": "integer" }, "hours": { "type": "integer" } }, "required": ["chat"] } },
        { "name": "save_draft", "description": "Propose a reply (Markdown) in a chat without sending it: the user sees it in ttuyrmsh, only on this computer, and sends it, changes it or drops it.",
          "inputSchema": { "type": "object", "properties": { "chat": chat, "text": { "type": "string" } }, "required": ["chat", "text"] } },
        { "name": "download_file", "description": "Download a file attached to a message, or an image in its text, into the Downloads folder; answers its path, to read it from disk.",
          "inputSchema": { "type": "object", "properties": { "chat": chat, "message_id": { "type": "string" }, "name": { "type": "string", "description": "which of its files or images (image-1…), when the message has several" } }, "required": ["chat", "message_id"] } },
        { "name": "agenda", "description": "Your calendar from now on: each event's id, times, people and their answers, join link and chat id.",
          "inputSchema": { "type": "object", "properties": { "days": { "type": "integer", "default": 1 } } } },
        { "name": "create_event", "description": "Make an event in the user's Outlook calendar: a time of their own, or a meeting (its people get the invitation by e-mail at once). Can have a Teams link, a place, a description, a reminder, and repeat.",
          "inputSchema": { "type": "object", "properties": {
            "subject": { "type": "string" },
            "start": { "type": "string", "description": "the user's local time, 2026-12-30T14:00 (or with an offset); a day alone, 2026-12-30, when all_day" },
            "end": { "type": "string", "description": "as start; when all_day, its last day" },
            "minutes": { "type": "integer", "description": "instead of end: how long it takes (30 when neither is given)" },
            "all_day": { "type": "boolean", "default": false },
            "attendees": { "type": "array", "items": { "type": "string" }, "description": "e-mail addresses, or a name only one person has" },
            "optional": { "type": "array", "items": { "type": "string" }, "description": "people invited as optional" },
            "teams": { "type": "boolean", "default": false, "description": "a Teams meeting, with its link" },
            "location": { "type": "string" },
            "description": { "type": "string", "description": "Markdown" },
            "repeat": { "type": "object", "properties": {
              "every": { "type": "string", "enum": ["day", "weekday", "week", "month", "year"], "description": "weekday: Monday to Friday" },
              "interval": { "type": "integer", "default": 1, "description": "2 with week: every other week" },
              "days": { "type": "array", "items": { "type": "string", "enum": ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"] }, "description": "with week: on which days (the start's when left out)" },
              "until": { "type": "string", "description": "the last day, 2027-03-31; for ever when left out" } }, "required": ["every"] },
            "show_as": { "type": "string", "enum": ["free", "tentative", "busy", "oof", "workingElsewhere"], "description": "busy when left out (free when all_day)" },
            "reminder": { "type": "integer", "description": "minutes before; -1 for none; Outlook's own when left out" },
            "private": { "type": "boolean", "default": false } }, "required": ["subject", "start"] } },
        { "name": "event_action", "description": "Answer an invitation (accept, tentative, decline: the organizer is told, with the comment if any), or delete an event: a meeting the user organizes is cancelled for everyone in it. An event_id of agenda is one day of a series; its series_id (or the id create_event gives) is the whole series.",
          "inputSchema": { "type": "object", "properties": { "event_id": { "type": "string", "description": "agenda's event_id, or series_id for the whole series" }, "action": { "type": "string", "enum": ["accept", "tentative", "decline", "delete"] }, "comment": { "type": "string", "description": "to the organizer, with an answer" } }, "required": ["event_id", "action"] } },
        { "name": "list_mail", "description": "Your Outlook mail: a folder's newest conversations (the inbox when none is said), with who wrote, how many unread and the last message.",
          "inputSchema": { "type": "object", "properties": { "folder": { "type": "string", "description": "a folder's name, or inbox, archive, sentitems, junkemail, deleteditems" }, "unread_only": { "type": "boolean", "default": false }, "limit": { "type": "integer", "default": 20 } } } },
        { "name": "read_mail", "description": "A mail conversation's messages, oldest first, as Markdown (only what each added; the quoted history left out). Does not mark them read.",
          "inputSchema": { "type": "object", "properties": { "conversation": { "type": "string", "description": "the conversation id list_mail or search_mail gives" } }, "required": ["conversation"] } },
        { "name": "search_mail", "description": "Find e-mails by their words, with Outlook's own search.",
          "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "limit": { "type": "integer", "default": 20 } }, "required": ["query"] } },
        { "name": "mail_action", "description": "Do something to one e-mail, in Outlook: read, unread, flag, unflag, archive, delete (to Deleted Items), junk (to Junk Email), not_junk (back to the Inbox), or move (to folder).",
          "inputSchema": { "type": "object", "properties": { "message_id": { "type": "string" }, "action": { "type": "string", "enum": ["read", "unread", "flag", "unflag", "archive", "delete", "junk", "not_junk", "move"] }, "folder": { "type": "string", "description": "for move: the folder's name" } }, "required": ["message_id", "action"] } },
        { "name": "list_tasks", "description": "Your task lists (Jira issues, GitHub issues and pull requests, each list a filter made in ttuyrmsh's GUI) and their items: key, title, status, who, when.",
          "inputSchema": { "type": "object", "properties": { "list": { "type": "string", "description": "one list, by its name; all when left out" }, "limit": { "type": "integer", "default": 30 } } } },
        { "name": "read_task", "description": "One issue or pull request in full: facts, text and comments as Markdown, links, checks, reviews, files, its history and commits, and the moves it can make now.",
          "inputSchema": { "type": "object", "properties": { "list": { "type": "string", "description": "the list it is in, by name" }, "key": { "type": "string", "description": "ABC-12 or owner/repo#34" } }, "required": ["list", "key"] } },
        { "name": "task_action", "description": "Act on an issue or pull request, in Jira or GitHub (the people on it see it): comment, move (Jira's transition, GitHub's close or reopen), approve, request_changes or review (a pull request's review with a comment).",
          "inputSchema": { "type": "object", "properties": { "list": { "type": "string" }, "key": { "type": "string" }, "action": { "type": "string", "enum": ["comment", "move", "approve", "request_changes", "review"] }, "text": { "type": "string", "description": "the comment (Jira's wiki markup, GitHub's Markdown); needed by comment, request_changes and review" }, "to": { "type": "string", "description": "for move: the move's name, id, or where it goes (read_task lists them)" } }, "required": ["list", "key", "action"] } },
        { "name": "signatures", "description": "The user's Outlook signatures (the same in Outlook web, Windows and Mac, and on mail sent from ttuyrmsh): each one's text as Markdown, and which goes on new mail and on replies.",
          "inputSchema": { "type": "object", "properties": {} } },
        { "name": "signature_action", "description": "Change the user's Outlook signatures, in Outlook: save (make one, or replace the one of that name, from a card or from Markdown), delete, use_on_new or use_on_reply (name \"none\" for none).",
          "inputSchema": { "type": "object", "properties": {
            "action": { "type": "string", "enum": ["save", "delete", "use_on_new", "use_on_reply"] },
            "name": { "type": "string", "description": "the signature's name in Outlook (no commas)" },
            "card": { "type": "object", "description": "for save: what it says; empty fields are left out", "properties": { "name": { "type": "string" }, "role": { "type": "string" }, "company": { "type": "string" }, "phone": { "type": "string" }, "email": { "type": "string" }, "site": { "type": "string" }, "extra": { "type": "string", "description": "more lines (an address, a note)" }, "color": { "type": "string", "description": "#rrggbb of the name" } } },
            "markdown": { "type": "string", "description": "for save, instead of card: the signature as Markdown" },
            "on_new": { "type": "boolean", "description": "for save: put it on new mail" },
            "on_reply": { "type": "boolean", "description": "for save: put it on replies and forwards" } }, "required": ["action", "name"] } },
        { "name": "settings", "description": "The user's Teams and Outlook settings as they are now: notifications, read receipts, where chats open; mail reading, calendar, invitations, junk, automatic replies, rules, categories.",
          "inputSchema": { "type": "object", "properties": {} } },
        { "name": "change_setting", "description": "Change one Teams or Outlook setting, in Teams or Outlook itself (the user's account): the key as settings shows it, Outlook's as part.field.",
          "inputSchema": { "type": "object", "properties": { "platform": { "type": "string", "enum": ["teams", "outlook"] }, "key": { "type": "string", "description": "Teams: read_receipts, mute_all, last_read, mentions…; Outlook: calendar.week_start, mail.focused_inbox, junk.enabled…" }, "value": { "description": "true/false, a number, or a choice" } }, "required": ["platform", "key", "value"] } },
        { "name": "call_status", "description": "The call running now (a meeting, or a 1:1 with someone), if one is: since when, who is in it, whose cameras are on (nine are shown at once), who shares a screen, who waits in the lobby; and whether calls can run on this computer (microphones and speakers found). Calls nobody.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "whoami", "description": "Who is logged in; ttuyrmsh's version, and a newer one if it is out.", "inputSchema": { "type": "object", "properties": {} } },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_have_schemas_and_names_fold() {
        let t = tools();
        let names: Vec<&str> = t.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            ["list_chats", "read_chat", "search_messages", "send_message", "react", "summarize_chat", "save_draft", "download_file", "agenda", "create_event", "event_action", "list_mail", "read_mail", "search_mail", "mail_action", "list_tasks", "read_task", "task_action", "signatures", "signature_action", "settings", "change_setting", "call_status", "whoami"]
        );
        assert!(t.as_array().unwrap().iter().all(|x| x["inputSchema"]["type"] == "object"));
        assert_eq!(fold("Reunião Ação"), "reuniao acao");
        assert_eq!(wrap(json!([1])), json!({ "result": [1] }));
    }
}
