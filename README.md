<h1 align="center"><img src="crates/ttuyrmsh-gui/icons/icon.svg" width="72" alt=""><br>ttuyrmsh</h1>

<p align="center">
  <b>One light workstation for all your projects.</b><br>
  Chat, e-mail, agents, calendar, tasks and music in one window,<br>
  for people who run several projects at once and work with AI on all of them.
</p>

<p align="center">
  <a href="https://github.com/rafaelsolli/ttuyrmsh/releases/latest"><img src="https://img.shields.io/github/v/release/rafaelsolli/ttuyrmsh?color=5b5fc7&label=version" alt="Latest version"></a>
  <a href="https://github.com/rafaelsolli/ttuyrmsh/actions/workflows/ci.yml"><img src="https://github.com/rafaelsolli/ttuyrmsh/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/runs%20on-Windows%20%7C%20macOS%20%7C%20Linux-5b5fc7" alt="Runs on Windows, macOS and Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-5b5fc7" alt="MIT license"></a>
</p>

<p align="center">
  <a href="https://rafaelsolli.github.io/ttuyrmsh/download.html"><b>Download</b></a> ·
  <a href="https://rafaelsolli.github.io/ttuyrmsh/app.html">Guide</a> ·
  <a href="https://rafaelsolli.github.io/ttuyrmsh/pt/">Em português</a> ·
  <a href="docs/FEATURES.md">Next to Teams, feature by feature</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/img/desk-dark-en.webp">
  <img src="site/img/desk-en.webp" alt="The window: chats, e-mail and agents on the left, a Claude Code session in the middle, the calendar, tasks and music on the right; all made up" width="100%">
</picture>

It began as a light client for Microsoft Teams and grew into the place where
the whole day happens:

- **Chat**: your Teams chats and meetings.
- **E-mail**: Outlook, with threads that read like chats.
- **Agents**: every Claude Code session on your computer, by project, and which
  ones wait for you.
- **Calendar**: the day, invitations, Join.
- **Tasks**: Jira and GitHub, from all your projects.
- **Music**: your Spotify.

They work together: open a Jira issue, choose *Develop*, and an agent starts in
that project's folder with the issue at hand, while you go on with your chats.

And it is light. Teams is a whole browser that stays open all day; ttuyrmsh, in
Rust, talks to the same services directly and keeps your chats on disk:

|  | memory | opens in | CPU at rest |
|---|---:|---:|---:|
| Teams web | 1,016 MB | 7.5 s | 16% |
| **ttuyrmsh, the window** | **223 MB** | **1.1 s** | **0.07%** |
| **ttuyrmsh, the terminal app** | **33 MB** | **0.03 s** | **0.15%** |
| **ttuyrmsh, the MCP server** | **8 MB** | **0.003 s** | **0%** |

<sub>Same laptop, same account. [How it was measured](#numbers). Each Claude Code session takes 100 MB or more of its own, here or in any terminal.</sub>

## Install

| | |
|---|---|
| **Windows 10, 11** | [Installer](https://github.com/rafaelsolli/ttuyrmsh/releases/latest/download/ttuyrmsh-setup.exe), for you alone, no administrator. It isn't signed yet: *More info*, then *Run anyway*. |
| **Mac** (M1 or newer), first test version | [.dmg](https://github.com/rafaelsolli/ttuyrmsh/releases/latest/download/ttuyrmsh-macos-arm64.dmg), without calls yet. Apple hasn't checked it: after the first try, *System Settings*, *Privacy & Security*, *Open Anyway*. |
| **Ubuntu, Debian** | [.deb](https://github.com/rafaelsolli/ttuyrmsh/releases/latest/download/ttuyrmsh_amd64.deb), then `sudo apt install ./ttuyrmsh_amd64.deb` |
| **Other Linux** | [.tar.gz](https://github.com/rafaelsolli/ttuyrmsh/releases/latest/download/ttuyrmsh-linux-x86_64.tar.gz), then `./install.sh`, no root |

Open it, scan the QR code with your phone, type the code it shows, and sign
in as you do in Teams. Every download has both the window and the terminal
app.

**Updates:** once a day it asks GitHub whether there is a new version and
tells you. It installs when you say so: the button at the top of the window,
<kbd>F5</kbd> in the terminal app, or `ttuyrmsh update`
([more](https://rafaelsolli.github.io/ttuyrmsh/download.html#updates)).

## What you get

### The window

Chats, e-mail and agents on the left, the day, the tasks and the music on the
right, what you are working on in the middle. It runs on the system's webview instead of a bundled browser,
in English, Portuguese and Spanish.

- **Chats**: rich text both ways, reactions, replies, forwards, pins, polls,
  scheduled send, drafts per chat, edit history, nicknames and tags.
- **E-mail** as conversations, **your calendar** with Join, and **lists from
  Jira and GitHub** you can comment on, move and approve.
- **Music**: Spotify's buttons and your playlists, with Premium and
  [a key of your own](https://rafaelsolli.github.io/ttuyrmsh/app.html#music).
- **Search** as you type, offline, accents or not; Teams' own search below.

<table>
<tr>
<td width="58%"><img src="site/img/mail-en.webp" alt="An e-mail thread as a conversation"></td>
<td width="42%"><img src="site/img/frame-en.webp" alt="A frame around some messages: a question to Claude, its answer and a draft"></td>
</tr>
<tr>
<td align="center"><sub>E-mail reads like a chat</sub></td>
<td align="center"><sub>Claude, about these messages, only for you</sub></td>
</tr>
</table>

[The app, part by part](https://rafaelsolli.github.io/ttuyrmsh/app.html)

### Agents

Claude Code runs in a terminal inside the window. The Agents block lists the
sessions on this computer by folder, the ones from other terminals too:
working, ready, or waiting for you. On Linux and Mac they go on while the
window is closed.

**Actions** are requests you write once, such as "Develop {key}" or "Review
{url}", and start from a Jira issue, a pull request, a chat, an e-mail or an
event. Each project remembers its folder.

<p align="center">
  <img src="site/img/actions-en.webp" alt="A Jira issue open, with the actions menu: Develop, New session about this, New action" width="80%">
</p>

[Agents, part by part](https://rafaelsolli.github.io/ttuyrmsh/ai.html#agents)

### Calls

Meetings run in the side column: sound, up to nine cameras, shared screens,
your camera and your screen. A button moves the call to a window of its own,
over all the others, and back. Call someone from your chat with them, or answer when
they call, with sound and cameras (the cameras are new, and not yet tried with
someone on the official Teams). The media stack loads only while a call
runs. [How calls work](https://rafaelsolli.github.io/ttuyrmsh/calls.html)

### The terminal app

`ttuyrmsh`: the same chats, calls, e-mail and tasks by keyboard or mouse, over
SSH too, with image previews in kitty, WezTerm, Ghostty, foot and others.

<p align="center">
  <img src="site/img/tui.webp" alt="ttuyrmsh in a terminal: the chat list, a group chat with code and reactions, today's agenda" width="100%">
</p>

And commands for scripts:

```sh
ttuyrmsh chats                       # your chats, most recent first
ttuyrmsh read 3                      # the latest messages of the 3rd
ttuyrmsh send me "remember the milk" # to your own Notes
ttuyrmsh send 3 --at "tomorrow 9h" "good morning!"   # Teams' scheduled send
ttuyrmsh search --server "deploy friday"
ttuyrmsh watch                       # new messages, live
```

[Keys and commands](https://rafaelsolli.github.io/ttuyrmsh/terminal.html)

### Claude in your chats, and Teams for your agents

Frame a few messages and ask Claude about them, in a private Claude Code
session that can also read your repository. Get a summary of the last day, or
a draft. Nothing is sent until you send it.

The other way round, `ttuyrmsh mcp` gives any MCP client your Teams, Outlook
and task lists as tools:

```sh
claude mcp add ttuyrmsh -- ttuyrmsh mcp
```

It hands the model Markdown instead of Teams' HTML and metadata: 30 messages
of a group chat cost **~2,900 tokens instead of ~11,200**.
[Setting it up, and every tool](https://rafaelsolli.github.io/ttuyrmsh/ai.html)

## From source

You need Rust (stable). To sign in, a phone or any browser will do.

```sh
git clone https://github.com/rafaelsolli/ttuyrmsh && cd ttuyrmsh
cargo build --release
./target/release/ttuyrmsh login --device   # a code to type on any device
./target/release/ttuyrmsh                  # the terminal app
```

The window needs WebKitGTK's headers on Linux:

```sh
sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev
cargo build --release -p ttuyrmsh-gui
./target/release/ttuyrmsh-gui
```

Calls are in the downloads; in your own build they are `--features calls`,
which needs clang ([vendor/README.md](vendor/README.md)). Without them,
meetings open in your browser. A build of your own hears of new versions but
doesn't replace itself.

## Numbers

Same machine, same chat, same scenario; measured by the scripts in
[`bench/`](bench/), which print numbers only.

<p align="center">
  <img src="docs/img/startup.svg" alt="Start-up race in real time: the TUI shows its chat list after 0.03 s, the GUI after 1.1 s, Teams web after 7.5 s" width="100%">
</p>

<p align="center">
  <img src="docs/img/bench.svg" alt="Memory, start-up and CPU of the TUI, the GUI, the MCP server and Teams web" width="100%">
</p>

|                                   | TUI | GUI | MCP | Teams web |
|-----------------------------------|----:|----:|----:|----------:|
| start-up to a usable chat list    | 0.03 s | 1.1 s | ready in 0.003 s | 7.5 s |
| memory at rest (PSS)              | 33 MB | 223 MB | 8 MB | 1,016 MB (peak 1,513) |
| CPU at rest (% of one core)       | 0.15% | 0.07% | 0% | 16% |
| CPU while messages arrive         | 0.2% | 8.4% | – | 26% |
| new message on screen after       | 0.35–0.48 s | 1.5–2.2 s¹ | – | 0.50–0.71 s |

Intel Core 7 150U laptop, Linux, 2026-12-16, a busy machine (load average
6–8); best of 3 start-ups, 60 s at rest, 5 incoming messages. ¹ the GUI's
time includes sending the message. Teams web ran in headless Chrome, so a real window (or the
desktop app, Chromium too) costs more: its numbers are a floor. Method,
caveats and history in [`bench/README.md`](bench/README.md).

## How it works

ttuyrmsh doesn't wrap a browser: it speaks the same internal APIs Teams web
speaks, and keeps everything on disk.

- **Login**: a real browser signs you in (MFA, conditional access, SSO
  all work), with Teams' own client id; ttuyrmsh reads the redirect
  through DevTools and exchanges the token for Teams' skypetoken. Or,
  with no browser at hand, the device-code flow: a page on any device
  and a code (a tenant may forbid it by policy).
- **Live**: Teams' push socket (Trouter) says *something changed*; an
  incremental sync from a cursor fetches exactly that, edits and reactions
  on old messages included.
- **Disk first**: messages are kept as the raw JSON Teams sent,
  compressed, in SQLite. Start-up draws from disk, scrolling reads disk
  before network, memory holds only what's on screen.

The crates: `ttuyrmsh-teams` (the Teams client), `ttuyrmsh-call` (WebRTC), `ttuyrmsh-core` (cache,
drafts, updates, Claude helpers), `ttuyrmsh-spotify`, `ttuyrmsh-work` (Jira and GitHub), `ttuyrmsh-tui`, `ttuyrmsh-mcp`, `ttuyrmsh-cli` (the `ttuyrmsh`
binary, which runs the other two) and `ttuyrmsh-gui`.
More in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

### The API, written down

Microsoft doesn't document what Teams' own client talks to. We had to
learn it anyway, so here it is:
[**`docs/api/openapi.yaml`**](docs/api/openapi.yaml), an OpenAPI 3.1 file
covering login, the chat service, saved messages and reminders, scheduled
send, sections, presence, images, the push socket and search, each
operation pointing at the Rust that calls it. Open it in
[Swagger Editor](https://editor.swagger.io) or any OpenAPI viewer.

## Good to know

- **It's your account**, used through the endpoints Teams uses, at its pace.
  Whether your organization is fine with a third-party client is between you
  and them. This project is not affiliated with or endorsed by Microsoft.
- **There is no server of ours.** Tokens and the cache stay on your machine,
  in files only you can read. It talks to Microsoft; to GitHub, for updates
  (you can turn that off) and your lists there; to Jira and to Spotify, if you add them; and to
  Claude, about what you ask and in the sessions you start.
- **It can break.** The APIs are undocumented and change now and then; the fix
  comes as an update.
- **Not here:** teams and channels, several accounts at once, sharing your
  screen in 1:1 calls, calls on a Mac, Intel Macs.

[More questions and what to do about problems](https://rafaelsolli.github.io/ttuyrmsh/help.html)

The name is the bricks it stands on, mashed together: **tty** + **tui** +
**rm** + **sh**. Say it "tuírmiche", roughly *too-EER-mee-shee*. Nobody gets
it right the first time.

## Contributing

Yes please. [CONTRIBUTING.md](CONTRIBUTING.md) has the build, the rules
(memory first; behave like Teams; never real data in the repo) and where
things go. The plan and its reasons live in
[docs/ROADMAP.md](docs/ROADMAP.md).

Standing on the shoulders of
[purple-teams](https://github.com/EionRobb/purple-teams),
[squads-app](https://github.com/kernoeb/squads-app) and
[teams-for-linux](https://github.com/IsmaelMartinez/teams-for-linux).
No code from them is copied here.

## License

[MIT](LICENSE). Teams' emoticon catalog
(`crates/ttuyrmsh-teams/assets/*.tsv`) comes from
[rusty-teams](https://github.com/danieldaeschle/rusty-teams), MIT, with its
[license](crates/ttuyrmsh-teams/assets/LICENSE-rusty-teams). Microsoft and Teams are trademarks of Microsoft
Corporation; this project only talks to them.
