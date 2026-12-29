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
const endedOpen = new Set(); // the folders whose ended sessions show

// a session is under its folder; one in a worktree of Claude Code's, under
// the repository's
const WORKTREE = /[\\/]\.claude[\\/]worktrees[\\/]([^\\/]+).*$/;
const agentFolder = (dir) => (dir || "").replace(WORKTREE, "").replace(/(.)[\\/]+$/, "$1");
const lastPart = (dir) => dir.split(/[\\/]/).filter(Boolean).pop() || dir;
// the folders you added, with a session or not
let agentFolders = JSON.parse(localStorage.getItem("agentFolders") || "[]");
function keepFolders(list) {
  agentFolders = [...new Set(list)];
  localStorage.setItem("agentFolders", JSON.stringify(agentFolders));
}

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
  const what = (r.state === "waiting" && agentWhy(r.why)) || agentSay[r.state]();
  const tree = (WORKTREE.exec(r.dir || "") || [])[1];
  const name = el("span", "name");
  name.appendChild(el("span", "t", r.name || shortDir(r.dir) || t("New session")));
  li.append(mark, name, when, el("span", "prev", [what, tree, place].filter(Boolean).join(" · ")));
  li.title = [r.from && r.from.title, r.dir].filter(Boolean).join("\n");
  li.addEventListener("click", () => agentOpen(r));
  li.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    showMenu([
      { icon: "terminal-window", label: r.state === "ended" ? t("Take it up again") : r.term ? t("Open") : t("Continue a copy here"), act: () => agentOpen(r, true) },
      { icon: "plus", label: t("New session in this folder"), act: () => agentIn(agentFolder(r.dir)) },
      r.term && terms.has(r.term) && { icon: "stop", label: t("End this session"), act: () => agentEnd(terms.get(r.term)) },
      r.state === "ended" && !r.past && { icon: "trash", label: t("Take it off the list"), act: () => {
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
  for (const id of ["agents-more", "agents-find", "agents-new"]) $(id).hidden = !agentsHere;
  const list = $("agents-list"), top = list.scrollTop;
  list.replaceChildren(...agentItems());
  list.scrollTop = top;
  markAgents();
}

// the one whose terminal is on screen
function markAgents() {
  for (const li of $("agents-list").querySelectorAll(".ag-row")) li.classList.toggle("on", panel === "term" && !!termOn && li.row.term === termOn.id);
}

// a section a folder, and one for your chats, each folding as the chats' do
function agentItems() {
  const items = [];
  if (agentsHere) items.push(...(agentFind ? foundAgents() : folderSections(agentRows, agentFolders)));
  const talks = agentFind ? [] : agentTalks();
  if (talks.length) items.push(...agentSection("agents:chats", { name: t("In your chats"), count: talks.length }, () => talks.map(chatLine)));
  if (!items.length) items.push(el("li", "nothing", t("No folder yet: + adds one.")));
  return items;
}

// a section's head and, open, its rows
function agentSection(key, { name, title, count, waits, buttons, menu, mark }, rows) {
  const open = !!agentFind || isOpenSec(key, true); // what is searched for shows
  const head = el("li", "sec" + (open ? "" : " shut"));
  head.appendChild(icon("caret-down"));
  if (mark) head.appendChild(Object.assign(icon(mark), { classList: "ico svc" }));
  head.appendChild(el("span", "t", name));
  if (title) head.title = title;
  head.append(...(buttons || []));
  if (!open && count) head.appendChild(el("span", "count" + (waits ? " waits" : ""), String(waits || count)));
  head.addEventListener("click", (e) => {
    if (e.target.closest(".more")) return;
    toggleSec(key, true);
    if (flyKey) fillFly();
  });
  if (menu) head.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    menu({ x: e.clientX, y: e.clientY });
  });
  if (!open) return [head];
  const ul = el("ul", "rows");
  ul.append(...rows());
  const body = el("li", "secbody");
  body.appendChild(ul);
  return [head, body];
}

const sectionButton = (ic, title, act) => {
  const b = el("button", "icon-btn more");
  b.title = title;
  b.appendChild(icon(ic));
  b.addEventListener("click", () => act(b));
  return b;
};

// the folders by name, or as found: the latest first
function folderSections(sessions, more, found) {
  const by = new Map(more.map((d) => [d, []]));
  for (const r of [...sessions].sort((a, b) => b.at - a.at)) {
    const d = agentFolder(r.dir);
    if (!by.has(d)) by.set(d, []);
    by.get(d).push(r);
  }
  const dirs = [...by.keys()];
  const same = (d) => dirs.filter((o) => lastPart(o) === lastPart(d)).length > 1;
  const name = (d) => (same(d) ? d.split(/[\\/]/).filter(Boolean).slice(-2).join("/") : lastPart(d));
  if (!found) dirs.sort((a, b) => name(a).localeCompare(name(b), LANG));
  return dirs.flatMap((d) => {
    const all = by.get(d);
    const open = all.filter((r) => r.state !== "ended").sort((a, b) => AGENT_STATES.indexOf(a.state) - AGENT_STATES.indexOf(b.state) || b.at - a.at);
    const ended = all.filter((r) => r.state === "ended");
    const menu = (at) => folderMenu(d, all, at);
    return agentSection("agents:" + d, {
      name: name(d), title: d, mark: "folder-simple", count: open.length, waits: open.filter((r) => r.state === "waiting").length, menu,
      buttons: [sectionButton("dots-three", t("More options"), menu), sectionButton("plus", t("New session in this folder"), () => agentIn(d))],
    }, () => {
      const rows = open.map(agentLine);
      if (found || endedOpen.has(d)) rows.push(...ended.map(agentLine));
      if (!found && ended.length) {
        const line = el("li", "agt-more", endedOpen.has(d) ? t("Hide the ended ones") : ended.length === 1 ? t("1 ended") : t("{0} ended", { 0: ended.length }));
        line.addEventListener("click", () => {
          endedOpen.has(d) ? endedOpen.delete(d) : endedOpen.add(d);
          drawAgents();
          if (flyKey) fillFly();
        });
        rows.push(line);
      }
      if (!rows.length) rows.push(el("li", "nothing", t("No session here: + opens one.")));
      return rows;
    });
  });
}

function folderMenu(d, all, at) {
  showMenu([
    { icon: "plus", label: t("New session in this folder"), act: () => agentIn(d) },
    { icon: "note-pencil", label: t("New session, with a first request…"), act: () => newAgent(d) },
    { icon: "folder-simple", label: t("Open the folder"), act: () => invoke("agent_show_folder", { dir: d }).catch((e) => toast(String(e))) },
    "-",
    // its open sessions keep it there
    { icon: "trash", label: t("Take the folder off the list"), off: all.some((r) => r.state !== "ended"), act: () => {
      keepFolders(agentFolders.filter((x) => x !== d));
      agentRows = agentRows.filter((r) => !all.includes(r));
      for (const r of all) invoke("agent_forget", { id: r.id }).catch((e) => toast(String(e)));
      drawAgents();
    } },
  ], at);
}

// a session in folder `d`, at once
const agentIn = (d) => openTerm("", d, (o) => invoke("agent_start", { new: { dir: d }, ...o })).catch((e) => toast(t("Couldn't: {0}", { 0: e })));

async function addFolder() {
  const got = await invoke("agent_folder").catch((e) => toast(String(e)));
  if (!got) return;
  const d = agentFolder(got);
  keepFolders([...agentFolders, d]);
  if (!isOpenSec("agents:" + d, true)) toggleSec("agents:" + d, true);
  drawAgents();
}

// ---- the search: the sessions open now, then the earlier conversations, as
// `claude --resume` offers them (past.rs), but of every folder

let agentFind = null; // { words, past: null while read, total }
let agentFindWait;

function foundAgents() {
  const words = fold(agentFind.words).split(/\s+/).filter(Boolean);
  const has = (...texts) => words.every((w) => fold(texts.filter(Boolean).join(" ")).includes(w));
  const open = agentRows.filter((r) => r.state !== "ended");
  const { past, total } = agentFind;
  const here = new Set(open.map((r) => r.id));
  const kept = new Map(agentRows.map((r) => [r.id, r]));
  const old = (past || []).filter((p) => !here.has(p.id)).map((p) => ({ ...p, name: (kept.get(p.id) || p).name || p.name, from: kept.get(p.id)?.from, state: "ended", term: null, why: "", place: "here", past: true }));
  const items = folderSections([...open.filter((r) => has(r.name, r.dir, r.from && r.from.title)), ...old], [], true);
  if (!past) items.push(el("li", "nothing", t("Loading…")));
  else if (total > past.length) items.push(el("li", "nothing", t("The latest {0} of {1}: write more to find the others", { 0: past.length, 1: total.toLocaleString(LANG) })));
  else if (!items.length) items.push(el("li", "nothing", t("Nothing found")));
  return items;
}

async function findAgents(words) {
  const at = (agentFind = { words, past: agentFind && agentFind.past, total: agentFind ? agentFind.total : 0 });
  drawAgents();
  const [past, total] = await invoke("agent_past", { words }).catch((e) => (toast(String(e)), [[], 0]));
  if (agentFind !== at) return;
  Object.assign(at, { past, total });
  drawAgents();
}

$("agents-find").addEventListener("click", () => {
  const box = $("agents-filters");
  box.hidden = !box.hidden;
  $("agents-find").classList.toggle("on", !box.hidden);
  clearTimeout(agentFindWait);
  if (box.hidden) {
    $("agents-filter").value = "";
    agentFind = null;
    return drawAgents();
  }
  $("agents-filter").focus();
  findAgents("");
});
$("agents-filter").addEventListener("input", () => {
  clearTimeout(agentFindWait);
  agentFindWait = setTimeout(() => findAgents($("agents-filter").value), 200);
});
$("agents-filter").addEventListener("keydown", (e) => {
  if (e.key === "Escape") return $("agents-find").click();
  const first = e.key === "Enter" && !e.isComposing && $("agents-list").querySelector(".ag-row");
  if (first) first.click();
});

FLY.agents = () => {
  if (!agentsShown()) return null;
  const ul = el("ul", "agt-fly");
  ul.append(...agentItems());
  return [el("h3", null, t("Agents")), ul];
};
dragHeight($("agents-grip"), $("agents-pane"), "--agents-h", "agentsHeight"); // panes.js
$("agents-new").addEventListener("click", addFolder);
$("agents-more").addEventListener("click", (e) => {
  const idle = agentRows.filter((r) => r.state === "idle" && terms.has(r.term));
  showMenu([
    idle.length > 0 && { icon: "stop", label: t("End the {0} that are ready, to free memory", { 0: idle.length }), act: () => idle.forEach((r) => termGone(terms.get(r.term))) },
    { icon: "note-pencil", label: t("New session, with a first request…"), act: () => newAgent() },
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
