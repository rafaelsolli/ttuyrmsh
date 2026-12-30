# What does what

Teams next to ttuyrmsh's three faces: the **TUI** (`ttuyrmsh`, a terminal
app), the **GUI** (`ttuyrmsh-gui`, a light desktop window) and the **MCP**
server (`ttuyrmsh mcp`, Teams for Claude Code and other agents). The CLI
(`ttuyrmsh send`, `read`, `search`…) sits with the MCP: scripts and agents.

✅ does it · ◐ partly (see the note) · — not there · 🌐 hands over to Teams web

## Chats

|                                                 | Teams | TUI | GUI | MCP / CLI |
|-------------------------------------------------|:-----:|:---:|:---:|:---------:|
| 1:1, group and meeting chats                    | ✅ | ✅ | ✅ | ✅ |
| Notes (chat with yourself)                      | ✅ | ✅ | ✅ | ✅ |
| Live: new messages, edits, reactions, typing    | ✅ | ✅ | ✅ | ◐ `watch` |
| Unread, read receipts ("Seen")                  | ✅ | ✅ | ✅ | — |
| Sections (Favorites, your own), move chats      | ✅ | ✅ | ✅ | — |
| Reorder a section's chats (custom order)        | ✅ | ◐ shows it | ✅ drag by the dots | — |
| New section                                     | ✅ | ✅ | ✅ | — |
| Section menu: unread only, sort, rename, remove | ✅ | ◐ shows it | ✅ | — |
| Unread / Chats / Meetings filters               | ✅ | ✅ | ✅ | ◐ `list_chats` query |
| Mute, hide, mark unread                         | ✅ | ✅ | ✅ | — |
| Nicknames and #tags for chats                   | — | ✅ | ✅ | — |
| Icons for sections and groups                   | ✅ emoji, picture | — | ✅ only here | — |
| New chat, group with a name                     | ✅ | ✅ | ✅ | — |
| Members: add, remove, rename, leave             | ✅ | ✅ | ✅ | — |
| Group picture: Teams' pictures, emoji, upload   | ✅ | — | ✅ | — |
| Shared tab (files and links of a chat)          | ✅ | ✅ | ✅ | — |
| Long history, offline, from the disk            | ◐ | ✅ | ✅ | ✅ |
| History backfill for local search               | — | ✅ | ✅ | ✅ `backfill` |

## Messages

|                                                 | Teams | TUI | GUI | MCP / CLI |
|-------------------------------------------------|:-----:|:---:|:---:|:---------:|
| Rich text: bold, lists, code, quotes, tables, colors | ✅ | ✅ | ✅ | ✅ Markdown |
| Mentions (kept while you trim them, and on edit) | ✅ | ✅ | ✅ | — |
| Emoji, as Teams' own                            | ✅ | ✅ | ✅ | ✅ |
| GIFs: search and send (Giphy, by Teams' own search) | ✅ | — | ✅ | — |
| Reply (quote)                                   | ✅ | ✅ | ✅ | ✅ |
| Edit, delete, edit history                      | ◐ no history | ✅ | ✅ | ✅ edit, delete |
| Reactions (every Teams emoji), who reacted      | ✅ | ✅ | ✅ | ✅ `react` |
| Forward (with comment, several at once)         | ✅ | ✅ | ✅ | — |
| Pin for everyone                                | ✅ | ✅ | ✅ | — |
| Save, with a due date                           | ◐ no due date | ✅ | ✅ | ◐ `saved` |
| Remind me (Teams' reminders)                    | ✅ | ✅ | ✅ | — |
| Scheduled send                                  | ✅ | ✅ | ✅ | ✅ `send --at` |
| Drafts per chat, kept across restarts           | ✅ | ✅ | ✅ | ✅ `save_draft` |
| Images: see, paste, send                        | ✅ | ◐ previews in kitty, WezTerm, foot… | ✅ | ◐ `send --file` |
| Files: send (OneDrive, as Teams), download, open | ✅ | ✅ | ✅ | ✅ `send --file`, `download_file` |
| Cards, Loop components, polls                   | ✅ | ◐ shown as text and a link | ◐ polls and forms answered (`Action.Execute`, and the Polls app's own vote), inputs checked as Teams; the rest as text and a link | ◐ |
| Make a poll (Polls, from Microsoft Forms)       | ✅ | — | ✅ group chats, our own dialog | — |
| Urgent / important                              | ✅ | ◐ shown | ◐ shown | — |
| Copy a message's link                           | ✅ | ✅ | ✅ | — |

## Finding things

|                                                 | Teams | TUI | GUI | MCP / CLI |
|-------------------------------------------------|:-----:|:---:|:---:|:---------:|
| Search as you type, offline (accents ignored)   | — | ✅ | ✅ | ✅ |
| Teams' own server search                        | ✅ | ✅ | ✅ | ✅ `server: true` |
| A result opens its chat at the message          | ✅ | ✅ | ✅ | — |
| Go to a chat by name                            | ✅ | ✅ | ✅ | ✅ |

## People, calendar, calls

|                                                 | Teams | TUI | GUI | MCP / CLI |
|-------------------------------------------------|:-----:|:---:|:---:|:---------:|
| Presence, profile card                          | ✅ | ✅ | ✅ | ◐ `presence` (counts only) |
| Your status and status message                  | ✅ | ✅ | ✅ | — |
| Agenda, the meeting on now, Join                | ✅ | ✅ | ✅ | ✅ `agenda` |
| "Meeting started" bar, Join                     | ✅ | — | ✅ | — |
| Answer invitations, delete an event             | ✅ | ✅ | ✅ | ✅ `event_action` |
| New event: people, Teams link, place, description, whole day, repeat, reminder, show as, private | ✅ | ◐ a Teams meeting: title, when, people | ✅ | ✅ `create_event` |
| A meeting's e-mail: when it is and what changed | — Outlook | ✅ | ✅ | — |
| @mention someone in an e-mail (Outlook's mention; adds them to To) | — Outlook | — | ✅ | — |
| Call history                                    | ✅ | ✅ | ✅ | — |
| Task lists: Jira issues, GitHub issues and pull requests | — | ◐ a board under the agenda, set up in the GUI | ✅ | ✅ `list_tasks`, `read_task` · `ttuyrmsh tasks` |
| Act on a task: comment, move (Jira's transitions, close or reopen), approve or request changes | — | ✅ c m a x | ✅ | ✅ `task_action` · `ttuyrmsh tasks --comment/--move/--approve` |
| Spotify: the media buttons, your library (in the window, each playlist a section of the Music pane) and its search (your own Client ID; needs Premium); with your Soloist key, the music plays on this computer too (set up in the window) | — | ✅ F6 to F9 | ✅ at the foot of the right column | ◐ `ttuyrmsh spotify` (no MCP tool) |
| Sign in, and open Jira and GitHub tasks as their own pages, inside the app (on Windows and macOS, in a window) (experimental, off at first) | — | — | ✅ Settings › General | — |
| E-mail signatures (Outlook's own): which go on new mail and replies, a new one from a card, change, delete | — Outlook | ✅ F5 | ✅ Settings › E-mail | ✅ `signatures`, `signature_action` · `ttuyrmsh signatures` |
| Calls and meetings (audio, video, screen)       | ✅ | ◐ meetings, up to 9 cameras at once; 1:1, sound, cameras and seeing their screen | ◐ meetings, up to 9 cameras at once; 1:1, sound, cameras and seeing their screen; in a window of its own, over the others | ◐ `ttuyrmsh call --meeting`, `--to`, `--wait`, `--status`, `--check` · `call_status` |
| Choose the microphone, speaker, camera, screen or window during a call | ✅ | — the system's | ✅ the arrow at each button | — |
| A picture, GIF or video for a while in the camera's place; a sound in the microphone's | — | — | ✅ only here: the arrow at the camera and at the microphone | — |
| Mute the call here · who has the microphone off, who speaks, who is spotlighted | ✅ | — | ✅ meetings; 1:1: mute here, who speaks | — |
| Raise your hand, react, turn someone's microphone off | ✅ | — | ✅ meetings (someone's microphone: their tile's ⋯ or a right click) | — |
| Desktop notifications (messages, calls, meetings) | ✅ | ✅ | ✅ | — |
| Activity (mentions, reactions, replies, invitations) | ✅ | — | ◐ read here, not marked read in Teams | — |
| The bell: Activity, unread chats and e-mails, agents, meetings and tasks in one list, whose count is on the app's icon | — | — | ✅ | — |

## Claude

|                                                 | Teams | TUI | GUI | MCP / CLI |
|-------------------------------------------------|:-----:|:---:|:---:|:---------:|
| Summary of a chat (80 messages, 24 h, 7 days)   | ◐ Copilot, paid | ✅ | ✅ | ✅ `summarize_chat` |
| Rewrite what you typed                          | ◐ Copilot, paid | ✅ | ✅ | — |
| Ask Claude about some messages (a "frame"), only you see it | — | ✅ | ✅ | — |
| … with a full Claude Code session in your repo  | — | ✅ | ✅ | — |
| Claude proposes a reply; you send it            | — | ✅ | ✅ | ✅ `save_draft` |
| Claude Code itself, in a terminal of the app    | — | — | ✅ | — |
| Every Claude Code session on this computer: who waits for you, works, is ready | — | — | ✅ | — |
| Your own actions ("Develop", "Review"…) on a Jira issue, a pull request, a chat, an e-mail or an event, as a Claude Code session | — | — | ✅ | — |
| Claude's model, effort, permissions, chosen in Settings | — | ✅ (the GUI's) | ✅ | — |
| Teams as tools for any agent                    | — | — | — | ✅ |

## Not here, on purpose

|                                                 | Teams | TUI | GUI | MCP / CLI |
|-------------------------------------------------|:-----:|:---:|:---:|:---------:|
| Teams and channels                              | ✅ | — | — | — |
| Several accounts at once                        | ◐ | — | — | — |
| Apps, tabs, Planner, Whiteboard…                | ✅ | — | — | — |

## Comfort

|                                                 | Teams | TUI | GUI | MCP / CLI |
|-------------------------------------------------|:-----:|:---:|:---:|:---------:|
| English, Portuguese, Spanish                    | ✅ | ◐ English | ✅ | English |
| New versions of ttuyrmsh, found and installed when you say | ✅ by itself | ✅ F5 | ✅ | ✅ `ttuyrmsh update` · `whoami` says |
| Light and dark themes                           | ✅ | your terminal's | ✅ | — |
| Keyboard first                                  | ◐ | ✅ | ✅ | — |
| Mouse                                           | ✅ | ✅ | ✅ | — |
| Over SSH                                        | — | ✅ | — | ✅ |
| Runs on Linux                                   | ◐ web only | ✅ | ✅ | ✅ |

And what it costs to have it open all day is in the
[benchmarks](../bench/README.md).
