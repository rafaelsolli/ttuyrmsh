"use strict";
// Lists of your own of Jira issues and GitHub issues and pull requests:
// "Tasks", at the calendar's foot, a section each, from a filter you paste
// (Jira's JQL, GitHub's issues filter, or the address of either's page).
// A row opens here, or as its own page (webHere, web.js).

let workLists = [];
// the services you have an account of, read while no list shows: the block
// shows for them too, its + making the first list
let workHas = { jira: false, github: false };
const workShown = () => workLists.some((l) => featureOn(l.source));
// list id → { rows, page, error, busy, at }; the last rows kept for the next start
const workRows = new Map(Object.entries(JSON.parse(localStorage.getItem("workRows") || "{}")).map(([k, v]) => [k, { ...v, at: 0 }]));
// each list read again every so many minutes (its dialog); 0: only by
// hand. The head's refresh button reads them all, its ring counting down
// to the next list due.
const WORK_EVERIES = [1, 2, 5, 10, 15, 30, 60, 0];
const workEveryOf = (l) => (l.every != null ? l.every : 5) * 60e3;
// folded ones too: their heads show how many rows they have
const workShownLists = () => workLists.filter((l) => featureOn(l.source));
const workEveryLabel = (m) => (m ? t("Every {0} min", { 0: m }) : t("Only by hand"));

async function loadWork() {
  if (!LIVE) return;
  try {
    workLists = await invoke("work_lists");
  } catch (e) {
    console.warn("work lists", e);
  }
  if (!workShown()) {
    try {
      const acc = await invoke("work_accounts");
      workHas = { jira: acc.jira.length > 0, github: acc.github.length > 0 };
    } catch (e) {
      console.warn("work accounts", e);
    }
  }
  drawTasks();
}

function keepWorkRows() {
  const out = {};
  for (const [id, v] of workRows) if (v.rows) out[id] = { rows: v.rows, page: v.page };
  localStorage.setItem("workRows", JSON.stringify(out));
}

async function readWork(id) {
  const had = workRows.get(id) || {};
  if (had.busy) return;
  workRows.set(id, { ...had, busy: true });
  drawWorkRing();
  try {
    const [rows, page] = await invoke("work_items", { id });
    workRows.set(id, { rows, page, at: Date.now() });
    const l = workLists.find((x) => x.id === id);
    if (l) noticeWork(l, had.rows, rows, !!had.at); // notices.js
    keepWorkRows();
  } catch (e) {
    workRows.set(id, { ...had, busy: false, error: String(e), at: Date.now() });
  }
  drawTasks();
  drawWorkRing();
}

// what its search keeps: words, and chips (only one service, only open)
const workView = { words: "", only: { jira: false, github: false, open: false } };
const workKeeps = (r) => {
  if (workView.only.open && ["done", "merged", "closed"].includes(r.state)) return false;
  const f = fold(workView.words.trim());
  return !f || [r.title, r.key, r.who, r.author, r.status, t(r.status || "")].some((x) => x && fold(String(x)).includes(f));
};

function workSections() {
  if (!LIVE) return [];
  return workLists.filter((l) => featureOn(l.source) && (workView.only.jira === workView.only.github || workView.only[l.source])).map((l) => {
    const key = "work:" + l.id;
    return {
      key,
      name: l.name,
      inbox: true, // open at first
      list: l,
      head: (open) => {
        const head = el("li", "sec" + (open ? "" : " shut"));
        head.dataset.sec = key;
        tintHead(head, key);
        head.appendChild(icon("caret-down"));
        // its own icon, else its service's mark
        head.appendChild(Object.assign(icon(icons[key] || (l.source === "jira" ? "kanban" : "github-logo")), { classList: icons[key] ? "ico own" : "ico svc" }));
        head.appendChild(el("span", "t", l.name));
        const more = el("button", "icon-btn more");
        more.title = t("More options");
        more.appendChild(icon("dots-three"));
        head.appendChild(more);
        const got = workRows.get(l.id);
        if (!open && got && got.rows && got.rows.length) head.appendChild(el("span", "count", got.rows.length >= 50 ? "50+" : String(got.rows.length)));
        return head;
      },
      rows: (ul) => {
        const got = workRows.get(l.id) || {};
        // never read since the start: now (then on the ring's time)
        if (!got.busy && !got.at) setTimeout(() => readWork(l.id), 0);
        if (got.error) ul.appendChild(el("li", "nothing", t("Couldn't read this list: {0}", { 0: got.error })));
        if (!got.rows) {
          if (!got.error) ul.appendChild(el("li", "nothing", t("Loading…")));
          return;
        }
        const kept = got.rows.filter(workKeeps);
        if (!kept.length) ul.appendChild(el("li", "nothing", t("Nothing here")));
        for (const r of kept) ul.appendChild(workRow(r, l.source, l.id));
      },
    };
  });
}

const WORK_DONE = new Set(["done", "merged", "closed"]);

// the lists under the calendar, each folding as a chat section does
function drawTasks() {
  const lists = workSections();
  const any = workShown();
  $("tasks").hidden = !any && !["jira", "github"].some((s) => workHas[s] && featureOn(s));
  $("tasks").classList.toggle("no-lists", !any); // its + stays in sight
  const title = $("tasks").querySelector("h2");
  title.textContent = t("Tasks");
  // each once, though in more than one list; not of the lists you left out
  // (their dialog, sections.js)
  const open = new Set(workShownLists().filter((l) => !icons["uncounted:work:" + l.id]).flatMap((l) => ((workRows.get(l.id) || {}).rows || []).filter((r) => !WORK_DONE.has(r.state)).map((r) => r.key)));
  paneCount(title, open.size, t("Open tasks in your lists")); // panes.js
  for (const b of $("tasks-chips").children) b.classList.toggle("on", workView.only[b.dataset.f]);
  if (!lists.length) return $("work-list").replaceChildren(el("li", "nothing", any ? t("Nothing here") : t("No list yet: + makes one.")));
  const ul = $("work-list");
  const kept = ul.scrollTop;
  const frag = document.createDocumentFragment();
  for (const w of inOrder(lists.map((x) => ({ key: x.key, w: x })))) {
    const open = isOpenSec(w.key, true);
    frag.appendChild(w.w.head(open));
    if (!open) continue;
    const body = el("li", "secbody");
    body.dataset.sec = w.key;
    const rows = el("ul", "rows");
    rows.setAttribute("role", "group");
    w.w.rows(rows);
    body.appendChild(rows);
    frag.appendChild(body);
  }
  ul.replaceChildren(frag);
  ul.scrollTop = kept;
}

// the head's buttons: …, search, new list, filter
$("tasks-more").addEventListener("click", (e) => showMenu([
  { icon: "gear-six", label: t("Tasks settings"), act: () => openSettings("tasks") },
], e.currentTarget));
$("tasks-refresh").addEventListener("click", () => refreshWork());

// every list on screen read again, and the ring starts over
function refreshWork() {
  for (const l of workShownLists()) readWork(l.id);
  drawWorkRing();
}

// the list due soonest: when, and its period
function workSoonest() {
  let best = null;
  for (const l of workShownLists()) {
    const every = workEveryOf(l);
    const at = (workRows.get(l.id) || {}).at;
    if (!every || !at) continue;
    const next = at + every;
    if (!best || next < best.next) best = { next, every };
  }
  return best;
}

// the ring: full just after a read, empty when the next list is due; turning while one runs
function drawWorkRing() {
  const b = $("tasks-refresh");
  const soon = workSoonest();
  const left = soon ? Math.max(0, soon.next - Date.now()) / soon.every : 0;
  b.style.setProperty("--left", left.toFixed(2)); // a pixel of it
  b.classList.toggle("busy", [...workRows.values()].some((v) => v.busy));
  b.classList.toggle("by-hand", !soon);
  b.title = soon ? t("Refresh now (next in {0})", { 0: Math.max(1, Math.ceil((soon.next - Date.now()) / 60e3)) + " min" }) : t("Refresh now");
}
$("tasks-find").addEventListener("click", () => {
  const box = $("tasks-filters");
  box.hidden = !box.hidden;
  $("tasks-find").classList.toggle("on", !box.hidden);
  // closing it takes its words and chips away
  if (box.hidden) {
    $("tasks-filter").value = "";
    workView.words = "";
    workView.only = { jira: false, github: false, open: false };
  } else $("tasks-filter").focus();
  drawTasks();
});
$("tasks-filter").addEventListener("input", () => {
  workView.words = $("tasks-filter").value;
  drawTasks();
});
$("tasks-filter").addEventListener("keydown", (e) => e.key === "Escape" && $("tasks-find").click());
$("tasks-new").addEventListener("click", (e) => showMenu([
  featureOn("jira") && { icon: "kanban", label: t("New Jira list"), act: () => workListDialog("jira") },
  featureOn("github") && { icon: "github-logo", label: t("New GitHub list"), act: () => workListDialog("github") },
].filter(Boolean), e.currentTarget));
for (const b of $("tasks-chips").children)
  b.addEventListener("click", () => {
    workView.only[b.dataset.f] = !workView.only[b.dataset.f];
    drawTasks();
  });

$("work-list").addEventListener("click", (e) => {
  const li = e.target.closest(".chat");
  if (li && li.work) return openWorkItem(li.listId, li.work);
  const sec = e.target.closest(".sec");
  if (!sec) return;
  const more = e.target.closest(".more");
  if (more) return workSectionMenu(sec.dataset.sec, more);
  toggleSec(sec.dataset.sec, true);
});
$("work-list").addEventListener("contextmenu", (e) => {
  const li = e.target.closest(".chat");
  if (li && li.work) {
    e.preventDefault();
    return workRowMenu(li, { x: e.clientX, y: e.clientY });
  }
  const sec = e.target.closest(".sec");
  if (!sec) return;
  e.preventDefault();
  workSectionMenu(sec.dataset.sec, { x: e.clientX, y: e.clientY });
});
// its top line drags: more calendar or more tasks (double click: as it was)
{
  dragHeight($("tasks").querySelector(".tasks-grip"), $("tasks"), "--tasks-h", "tasksHeight", { pane: "tasks", prop: "--music-h", key: "musicHeight" }); // panes.js
}

function workRowMenu(li, anchor) {
  const l = workLists.find((x) => x.id === li.listId);
  if (!l) return;
  const r = li.work;
  showMenu([
    ...(actionsOn() ? [...actionItems(workAction(l.id, r, l.source)), "-"] : []), // actions.js
    { icon: "arrow-square-out", label: l.source === "jira" ? t("Open in Jira") : t("Open in GitHub"), act: () => invoke("open_url", { url: r.url }).catch((e) => toast(String(e))) },
    { icon: "link", label: t("Copy link"), act: () => { copy(r.url); toast(t("Link copied")); } },
  ], anchor);
}

// how far an open pull request is, as GitHub colors it: green once approved
// (whatever is still in the way, its words say), red when stopped, yellow
// while it waits for a review, orange when that review is yours
function prMark(r) {
  if (r.kind !== "pr" || r.state !== "open") return "";
  if (/^(approved|ready)/.test(r.status)) return " pr-ok";
  if (r.status === "your review requested") return " pr-ask";
  return ["changes requested", "merge conflicts", "checks failing"].includes(r.status) ? " pr-bad" : " pr-wait";
}

// as a session's in Agents: who has it (Jira's assignee; on
// GitHub, who opened it) with its state's dot, the title,
// and under it the status and the key
function workRow(r, source, listId) {
  const li = el("li", "chat work st-" + r.state + prMark(r));
  li.listId = listId;
  li.setAttribute("role", "option");
  li.work = r;
  const status = source === "github" ? t(r.status) : r.status;
  // rows kept from before the author came: GitHub's `who` is them too
  const author = r.author || (source === "github" ? r.who : "");
  li.title = [r.title, r.key + " · " + status, r.yours && t("Your turn"), author && t("Author") + ": " + author, source === "jira" && t("Assignee") + ": " + (r.who || t("Unassigned"))].filter(Boolean).join("\n");
  const mark = el("span", "ag-mark");
  mark.appendChild(workFace(source === "jira" ? r.who : author, 32, r.face));
  const name = el("span", "name");
  name.appendChild(el("span", "t", r.title || r.key));
  // the repo's owner is on hover
  li.append(mark, name, el("span", "when", r.ms ? listTime(r.ms) : ""), el("span", "prev", [status, r.key.replace(/^[^/#]+\//, "")].filter(Boolean).join(" · ")));
  return li;
}

// on its service's own page: here when that is on (web.js), else in your browser
function openWork(r, source) {
  if (webHere()) return openWeb(r, source);
  invoke("open_url", { url: r.url }).catch((e) => toast(String(e)));
}

// ---- one issue or pull request, in the conversation's place ----------------
// Its page's parts as the service has them: the facts, the checks, reviews
// and files of a pull request, a Jira issue's parent, subtasks and links,
// the description and the comments. Its own page stays a click away.

let workOpen = null; // { listId, row, source }


function openWorkItem(listId, row) {
  readNotices((n) => n.kind === "task" && n.to === row.key); // notices.js
  const l = workLists.find((x) => x.id === listId);
  if (!l || webHere()) return openWork(row, l ? l.source : "");
  if (typeof closeMail === "function") closeMail();
  closeResults();
  closeSide();
  if (!panel) {
    $("conv").hidden = true;
    $("empty").hidden = true;
  }
  panel = "work";
  tellViewing();
  workOpen = { listId, row, source: l.source };
  for (const li of document.querySelectorAll("#work-list .chat")) li.classList.toggle("on", li.work && li.work.key === row.key);
  $("panel").hidden = false;
  $("panel").replaceChildren(workHead(row, l.source), el("p", "nothing", t("Loading…")));
  readWorkItem();
}

async function readWorkItem() {
  const at = workOpen;
  if (!at) return;
  try {
    const d = await invoke("work_item", { id: at.listId, key: at.row.key });
    if (workOpen !== at || panel !== "work") return;
    drawWorkItem(d, at.source);
  } catch (e) {
    if (workOpen !== at || panel !== "work") return;
    $("panel").replaceChildren(workHead(at.row, at.source), el("p", "nothing", t("Couldn't read it: {0}", { 0: String(e) })));
  }
}

// the bar above it: where it is (the repo, or the project), and the
// buttons; the page itself is drawn as its service draws it
function workHead(r, source) {
  const head = el("div", "res-head wk-head");
  const where = el("div", "wk-crumbs");
  if (source === "github") {
    const [repo, n] = (r.key || "").split("#");
    where.append(icon("github-logo"), el("span", null, repo || ""), el("span", "wk-sep", "/"), el("span", null, (r.kind === "pr" ? t("Pull requests") : t("Issues")) + (n ? " #" + n : "")));
  } else {
    const proj = (r.key || "").split("-")[0];
    where.append(el("span", "jr-crumb", t("Projects")), el("span", "wk-sep", "/"), el("span", "jr-crumb", proj), el("span", "wk-sep", "/"), jiraType(r.kind), el("span", "jr-crumb", r.key));
  }
  const web = el("button", "icon-btn");
  web.title = source === "jira" ? t("Open in Jira") : t("Open in GitHub");
  web.appendChild(icon("arrow-square-out"));
  web.addEventListener("click", () => openWork(r));
  const again = el("button", "icon-btn");
  again.title = t("Refresh");
  again.appendChild(icon("arrows-clockwise"));
  again.addEventListener("click", () => readWorkItem());
  const x = el("button", "icon-btn");
  x.appendChild(icon("x"));
  x.title = t("Close");
  x.addEventListener("click", () => {
    workOpen = null;
    for (const li of document.querySelectorAll("#work-list .chat.on")) li.classList.remove("on");
    closePanel();
  });
  head.append(where, actionsButton(workAction(workOpen.listId, r, source)), web, again, x);
  return head;
}

const workWhen = (ms) => new Date(Number(ms)).toLocaleString(LANG, { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
// "2 days ago", as both pages say it; the full time on hover
function workAgo(ms) {
  const s = (Number(ms) - Date.now()) / 1000;
  const rtf = new Intl.RelativeTimeFormat(LANG, { numeric: "auto" });
  const [n, unit] = Math.abs(s) < 60 ? [s, "second"] : Math.abs(s) < 3600 ? [s / 60, "minute"] : Math.abs(s) < 86400 ? [s / 3600, "hour"] : Math.abs(s) < 30 * 86400 ? [s / 86400, "day"] : Math.abs(s) < 365 * 86400 ? [s / (30 * 86400), "month"] : [s / (365 * 86400), "year"];
  const span = el("span", "wk-ago", rtf.format(Math.round(n), unit));
  span.title = workWhen(ms);
  return span;
}
// a person as both pages show one: a round picture (here, their initials)
// the pictures of the item open (name → address), and who you are
let workFaces = new Map();
const workMe = () => (typeof ME_NAME === "string" && ME_NAME) || t("You");
function workFace(name, size, face) {
  const f = el("span", "wk-face", name ? initials(name) : "?");
  f.style.setProperty("--face", `hsl(${hash(name || "?") % 360} 45% 45%)`);
  if (size) f.style.setProperty("--size", size + "px");
  const url = face || (name && workFaces.get(name));
  if (url) {
    const img = el("img");
    img.src = url;
    img.alt = "";
    img.onerror = () => img.remove();
    f.appendChild(img);
  }
  return f;
}
const workFact = (d, what) => (d.facts.find(([k]) => k === what) || [])[1] || "";
const workHtml = (cls, html, empty) => {
  const box = el("div", "wk-html " + cls);
  if (html) box.innerHTML = html; // sanitized in Rust (ammonia)
  else if (empty) box.appendChild(el("p", "wk-muted", empty));
  return box;
};
function workLinksOut(root) {
  root.addEventListener("click", (e) => {
    const a = e.target.closest(".wk-html a[href]");
    if (!a) return;
    e.preventDefault();
    invoke("open_url", { url: a.href }).catch(() => {});
  });
}

function drawWorkItem(d, source) {
  workFaces = new Map(d.avatars || []);
  const page = source === "github" ? githubPage(d) : jiraPage(d);
  workLinksOut(page);
  $("panel").replaceChildren(workHead({ ...workOpen.row, title: d.title, state: d.state, kind: d.kind }, source), page);
}

// ---- acting on it: a move (Jira's transitions, GitHub's close or reopen),
// a pull request's review, a comment. Seen by the people on it.

async function workDo(what, arg, text, done) {
  const at = workOpen;
  if (!at) return false;
  try {
    await invoke("work_act", { id: at.listId, key: at.row.key, what, arg: arg || null, text: text || null });
    toast(done);
    readWorkItem();
    if (typeof readWork === "function") readWork(at.listId);
    return true;
  } catch (e) {
    toast(t("Couldn't do it: {0}", { 0: String(e) }));
    return false;
  }
}

async function workMoves() {
  const at = workOpen;
  const moves = await invoke("work_moves", { id: at.listId, key: at.row.key });
  return workOpen === at ? moves : null;
}

function workSectionMenu(key, anchor) {
  const l = workLists.find((x) => "work:" + x.id === key);
  if (!l) return;
  const got = workRows.get(l.id) || {};
  showMenu([
    { icon: "arrows-clockwise", label: t("Refresh"), act: () => readWork(l.id) },
    got.page && { icon: "arrow-square-out", label: l.source === "jira" ? t("Open in Jira") : t("Open in GitHub"), act: () => openWork({ url: got.page, title: l.name }, l.source) },
    { icon: "pencil-simple", label: t("Edit section…"), act: () => sectionDialog({ kind: "work", source: l.source, list: l }) },
    "-",
    { icon: "trash", label: t("Remove list"), act: () => removeWorkList(l) },
  ].filter(Boolean), anchor);
}

const WORK_HINT = {
  jira: "Paste the JQL, or the address of Jira's page with the filter (its site comes with it). E.g. assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC",
  github: "Paste the filter of GitHub's issues page, or its address (the repo comes with it). E.g. is:pr is:open review-requested:@me. Empty: the repository's open ones.",
};

// a new list, or `l` changed: its name and filter; the account too, if missing
// a new list, or one changed: the sections' dialog (sections.js)
const workListDialog = (source, l) => sectionDialog({ kind: "work", source, list: l });

function removeWorkList(l) {
  confirmDialog(t("Remove the list {0}?", { 0: l.name }), t("Remove"), async () => {
    try {
      await invoke("work_remove_list", { id: l.id });
    } catch (e) {
      return toast(t("Couldn't: {0}", { 0: e }));
    }
    workRows.delete(l.id);
    keepWorkRows();
    loadWork();
  });
}

// Settings ▸ Jira and GitHub: each its accounts first; its lists once there
// is one
function workSettings() {
  const jira = el("div");
  const github = el("div");
  const draw = async () => {
    const acc = await invoke("work_accounts").catch(() => ({ jira: [], github: [] }));
    const jl = el("div", "acct-list");
    jl.append(...acc.jira.map((a) => acctLine("kanban", a.email, a.site.replace(/^https?:\/\//, ""), () => invoke("work_remove_jira", { key: a.key }), draw)));
    const gl = el("div", "acct-list");
    gl.append(...acc.github.map((a) => acctLine("github-logo", a.login, a.from === "gh" ? t("no token: the gh program's login") : t("token"), a.from === "token" ? () => invoke("work_remove_github", { login: a.login }) : null, draw)));
    jira.replaceChildren(group(t("Jira"), t("Lists of issues from a JQL filter. One account per site and e-mail, each with an API token."),
      ...(acc.jira.length ? [jl, featureToggle("jira", t("Show Jira lists"), null, draw)] : [el("p", "hint", t("No Jira account yet."))]),
      ...(acc.jira.length && featureOn("jira") ? [addButton(t("New Jira list"), () => workListDialog("jira"))] : []),
      addButton(t("Add a Jira account"), () => addJiraAccount(draw))),
      ...(acc.jira.length && featureOn("jira") ? [noticeGroup([ // settings.js
        ["jiraNew", t("An issue new in a list")],
        ["jiraChanged", t("An issue that changed status")],
      ], t("Jira notifications"))] : []));
    github.replaceChildren(group(t("GitHub"), t("Lists of issues and pull requests from a filter. One token per account (the company's, your own…); without one, the gh program's login, if there is one."),
      ...(acc.github.length ? [gl, featureToggle("github", t("Show GitHub lists"), null, draw)] : [el("p", "hint", t("No GitHub account yet."))]),
      ...(acc.github.length && featureOn("github") ? [addButton(t("New GitHub list"), () => workListDialog("github"))] : []),
      addButton(t("Add a GitHub account"), () => addGithubAccount(draw))),
      ...(acc.github.length && featureOn("github") ? [noticeGroup([
        ["ghReview", t("Your review is asked for")],
        ["ghAsked", t("Changes asked for, or comments, on your pull request")],
        ["ghBroken", t("Checks failing, or conflicts, on your pull request")],
        ["ghReady", t("Your pull request approved, or ready to merge")],
        ["ghDone", t("Merged, closed or reopened"), t("While the list still shows it: one of only open ones drops it")],
        ["ghNew", t("Another issue or pull request new in a list")],
      ], t("GitHub notifications"))] : []));
  };
  jira.appendChild(el("p", "hint", t("Loading…")));
  draw();
  return [jira, github];
}

// each list on screen read again on its own time
setInterval(() => {
  if (!LIVE) return;
  if (!document.hidden)
    for (const l of workShownLists()) {
      const got = workRows.get(l.id) || {};
      const every = workEveryOf(l);
      // never read since the start (a folded one), or due
      if (!got.busy && (!got.at || (every && Date.now() >= got.at + every))) readWork(l.id);
    }
  drawWorkRing();
}, 1000);

loadWork();
