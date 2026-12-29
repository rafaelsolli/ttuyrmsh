"use strict";
// The Agents block, at the foot of the left column: every Claude Code session on this computer (agents.rs),
// the ones that wait for you first, then the chats where you talk with
// Claude.

const AGENT_STATES = ["waiting", "busy", "idle", "ended"];
const agentSay = {
  waiting: () => t("Waiting for you"), busy: () => t("Working"), idle: () => t("Ready"), ended: () => t("Ended"),
};
// what it waits for, in Claude Code's words; others show as they are
const agentWhy = (why) => ({ "permission prompt": t("asks permission"), "input needed": t("asks you something"), "": "" })[why] ?? why;
// what it was started from (actions.js)
const AGENT_FROM = { jira: "kanban", issue: "github-logo", pr: "github-logo", chat: "chat-circle-text", messages: "chat-circle-text", mail: "envelope-simple", mails: "envelope-simple", event: "calendar-blank" };
let endedAll = false;

// "~/Documents/x" → the last two parts; the whole is in the tooltip
function shortDir(dir) {
  const parts = (dir || "").split(/[\\/]/).filter(Boolean);
  return parts.length > 2 ? "…/" + parts.slice(-2).join("/") : dir || "";
}

function agentLine(r) {
  const li = el("li", "chat mail ag-row " + r.state);
  li.row = r;
  const mark = el("span", "ag-mark");
  mark.appendChild(icon((r.from && AGENT_FROM[r.from.kind]) || "terminal-window"));
  const when = el("span", "when", listTime(r.at));
  when.title = dateLabel(r.at);
  const place = r.place === "elsewhere" ? t("in another terminal") : r.place === "background" ? t("in the background") : "";
  const what = r.state === "waiting" ? agentWhy(r.why) : ""; // its section says the state
  const name = el("span", "name");
  name.appendChild(el("span", "t", r.name || shortDir(r.dir) || t("New session")));
  li.append(mark, name, when, el("span", "prev", [what, r.dir.split(/[\\/]/).filter(Boolean).pop(), place].filter(Boolean).join(" · ")));
  li.title = [r.from && r.from.title, r.dir].filter(Boolean).join("\n");
  li.addEventListener("click", () => agentOpen(r));
  li.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    showMenu([
      { icon: "terminal-window", label: r.state === "ended" ? t("Take it up again") : r.term ? t("Open") : t("Continue a copy here"), act: () => agentOpen(r, true) },
      { icon: "plus", label: t("New session in this folder"), act: () => newAgent(r.dir) },
      r.term && terms.has(r.term) && { icon: "stop", label: t("End this session"), act: () => agentEnd(terms.get(r.term)) },
      r.state === "ended" && { icon: "trash", label: t("Take it off the list"), act: () => {
        agentRows = agentRows.filter((x) => x !== r);
        drawAgents();
        invoke("agent_forget", { id: r.id }).catch((err) => toast(String(err)));
      } },
    ].filter(Boolean), { x: e.clientX, y: e.clientY });
  });
  return li;
}

function chatLine(c) {
  const li = el("li", "chat mail ag-talk" + (c.claude === 2 ? " unread" : ""));
  const name = el("span", "name");
  name.appendChild(el("span", "t", c.title));
  const when = el("span", "when", listTime(c.ms));
  when.title = dateLabel(c.ms);
  li.append(avatar(c.title, c.kind, c.id), name, when, el("span", "prev", c.claude === 2 ? t("A reply by Claude waits here") : t("You talked to Claude about this chat")));
  li.addEventListener("click", () => openChat(c.id).catch((e) => toast(String(e))));
  li.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    showMenu([{ icon: "sparkle", label: t("End conversations with Claude"), act: () => endClaude(c) }], { x: e.clientX, y: e.clientY });
  });
  return li;
}

const agentTalks = () => (featureOn("claude") ? chats.filter((c) => c.claude).sort((a, b) => b.ms - a.ms) : []);
const agentsShown = () => featureOn("claude") && (agentsHere || agentTalks().length > 0);

function drawAgents() {
  $("agents-pane").hidden = !agentsShown();
  if ($("agents-pane").hidden) return;
  // the ones that wait for you, else how many are open: also while folded
  const waiting = agentRows.filter((r) => r.state === "waiting").length;
  const open = agentRows.filter((r) => r.state !== "ended").length;
  paneCount($("agents-pane").querySelector("h1"), waiting || open, waiting ? t("Waiting for you") : t("Open sessions"), waiting > 0); // panes.js
  $("agents-more").hidden = $("agents-new").hidden = !agentsHere;
  const list = $("agents-list"), top = list.scrollTop;
  list.replaceChildren(...agentItems());
  list.scrollTop = top;
  markAgents();
}

// the one whose terminal is on screen
function markAgents() {
  for (const li of $("agents-list").querySelectorAll(".ag-row")) li.classList.toggle("on", panel === "term" && !!termOn && li.row.term === termOn.id);
}

// a section a state, and one for your chats, each folding as the chats' do;
// what ended starts folded
function agentItems() {
  const items = [];
  const section = (key, name, rows, byDefault, more) => {
    if (!rows.length) return;
    const open = isOpenSec(key, byDefault);
    const head = el("li", "sec" + (open ? "" : " shut"));
    head.append(icon("caret-down"), el("span", "t", name));
    if (!open) head.appendChild(el("span", "count", String(rows.length)));
    head.addEventListener("click", () => {
      toggleSec(key, byDefault);
      if (flyKey) fillFly();
    });
    items.push(head);
    if (!open) return;
    const ul = el("ul", "rows");
    ul.append(...(more && !endedAll ? rows.slice(0, 5) : rows));
    if (more && !endedAll && rows.length > 5) {
      const all = el("li", "agt-more", t("Show {0} more", { 0: rows.length - 5 }));
      all.addEventListener("click", () => {
        endedAll = true;
        drawAgents();
        if (flyKey) fillFly();
      });
      ul.appendChild(all);
    }
    const body = el("li", "secbody");
    body.appendChild(ul);
    items.push(body);
  };
  for (const state of AGENT_STATES) {
    const rows = agentRows.filter((r) => r.state === state).sort((a, b) => b.at - a.at);
    section("agents:" + state, agentSay[state](), rows.map(agentLine), state !== "ended", state === "ended");
  }
  section("agents:chats", t("In your chats"), agentTalks().map(chatLine), true);
  if (!items.length) items.push(el("li", "nothing", t("No session yet: + starts one.")));
  return items;
}

FLY.agents = () => {
  if (!agentsShown()) return null;
  const ul = el("ul", "agt-fly");
  ul.append(...agentItems());
  return [el("h3", null, t("Agents")), ul];
};
dragHeight($("agents-grip"), $("agents-pane"), "--agents-h", "agentsHeight"); // panes.js
$("agents-new").addEventListener("click", () => newAgent());
$("agents-more").addEventListener("click", (e) => {
  const idle = agentRows.filter((r) => r.state === "idle" && terms.has(r.term));
  showMenu([
    idle.length > 0 && { icon: "stop", label: t("End the {0} that are ready, to free memory", { 0: idle.length }), act: () => idle.forEach((r) => termGone(terms.get(r.term))) },
    { icon: "gear-six", label: t("Claude settings"), act: () => openSettings("ai") },
  ].filter(Boolean), e.currentTarget);
});

async function agentOpen(r, sure) {
  const had = r.term && terms.get(r.term);
  if (had) {
    return termShow(had);
  }
  // two at once on one conversation would write over each other
  if (r.place === "elsewhere" && r.state !== "ended" && !sure) {
    return modal(t("This session is open in another terminal"), (card, close) => {
      card.appendChild(el("p", "hint", t("Here it can go on in a copy: from this point, each follows its own way.")));
      buttons(card, close, t("Continue a copy here"), () => agentOpen(r, true)).focus();
    });
  }
  try {
    await openTerm(r.name, r.dir, (at) => invoke("agent_resume", { id: r.id, ...at }));
  } catch (e) {
    toast(t("Couldn't: {0}", { 0: e }));
  }
}

function agentEnd(one) {
  const r = agentRows.find((x) => x.term === one.id);
  const go = () => {
    termGone(one);
    drawAgents();
  };
  if (!r || r.state !== "busy") return go();
  confirmDialog(t("It is still working. End it? The conversation stays, to take up again."), t("End"), go);
}

// the folders of the sessions there are, the latest first
const agentDirs = () => [...new Set([...agentRows].sort((a, b) => b.at - a.at).map((r) => r.dir).filter((d) => d && !/[\\/]\.claude[\\/]worktrees[\\/]/.test(d)))].slice(0, 6);

// a folder: typed, chosen, or one of the latest
function folderField(card, dir, label) {
  card.appendChild(el("label", "ag-label", label || t("Folder")));
  const row = el("div", "ag-folder");
  const where = tokenField(row, "~/", "text");
  where.value = dir;
  where.spellcheck = false;
  const pick = el("button", "btn", t("Choose…"));
  pick.addEventListener("click", async () => {
    const got = await invoke("agent_folder").catch((e) => toast(String(e)));
    if (got) where.value = got;
  });
  row.appendChild(pick);
  card.appendChild(row);
  const recent = el("div", "ag-recent");
  for (const d of agentDirs()) {
    const b = el("button", "btn small", shortDir(d));
    b.title = d;
    b.addEventListener("click", () => (where.value = d));
    recent.appendChild(b);
  }
  card.appendChild(recent);
  return where;
}

function newAgent(dir) {
  modal(t("New session"), (card, close) => {
    card.classList.add("work-dialog", "ag-new");
    const where = folderField(card, dir || agentDirs()[0] || "");
    card.appendChild(el("label", "ag-label", t("First request (optional)")));
    const ask = el("textarea", "field");
    ask.rows = 3;
    card.appendChild(ask);
    const go = () => {
      const at = where.value.trim();
      if (!at) return where.focus();
      close();
      openTerm("", at, (o) => invoke("agent_start", { new: { dir: at, prompt: ask.value }, ...o })).catch((e) => toast(t("Couldn't: {0}", { 0: e })));
    };
    const bar = el("div", "btns");
    const no = el("button", "btn", t("Cancel"));
    no.addEventListener("click", close);
    const ok = el("button", "btn primary", t("Start"));
    ok.addEventListener("click", go);
    bar.append(no, ok);
    card.appendChild(bar);
    card.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.target.tagName !== "BUTTON") {
        e.preventDefault();
        go();
      }
    });
    setTimeout(() => (where.value ? ask : where).focus(), 0);
  });
}

listen("agents", (e) => {
  agentRows = e.payload;
  for (const r of agentRows) {
    const one = r.term && terms.get(r.term);
    if (one) termNamed(one, r.name, r.dir || one.dir);
  }
  drawStrip();
  drawAgents();
});
listen("agents-closing", (e) => confirmDialog(
  e.payload === 1 ? t("A Claude session here is still at work. Close anyway? Its conversation stays, to take up again.") : t("{0} Claude sessions here are still at work. Close anyway? Their conversations stay, to take up again.", { 0: e.payload }),
  t("Close"), () => invoke("agents_quit").catch((err) => toast(String(err)))));

// on while Claude's features are (Settings)
async function watchAgents() {
  if (!LIVE && !window.__TTUYRMSH_AGENTS__) return;
  const on = featureOn("claude");
  agentsHere = await invoke("agents_watch", { on }).catch(() => false) && on;
  if (!on) agentRows = [];
  drawStrip();
  drawAgents();
}
watchAgents();
