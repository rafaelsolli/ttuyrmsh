//! ttuyrmsh-cli: the `ttuyrmsh` binary. Commands for scripts (`send`,
//! `read`, `search`, `login`…); `mcp` runs ttuyrmsh-mcp's server and no
//! command at all ttuyrmsh-tui's terminal app.

use std::io::{self, BufRead, Write};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use ttuyrmsh_core::reqwest::Client;
use ttuyrmsh_core::chatsvc::{
    http_client, new_client_message_id, ChatClient, ConversationKind, NOTES_ID,
};
use ttuyrmsh_core::session::{self, Session};
use ttuyrmsh_core::profiles::{self, Names};
use ttuyrmsh_core::sync::{ChatSync, Event};
use ttuyrmsh_core::{auth, browser, html};

mod inventory;
mod tasks;

/// `ttuyrmsh update`.
async fn update(check: bool, auto: Option<String>, file: Option<std::path::PathBuf>) -> Result<()> {
    use ttuyrmsh_core::update as up;
    if let Some(a) = auto {
        up::set_auto(a == "on")?;
        println!("{}", if a == "on" { "looks for new versions once a day" } else { "looks for new versions only when you ask" });
        return Ok(());
    }
    if let Some(f) = file {
        tokio::task::spawn_blocking(move || up::install_file(&f, up::Ask::Terminal, false)).await??;
        println!("installed");
        return Ok(());
    }
    let s = up::check().await?;
    let Some(r) = s.new else {
        println!("ttuyrmsh {} is the latest version", s.current);
        return Ok(());
    };
    println!("ttuyrmsh {} is out (this is {}) · {}", r.version, s.current, r.page);
    if check {
        std::process::exit(10);
    }
    if !s.installs {
        println!("this copy was not installed from a download: get the new one at {}, or build it", up::PAGE);
        return Ok(());
    }
    let tty = io::IsTerminal::is_terminal(&io::stderr());
    up::install(&r, up::Ask::Terminal, false, |p| {
        if tty {
            eprint!("\rdownloading {p}%{}", if p == 100 { "\n" } else { "" });
        }
    })
    .await?;
    println!("installed: what is open now is still {}, open it again", s.current);
    Ok(())
}

/// `ttuyrmsh signatures`.
async fn signatures(
    http: &Client,
    show: Option<String>,
    save: Option<(String, ttuyrmsh_core::signatures::Card, Option<std::path::PathBuf>, Option<std::path::PathBuf>)>,
    delete: Option<String>,
    on_new: Option<String>,
    on_reply: Option<String>,
) -> Result<()> {
    use ttuyrmsh_core::{mail::Sign, signatures as sg};
    let mut session = Session::load()?;
    session.ensure_fresh(http).await?;
    let t = session.token_for(http, ttuyrmsh_core::mail::OUTLOOK_RESOURCE).await?;
    if let Some((name, mut card, logo, html_file)) = save {
        let html = match html_file {
            Some(f) => std::fs::read_to_string(&f).with_context(|| format!("reading {}", f.display()))?,
            None => {
                if let Some(f) = logo {
                    use base64::Engine;
                    let bytes = std::fs::read(&f).with_context(|| format!("reading {}", f.display()))?;
                    if bytes.len() > 200_000 {
                        bail!("pick a logo under 200 KB: it goes in every e-mail");
                    }
                    let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("png").to_lowercase();
                    let mime = match ext.as_str() {
                        "jpg" | "jpeg" => "image/jpeg",
                        "gif" => "image/gif",
                        _ => "image/png",
                    };
                    card.logo = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
                }
                sg::from_card(&card)
            }
        };
        if html::to_plain(&html).trim().is_empty() && !html.contains("<img") {
            bail!("say what it says: --name, --role, --company… or --html");
        }
        sg::save(http, &t, &name, &html).await?;
        println!("saved “{name}” in Outlook");
    }
    if let Some(name) = delete {
        sg::delete(http, &t, &name).await?;
        println!("deleted “{name}”");
    }
    for (kind, to) in [(Sign::New, on_new), (Sign::Reply, on_reply)] {
        if let Some(n) = to {
            sg::set_default(http, &t, kind, (n != "none").then_some(n.as_str())).await?;
            }
    }
    if let Some(name) = show {
        let h = sg::html(http, &t, &name).await?.ok_or_else(|| anyhow!("no signature called “{name}”"))?;
        println!("{}", html::to_plain(&h).trim());
        return Ok(());
    }
    let l = sg::list(http, &t).await?;
    if l.names.is_empty() {
        println!("no signatures yet (ttuyrmsh signatures --save Work --name … --role …)");
    }
    for n in &l.names {
        let mut on = Vec::new();
        if l.new.as_ref() == Some(n) {
            on.push("new mail");
        }
        if l.reply.as_ref() == Some(n) {
            on.push("replies");
        }
        println!("{n}{}", if on.is_empty() { String::new() } else { format!("  (on {})", on.join(" and ")) });
    }
    Ok(())
}

use ttuyrmsh_tui::util::{self, desktop_notify, fit, kind_tag, short_time};

#[derive(Parser)]
#[command(name = "ttuyrmsh", version, about = "Minimal Microsoft Teams chat client (unofficial)")]
struct Cli {
    /// No desktop notifications in the TUI
    #[arg(long)]
    no_notify: bool,

    /// How notification cards are grouped: grouped (one card per chat with
    /// the latest messages), latest (one card per chat, newest message only)
    /// or separate (one per message)
    #[arg(long, value_parser = ["grouped", "latest", "separate"], default_value = "grouped")]
    notify_style: String,

    /// Leave the mouse to the terminal (native text selection); F2 toggles it in the TUI
    #[arg(long, global = true)]
    no_mouse: bool,

    /// Show memory use (RSS and its peak) in the TUI's status line
    #[arg(long)]
    stats: bool,

    /// Don't download chat history in the background (for local search)
    #[arg(long)]
    no_backfill: bool,

    /// Image previews in the conversation, from Teams' reduced images, in
    /// terminals that draw images (kitty, WezTerm, Ghostty, foot, Konsole,
    /// iTerm2…); a few MB more. `--previews=halfblocks` draws them with
    /// colored blocks anywhere (coarse)
    #[arg(long, num_args = 0..=1, default_missing_value = "auto", value_parser = ["auto", "halfblocks"])]
    previews: Option<String>,
    /// Without a command, ttuyrmsh opens the terminal UI
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Log in through your browser (or, with --device, with a code on any device)
    Login {
        /// Tenant id or domain; "organizations" works for most work accounts
        #[arg(long, default_value = "organizations")]
        tenant: String,
        /// Paste the redirect URL by hand instead of driving a local Chrome
        #[arg(long)]
        manual: bool,
        /// No browser here: open a page on any device (a phone will do) and
        /// type the code shown. For SSH and machines without a desktop
        #[arg(long, conflicts_with = "manual")]
        device: bool,
    },
    /// Forget the stored session
    Logout,
    /// Show who is logged in and where
    Whoami,
    /// Install the new version of ttuyrmsh, if one is out (both programs)
    Update {
        /// Only say whether one is out (exit code 10 if so)
        #[arg(long)]
        check: bool,
        /// Ask for new versions by itself once a day: on or off
        #[arg(long, value_name = "on|off", value_parser = ["on", "off"], conflicts_with = "check")]
        auto: Option<String>,
        /// A package already downloaded, instead (checks no sum)
        #[arg(long, hide = true, conflicts_with_all = ["check", "auto"])]
        file: Option<std::path::PathBuf>,
    },
    /// List chats (1:1, group, meeting), most recent first
    Chats {
        /// Also show channels and system threads
        #[arg(long)]
        all: bool,
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
    },
    /// Print the latest messages of a chat (number from `chats`, `me`, or a conversation id)
    Read {
        chat: String,
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: u32,
    },
    /// Calls: to someone, from someone, a meeting, or Teams' test call (a bot records you and plays it back)
    #[cfg(feature = "calls")]
    Call {
        /// Call the test bot
        #[arg(long, conflicts_with = "meeting")]
        test: bool,
        /// Call someone, sound only (it rings on their Teams at once): your 1:1 chat with them (number from `chats`, or id), or their id ("8:orgid:…")
        #[arg(long, conflicts_with_all = ["test", "meeting"])]
        to: Option<String>,
        /// Wait for someone to call you: Enter answers, d and Enter declines, Ctrl+C lets it ring elsewhere
        #[arg(long, conflicts_with_all = ["test", "meeting", "to"])]
        wait: bool,
        /// For another program (the GUI, the TUI): take the ring it got from the push (its details, JSON, in the first line of stdin), and wait for "answer" or "decline"
        #[arg(long, requires = "events", conflicts_with_all = ["test", "meeting", "to", "wait"])]
        ring: bool,
        /// Only see that calls can run here (the media stack, microphones, speakers, cameras): calls nobody, needs no sign-in
        #[arg(long, conflicts_with_all = ["test", "meeting"])]
        check: bool,
        /// Who is in the call running now (in the app, the terminal or here), whose cameras are on, who waits in the lobby
        #[arg(long, conflicts_with_all = ["test", "meeting", "check"])]
        status: bool,
        /// With --check or --status: as JSON
        #[arg(long)]
        json: bool,
        /// Join a meeting: its join link, or its chat (number from `chats`, or id). You only listen, unless --mic
        #[arg(long)]
        meeting: Option<String>,
        /// Join the meeting with the microphone on
        #[arg(long, requires = "meeting")]
        mic: bool,
        /// Send a soft tone instead of the microphone, and play nothing
        #[arg(long, conflicts_with = "mic")]
        tone: bool,
        /// Take the others' cameras too (in a meeting or a 1:1); --video-shot keeps their pictures
        #[arg(long, conflicts_with_all = ["test", "check", "status"])]
        video: bool,
        /// With --video: write the last picture of each camera beside this file (<name>-<line>.ppm), every two seconds
        #[arg(long, requires = "video")]
        video_shot: Option<std::path::PathBuf>,
        /// With --video: send a moving test picture as our camera (a test: the camera stays shut)
        #[arg(long, requires = "video")]
        test_picture: bool,
        /// With --video: send our webcam (this one: its name, its number, or its path on Linux; bare, the first)
        #[arg(long, requires = "video", num_args = 0..=1, default_missing_value = "")]
        camera: Option<String>,
        /// With --camera or --test-picture: join with it off (c and Enter, or "camera" with --events, turns it on)
        #[arg(long, requires = "video")]
        camera_off: bool,
        /// For another program (the GUI): what happens as JSON lines on stdout; asks as lines on stdin (mute, camera, screen, share screen|window [number], devices, microphone|speaker|webcam <name>, admit, look <who>, answer, decline, hangup; its end hangs up)
        #[arg(long)]
        events: bool,
        /// Seconds to stay once the call connects [default: 50 (the bot plays you back from about 25 on), 4 hours in a meeting]
        #[arg(long)]
        seconds: Option<u64>,
        /// Write what happens to this file, without names, ids or links (safe to pass on)
        #[arg(long)]
        log: Option<std::path::PathBuf>,
    },
    /// Follow new messages live (Ctrl+C to stop)
    Watch {
        /// Seconds between checks while push is unavailable (with push, news shows at once)
        #[arg(long, default_value_t = 5)]
        interval: u64,
        /// Also replay messages from the last N minutes
        #[arg(long, default_value_t = 0)]
        since_minutes: u64,
        /// Desktop notifications (notify-send) for messages from others
        #[arg(long)]
        notify: bool,
    },
    /// Join a meeting chat's meeting, or open any chat in Teams web
    Open { chat: String },
    /// Download every chat's history into the cache, at the TUI's gentle pace (resumable; Ctrl+C to stop)
    Backfill,
    /// Count message types and fields in recent chats (no text, names or links: safe to share)
    Inventory {
        /// How many recent chats to look at
        #[arg(long, default_value_t = 30)]
        chats: usize,
        /// Messages per chat (the latest page)
        #[arg(short = 'n', long, default_value_t = 200)]
        limit: u32,
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Count the people of your recent 1:1 chats by presence (no names)
    Presence,
    /// An MCP server over stdio, for Claude Code and other agents
    /// (`claude mcp add ttuyrmsh -- ttuyrmsh mcp`)
    Mcp,
    /// Your e-mail as conversations: the newest threads of a folder; with
    /// --watch, new mail as it comes (Outlook web's channel)
    Mail {
        /// The folder: inbox, sentitems, archive… or a folder's id
        #[arg(long, default_value = "inbox")]
        folder: String,
        /// How many messages to read
        #[arg(long, default_value_t = 50)]
        top: usize,
        /// Stay and print new mail as it comes
        #[arg(long)]
        watch: bool,
        /// Print the Nth thread of the list (1 is the newest), each message
        /// with only what it added; it stays unread
        #[arg(long)]
        open: Option<usize>,
        /// With --open: do this to that thread instead: read, unread, flag,
        /// unflag, archive, delete, or move:<folder>
        #[arg(long = "do", requires = "open")]
        act: Option<String>,
        /// With --open: answer that thread's newest message, to all, with
        /// this text (Outlook's history goes below it)
        #[arg(long, requires = "open")]
        reply: Option<String>,
        /// With --open: forward its newest message to this address (with
        /// --reply's text on top, if given)
        #[arg(long, requires = "open")]
        forward: Option<String>,
        /// List the threads with these words, in any folder, instead
        #[arg(long)]
        search: Option<String>,
        /// Write a new e-mail to this address instead (with --subject and --text)
        #[arg(long, requires = "subject")]
        new: Option<String>,
        #[arg(long)]
        subject: Option<String>,
        #[arg(long)]
        text: Option<String>,
        /// Print your Outlook signature (for new mail, and for answers)
        #[arg(long)]
        signature: bool,
    },
    /// Your task lists (Jira, GitHub issues and pull requests; made in the
    /// GUI's Settings): each list's items, or one item in full and what to
    /// do to it
    Tasks {
        /// One list, by its name (all when left out)
        list: Option<String>,
        /// An item of that list (ABC-12, owner/repo#34): printed in full
        key: Option<String>,
        /// Comment on it (Jira's wiki markup, GitHub's Markdown)
        #[arg(long, requires = "key")]
        comment: Option<String>,
        /// Move it: a move's name, id or where it goes (printed with the item)
        #[arg(long = "move", requires = "key")]
        to: Option<String>,
        /// Approve the pull request (with --say's text, if given)
        #[arg(long, requires = "key")]
        approve: bool,
        /// Ask the pull request for changes: what to change
        #[arg(long, requires = "key")]
        request_changes: Option<String>,
        /// With --approve: the review's text
        #[arg(long)]
        say: Option<String>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Your Outlook signatures (the same in Outlook web, Windows and Mac):
    /// which there are and which go on new mail and on replies; with
    /// --save, one made from what the other options say (or --html)
    Signatures {
        /// Print this one's text
        #[arg(long)]
        show: Option<String>,
        /// Make (or replace) the signature of this name, from --name,
        /// --role… or from --html
        #[arg(long)]
        save: Option<String>,
        #[arg(long, requires = "save")]
        name: Option<String>,
        #[arg(long, requires = "save")]
        role: Option<String>,
        #[arg(long, requires = "save")]
        company: Option<String>,
        #[arg(long, requires = "save")]
        phone: Option<String>,
        #[arg(long, requires = "save")]
        email: Option<String>,
        #[arg(long, requires = "save")]
        site: Option<String>,
        /// More lines (an address, a note)
        #[arg(long, requires = "save")]
        extra: Option<String>,
        /// The colour of the name, #rrggbb
        #[arg(long, requires = "save")]
        color: Option<String>,
        /// A picture under it (a logo): a PNG, JPEG or GIF file
        #[arg(long, requires = "save")]
        logo: Option<std::path::PathBuf>,
        /// The signature as an HTML file, instead of the card
        #[arg(long, requires = "save")]
        html: Option<std::path::PathBuf>,
        /// Delete the signature of this name
        #[arg(long)]
        delete: Option<String>,
        /// Put this one on new mail ("none" for none)
        #[arg(long)]
        on_new: Option<String>,
        /// Put this one on replies and forwards ("none" for none)
        #[arg(long)]
        on_reply: Option<String>,
    },
    /// Spotify: what plays, and its controls (they need Premium)
    Spotify {
        #[command(subcommand)]
        what: Option<Spotify>,
    },
    /// Your calendar from now on: what is next, with join links
    Agenda {
        /// How many days ahead
        #[arg(long, default_value_t = 1)]
        days: i64,
        /// Print the events as JSON (for agents: what is next and its link)
        #[arg(long)]
        json: bool,
    },
    /// Your saved messages, the latest saved first
    Saved {
        /// Only those with a due date (set in the TUI's Saved, with t), by
        /// date: overdue first
        #[arg(long)]
        due: bool,
        #[arg(long)]
        json: bool,
    },
    /// Find messages in the local cache (every word, accents ignored), or
    /// with --server in Teams' own search (what was never downloaded too)
    Search {
        #[arg(long, default_value_t = 30)]
        limit: u32,
        /// Ask Teams' search instead of the cache
        #[arg(long)]
        server: bool,
        #[arg(required = true, trailing_var_arg = true)]
        words: Vec<String>,
    },
    /// Send a text message to a chat (prints the new message's id)
    Send {
        chat: String,
        /// Attach a file; repeat for more. Images show in the message; other
        /// files go to your OneDrive, readable by the people in the chat (as Teams does)
        #[arg(long = "file", short = 'f')]
        files: Vec<std::path::PathBuf>,
        /// Leave it to Teams' scheduled send: "10:00", "amanhã 9h",
        /// "fri 14:00", "+2h" (prints the scheduled message's id)
        #[arg(long)]
        at: Option<String>,
        #[arg(trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Messages waiting in Teams' scheduled send, soonest first
    Scheduled {
        /// Cancel one (its id from this list or from `send --at`)
        #[arg(long)]
        cancel: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Replace the text of one of your messages (id from `send` or `read`)
    Edit {
        chat: String,
        message: String,
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Delete one of your messages
    Delete { chat: String, message: String },
    /// Find people in your organization by name, or by e-mail address
    People {
        query: String,
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum Spotify {
    /// What plays now (also with no command)
    Status,
    /// Connect your account, with the Client ID of an app you make at
    /// developer.spotify.com/dashboard (redirect URI http://127.0.0.1:8898/callback)
    Login { client_id: String },
    /// Forget the account here
    Logout,
    Play,
    Pause,
    Next,
    Previous,
    /// The volume, 0 to 100
    Volume {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
    },
}

/// `ttuyrmsh spotify`.
async fn spotify(http: &Client, what: Spotify) -> Result<()> {
    use ttuyrmsh_spotify::{self as sp, music};
    let cache = ttuyrmsh_core::cache::Cache::open_default()?;
    let act = match what {
        Spotify::Login { client_id } => {
            let login = sp::Login::start(&client_id).await?;
            println!("say yes in the browser; if it doesn't open: {}", login.url);
            let _ = ttuyrmsh_core::system::open_url(&login.url);
            println!("connected: {}", music::finish(http, &cache, &client_id, login).await?);
            return Ok(());
        }
        Spotify::Logout => {
            music::forget(&cache)?;
            println!("forgotten here; to take the access back: https://www.spotify.com/account/apps");
            return Ok(());
        }
        Spotify::Status => {
            match music::playing(http, &cache).await? {
                Some(p) => {
                    let song = p.item.map_or("something Spotify doesn't name".into(), |i| if i.by.is_empty() { i.name } else { format!("{} · {}", i.name, i.by) });
                    println!("{} {song} ({})", if p.playing { "playing:" } else { "paused:" }, p.device.name);
                }
                None => println!("nothing playing"),
            }
            return Ok(());
        }
        Spotify::Play => sp::Act::Play,
        Spotify::Pause => sp::Act::Pause,
        Spotify::Next => sp::Act::Next,
        Spotify::Previous => sp::Act::Previous,
        Spotify::Volume { percent } => sp::Act::Volume { percent },
    };
    // the music would outlive this command, with nothing to stop its player
    ttuyrmsh_spotify::player::not_here();
    music::act(http, &cache, &act).await
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    ttuyrmsh_core::notify::set_mode(ttuyrmsh_core::notify::Mode::parse(&cli.notify_style).unwrap_or_default());
    let http = http_client();
    let Some(cmd) = cli.cmd else {
        return ttuyrmsh_tui::run(http, !cli.no_notify, !cli.no_mouse, cli.stats, !cli.no_backfill, cli.previews.as_deref()).await;
    };
    match cmd {
        Cmd::Login { tenant, manual, device } => {
            if device {
                login_device(&http, &tenant).await
            } else {
                login(&http, &tenant, manual).await
            }
        }
        Cmd::Logout => {
            Session::delete()?;
            println!("session removed");
            Ok(())
        }
        Cmd::Spotify { what } => spotify(&http, what.unwrap_or(Spotify::Status)).await,
        Cmd::Update { check, auto, file } => update(check, auto, file).await,
        Cmd::Whoami => {
            let s = load(&http).await?;
            println!("{} ({})", s.display_name, s.me);
            println!("chat service: {}", s.chat_service);
            println!("region: {}", s.region.as_deref().unwrap_or("?"));
            Ok(())
        }
        Cmd::Chats { all, limit } => chats(&http, all, limit).await,
        Cmd::Read { chat, limit } => read(&http, &chat, limit).await,
        #[cfg(feature = "calls")]
        Cmd::Call { check: true, json, .. } => {
            let found = ttuyrmsh_call::check().await?;
            if json {
                println!("{}", serde_json::json!({ "calls": true, "microphones": found.microphones, "speakers": found.speakers, "cameras": found.cameras }));
                return Ok(());
            }
            let list = |names: &[String]| if names.is_empty() { "none found".to_string() } else { names.join(", ") };
            println!("calls can run here");
            println!("microphones: {}", list(&found.microphones));
            println!("speakers: {}", list(&found.speakers));
            println!("cameras: {}", list(&found.cameras));
            Ok(())
        }
        #[cfg(feature = "calls")]
        Cmd::Call { status: true, json, .. } => {
            let running = ttuyrmsh_core::callstatus::read();
            if json {
                println!("{}", serde_json::to_string(&running)?);
            } else {
                println!("{}", running.map_or("no call runs".into(), |r| call_words(&r)));
            }
            Ok(())
        }
        #[cfg(feature = "calls")]
        Cmd::Call { to: Some(who), tone, video, video_shot, test_picture, camera, camera_off, seconds, log, events, .. } => {
            let video = video_in(video, video_shot, test_picture, camera, camera_off, events);
            EVENTS.store(events, std::sync::atomic::Ordering::Relaxed);
            call_person(&http, &who, tone, video, seconds.unwrap_or(4 * 3600), log).await
        }
        #[cfg(feature = "calls")]
        Cmd::Call { wait, ring, tone, video, video_shot, test_picture, camera, camera_off, seconds, log, events, .. } if wait || ring => {
            let video = video_in(video, video_shot, test_picture, camera, camera_off, events);
            EVENTS.store(events, std::sync::atomic::Ordering::Relaxed);
            answer_call(&http, ring, tone, video, seconds.unwrap_or(4 * 3600), log).await
        }
        #[cfg(feature = "calls")]
        Cmd::Call { meeting: Some(m), mic, tone, video, video_shot, test_picture, camera, camera_off, seconds, log, events, .. } => {
            let video = video_in(video, video_shot, test_picture, camera, camera_off, events);
            EVENTS.store(events, std::sync::atomic::Ordering::Relaxed);
            call_meeting(&http, &m, mic, tone, video, seconds.unwrap_or(4 * 3600), log).await
        }
        #[cfg(feature = "calls")]
        Cmd::Call { test, tone, seconds, log, .. } => call(&http, test, tone, seconds.unwrap_or(50), log).await,
        Cmd::Watch {
            interval,
            since_minutes,
            notify,
        } => watch(&http, interval, since_minutes, notify).await,
        Cmd::Open { chat } => open(&http, &chat).await,
        Cmd::Send { chat, files, at: Some(at), text } if files.is_empty() => schedule(&http, &chat, &text.join(" "), &at).await,
        Cmd::Send { at: Some(_), .. } => bail!("--at sends text only (no --file)"),
        Cmd::Send { chat, files, at: None, text } => send(&http, &chat, &text.join(" "), &files).await,
        Cmd::Scheduled { cancel, json } => scheduled(&http, cancel.as_deref(), json).await,
        Cmd::Edit { chat, message, text } => edit(&http, &chat, &message, &text.join(" ")).await,
        Cmd::Delete { chat, message } => delete(&http, &chat, &message).await,
        Cmd::People { query, json } => people(&http, &query, json).await,
        Cmd::Backfill => backfill(&http).await,
        Cmd::Presence => presence(&http).await,
        Cmd::Agenda { days, json } => agenda(&http, days, json).await,
        Cmd::Signatures { show, save, name, role, company, phone, email, site, extra, color, logo, html, delete, on_new, on_reply } => {
            let card = ttuyrmsh_core::signatures::Card {
                name: name.unwrap_or_default(),
                role: role.unwrap_or_default(),
                company: company.unwrap_or_default(),
                phone: phone.unwrap_or_default(),
                email: email.unwrap_or_default(),
                site: site.unwrap_or_default(),
                extra: extra.unwrap_or_default(),
                color: color.unwrap_or_default(),
                logo: String::new(),
            };
            signatures(&http, show, save.map(|n| (n, card, logo, html)), delete, on_new, on_reply).await
        }
        Cmd::Tasks { list, key, comment, to, approve, request_changes, say, limit, json } => {
            let act = match (comment, to, approve, request_changes) {
                (Some(c), None, false, None) => Some(tasks::Do::Act(ttuyrmsh_work::Act::Comment(c))),
                (None, Some(t), false, None) => Some(tasks::Do::Move(t)),
                (None, None, true, None) => Some(tasks::Do::Act(ttuyrmsh_work::Act::Review("APPROVE".into(), say.unwrap_or_default()))),
                (None, None, false, Some(r)) => Some(tasks::Do::Act(ttuyrmsh_work::Act::Review("REQUEST_CHANGES".into(), r))),
                (None, None, false, None) => None,
                _ => anyhow::bail!("one thing at a time: --comment, --move, --approve or --request-changes"),
            };
            tasks::run(&http, list.as_deref(), key.as_deref(), act, limit, json).await
        }
        Cmd::Mail { folder, top, watch, open, act, reply, forward, search, new, subject, text, signature } => {
            if let Some(to) = new {
                return mail_new(&http, &to, &subject.unwrap_or_default(), &text.unwrap_or_default()).await;
            }
            mail(&http, &folder, top, watch, open, act, reply, forward, search, signature).await
        }
        Cmd::Saved { due, json } => saved(&http, due, json).await,
        Cmd::Mcp => ttuyrmsh_mcp::run(http).await,
        Cmd::Search { limit, server, words } => search(&http, &words.join(" "), limit, server).await,
        Cmd::Inventory { chats, limit, json } => inventory::run(&http, chats, limit, json).await,
    }
}

fn open_cache() -> Option<std::sync::Arc<ttuyrmsh_core::cache::Cache>> {
    ttuyrmsh_core::cache::open_or_warn()
}

/// A chat client that writes what it fetches to the disk cache.
fn client_for(http: &Client, s: &Session) -> ChatClient {
    let client = ChatClient::new(http.clone(), s);
    match open_cache() {
        Some(c) => client.with_cache(c),
        None => client,
    }
}

/// `ttuyrmsh backfill`: the TUI's background backfill, in the foreground.
async fn backfill(http: &Client) -> Result<()> {
    use ttuyrmsh_core::backfill;
    let cache = open_cache().ok_or_else(|| anyhow!("no disk cache to fill"))?;
    let mut s = load(http).await?;
    // the chat list first: the backfill works from the cached one
    client_for(http, &s).conversations().await?;
    let mut backoff = Duration::from_secs(30);
    loop {
        s.ensure_fresh(http).await?;
        let client = ChatClient::new(http.clone(), &s).with_cache(cache.clone());
        match backfill::step(&client, &cache).await {
            Ok(p) => {
                eprint!("\rhistory {}% ({}/{} chats complete)", p.percent(), p.done, p.total);
                if p.complete() {
                    eprintln!();
                    return Ok(());
                }
                backoff = Duration::from_secs(30);
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            Err(e) if backfill::is_throttle(&e) => {
                eprintln!("\nthe service asks to slow down; waiting {}s", backoff.as_secs());
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(600));
            }
            Err(e) => return Err(e),
        }
    }
}

pub(crate) async fn load(http: &Client) -> Result<Session> {
    let mut s = Session::load()?;
    s.ensure_fresh(http).await?;
    Ok(s)
}


async fn login(http: &Client, tenant: &str, manual: bool) -> Result<()> {
    let pkce = auth::Pkce::new();
    let url = auth::authorize_url(tenant, &pkce);
    let redirect = if manual {
        println!("1. Log in on the browser page that is opening (or open this URL yourself):\n\n{url}\n");
        println!("2. You will land on a blank page that redirects away after 3 seconds.");
        println!("   Copy its full URL (it contains `code=`) before that and paste it here:");
        util::open_url(&url);
        print!("> ");
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        line
    } else {
        println!("Log in on the browser window that is opening; it closes by itself when done.");
        browser::capture_redirect(&url, Duration::from_secs(600)).await?
    };
    let code = auth::extract_code(&redirect)?;
    let tokens = auth::redeem_code(http, tenant, &code, &pkce.verifier).await?;
    let s = Session::from_oauth(http, tenant, tokens).await?;
    s.save()?;
    println!("\nLogged in as {} ({})", s.display_name, s.me);
    Ok(())
}

async fn login_device(http: &Client, tenant: &str) -> Result<()> {
    let code = auth::device_code_start(http, tenant).await?;
    println!("On any device (your phone will do), open\n\n    {}\n\nand enter the code\n\n    {}\n", code.verification_uri, code.user_code);
    println!("Waiting for you to finish there (the code lasts {} minutes)…", code.expires_in / 60);
    let tokens = auth::device_code_wait(http, tenant, &code).await?;
    let s = Session::from_oauth(http, tenant, tokens).await?;
    s.save()?;
    println!("\nLogged in as {} ({})", s.display_name, s.me);
    Ok(())
}

fn last_list_path() -> Result<std::path::PathBuf> {
    Ok(session::cache_dir()?.join("last_chats.json"))
}

/// "3" -> id of the 3rd chat in the last `ttuyrmsh chats` output; "me" -> your
/// Notes chat; anything else is taken as a conversation id.
fn resolve_chat(arg: &str) -> Result<String> {
    if matches!(arg, "me" | "notes") {
        return Ok(NOTES_ID.to_string());
    }
    if let Ok(n) = arg.parse::<usize>() {
        let data = std::fs::read(last_list_path()?)
            .context("no previous `ttuyrmsh chats` listing to take numbers from")?;
        let ids: Vec<String> = serde_json::from_slice(&data)?;
        return ids
            .get(n.wrapping_sub(1))
            .cloned()
            .ok_or_else(|| anyhow!("no chat #{n} in the last listing"));
    }
    Ok(arg.to_string())
}

async fn presence(http: &Client) -> Result<()> {
    let mut s = load(http).await?;
    let client = client_for(http, &s);
    let mut mris: Vec<String> = client
        .conversations()
        .await?
        .iter()
        .filter(|c| c.kind() == ConversationKind::OneOnOne)
        .filter_map(|c| c.other_member(&s.me))
        .collect();
    mris.sort();
    mris.dedup();
    let mut counts = std::collections::BTreeMap::new();
    for batch in mris.chunks(100) {
        let found = ttuyrmsh_core::teams::presence(http, &mut s, batch).await?;
        for p in found.values() {
            let what = if p.out_of_office { format!("{} (out of office)", p.availability) } else { p.availability.clone() };
            *counts.entry(what).or_insert(0) += 1;
        }
        *counts.entry("(no answer)".to_string()).or_insert(0) += batch.len() - found.len();
    }
    println!("{} people", mris.len());
    for (what, n) in counts {
        println!("{n:5}  {what}");
    }
    Ok(())
}

async fn chats(http: &Client, all: bool, limit: usize) -> Result<()> {
    let s = load(http).await?;
    let client = client_for(http, &s);
    let convs: Vec<_> = client
        .conversations()
        .await?
        .into_iter()
        .filter(|c| {
            all || !matches!(c.kind(), ConversationKind::System | ConversationKind::Channel)
        })
        .take(limit)
        .collect();

    let mut names = Names::load();
    let wanted = convs.iter().filter_map(|c| c.other_member(&s.me));
    if let Err(e) = names.resolve(http, &s, wanted).await {
        eprintln!("warning: could not fetch names: {e:#}");
    }
    let _ = names.resolve_groups(http, &s, &client, &convs).await;

    let ids: Vec<&str> = convs.iter().map(|c| c.id.as_str()).collect();
    session::write_private(&last_list_path()?, &serde_json::to_vec(&ids)?)?;
    for (i, c) in convs.iter().enumerate() {
        let preview = c
            .last_message
            .as_ref()
            .filter(|m| m.is_chat())
            .map(|m| {
                let text = m.preview();
                let who = if m.sender_mri() == Some(s.me.as_str()) {
                    Some("you".to_string())
                } else if c.kind() != ConversationKind::OneOnOne {
                    m.imdisplayname
                        .as_deref()
                        .and_then(|n| n.split_whitespace().next())
                        .map(str::to_string)
                } else {
                    None
                };
                match who {
                    Some(w) => format!("{w}: {text}"),
                    None => text,
                }
            })
            .unwrap_or_default();
        println!(
            "{:>3}  {}  {:<11}  {}  {}",
            i + 1,
            kind_tag(c.kind()),
            short_time(c.last_activity()),
            fit(&c.title(&s.me, &names), 30),
            fit(&preview, 60).trim_end()
        );
    }
    Ok(())
}

async fn read(http: &Client, chat: &str, limit: u32) -> Result<()> {
    let s = load(http).await?;
    let id = resolve_chat(chat)?;
    let client = client_for(http, &s);
    let msgs = client.messages(&id, limit).await?;
    // quotes whose author is the "Display Name" placeholder: the names of their MRIs
    let mut names = Names::load();
    let quoted = msgs.iter().flat_map(|m| html::placeholder_quote_mris(m.content.as_deref().unwrap_or("")));
    let _ = names.resolve(http, &s, quoted.filter(|q| *q != s.me).collect::<Vec<_>>()).await;
    let name_of = |mri: &str| if mri == s.me { Some("me".to_string()) } else { names.get(mri).map(str::to_string) };
    for m in msgs {
        if !m.is_chat() {
            continue;
        }
        let who = if m.sender_mri() == Some(s.me.as_str()) {
            "me".to_string()
        } else {
            m.imdisplayname.clone().unwrap_or_else(|| "?".into())
        };
        let mut body = match m.card_html() {
            Some(card) => html::to_plain(&card),
            None => html::to_plain(&html::name_quote_authors(m.content.as_deref().unwrap_or(""), name_of)),
        };
        for f in m.files() {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(&format!("📎 {}", f.name));
        }
        println!("[{}] {}: {}", short_time(m.time()), who, body);
    }
    Ok(())
}

/// `people`: an address goes straight to its person, anything else to the
/// search of Teams' "new chat" box.
async fn people(http: &Client, query: &str, json: bool) -> Result<()> {
    let s = load(http).await?;
    let q = query.trim();
    let is_address = q.contains('@') && !q.contains(char::is_whitespace);
    let mut found = if is_address { profiles::fetch_by_email(http, &s, &[q.to_string()]).await? } else { Vec::new() };
    let via = if found.is_empty() {
        found = profiles::search(http, &s, q).await?;
        "search"
    } else {
        "address"
    };
    if json {
        let list: Vec<_> = found
            .iter()
            .map(|p| serde_json::json!({ "mri": p.mri, "name": p.display_name, "email": p.email, "title": p.job_title, "department": p.department, "via": via }))
            .collect();
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }
    if found.is_empty() {
        println!("nobody found");
    }
    for p in &found {
        let extra: Vec<&str> = [p.job_title.as_deref(), p.department.as_deref()].into_iter().flatten().filter(|x| !x.is_empty()).collect();
        println!(
            "{}  <{}>  {}{}",
            p.display_name.as_deref().unwrap_or("?"),
            p.email.as_deref().unwrap_or(""),
            p.mri,
            if extra.is_empty() { String::new() } else { format!("  ({})", extra.join(", ")) }
        );
    }
    Ok(())
}

async fn send(http: &Client, chat: &str, text: &str, files: &[std::path::PathBuf]) -> Result<()> {
    if text.trim().is_empty() && files.is_empty() {
        bail!("empty message");
    }
    let mut s = load(http).await?;
    let id = resolve_chat(chat)?;
    let mut body = if text.trim().is_empty() { String::new() } else { html::from_markdown(text) };
    let mut shared = Vec::new();
    let client = client_for(http, &s);
    let mut readers: Option<Vec<String>> = None;
    for f in files {
        let bytes = std::fs::read(f).with_context(|| format!("reading {}", f.display()))?;
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        if ttuyrmsh_core::upload::image_kind(&bytes).is_some() {
            body.push_str(&ttuyrmsh_core::upload::image(http, &s, &id, &name, bytes).await?);
        } else {
            // other files: your OneDrive, the people in the chat may read them
            if readers.is_none() {
                readers = Some(ttuyrmsh_core::share::readers(&client.thread_info(&id).await?.members, &s.me));
            }
            let token = s.token_for(http, ttuyrmsh_core::share::GRAPH_RESOURCE).await?;
            eprintln!("uploading {name}…");
            shared.push(ttuyrmsh_core::share::file(http, &token, &name, bytes, readers.as_deref().unwrap_or_default()).await?);
        }
    }
    let props = if shared.is_empty() {
        serde_json::json!({})
    } else {
        serde_json::json!({ "files": serde_json::Value::Array(shared).to_string() })
    };
    let sent = client.send_with_properties(&id, &body, &s.display_name, &new_client_message_id(), props).await?;
    match sent {
        Some(mid) => println!("sent (message {mid})"),
        None => println!("sent"),
    }
    Ok(())
}

/// `send --at`: the text to Teams' scheduled send.
async fn schedule(http: &Client, chat: &str, text: &str, at: &str) -> Result<()> {
    if text.trim().is_empty() {
        bail!("empty message");
    }
    let now = chrono::Local::now();
    let when = ttuyrmsh_core::due::parse_when(at, now.naive_local())
        .and_then(|t| t.and_local_timezone(chrono::Local).earliest())
        .ok_or_else(|| anyhow::anyhow!("\"{at}\" is not a time: 10:00, amanhã 9h, fri 14:00, 20/12 8:00, +2h"))?;
    let s = load(http).await?;
    let id = resolve_chat(chat)?;
    let client = client_for(http, &s);
    let draft = client.schedule(&id, &s.me, &s.display_name, &html::from_markdown(text), "[]", &new_client_message_id(), when.to_utc()).await?;
    println!("scheduled for {} (id {draft}; `ttuyrmsh scheduled --cancel {draft}` cancels it)", when.format("%a %d/%m %H:%M"));
    Ok(())
}

/// `ttuyrmsh scheduled [--cancel ID]`.
async fn scheduled(http: &Client, cancel: Option<&str>, json: bool) -> Result<()> {
    let s = load(http).await?;
    let client = client_for(http, &s);
    if let Some(id) = cancel {
        client.cancel_scheduled(id).await?;
        println!("cancelled: it will not be sent");
        return Ok(());
    }
    let list = client.scheduled().await?;
    if json {
        let out: Vec<serde_json::Value> = list.iter().map(|x| serde_json::json!({ "id": x.id, "chat": x.conv, "send_at": x.send_at.to_rfc3339(), "text": html::to_plain(&x.html) })).collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else if list.is_empty() {
        println!("nothing scheduled");
    } else {
        for x in &list {
            println!("{}  {}  {}", x.send_at.with_timezone(&chrono::Local).format("%a %d/%m %H:%M"), x.id, html::to_plain(&x.html).replace('\n', " "));
            println!("    {}", x.conv);
        }
    }
    Ok(())
}

async fn search(http: &Client, query: &str, limit: u32, server: bool) -> Result<()> {
    let cache = open_cache().ok_or_else(|| anyhow::anyhow!("the cache could not be opened"))?;
    let me = Session::load().map(|s| s.me).unwrap_or_default();
    let names = Names::load();
    let titles: std::collections::HashMap<String, String> = cache
        .conversations(5000)?
        .into_iter()
        .map(|c| (c.id.clone(), c.title(&me, &names)))
        .collect();
    let found = if server {
        let mut session = Session::load()?;
        session.ensure_fresh(http).await?;
        let mut found = Vec::new();
        while (found.len() as u32) < limit {
            let page = ttuyrmsh_core::search::messages(http, &mut session, query, None, found.len() as u32, (limit - found.len() as u32).min(25)).await?;
            let done = page.messages.is_empty() || (found.len() + page.messages.len()) as u64 >= page.total;
            found.extend(page.messages);
            if done {
                break;
            }
        }
        found
    } else {
        while cache.index_some(5000)? {}
        cache.search(query, limit)?
    };
    for (conv, m) in &found {
        let who = if m.sender_mri() == Some(me.as_str()) { "me".to_string() } else { m.imdisplayname.clone().unwrap_or_else(|| "?".into()) };
        let text: String = html::to_plain(m.content.as_deref().unwrap_or("")).split_whitespace().collect::<Vec<_>>().join(" ");
        let text: String = text.chars().take(160).collect();
        println!("[{}] {} · {}: {}", short_time(m.time()), titles.get(conv).map(String::as_str).unwrap_or("?"), who, text);
    }
    if found.is_empty() && server {
        println!("nothing found");
    } else if found.is_empty() {
        println!("nothing found (the cache has what the TUI and `backfill` downloaded; --server asks Teams)");
    }
    Ok(())
}

/// Your events from the start of today to `days` ahead (kept in the cache
/// for the TUI's agenda), as lines or JSON.
/// `ttuyrmsh saved [--due]`: Teams' saved messages, with our due dates.
async fn saved(http: &Client, only_due: bool, json: bool) -> Result<()> {
    use ttuyrmsh_core::due;
    let mut session = Session::load()?;
    session.ensure_fresh(http).await?;
    let client = client_for(http, &session);
    let names = Names::load();
    let dues: std::collections::HashMap<String, chrono::NaiveDate> = open_cache()
        .and_then(|c| c.own("due").ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, d)| Some((k, chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?)))
        .collect();
    let mut refs: Vec<(Option<chrono::NaiveDate>, ttuyrmsh_core::chatsvc::SavedRef)> =
        client.saved().await?.into_iter().map(|r| (dues.get(&due::key(&r.conversation, &r.message_id)).copied(), r)).collect();
    if only_due {
        refs.retain(|(d, _)| d.is_some());
        refs.sort_by_key(|(d, _)| *d);
    }
    let today = chrono::Local::now().date_naive();
    let mut out = Vec::new();
    for (d, r) in refs.iter().take(100) {
        let m = client.message(&r.conversation, &r.message_id).await.ok();
        let who = m.as_ref().and_then(|m| m.imdisplayname.clone().filter(|n| !n.is_empty()).or_else(|| m.sender_mri().and_then(|s| names.get(s)).map(str::to_string))).unwrap_or_default();
        let text = m.as_ref().map(|m| m.preview()).unwrap_or_default();
        let status = d.map(|d| due::status(d, today).1);
        if json {
            out.push(serde_json::json!({ "chat": r.conversation, "message_id": r.message_id, "from": who, "text": text, "due": d.map(|d| d.to_string()), "status": status }));
        } else {
            let lead = status.map(|s| format!("[{s}] ")).unwrap_or_default();
            println!("{lead}{who}: {}", text.replace('\n', " "));
            println!("    {} {}", r.conversation, r.message_id);
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else if refs.is_empty() {
        println!("{}", if only_due { "no saved message has a due date (set one in the TUI: Saved, t)" } else { "nothing saved" });
    }
    Ok(())
}

/// `mail --new ADDRESS --subject … --text …`
async fn mail_new(http: &Client, to: &str, subject: &str, text: &str) -> Result<()> {
    use ttuyrmsh_core::mail;
    let mut session = Session::load()?;
    session.ensure_fresh(http).await?;
    let token = session.token_for(http, mail::OUTLOOK_RESOURCE).await?;
    let html = text.lines().map(|l| format!("<div>{}</div>", html::escape(l))).collect::<String>();
    let to = [mail::Address { name: to.to_string(), email: to.to_string() }];
    let how = mail::Compose::New(subject.to_string());
    let outlook = session.token_for(http, mail::OUTLOOK_RESOURCE).await?;
    let mut parts = Vec::new();
    let html = mail::sign_into(http, &outlook, &html, &how, &mut parts).await;
    mail::send(http, &token, &how, &html, &to, &[], &[], parts).await?;
    println!("sent to {}", to[0].email);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn mail(http: &Client, folder: &str, top: usize, watch: bool, open: Option<usize>, act: Option<String>, reply: Option<String>, forward: Option<String>, search: Option<String>, signature: bool) -> Result<()> {
    use ttuyrmsh_core::mail;
    let mut session = Session::load()?;
    session.ensure_fresh(http).await?;
    let token = session.token_for(http, mail::OUTLOOK_RESOURCE).await?;
    let me = mail::address(&token).unwrap_or_default();
    if signature {
        let outlook = session.token_for(http, mail::OUTLOOK_RESOURCE).await?;
        for (kind, what) in [(mail::Sign::New, "new mail"), (mail::Sign::Reply, "answers")] {
            match mail::signature(http, &outlook, kind).await? {
                Some(s) => println!("— for {what}: {}\n{}\n", s.name, s.html),
                None => println!("— for {what}: none"),
            }
        }
        return Ok(());
    }
    let found = match &search {
        Some(q) => mail::search(http, &token, q, top).await?,
        None => mail::messages(http, &token, folder, top, 0).await?,
    };
    let threads = mail::threads(&found, &me);
    if let Some(n) = open {
        let t = threads.get(n.saturating_sub(1)).context("no such thread")?;
        if let Some(act) = act {
            let what = match act.as_str() {
                "read" => mail::Act::Read(true),
                "unread" => mail::Act::Read(false),
                "flag" => mail::Act::Flag(true),
                "unflag" => mail::Act::Flag(false),
                "archive" => mail::Act::Move("archive".into()),
                "delete" => mail::Act::Delete,
                a => mail::Act::Move(a.strip_prefix("move:").context("read, unread, flag, unflag, archive, delete or move:<folder>")?.to_string()),
            };
            let ids = mail::ids_in(http, &token, folder, &t.conversation).await?;
            mail::act(http, &token, &ids, &what).await?;
            println!("{act}: {} ({} message(s))", t.subject, ids.len());
            return Ok(());
        }
        if reply.is_some() || forward.is_some() {
            let held = mail::thread(http, &token, &t.conversation).await?;
            let last = held.last().context("an empty thread")?;
            let text = reply.unwrap_or_default();
            let html = text.lines().map(|l| format!("<div>{}</div>", html::escape(l))).collect::<String>();
            let (how, to, cc) = match &forward {
                Some(addr) => (mail::Compose::Forward(last.id.clone()), vec![mail::Address { name: addr.clone(), email: addr.clone() }], Vec::new()),
                None => {
                    let (to, cc) = mail::reply_all_people(last, &me);
                    (mail::Compose::ReplyAll(last.id.clone()), to, cc)
                }
            };
            let outlook = session.token_for(http, mail::OUTLOOK_RESOURCE).await?;
            let mut parts = Vec::new();
            let html = mail::sign_into(http, &outlook, &html, &how, &mut parts).await;
            mail::send(http, &token, &how, &html, &to, &cc, &[], parts).await?;
            let names = |l: &[mail::Address]| l.iter().map(|a| a.email.as_str()).collect::<Vec<_>>().join(", ");
            println!("sent to {}{}", names(&to), if cc.is_empty() { String::new() } else { format!(" (cc {})", names(&cc)) });
            return Ok(());
        }
        println!("{} ({} messages)", t.subject, t.count);
        for m in mail::with_history(mail::thread(http, &token, &t.conversation).await?) {
            let text = html::to_plain(&m.html);
            let quoted = if m.id.contains("#q") { " (quoted)" } else { "" };
            println!("\n{} · {}{quoted}\n{}", m.from.name, short_time(Some(&m.received.to_rfc3339())), text.trim());
            if m.html.contains("cid:") && quoted.is_empty() {
                let parts = mail::inline_parts(http, &token, &m.id).await?;
                let size: usize = parts.iter().map(|p| p.2.len()).sum();
                println!("[{} picture(s) sent with it, {} KB]", parts.len(), size.div_ceil(1024));
            }
        }
        return Ok(());
    }
    for t in threads {
        let who = t.people.first().map_or(t.last.from.name.as_str(), |p| p.name.as_str());
        let n = if t.count > 1 { format!(" ({})", t.count) } else { String::new() };
        println!(
            "{} {} {}{} · {}{}",
            if t.unread > 0 { "●" } else { " " },
            short_time(Some(&t.last.received.to_rfc3339())),
            fit(who, 24),
            n,
            fit(&t.subject, 60),
            if t.notice { "  [notice]" } else { "" },
        );
    }
    if !watch {
        return Ok(());
    }
    let inbox = mail::folders(http, &token).await?.into_iter().find(|f| f.well_known.as_deref() == Some("inbox")).map(|f| f.id).context("no inbox")?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session = std::sync::Arc::new(tokio::sync::Mutex::new(session));
    let h = http.clone();
    tokio::spawn(mail::keep_up(http.clone(), move || {
        let (h, s, inbox) = (h.clone(), session.clone(), inbox.clone());
        async move {
            let mut s = s.lock().await;
            s.ensure_fresh(&h).await?;
            Ok((s.token_for(&h, mail::OUTLOOK_RESOURCE).await?, inbox))
        }
    }, tx));
    let mut seen = std::collections::HashSet::new();
    while let Some(p) = rx.recv().await {
        match p {
            mail::MailPush::Up => eprintln!("listening for new mail…"),
            mail::MailPush::Down(why) => eprintln!("channel down ({why}); reconnecting"),
            mail::MailPush::Folder(..) => {}
            mail::MailPush::Row(m) => {
                if !m.read && seen.insert(m.id.clone()) {
                    println!("✉ {} · {} · {}", m.from.name, m.subject, fit(m.preview.lines().next().unwrap_or(""), 80));
                }
            }
        }
    }
    Ok(())
}

async fn agenda(http: &Client, days: i64, json: bool) -> Result<()> {
    use ttuyrmsh_core::calendar;
    let mut session = Session::load()?;
    session.ensure_fresh(http).await?;
    let token = session.token_for(http, calendar::RESOURCE).await?;
    let today = chrono::Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap().and_local_timezone(chrono::Local).unwrap().with_timezone(&chrono::Utc);
    let (from, to) = (today, today + chrono::Duration::days(days.max(1)));
    let found = calendar::events(http, &token, from, to).await?;
    if let Some(cache) = open_cache() {
        let rows: Vec<_> = found.iter().map(|(e, raw)| (e.id.clone(), e.start.timestamp_millis(), e.end.timestamp_millis(), raw.clone())).collect();
        let _ = cache.put_events(from.timestamp_millis(), to.timestamp_millis(), &rows);
    }
    let now = chrono::Utc::now();
    let events: Vec<&calendar::Event> = found.iter().map(|(e, _)| e).filter(|e| e.end > now && !e.cancelled).collect();
    if json {
        let out: Vec<serde_json::Value> = events
            .iter()
            .map(|e| {
                serde_json::json!({
                    "subject": e.subject, "start": e.start.to_rfc3339(), "end": e.end.to_rfc3339(), "all_day": e.all_day,
                    "response": e.response.as_str(), "show_as": e.show_as, "organizer": e.organizer, "location": e.location,
                    "join_url": e.join_url, "chat": e.chat, "id": e.id,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let mut day = None;
    for e in &events {
        let start = e.start.with_timezone(&chrono::Local);
        // an all-day event under way shows today
        let on = e.day().max(chrono::Local::now().date_naive());
        if day != Some(on) {
            day = Some(on);
            println!("{}", on.format("%a %d/%m"));
        }
        let when = if e.all_day { "all day    ".to_string() } else { format!("{}–{}", start.format("%H:%M"), e.end.with_timezone(&chrono::Local).format("%H:%M")) };
        let now_mark = if e.start <= now { "▶" } else { " " };
        println!(" {now_mark}{when} {} {}{}", e.response.mark(), e.subject, if e.organizer.is_empty() || e.response == calendar::Response::Organizer { String::new() } else { format!(" · {}", e.organizer) });
        if let Some(u) = &e.join_url {
            println!("              {u}");
        }
    }
    if events.is_empty() {
        println!("nothing on your calendar");
    }
    Ok(())
}

async fn edit(http: &Client, chat: &str, message: &str, text: &str) -> Result<()> {
    if text.trim().is_empty() {
        bail!("empty message: use `delete` to remove it");
    }
    let s = load(http).await?;
    let id = resolve_chat(chat)?;
    client_for(http, &s).edit(&id, message, &html::from_markdown(text), &s.display_name, "[]").await?;
    println!("edited");
    Ok(())
}

async fn delete(http: &Client, chat: &str, message: &str) -> Result<()> {
    let s = load(http).await?;
    let id = resolve_chat(chat)?;
    client_for(http, &s).delete(&id, message).await?;
    println!("deleted");
    Ok(())
}

#[cfg(feature = "calls")]
async fn call(http: &Client, test: bool, tone: bool, seconds: u64, log: Option<std::path::PathBuf>) -> Result<()> {
    let log = call_log(log)?;
    use ttuyrmsh_call::Source;
    if !test {
        anyhow::bail!("say which: ttuyrmsh call --to <chat>, --wait, --meeting <link or chat>, or --test");
    }
    let mut s = load(http).await?;
    s.ensure_fresh(http).await?;
    let ic3_token = s.token_for(http, ttuyrmsh_core::trouter::IC3_RESOURCE).await?;
    // our chat with the test bot, if there is one (Teams makes it on the first test call)
    let chat = ChatClient::new(http.clone(), &s);
    let mut echo_thread = None;
    for id in ttuyrmsh_call::echo_thread_ids(&s.me) {
        if chat.thread_info(&id).await.is_ok() {
            echo_thread = Some(id);
            break;
        }
    }
    if echo_thread.is_none() {
        eprintln!("· making your chat with the test bot (once, as Teams does)");
        chat.create_echo_chat(&s.me).await?;
        for id in ttuyrmsh_call::echo_thread_ids(&s.me) {
            if chat.thread_info(&id).await.is_ok() {
                echo_thread = Some(id);
                break;
            }
        }
    }
    let me = ttuyrmsh_call::Me { mri: s.me.clone(), display_name: s.display_name.clone(), skype_token: s.skype_token.clone(), ic3_token, echo_thread };
    let source = if tone { Source::Tone } else { Source::Device };
    eprintln!("test call (Enter: microphone on/off · Ctrl+C hangs up)");
    ttuyrmsh_call::test_call(http.clone(), me, source, Duration::from_secs(seconds), call_keys(), log, call_news).await
}

/// What `call` was asked about pictures: the others' in, and ours out.
#[cfg(feature = "calls")]
fn video_in(video: bool, shot: Option<std::path::PathBuf>, test_picture: bool, camera: Option<String>, camera_off: bool, events: bool) -> Option<ttuyrmsh_call::VideoIn> {
    let send = match (test_picture, camera) {
        (true, _) => Some(ttuyrmsh_call::VideoOut::Pattern),
        (false, Some(c)) => Some(ttuyrmsh_call::VideoOut::Camera((!c.is_empty()).then_some(c))),
        _ => None,
    };
    let pictures = events.then(|| -> ttuyrmsh_call::PictureSink {
        std::sync::Arc::new(|line: &str, jpeg: &[u8]| {
            use base64::Engine;
            let v = serde_json::json!({ "type": "picture", "line": line, "jpeg": base64::engine::general_purpose::STANDARD.encode(jpeg) });
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{v}");
            let _ = out.flush();
        })
    });
    video.then(|| ttuyrmsh_call::VideoIn { shot, send, camera_on: !camera_off, pictures })
}

#[cfg(feature = "calls")]
async fn call_meeting(http: &Client, which: &str, mic: bool, tone: bool, video: Option<ttuyrmsh_call::VideoIn>, seconds: u64, log: Option<std::path::PathBuf>) -> Result<()> {
    let log = call_log(log)?;
    use ttuyrmsh_call::{Meeting, Source};
    let mut s = load(http).await?;
    s.ensure_fresh(http).await?;
    let url = if which.starts_with("https://") {
        which.to_string()
    } else {
        ChatClient::new(http.clone(), &s).meeting_join_url(&resolve_chat(which)?).await?.context("this chat has no meeting")?
    };
    let meeting = Meeting::from_join_url(&url).context("not a meeting link I can read")?;
    let ic3_token = s.token_for(http, ttuyrmsh_core::trouter::IC3_RESOURCE).await?;
    let me = ttuyrmsh_call::Me { mri: s.me.clone(), display_name: s.display_name.clone(), skype_token: s.skype_token.clone(), ic3_token, echo_thread: None };
    let source = if tone { Source::Tone } else { Source::Device };
    eprintln!("meeting, microphone {} (Enter: on/off · a and Enter: let in who waits in the lobby · Ctrl+C leaves)", if mic { "ON" } else { "off" });
    ttuyrmsh_call::join_meeting(http.clone(), me, &meeting, source, !mic, video, Duration::from_secs(seconds), call_keys(), log, call_news).await
}

/// Who we are in a call, with fresh tokens.
#[cfg(feature = "calls")]
async fn call_me(http: &Client) -> Result<ttuyrmsh_call::Me> {
    let mut s = load(http).await?;
    s.ensure_fresh(http).await?;
    let ic3_token = s.token_for(http, ttuyrmsh_core::trouter::IC3_RESOURCE).await?;
    Ok(ttuyrmsh_call::Me { mri: s.me.clone(), display_name: s.display_name.clone(), skype_token: s.skype_token.clone(), ic3_token, echo_thread: None })
}

/// Whom `call --to` calls: the other one of a 1:1 chat, or an id as it is.
#[cfg(feature = "calls")]
fn callee(chat: &str, me: &str) -> Result<String> {
    if chat.starts_with("8:") {
        anyhow::ensure!(chat != me, "that is you");
        return Ok(chat.to_string());
    }
    let two = ttuyrmsh_core::chatsvc::one_on_one_members(chat).context("only a 1:1 chat can be called (a meeting: --meeting)")?;
    two.into_iter().find(|m| m != me).context("that is you")
}

#[cfg(feature = "calls")]
async fn call_person(http: &Client, which: &str, tone: bool, video: Option<ttuyrmsh_call::VideoIn>, seconds: u64, log: Option<std::path::PathBuf>) -> Result<()> {
    let log = call_log(log)?;
    let me = call_me(http).await?;
    let mri = callee(&resolve_chat(which)?, &me.mri)?;
    let name = Names::load().get(&mri).unwrap_or_default().to_string();
    let source = if tone { ttuyrmsh_call::Source::Tone } else { ttuyrmsh_call::Source::Device };
    eprintln!("calling {} (Enter: microphone on/off · Ctrl+C hangs up)", if name.is_empty() { &mri } else { &name });
    ttuyrmsh_call::call_person(http.clone(), me, &(mri.clone(), name.clone()), source, video, Duration::from_secs(seconds), call_keys(), log, call_news).await
}

/// A call to us: the one a program hands over (`given`), or the next one.
#[cfg(feature = "calls")]
async fn answer_call(http: &Client, given: bool, tone: bool, video: Option<ttuyrmsh_call::VideoIn>, seconds: u64, log: Option<std::path::PathBuf>) -> Result<()> {
    let log = call_log(log)?;
    let payload = if given {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        serde_json::from_str(&line).context("the ring's details")?
    } else {
        eprintln!("waiting for a call (Ctrl+C to stop)");
        let c = next_ring(http).await?;
        println!("📞 {} is calling you: Enter answers, d and Enter declines, Ctrl+C lets it ring elsewhere", if c.name.is_empty() { &c.from } else { &c.name });
        c.payload
    };
    let me = call_me(http).await?;
    let source = if tone { ttuyrmsh_call::Source::Tone } else { ttuyrmsh_call::Source::Device };
    ttuyrmsh_call::ring(http.clone(), me, &payload, source, video, Duration::from_secs(seconds), call_keys(), log, call_news).await
}

/// The next call that rings.
#[cfg(feature = "calls")]
async fn next_ring(http: &Client) -> Result<ttuyrmsh_core::trouter::IncomingCall> {
    use ttuyrmsh_core::trouter::{self, Push};
    let session = std::sync::Arc::new(tokio::sync::Mutex::new(load(http).await?));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let client = http.clone();
    let tokens = move || {
        let (session, http) = (session.clone(), client.clone());
        async move {
            let mut s = session.lock().await;
            s.ensure_fresh(&http).await?;
            let ic3 = s.token_for(&http, trouter::IC3_RESOURCE).await?;
            anyhow::Ok((s.skype_token.clone(), ic3))
        }
    };
    // its own endpoint: the TUI and the GUI keep their push
    let up = tokio::spawn(trouter::keep_up(http.clone(), trouter::endpoint_id("endpoint_id_wait"), tokens, tx, None));
    let ring = async {
        while let Some(p) = rx.recv().await {
            match p {
                Push::Up(_) => eprintln!("· connected"),
                Push::Down(why) => eprintln!("· push unavailable ({why}): trying again"),
                Push::Event(body) => {
                    if let Some(c) = trouter::incoming_call(&body) {
                        return Ok(c);
                    }
                }
            }
        }
        anyhow::bail!("the push connection ended")
    }
    .await;
    up.abort();
    ring
}

#[cfg(feature = "calls")]
fn call_log(path: Option<std::path::PathBuf>) -> Result<ttuyrmsh_call::Log> {
    path.map_or(Ok(ttuyrmsh_call::Log::default()), |p| ttuyrmsh_call::Log::to_file(&p))
}

/// `call --events`: for another program (the GUI), not a person.
#[cfg(feature = "calls")]
static EVENTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "calls")]
fn events() -> bool {
    EVENTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A program's pick of what to call with: "microphone <id>", "speaker <id>"
/// (alone, the system's), "webcam <id>", "show <file>" and "play <file>" (a
/// clip in the camera's or the microphone's place; alone, it stops), "share screen" or "share window",
/// with the number of the one where the system doesn't ask.
#[cfg(feature = "calls")]
fn picks(line: &str) -> Option<ttuyrmsh_call::Command> {
    use ttuyrmsh_call::{Command, Share};
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    Some(match word {
        "microphone" => Command::Microphone(rest.into()),
        "speaker" => Command::Speaker(rest.into()),
        "webcam" => Command::Camera(rest.into()),
        "mute-person" if !rest.is_empty() => Command::MutePerson(rest.into()),
        "react" => Command::React(rest.into()),
        "light" => Command::Light(rest == "on"),
        // "sizes 3=320 20=640": how wide each line is shown; the others are out of sight
        "sizes" => Command::Sizes(rest.split_whitespace().filter_map(|s| s.split_once('=')).filter_map(|(l, w)| Some((l.to_string(), w.parse().ok()?))).collect()),
        "show" => Command::Show((!rest.is_empty()).then(|| rest.into())),
        "play" => Command::Play((!rest.is_empty()).then(|| rest.into())),
        "share" => {
            let (kind, id) = rest.split_once(' ').unwrap_or((rest, ""));
            let id = if id.is_empty() { None } else { Some(id.parse().ok()?) };
            Command::Share(match kind {
                "screen" => Share::Screen(id),
                "window" => Share::Window(id),
                _ => return None,
            })
        }
        _ => return None,
    })
}

/// The keys of a call: Enter turns the microphone on and off, Ctrl+C hangs
/// up; with --events, a program's words instead.
#[cfg(feature = "calls")]
fn call_keys() -> ttuyrmsh_call::Commands {
    use ttuyrmsh_call::Command;
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let keys = tx.clone();
    if events() {
        // a program's asks, a word a line; its end (it closed, or died) hangs up
        std::thread::spawn(move || {
            for line in std::io::stdin().lines() {
                let Ok(line) = line else { break };
                let line = line.trim();
                let command = match line {
                    // whose camera is shown big (its mri; alone, nobody's)
                    _ if line == "look" || line.starts_with("look ") => Command::Look(line.get(5..).map(str::to_string)),
                    _ if picks(line).is_some() => picks(line).unwrap_or(Command::Devices),
                    "devices" => Command::Devices,
                    "mute" => Command::ToggleMute,
                    "sound" => Command::ToggleSound,
                    "hand" => Command::ToggleHand,
                    "admit" => Command::AdmitLobby,
                    "camera" => Command::ToggleCamera,
                    "screen" => Command::ToggleScreen,
                    "answer" => Command::Answer,
                    "decline" => Command::Decline,
                    "hangup" => Command::HangUp,
                    _ => continue,
                };
                if keys.send(command).is_err() {
                    return;
                }
            }
            let _ = keys.send(Command::HangUp);
        });
        return rx;
    }
    // a thread of its own: a read waiting for Enter must not hold the exit
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            // "a" and Enter: let in who waits in the lobby; "c": the camera; "s": share the screen; Enter alone: the microphone
            let command = match line.trim().to_ascii_lowercase().as_str() {
                "a" => Command::AdmitLobby,
                "c" => Command::ToggleCamera,
                "s" => Command::ToggleScreen,
                "d" => Command::Decline,
                _ => Command::ToggleMute,
            };
            if keys.send(command).is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        let _ = tx.send(Command::HangUp);
    });
    rx
}

/// A running call in words, for `call --status`.
#[cfg(feature = "calls")]
fn call_words(r: &ttuyrmsh_core::callstatus::Running) -> String {
    let name = |n: &str| if n.is_empty() { "a guest".to_string() } else { n.to_string() };
    let on = |b: bool| if b { "on" } else { "off" };
    let mut out = match r.since_ms {
        Some(ms) => format!("in a call for {} min", (chrono::Utc::now().timestamp_millis() - ms).max(0) / 60_000),
        None => format!("joining: {}", r.step),
    };
    out += &format!("\nyou: microphone {}, camera {}{}", on(!r.muted), on(r.camera), if r.sharing { ", sharing your screen" } else { "" });
    let cameras = r.people.iter().filter(|p| p.camera).count();
    out += &format!("\n{} other(s), {cameras} camera(s) on", r.people.len());
    for p in &r.people {
        let camera = match (p.camera, p.shown) {
            (true, true) => " · camera",
            (true, false) => " · camera (not shown: nine at most)",
            _ => "",
        };
        out += &format!("\n  {}{camera}{}", name(&p.name), if p.screen { " · sharing a screen" } else { "" });
    }
    if !r.lobby.is_empty() {
        out += &format!("\nin the lobby: {}", r.lobby.iter().map(|n| name(n)).collect::<Vec<_>>().join(", "));
    }
    out
}

/// Keeps the running call's file (`call --status`, the MCP server) as the
/// call goes: written when something changed, or to say it is still alive.
#[cfg(feature = "calls")]
fn keep_status(u: &ttuyrmsh_call::Update) {
    use ttuyrmsh_call::Update;
    use ttuyrmsh_core::callstatus::{self, Person, Running};
    static NOW: std::sync::Mutex<Option<Running>> = std::sync::Mutex::new(None);
    let Ok(mut now) = NOW.lock() else { return };
    let ms = chrono::Utc::now().timestamp_millis();
    let was = now.clone();
    let r = now.get_or_insert_with(Default::default);
    match u {
        Update::Ended(_) => {
            *now = None;
            return callstatus::clear();
        }
        Update::Step(s) if s == "in the meeting" || s == "in the call" => (r.since_ms, r.step) = (Some(ms), String::new()),
        Update::Step(s) if r.since_ms.is_none() => r.step = s.clone(),
        Update::Step(_) | Update::Devices(_) | Update::Sound(_) | Update::Hand(_) | Update::Speaking(_) | Update::Reaction(..) | Update::Playing { .. } => {}
        Update::Counts(_) => r.since_ms = r.since_ms.or(Some(ms)),
        Update::Muted(m) => r.muted = *m,
        Update::Camera(on) => r.camera = *on,
        Update::Screen(on) => r.sharing = *on,
        Update::Lobby(who) => r.lobby = who.iter().map(|(_, name)| name.clone()).collect(),
        Update::People(people) => r.people = people.iter().map(|p| Person { name: p.name.clone(), camera: p.camera, shown: p.line.is_some(), screen: p.screen.is_some() }).collect(),
    }
    if was.as_ref() != Some(r) || ms - r.renewed_ms > callstatus::RENEW_MS {
        r.renewed_ms = ms;
        let _ = callstatus::write(r);
    }
}

#[cfg(feature = "calls")]
fn call_news(u: ttuyrmsh_call::Update) {
    use ttuyrmsh_call::Update;
    keep_status(&u);
    if events() {
        let v = match u {
            Update::Step(s) => serde_json::json!({ "type": "step", "text": s }),
            Update::Counts(c) => serde_json::json!({ "type": "counts", "sent": c.packets_sent, "received": c.packets_received, "level": c.level_in }),
            Update::Muted(m) => serde_json::json!({ "type": "muted", "muted": m }),
            Update::Lobby(who) => {
                let (mris, names): (Vec<_>, Vec<_>) = who.into_iter().unzip();
                serde_json::json!({ "type": "lobby", "names": names, "mris": mris })
            }
            Update::Camera(on) => serde_json::json!({ "type": "camera", "on": on }),
            Update::Screen(on) => serde_json::json!({ "type": "screen", "on": on }),
            Update::People(people) => serde_json::json!({ "type": "people", "people": people.iter().map(|p| serde_json::json!({ "mri": p.mri, "name": p.name, "camera": p.camera, "line": p.line, "screen": p.screen, "muted": p.muted, "hand": p.hand, "spotlight": p.spotlight })).collect::<Vec<_>>() }),
            Update::Sound(on) => serde_json::json!({ "type": "sound", "on": on }),
            Update::Hand(up) => serde_json::json!({ "type": "hand", "up": up }),
            Update::Speaking(who) => serde_json::json!({ "type": "speaking", "who": who }),
            Update::Reaction(who, name) => serde_json::json!({ "type": "reaction", "who": who, "name": name }),
            Update::Devices(d) => {
                let of = |l: &[ttuyrmsh_call::Device]| l.iter().map(|d| serde_json::json!({ "id": d.id, "name": d.name })).collect::<Vec<_>>();
                // the numbers as text: a script's can't hold 64 bits
                let shown = |l: &[ttuyrmsh_call::Shareable]| l.iter().map(|s| serde_json::json!({ "id": s.id.to_string(), "name": s.title })).collect::<Vec<_>>();
                serde_json::json!({
                    "type": "devices",
                    "microphones": of(&d.microphones), "speakers": of(&d.speakers), "cameras": of(&d.cameras),
                    "microphone": d.microphone, "speaker": d.speaker, "camera": d.camera,
                    "picker": d.picker, "screens": shown(&d.screens), "windows": shown(&d.windows),
                })
            }
            Update::Playing { picture, sound } => serde_json::json!({ "type": "playing", "picture": picture, "sound": sound }),
            Update::Ended(why) => serde_json::json!({ "type": "ended", "why": why }),
        };
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
        return;
    }
    match u {
        Update::Step(s) => eprintln!("· {s}"),
        Update::Counts(c) => eprintln!(
            "  sent {} · received {} packets ({} KB) · level {:.2} · energy {:.3}{}",
            c.packets_sent,
            c.packets_received,
            c.bytes_received / 1024,
            c.level_in,
            c.energy_in,
            if c.video_frames > 0 { format!(" · {} video pictures", c.video_frames) } else { String::new() }
        ),
        Update::Muted(m) => eprintln!("· microphone {}", if m { "off" } else { "ON" }),
        Update::Lobby(names) if names.is_empty() => eprintln!("· nobody in the lobby now"),
        Update::Lobby(names) => eprintln!("· in the lobby: {} (a and Enter lets them in)", names.iter().map(|(_, n)| if n.is_empty() { "a guest" } else { n.as_str() }).collect::<Vec<_>>().join(", ")),
        Update::Camera(on) => eprintln!("· camera {}", if on { "ON" } else { "off" }),
        Update::Screen(on) => eprintln!("· screen {}", if on { "SHARED" } else { "not shared" }),
        Update::People(people) => eprintln!("· in the call: {}", people.iter().map(|p| format!("{}{}", if p.name.is_empty() { "a guest" } else { &p.name }, match (&p.line, &p.screen) { (_, Some(_)) => " (sharing a screen)", (Some(_), _) => " (camera)", _ => "" })).collect::<Vec<_>>().join(", ")),
        Update::Devices(_) | Update::Speaking(_) => {}
        Update::Sound(on) => eprintln!("· the call's sound {}", if on { "ON" } else { "off" }),
        Update::Hand(up) => eprintln!("· your hand is {}", if up { "UP" } else { "down" }),
        Update::Reaction(_, name) => eprintln!("· a reaction: {name}"),
        Update::Playing { picture, sound } => eprintln!("· your clips: {}", match (picture, sound) { (true, true) => "a film", (true, false) => "a picture", (false, true) => "a sound", _ => "none" }),
        Update::Ended(why) => eprintln!("call ended: {why}"),
    }
}

async fn watch(http: &Client, interval: u64, since_minutes: u64, notify: bool) -> Result<()> {
    use ttuyrmsh_core::trouter::{self, Push};
    let session = std::sync::Arc::new(tokio::sync::Mutex::new(load(http).await?));
    let me = session.lock().await.me.clone();
    let mut names = Names::load();
    let start = chrono::Utc::now().timestamp_millis() as u64 - since_minutes * 60_000;
    let mut sync = ChatSync::new(start);
    let base = Duration::from_secs(interval.max(1));
    let mut delay = base;
    eprintln!("watching for new messages (Ctrl+C to stop)");
    let cache = open_cache();

    // push wakes the loop as things happen; polling stays as a safety net
    let (ptx, mut prx) = tokio::sync::mpsc::unbounded_channel();
    let tokens = {
        let (session, http) = (session.clone(), http.clone());
        move || {
            let (session, http) = (session.clone(), http.clone());
            async move {
                let mut s = session.lock().await;
                s.ensure_fresh(&http).await?;
                let ic3 = s.token_for(&http, trouter::IC3_RESOURCE).await?;
                anyhow::Ok((s.skype_token.clone(), ic3))
            }
        }
    };
    // its own endpoint, so a TUI running at the same time keeps its push
    tokio::spawn(trouter::keep_up(http.clone(), trouter::endpoint_id("endpoint_id_watch"), tokens, ptx, None));
    let mut pushed: Option<bool> = None;
    let on_push = |p: Push, pushed: &mut Option<bool>| -> bool {
        match p {
            Push::Up(_) => {
                if *pushed != Some(true) {
                    eprintln!("push connected: new messages show as they arrive");
                }
                *pushed = Some(true);
                true
            }
            Push::Down(why) => {
                if *pushed != Some(false) {
                    eprintln!("push unavailable ({why}): checking every {}s", base.as_secs());
                }
                *pushed = Some(false);
                false
            }
            Push::Event(body) if trouter::incoming_call(&body).is_some() => {
                if let Some(c) = trouter::incoming_call(&body).filter(trouter::first_ring) {
                    let who = if c.name.is_empty() { c.from.clone() } else { c.name.clone() };
                    let kind = if c.video { "video call" } else { "call" };
                    println!("📞 {who} is calling you ({kind}): answer in ttuyrmsh or in Teams");
                    if notify {
                        ttuyrmsh_core::notify::desktop_alert(&format!("📞 {who} is calling you"), &format!("{kind} · answer in ttuyrmsh or in Teams"));
                    }
                }
                false
            }
            // typing is for the TUI
            Push::Event(body) => trouter::typing(&body).is_none() && ttuyrmsh_core::teams::presence_push(&body).is_none(),
        }
    };

    loop {
        let result = async {
            let client = {
                let mut s = session.lock().await;
                s.ensure_fresh(http).await?;
                ChatClient::new(http.clone(), &s)
            };
            let client = match &cache {
                Some(c) => client.with_cache(c.clone()),
                None => client,
            };
            sync.tick(&client).await
        }
        .await;
        match result {
            Ok(events) => {
                delay = base;
                // `watch` prints what arrives; changes to old messages and
                // reads elsewhere are for the TUI
                let events: Vec<_> = events
                    .into_iter()
                    .filter_map(|e| match e {
                        Event::NewMessage { conversation, message } if message.is_chat() => Some((conversation, message)),
                        _ => None,
                    })
                    .collect();
                let wanted: Vec<String> =
                    events.iter().filter_map(|(conversation, _)| conversation.other_member(&me)).collect();
                if !wanted.is_empty() {
                    let s = session.lock().await.clone();
                    let _ = names.resolve(http, &s, wanted).await;
                }
                let groups: Vec<_> = events.iter().map(|(c, _)| ttuyrmsh_core::chatsvc::Conversation::clone(c)).filter(|c| c.is_unnamed_group()).collect();
                if !groups.is_empty() {
                    let s = session.lock().await.clone();
                    let _ = names.resolve_groups(http, &s, &ChatClient::new(http.clone(), &s), &groups).await;
                }
                for (conversation, message) in events {
                    let mine = message.sender_mri() == Some(me.as_str());
                    let title = conversation.title(&me, &names);
                    let who = if mine {
                        "me".to_string()
                    } else {
                        message.imdisplayname.clone().unwrap_or_else(|| "?".into())
                    };
                    let body = html::to_plain(message.content.as_deref().unwrap_or(""));
                    println!(
                        "[{}] {} | {}: {}",
                        short_time(message.time()),
                        title,
                        who,
                        body
                    );
                    if notify && !mine {
                        // in a 1:1 chat the title is the person: no name to repeat
                        let who = if conversation.kind() == ConversationKind::OneOnOne { "" } else { who.as_str() };
                        desktop_notify(&conversation.id, &title, who, &message.preview());
                    }
                }
            }
            Err(e) => {
                delay = (delay * 2).min(Duration::from_secs(120));
                eprintln!("warning: {e:#} (retrying in {}s)", delay.as_secs());
            }
        }
        // until the next check is due, or push says something happened
        let wait = if delay > base { delay } else if pushed == Some(true) { POLL_PUSHED.max(base) } else { base };
        let due = tokio::time::sleep(wait);
        tokio::pin!(due);
        loop {
            tokio::select! {
                _ = &mut due => break,
                Some(p) = prx.recv() => {
                    if on_push(p, &mut pushed) {
                        break;
                    }
                }
            }
        }
        // a burst of events makes one check
        while let Ok(p) = prx.try_recv() {
            on_push(p, &mut pushed);
        }
    }
}

/// `watch` with push connected: polling is only a safety net.
const POLL_PUSHED: Duration = Duration::from_secs(30);


async fn open(http: &Client, chat: &str) -> Result<()> {
    let s = load(http).await?;
    let id = resolve_chat(chat)?;
    let client = client_for(http, &s);
    let conv = client
        .conversations()
        .await?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| anyhow!("chat not found in your recent conversations"))?;
    let join = if conv.kind() == ConversationKind::Meeting {
        client.meeting_join_url(&conv.id).await?
    } else {
        None
    };
    let url = join.unwrap_or_else(|| conv.web_url());
    println!("{url}");
    if !browser::open_app(&url)? {
        util::open_url(&url);
    }
    Ok(())
}

#[cfg(all(test, feature = "calls"))]
mod tests {
    use super::callee;

    #[test]
    fn whom_a_chat_calls() {
        let (a, b) = ("11111111-2222-3333-4444-555555555555", "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        let (me, them) = (format!("8:orgid:{a}"), format!("8:orgid:{b}"));
        assert_eq!(callee(&format!("19:{a}_{b}@unq.gbl.spaces"), &me).unwrap(), them);
        assert_eq!(callee(&them, &me).unwrap(), them);
        // never ourselves, nor a group by mistake
        assert!(callee(&me, &me).is_err());
        assert!(callee("19:abc@thread.v2", &me).is_err());
        assert!(callee("48:notes", &me).is_err());
    }
}

#[cfg(all(test, feature = "calls"))]
mod call_words_in {
    use ttuyrmsh_call::{Command, Share};

    #[test]
    fn a_program_picks_what_to_call_with() {
        assert_eq!(super::picks("microphone Headset Pro (2)"), Some(Command::Microphone("Headset Pro (2)".into())));
        assert_eq!(super::picks("speaker"), Some(Command::Speaker(String::new())));
        assert_eq!(super::picks("share screen"), Some(Command::Share(Share::Screen(None))));
        assert_eq!(super::picks("share window 18446744073709551615"), Some(Command::Share(Share::Window(Some(u64::MAX)))));
        assert_eq!(super::picks("share window x"), None);
        assert_eq!(super::picks("sizes 3=320 20=640"), Some(Command::Sizes([("3".into(), 320), ("20".into(), 640)].into())));
        // nothing in sight
        assert_eq!(super::picks("sizes"), Some(Command::Sizes(Default::default())));
        // the camera's switch, not a pick
        assert_eq!(super::picks("camera"), None);
    }
}
