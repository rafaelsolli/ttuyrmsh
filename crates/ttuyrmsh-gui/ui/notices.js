"use strict";
// What the bell lists besides Teams' own Activity (activity.js): the chats
// and the e-mails not read yet, as they are now, and what came from the
// agents, the calendar and the tasks, kept here (localStorage) since nothing
// else remembers it. The same list gives the count on the bell and on the
// app's icon, and says which desktop cards are still news: once read, here
// or elsewhere, a card goes away (alerts.rs).

const NOTICES_KEPT = 60;
const NOTICE_FOR = 7 * 864e5; // older ones leave the list, read or not
// [{ id, card, kind: "agent" | "event" | "task" | "claude" | "done", at, name, say, prev, where, icon, to, waits, read }]
let notices = JSON.parse(localStorage.getItem("notices") || "[]");

function keepNotices() {
  notices = notices.filter((n) => Date.now() - n.at < NOTICE_FOR).sort((a, b) => b.at - a.at).filter((n, i) => i < NOTICES_KEPT || !n.read);
  localStorage.setItem("notices", JSON.stringify(notices));
}

// one line about each thing: its newest
function addNotice(n) {
  notices = notices.filter((x) => x.id !== n.id);
  notices.push({ card: n.id, at: Date.now(), read: false, ...n });
  keepNotices();
  countBell();
}

function readNotices(which) {
  const now = notices.filter((n) => !n.read && which(n));
  if (!now.length) return;
  for (const n of now) n.read = true;
  keepNotices();
  countBell();
}

// Where each kind shows, as its block's settings say: "banner" (a desktop
// card and the bell), "feed" (only the bell) or "off". Chats have Teams' own.
const NOTICE_FIRST = {
  meeting: () => (PREF.get("notifyMeetings", "1") === "1" ? "banner" : "off"), // the switch it was before
  invite: () => "feed", // it comes by e-mail too
  mail: () => (PREF.get("notify", "all") === "all" ? "banner" : "feed"), // it followed the chats'
};
const noticeLevel = (source) => PREF.get("notice:" + source, NOTICE_FIRST[source] ? NOTICE_FIRST[source]() : source?.startsWith("mailFolder:") ? "off" : "banner");
const noticesOn = () => notices.filter((n) => noticeLevel(n.source) !== "off");

// What you did yourself and may want again (saved, sent on, downloaded):
// in the list with no count and no card; the bell moves to say it is there
function noticeDone(n) {
  addNotice({ kind: "done", read: true, ...n });
  const b = $("bell");
  b.classList.remove("took");
  void b.offsetWidth; // the movement again, from its start
  b.classList.add("took");
}
function dropNotice(id) {
  notices = notices.filter((n) => n.id !== id);
  keepNotices();
  countBell();
}

// Claude answered, or finished a summary, while you looked elsewhere.
// `at`: the chat's id, or "mail:<conversation>"
const claudeInSight = (at) => document.hasFocus() && !panel && (at.startsWith("mail:") ? mailFrameKey() === at : !!current && current.id === at);
function noticeClaude(at, title, say, to) {
  if (claudeInSight(at) || noticeLevel("claudeAnswer") === "off") return;
  addNotice({ id: "claude:" + at, kind: "claude", source: "claudeAnswer", name: "Claude", say, where: title, icon: "sparkle", to: { at, title, ...to } });
  if (noticeLevel("claudeAnswer") === "banner") noticeCard("claude:" + at, "Claude", say + " · " + title);
}
// a message in a line: its text, else its file's name
const noticeText = (m) => textOf(m).replace(/\s+/g, " ").slice(0, 120) || (m.files && m.files[0] ? m.files[0].name : "");
// where a chat's message, or an e-mail's, is: for a line to go back to it
const inChat = (c, m) => ({ at: c.id, title: c.title, kind: c.kind, msg: m && m.id });
const inMail = (r) => ({ at: "mail:" + r.conversation, title: r.subject, people: r.people, emails: r.emails });

const noticeCard = (key, title, text) => invoke("notice_card", { key, title, text }).catch(() => {});

// ---- where each comes from ---------------------------------------------------

const chatsNew = () => chats.filter((c) => c.unread && !c.muted && !c.hidden);

// The folders whose e-mails are news: the inbox, and those you chose in the
// settings; [{ id, inbox, level }]. One hidden from the list has none
const mailSource = (s) => (s.inbox ? "mail" : "mailFolder:" + s.key.slice(5));
const mailFolders = () => (typeof mailSections === "function" ? mailSections().filter((s) => s.key !== "mail:saved") : []);
const mailWatched = () => mailFolders().map((s) => ({ id: s.key.slice(5), inbox: !!s.inbox, level: noticeLevel(mailSource(s)) })).filter((f) => f.level !== "off");
// their threads not read, each once: [{ row, folder }]
function mailUnread() {
  const out = new Map();
  for (const f of mailWatched()) {
    const rows = mailbox.threads.get(f.id);
    if (Array.isArray(rows)) for (const row of rows) if (row.unread && !out.has(row.conversation)) out.set(row.conversation, { row, folder: f.id });
  }
  return [...out.values()];
}
// the ones the bell has
const mailNew = () => mailUnread().filter((m) => Date.now() - m.row.ms < NOTICE_FOR);

// They are read even with their section folded. folder -> since when it is
// watched: what came before has no card
const mailFrom = new Map();
function askMail() {
  if (!mailbox.folders) return;
  const on = mailWatched();
  for (const id of mailFrom.keys()) if (!on.some((f) => f.id === id)) mailFrom.delete(id);
  for (const f of on) {
    if (mailFrom.has(f.id)) continue;
    mailFrom.set(f.id, Date.now());
    if (!mailbox.threads.has(f.id)) setTimeout(() => loadThreads(f.id), 0);
  }
}

// Outlook's channel gives the inbox's e-mails (their cards are mail.rs's)
// but only the counts of the other folders: a chosen one is read when its
// count moves, and what came has its card
let mailCountTimer = null;
const mailCounted = new Set();
function mailCountMoved(folder) {
  if (!mailWatched().some((f) => f.id === folder && !f.inbox)) return;
  mailCounted.add(folder);
  clearTimeout(mailCountTimer);
  mailCountTimer = setTimeout(() => {
    const now = [...mailCounted];
    mailCounted.clear();
    now.forEach(syncMail);
  }, 1500);
}
// and looked at every two minutes, should Outlook not tell a count (only
// what changed is asked for)
function checkMailFolders() {
  if (!LIVE || !mailbox.folders) return;
  for (const f of mailWatched()) if (!f.inbox && Array.isArray(mailbox.threads.get(f.id))) syncMail(f.id);
}
setInterval(checkMailFolders, 120e3);
const mailTold = new Map(); // conversation -> its newest e-mail with a card
function noticeMail(folder) {
  const f = mailWatched().find((x) => x.id === folder);
  if (!f || f.inbox || f.level !== "banner") return;
  for (const r of mailbox.threads.get(folder) || []) {
    if (!r.unread || r.mine || r.ms < mailFrom.get(folder) || mailTold.get(r.conversation) >= r.ms) continue;
    mailTold.set(r.conversation, r.ms);
    const looking = document.hasFocus() && !panel && mailFrameKey() === "mail:" + r.conversation;
    if (!looking) noticeCard("mail:" + r.conversation, "✉ " + r.subject, [r.people[0], PREF.get("notifyPreview", "1") === "1" ? r.preview : ""].filter(Boolean).join(": "));
  }
}

// what each session was doing, by its id; null: not told yet
let agentWas = null;
const agentInSight = (term) => !!term && document.hasFocus() && panel === "term" && !!termOn && termOn.id === term;

function agentNotice(r, waits, card) {
  const source = waits ? "agentWaits" : "agentDone";
  if (noticeLevel(source) === "off") return;
  const say = waits ? t("waits for you") + (agentWhy(r.why) ? ": " + agentWhy(r.why) : "") : t("finished");
  const name = r.name || t("New session"), where = lastPart(agentFolder(r.dir));
  const read = agentInSight(r.term);
  addNotice({ id: "agent:" + r.id, kind: "agent", source, name, say, where, icon: (r.from && AGENT_FROM[r.from.kind]) || "terminal-window", to: r.id, waits, read });
  if (card && !read && noticeLevel(source) === "banner") noticeCard("agent:" + r.id, name, `${say} · ${where}`);
}

// the board changed (agents.js): one that waits for you, or that finished
function noticeAgents(rows) {
  const first = !agentWas, was = agentWas || new Map();
  agentWas = new Map(rows.map((r) => [r.id, r.state]));
  // answered, at work again, or gone
  readNotices((n) => n.kind === "agent" && (n.waits ? agentWas.get(n.to) !== "waiting" : agentWas.get(n.to) === "busy"));
  for (const r of rows) {
    if (r.state === was.get(r.id)) continue;
    if (r.state === "waiting") {
      // waiting since before this window: in the list, with no card
      if (!notices.some((n) => n.id === "agent:" + r.id && n.waits && !n.read)) agentNotice(r, true, !first);
    } else if (r.state === "idle" && was.get(r.id) === "busy" && r.term) {
      // ready for a moment only, between two steps: no news
      setTimeout(() => {
        const now = agentRows.find((x) => x.id === r.id);
        if (now && now.state === "idle" && !notices.some((n) => n.id === "agent:" + r.id && !n.read)) agentNotice(now, false, true);
      }, 5000);
    }
  }
}

// what an open pull request waits for (github.rs's words), when that is up to you
const prAsks = (r) => {
  if (r.kind !== "pr" || !r.yours) return null;
  if (r.status === "your review requested") return "ghReview";
  if (/changes requested|review comments/.test(r.status)) return "ghAsked";
  if (/failing|conflicts/.test(r.status)) return "ghBroken";
  return "ghReady";
};
// which setting a row new in its list goes by: asked to review is what brings it there
const taskIsNew = (l, r) => (l.source === "jira" ? "jiraNew" : prAsks(r) === "ghReview" ? "ghReview" : "ghNew");
// ...and one that changed; null: no news
function taskNews(l, o, r) {
  if (o.status === r.status && o.state === r.state) return null;
  if (l.source === "jira") return "jiraChanged";
  const over = (x) => x.state === "merged" || x.state === "closed";
  if (over(r) || over(o)) return o.state !== r.state ? "ghDone" : null;
  return o.status === "open" ? null : prAsks(r); // a bare "open": what it waited for could not be read
}

// a list read again (work.js): what is new in it, and what changed that asks
// for you. `fresh`: since the last read, not since the app was last open
function noticeWork(l, had, rows, fresh) {
  if (!had) return;
  const old = new Map(had.map((r) => [r.key, r])), here = new Set(rows.map((r) => r.key));
  readNotices((n) => n.kind === "task" && n.list === l.id && !here.has(n.to));
  const news = [];
  for (const r of rows) {
    const o = old.get(r.key);
    // a full list: an old one that moved up is not new
    const source = o ? taskNews(l, o, r) : had.length < 50 ? taskIsNew(l, r) : null;
    if (!source || noticeLevel(source) === "off") continue;
    const say = /New$/.test(source) ? t("is new in the list") : t("is now: {0}", { 0: l.source === "jira" ? r.status : t(r.status) });
    const read = document.hasFocus() && panel === "work" && !!workOpen && workOpen.row.key === r.key;
    const key = r.key.replace(/^[^/#]+\//, "");
    addNotice({ id: "task:" + r.key, card: "work:" + l.id, kind: "task", source, name: key, say, prev: r.title, where: l.name, icon: l.source === "jira" ? "kanban" : "github-logo", to: r.key, list: l.id, read });
    if (!read && noticeLevel(source) === "banner") news.push([`${key} ${say}`, r.title]);
  }
  if (!fresh || !news.length) return;
  // one card a list, however many changed
  const key = "work:" + l.id;
  invoke("notice_close", { keys: [key] }).catch(() => {});
  if (news.length === 1) noticeCard(key, news[0][0], news[0][1]);
  else noticeCard(key, `${l.name}: ${t("{0} tasks changed", { 0: news.length })}`, news.map((n) => n[0]).join(" · "));
}

// what is on screen now is read (app.js's tellViewing, work.js)
function noticesSeen() {
  if (!document.hasFocus()) return;
  readNotices((n) => n.kind === "claude" && claudeInSight(n.to.at));
  if (panel === "work" && workOpen) readNotices((n) => n.kind === "task" && n.to === workOpen.row.key);
  if (panel !== "term" || !termOn) return;
  const r = agentRows.find((x) => x.term && x.term === termOn.id);
  if (r) readNotices((n) => n.kind === "agent" && n.to === r.id);
}

// ---- the list and its count ----------------------------------------------------

// a mention or a reply in a chat not read yet: that chat's line says it
const inNewChat = (a) => (a.kind === "mention" || a.kind === "reply") && feedUnread(a) && chatsNew().some((c) => c.id === a.conv);

// every line, the latest first: { key, at, unread, counts, chat | mail | notice | feed }
function bellItems() {
  const items = [];
  for (const c of chatsNew()) items.push({ key: c.id, at: c.ms, unread: true, counts: true, chat: c });
  for (const { row: r, folder } of mailNew()) items.push({ key: "mail:" + r.conversation, at: r.ms, unread: true, counts: true, mail: r, folder });
  for (const n of noticesOn()) items.push({ key: n.id, at: n.at, unread: !n.read, counts: !n.read, notice: n });
  for (const a of feed.items || []) {
    if (a.kind === "meeting" && noticeLevel("invite") === "off") continue;
    const unread = feedUnread(a);
    // a reaction or an invitation counts until you look at the list
    items.push({ key: feedKey(a), at: a.at_ms, unread, counts: unread && a.at_ms > feed.seen && !inNewChat(a), feed: a });
  }
  return items.sort((a, b) => b.at - a.at);
}

let bellDrawn = ""; // what the open list shows
let bellTold = -1; // the count the app's icon has
let cardsOf = new Set(); // what a desktop card may be about, last time

function countBell() {
  if (!LIVE || typeof mailbox === "undefined" || typeof feed === "undefined") return; // still loading
  askMail();
  const items = bellItems();
  const n = items.filter((i) => i.counts).length;
  $("bell-n").hidden = !n;
  $("bell-n").textContent = n > 99 ? "99+" : n;
  if (n !== bellTold) invoke("set_unread", { n }).catch(() => {});
  bellTold = n;
  // read since: their cards go. A muted chat has one too, for an @ to you
  const now = new Set([...chats.filter((c) => c.unread).map((c) => c.id), ...mailUnread().map((m) => "mail:" + m.row.conversation), ...noticesOn().filter((x) => !x.read).map((x) => x.card)]);
  for (const i of items) if (i.feed && i.counts) now.add(feedCard(i.feed));
  const gone = [...cardsOf].filter((k) => !now.has(k));
  cardsOf = now;
  if (gone.length) invoke("notice_close", { keys: gone }).catch(() => {});
  const drawn = bellSays(items);
  if (!$("activity").hidden && drawn !== bellDrawn) drawFeed(items);
}
const FEED_CARD = "48:notifications"; // the reactions' card (alerts.rs)
const feedCard = (a) => (a.kind === "meeting" ? "invite:" + a.id : FEED_CARD);

// the Activity read again (activity.js): an invitation, or a change to a
// meeting, that came since the last time has its card when you want one
let invitesTo = null; // the newest seen; null: not read yet
function noticeInvites(list) {
  const from = invitesTo;
  invitesTo = Math.max(from || 0, ...list.map((a) => a.at_ms));
  if (from === null || noticeLevel("invite") !== "banner") return;
  for (const a of list) if (a.kind === "meeting" && a.at_ms > from && feedUnread(a)) noticeCard(feedCard(a), a.preview, `${a.name} ${feedText(a)}`);
}
const bellSays = (items) => items.map((i) => i.key + i.at + i.unread).join();

// the reminders of meetings under way are no longer news
setInterval(() => readNotices((n) => n.kind === "event" && Date.now() > n.start_ms + 5 * 60e3), 30e3);

function readAllNotices() {
  for (const c of chatsNew()) chatAct(c, () => { c.unread = false; }, "mark_read", { conv: c.id });
  for (const m of mailNew()) mailDo(m.row, m.folder, "read");
  readNotices(() => true);
  if (feed.items) feedRead(feed.items);
}

// ---- its lines -------------------------------------------------------------------

const bellBadge = (kind, ic) => {
  const b = el("span", "act-badge " + kind);
  b.appendChild(icon(ic));
  return b;
};

// { face, name, say, prev, where } of a chat, an e-mail or a notice
function bellLine(i) {
  if (i.chat) {
    const c = i.chat;
    const face = avatar(c.title, c.kind, c.id);
    const at = (feed.items || []).find((a) => a.conv === c.id && inNewChat(a));
    face.appendChild(at ? feedBadge(at) : bellBadge("chat", "chat-circle-text"));
    return { face, name: at ? at.name : c.title, say: at ? feedText(at) : "", prev: at ? at.preview : c.preview, where: at && c.kind !== "one" ? c.title : t("Chat") };
  }
  if (i.mail) {
    const r = i.mail, who = r.people[0] || t("You");
    const face = avatar(who, "one", null, r.emails[0]);
    face.appendChild(bellBadge("mail", "envelope-simple"));
    return { face, name: who, say: "", prev: r.subject, where: mailFolders().find((s) => !s.inbox && s.key === "mail:" + i.folder)?.name || t("E-mail") };
  }
  const n = i.notice;
  const face = el("div", "avatar act-mark");
  face.appendChild(icon(n.icon));
  if (n.kind === "agent") face.appendChild(bellBadge(n.waits ? "waits" : "done", n.waits ? "clock" : "check"));
  return { face, name: n.name, say: n.say, prev: n.prev, where: n.where };
}

function bellRow(i) {
  if (i.feed) return feedRow(i.feed);
  const { face, name, say, prev, where } = bellLine(i);
  const li = el("li", "act" + (i.unread ? " unread" : ""));
  const row = el("button");
  const what = el("span", "act-what");
  what.append(el("b", null, name), say ? " " + say : "");
  const when = el("span", "when", listTime(i.at));
  when.title = dateLabel(i.at);
  row.append(face, what, when, el("span", "act-prev", prev || ""), el("span", "act-where", where || ""));
  row.addEventListener("click", () => openBellItem(i).catch((e) => toast(String(e))));
  li.appendChild(row);
  return li;
}

async function openBellItem(i) {
  showFeed(false);
  document.querySelector(".settings-page")?.remove();
  if (i.chat) return openChat(i.chat.id);
  if (i.mail) return openThread(i.mail, i.folder);
  const n = i.notice;
  readNotices((x) => x.id === n.id);
  if (n.kind === "event") return showEvent({ event: n.to, start_ms: n.start_ms, preview: n.name });
  if (n.kind === "agent") {
    const r = agentRows.find((x) => x.id === n.to);
    return r ? agentOpen(r) : toast(t("This session is no longer open"));
  }
  if (n.kind === "claude" || n.kind === "done") return openAgain(n.to);
  const row = ((workRows.get(n.list) || {}).rows || []).find((r) => r.key === n.to);
  return row ? openWorkItem(n.list, row) : toast(t("No longer in the list"));
}

// what a line of Claude's or yours is about: a file, an event, an e-mail or
// a chat, at its message
async function openAgain(to) {
  if (to.file) return openFile(to.file);
  if (to.mailFile) return openMailFile(to.mailFile);
  if (to.event) return showEvent({ start_ms: to.event, preview: to.title });
  if (to.at.startsWith("mail:")) {
    const row = { conversation: to.at.slice(5), subject: to.title, people: to.people, emails: to.emails, unread: 0, count: 1 };
    return openThread(row, null);
  }
  await openById(to.at, to.title, to.kind || "group");
  if (to.msg) await jumpTo(Number(to.msg));
}

// a click on a desktop card: the window came forward (main.rs), on this
async function openCard(key) {
  const invite = (feed.items || []).find((a) => a.kind === "meeting" && feedCard(a) === key);
  if (invite) return openActivity(invite);
  const about = bellItems().filter((i) => (i.notice ? i.unread && i.notice.card === key : !i.feed && i.key === key));
  if (about.length === 1) return openBellItem(about[0]);
  document.querySelector(".settings-page")?.remove();
  const chat = chats.find((c) => c.id === key);
  if (chat) return openChat(key);
  // several tasks, reactions, or an e-mail not in the list yet
  showFeed(true);
}

if (LIVE) {
  listen("notice_open", ({ payload }) => openCard(payload).catch((e) => toast(String(e))));
  listen("meeting_soon", ({ payload: m }) =>
    addNotice({ id: "event:" + m.id, kind: "event", source: "meeting", name: m.subject, say: t("starts at {0}", { 0: dateText(new Date(m.start_ms), { hour: HOUR, minute: "2-digit" }) }), where: t("Calendar"), icon: "calendar-blank", to: m.id, start_ms: m.start_ms }));
}
