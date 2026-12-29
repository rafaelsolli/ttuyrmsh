# ttuyrmsh-mcp

Microsoft Teams and Outlook as MCP tools: what `ttuyrmsh mcp` serves over
stdio to Claude Code or any MCP client. `list_chats`, `read_chat`,
`search_messages` (the local cache, or Teams' own search), `send_message`,
`react`, `summarize_chat`, `save_draft` (a reply you approve in the app),
`download_file`; the calendar: `agenda`, `create_event` (people, a Teams
link, whole days, series…), `event_action` (answer, delete); mail: `list_mail`, `read_mail` (Markdown, not
marked read), `search_mail`, `mail_action` (read, flag, archive, delete,
junk, not junk, move); `settings` and `change_setting` (Teams' and
Outlook's own, in the account); `call_status` (who is in the call running now, and whether calls run here);
`whoami`.

```sh
claude mcp add ttuyrmsh -- ttuyrmsh mcp
```

Latency and tokens per tool are in [bench/README.md](../../bench/README.md).
