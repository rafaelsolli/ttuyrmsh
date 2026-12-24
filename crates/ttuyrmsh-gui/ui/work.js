"use strict";
// Lists of your own of Jira issues and GitHub issues and pull requests:
// "Tasks", at the calendar's foot, a section each, from a filter you paste
// (Jira's JQL, GitHub's issues filter, or the address of either's page).
// A row opens on the web.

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
  return !f || [r.title, r.key, r.who, r.status].some((x) => x && fold(String(x)).includes(f));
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

// the lists under the calendar, each folding as a chat section does
function drawTasks() {
  const lists = workSections();
  const any = workShown();
  $("tasks").hidden = !any && !["jira", "github"].some((s) => workHas[s] && featureOn(s));
  $("tasks").classList.toggle("no-lists", !any); // its + stays in sight
  $("tasks").querySelector("h2").textContent = t("Tasks");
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
  b.style.setProperty("--left", left.toFixed(4));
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
  const sec = e.target.closest(".sec");
  if (!sec) return;
  e.preventDefault();
  workSectionMenu(sec.dataset.sec, { x: e.clientX, y: e.clientY });
});
// its top line drags: more calendar or more tasks (double click: as it was)
{
  const h = localStorage.getItem("tasksHeight");
  if (h) $("agenda").style.setProperty("--tasks-h", h);
  const grip = $("tasks").querySelector(".tasks-grip");
  grip.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    const pane = $("agenda").getBoundingClientRect();
    const move = (ev) => $("agenda").style.setProperty("--tasks-h", Math.round(Math.min(pane.height - 160, Math.max(96, pane.bottom - ev.clientY))) + "px");
    addEventListener("pointermove", move);
    addEventListener("pointerup", () => {
      removeEventListener("pointermove", move);
      localStorage.setItem("tasksHeight", $("agenda").style.getPropertyValue("--tasks-h"));
    }, { once: true });
  });
  grip.addEventListener("dblclick", () => {
    $("agenda").style.removeProperty("--tasks-h");
    localStorage.removeItem("tasksHeight");
  });
}

// Jira's or GitHub's state, as a mark and a word
const WORK_ICON = { todo: "note", doing: "arrows-clockwise", done: "check-circle", open: "warning-circle", draft: "pencil-simple-line", merged: "check-circle", closed: "x" };

function workRow(r, source, listId) {
  const li = el("li", "chat work st-" + r.state);
  li.listId = listId;
  li.setAttribute("role", "option");
  li.work = r;
  li.title = [r.key, r.status, r.who].filter(Boolean).join(" · ");
  const mark = el("span", "wk-mark");
  mark.appendChild(icon(r.kind === "pr" ? "code" : r.kind === "Bug" ? "bug" : WORK_ICON[r.state] || "note"));
  const name = el("span", "name");
  name.appendChild(el("span", "t", r.title || r.key));
  const status = source === "github" ? t(r.status) : r.status;
  const prev = el("span", "prev", [r.key, status, r.who].filter(Boolean).join(" · "));
  li.append(mark, name, el("span", "when", r.ms ? listTime(r.ms) : ""), prev);
  return li;
}

function openWork(r) {
  invoke("open_url", { url: r.url }).catch((e) => toast(String(e)));
}

// ---- one issue or pull request, in the conversation's place ----------------
// Its page's parts as the service has them: the facts, the checks, reviews
// and files of a pull request, a Jira issue's parent, subtasks and links,
// the description and the comments. Its own page stays a click away.

let workOpen = null; // { listId, row, source }


function openWorkItem(listId, row) {
  const l = workLists.find((x) => x.id === listId);
  if (!l) return openWork(row);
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
  head.append(where, web, again, x);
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
function workFace(name, size) {
  const f = el("span", "wk-face", name ? initials(name) : "?");
  f.style.setProperty("--face", `hsl(${hash(name || "?") % 360} 45% 45%)`);
  if (size) f.style.setProperty("--size", size + "px");
  const url = name && workFaces.get(name);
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

// ---- GitHub: its pull request (or issue) page, as it is now -----------------

const GH_CHECK = { success: ["check", "ok"], failure: ["x", "bad"], cancelled: ["prohibit", "muted"], pending: ["circle-dashed", "wait"], skipped: ["minus", "muted"], neutral: ["minus", "muted"] };

// a label in its own colour, as GitHub works it out for each theme
function ghLabel(name, hex) {
  const p = el("span", "gh-label", name);
  const c = /^[0-9a-f]{6}$/i.test(hex || "") ? hex : "8b949e";
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(c.slice(i, i + 2), 16));
  p.style.setProperty("--lr", r);
  p.style.setProperty("--lg", g);
  p.style.setProperty("--lb", b);
  // light: the colour itself, the text dark or white as it reads
  p.style.setProperty("--l-text", (r * 299 + g * 587 + b * 114) / 1000 > 150 ? "#1f2328" : "#ffffff");
  return p;
}

function githubPage(d) {
  const pr = d.kind === "pr";
  const n = d.key.split("#")[1] || "";
  const author = workFact(d, "author");
  const page = el("div", "gh");
  const title = el("h1", "gh-title");
  title.append(el("bdi", null, d.title), document.createTextNode(" "), el("span", "gh-num", "#" + n));
  const state = el("span", "gh-state st-" + d.state);
  const [word, ic] = pr
    ? { open: ["Open", "git-pull-request"], draft: ["Draft", "git-pull-request"], merged: ["Merged", "git-merge"], closed: ["Closed", "git-pull-request"] }[d.state] || [d.status, "git-pull-request"]
    : { open: ["Open", "record"], closed: ["Closed", "check-circle"] }[d.state] || [d.status, "record"];
  state.append(icon(ic), el("span", null, t(word)));
  const meta = el("div", "gh-meta");
  meta.appendChild(state);
  const line = el("span", "gh-meta-text");
  const [head, base] = workFact(d, "branch").split(" → ");
  if (pr && head) {
    const commits = Number(workFact(d, "commits")) || d.commits.length;
    const copy = el("button", "gh-icon-btn");
    copy.title = t("Copy");
    copy.appendChild(icon("copy"));
    copy.addEventListener("click", () => navigator.clipboard.writeText(head).then(() => toast(t("Copied"))));
    line.append(el("b", null, author), document.createTextNode(" " + (d.state === "merged" ? t("merged {0} commits into", { 0: commits }) : t("wants to merge {0} commits into", { 0: commits })) + " "), el("code", "gh-ref", base || ""), document.createTextNode(" " + t("from") + " "), el("code", "gh-ref", head), copy);
  } else {
    line.append(el("b", null, author || ""), document.createTextNode(" " + t("opened this issue") + " "), workAgo(workFact(d, "created")), document.createTextNode(" · " + t("{0} comments", { 0: d.comments.length })));
  }
  meta.appendChild(line);
  page.append(title, meta);
  // the tabs
  const tabs = el("nav", "gh-tabs");
  const views = {}, buttons = {};
  const tab = (key, ic, label, count) => {
    const b = el("button", "gh-tab");
    b.type = "button";
    b.append(icon(ic), el("span", null, label));
    if (count != null && count !== "") b.appendChild(el("span", "gh-count", String(count)));
    b.addEventListener("click", () => show(key));
    tabs.appendChild(b);
    buttons[key] = b;
  };
  tab("conv", "chat-circle-text", t("Conversation"), d.comments.length);
  if (pr) {
    tab("commits", "git-commit", t("Commits"), workFact(d, "commits") || d.commits.length);
    if (d.checks.length) tab("checks", "check-square", t("Checks"), d.checks.length);
    tab("files", "git-diff", t("Files changed"), workFact(d, "files") || d.files.length);
    const [add, del] = workFact(d, "changes").split(" ");
    const stat = el("span", "gh-diffstat");
    const a = Number((add || "0").replace(/\D/g, "")), r = Number((del || "0").replace(/\D/g, ""));
    stat.append(el("span", "gh-add", add || ""), el("span", "gh-del", (del || "").replace("−", "-")), ghSquares(a, r));
    tabs.appendChild(stat);
  }
  const show = (key) => {
    for (const [k, b] of Object.entries(buttons)) b.classList.toggle("on", k === key);
    for (const [k, v] of Object.entries(views)) v.hidden = k !== key;
  };
  page.appendChild(tabs);
  const layout = el("div", "gh-layout");
  const main = el("div", "gh-main");
  const timeline = el("div", "gh-timeline");
  timeline.appendChild(ghComment(author, workFact(d, "created"), d.body_html, author, t("No description provided.")));
  // the timeline as GitHub gives it; without one (an older answer), the comments and reviews
  const events = d.events.length
    ? d.events
    : [...d.comments.map((c) => ({ kind: "commented", who: c.who, ms: c.ms, html: c.html })), ...d.reviews.filter((r) => r.state !== "pending").map((r) => ({ kind: "reviewed", who: r.who, ms: r.ms, html: r.html, state: r.state }))].sort((a, b) => a.ms - b.ms);
  for (const e of events) {
    const item = ghEvent(e, author, pr);
    if (item) timeline.appendChild(item);
  }
  main.appendChild(timeline);
  if (pr && d.state !== "merged" && d.state !== "closed") main.appendChild(githubMergeBox(d));
  main.appendChild(githubCommentForm(d));
  layout.append(main, githubSide(d, events));
  views.conv = layout;
  page.appendChild(layout);
  if (pr) {
    page.appendChild((views.commits = githubCommits(d)));
    if (buttons.checks) page.appendChild((views.checks = githubChecks(d)));
    page.appendChild((views.files = githubFiles(d)));
  }
  show("conv");
  return page;
}

function ghSquares(add, del) {
  const sq = el("span", "gh-squares");
  const total = add + del;
  const green = total ? Math.round((add / total) * 5) : 0;
  const red = total ? Math.min(5 - green, Math.round((del / total) * 5)) : 0;
  for (let i = 0; i < 5; i++) sq.appendChild(el("i", i < green ? "a" : i < green + red ? "d" : "n"));
  return sq;
}

function ghComment(who, ms, html, author, empty, verb) {
  const item = el("div", "gh-item");
  const box = el("div", "gh-comment");
  const head = el("div", "gh-comment-head");
  const text = el("span", "gh-comment-who");
  text.append(el("b", null, who || "?"), document.createTextNode(" " + (verb || t("commented")) + " "), ms ? workAgo(ms) : "");
  head.appendChild(text);
  if (who && who === author) head.appendChild(el("span", "gh-label-role", t("Author")));
  box.append(head, workHtml("gh-body markdown", html, empty));
  item.append(workFace(who, 40), box);
  return item;
}

// a line of the timeline: its icon on the line, a small picture, who and what
function ghLine(ic, cls, who, ...what) {
  const row = el("div", "gh-event");
  const badge = el("span", "gh-badge " + (cls || ""));
  badge.appendChild(icon(ic));
  const text = el("div", "gh-event-text");
  if (who) text.append(workFace(who, 20), el("b", null, who), document.createTextNode(" "));
  for (const w of what) text.append(typeof w === "string" ? document.createTextNode(w + " ") : w, document.createTextNode(" "));
  row.append(badge, text);
  return row;
}

function ghEvent(e, author, pr) {
  const x = e.extra || [];
  const ago = () => (e.ms ? workAgo(e.ms) : "");
  switch (e.kind) {
    case "commented":
      return ghComment(e.who, e.ms, e.html, author);
    case "reviewed": {
      const [ic, cls, word] = e.state === "approved" ? ["check", "ok", t("approved these changes")] : e.state === "changes_requested" ? ["git-diff", "bad", t("requested changes")] : ["eye", "", t("reviewed")];
      const wrap = el("div", "gh-review");
      const line = ghLine(ic, cls, null);
      line.classList.add("gh-event-big");
      line.querySelector(".gh-event-text").append(el("b", null, e.who), document.createTextNode(" " + word + " "), ago());
      line.insertBefore(workFace(e.who, 40), line.firstChild);
      wrap.appendChild(line);
      if (e.html) {
        const c = ghComment(e.who, 0, e.html, author, null, t("left a comment"));
        c.classList.add("gh-review-body");
        c.querySelector(".wk-face").style.visibility = "hidden";
        wrap.appendChild(c);
      }
      return wrap;
    }
    case "committed": {
      const row = ghLine("git-commit", "", e.who);
      const msg = el("code", "gh-commit-msg", x[1] || "");
      row.querySelector(".gh-event-text").appendChild(msg);
      row.appendChild(el("code", "gh-sha", x[0] || ""));
      return row;
    }
    case "labeled":
    case "unlabeled":
      return ghLine("tag", "", e.who, e.kind === "labeled" ? t("added") : t("removed"), ghLabel(x[0], x[1]), t("label"), ago());
    case "assigned":
    case "unassigned":
      return x[0] === e.who ? ghLine("user", "", e.who, e.kind === "assigned" ? t("self-assigned this") : t("removed their assignment"), ago()) : ghLine("user", "", e.who, e.kind === "assigned" ? t("assigned") : t("unassigned"), el("b", null, x[0] || ""), ago());
    case "review_requested":
      return ghLine("eye", "", e.who, t("requested a review from"), el("b", null, x[0] || ""), ago());
    case "review_request_removed":
      return ghLine("eye", "", e.who, t("removed the request for review from"), el("b", null, x[0] || ""), ago());
    case "renamed": {
      const from = el("del", null, x[0] || ""), to = el("ins", null, x[1] || "");
      return ghLine("pencil-simple", "", e.who, t("changed the title"), from, to, ago());
    }
    case "milestoned":
      return ghLine("flag", "", e.who, t("added this to the"), el("b", null, x[0] || ""), t("milestone"), ago());
    case "demilestoned":
      return ghLine("flag", "", e.who, t("removed this from the"), el("b", null, x[0] || ""), t("milestone"), ago());
    case "closed":
      return ghLine(pr ? "git-pull-request" : "check-circle", pr ? "bad" : "done", e.who, pr ? t("closed this") : t("closed this as completed"), ago());
    case "reopened":
      return ghLine(pr ? "git-pull-request" : "record", "ok", e.who, t("reopened this"), ago());
    case "merged":
      return ghLine("git-merge", "merged", e.who, t("merged this"), ago());
    case "ready_for_review":
      return ghLine("eye", "", e.who, t("marked this pull request as ready for review"), ago());
    case "convert_to_draft":
      return ghLine("git-pull-request", "", e.who, t("marked this pull request as draft"), ago());
    case "head_ref_force_pushed":
      return ghLine("git-branch", "", e.who, t("force-pushed the branch"), ago());
    case "head_ref_deleted":
      return ghLine("git-branch", "", e.who, t("deleted the branch"), ago());
    case "cross-referenced": {
      const row = ghLine("link-simple", "", e.who, pr ? t("mentioned this pull request") : t("mentioned this issue"), ago());
      const ref = el("div", "gh-ref-card");
      ref.append(el("b", null, x[0] || ""), el("span", "wk-muted", " " + (x[1] || "").replace(/^.*#/, "#")));
      const st = el("span", "gh-state small st-" + (x[2] === "closed" ? "closed" : "open"));
      st.append(icon(x[3] === "pr" ? "git-pull-request" : "record"), el("span", null, t(x[2] === "closed" ? "Closed" : "Open")));
      ref.appendChild(st);
      row.querySelector(".gh-event-text").appendChild(ref);
      return row;
    }
  }
  return null;
}

// the box above the comment form, as GitHub's: the reviews, then the checks
function githubMergeBox(d) {
  const wrap = el("div", "gh-item gh-merge-item");
  const mark = el("span", "gh-merge-mark st-" + d.state);
  mark.appendChild(icon(d.state === "draft" ? "git-pull-request" : "git-merge"));
  const box = el("div", "gh-merge");
  const row = (ic, cls, title, sub, more) => {
    const r = el("div", "gh-merge-row");
    const b = el("span", "gh-merge-icon " + cls);
    b.appendChild(icon(ic));
    const txt = el("div", "gh-merge-text");
    txt.append(el("b", null, title));
    if (sub) txt.appendChild(el("span", "wk-muted", sub));
    r.append(b, txt);
    box.appendChild(r);
    if (more) {
      const caret = icon("caret-down");
      caret.classList.add("gh-caret");
      r.appendChild(caret);
      r.classList.add("gh-click");
      r.addEventListener("click", () => {
        more.hidden = !more.hidden;
        r.classList.toggle("open", !more.hidden);
      });
      box.appendChild(more);
    }
    return r;
  };
  const changes = d.reviews.filter((r) => r.state === "changes_requested").length;
  const ok = d.reviews.filter((r) => r.state === "approved").length;
  const asked = d.reviews.filter((r) => r.state === "pending").length;
  if (changes) row("git-diff", "bad", t("Changes requested"), t("{0} review requesting changes", { 0: changes }));
  else if (ok) row("check", "ok", t("Changes approved"), t("{0} approving review", { 0: ok }));
  else row("eye", "warn", t("Review required"), asked ? t("{0} review requested", { 0: asked }) : t("At least 1 approving review is required to merge this pull request."));
  if (d.checks.length) {
    const bad = d.checks.filter((c) => c.state === "failure" || c.state === "cancelled").length;
    const wait = d.checks.filter((c) => c.state === "pending").length;
    const good = d.checks.filter((c) => c.state === "success").length;
    const skip = d.checks.length - bad - wait - good;
    const parts = [bad && t("{0} failing", { 0: bad }), wait && t("{0} in progress", { 0: wait }), skip && t("{0} skipped", { 0: skip }), good && t("{0} successful", { 0: good })].filter(Boolean).join(", ");
    const list = githubCheckList(d.checks);
    list.hidden = !bad;
    const r = bad ? ["x", "bad", t("Some checks were not successful")] : wait ? ["circle-dashed", "wait", t("Some checks haven't completed yet")] : ["check", "ok", t("All checks have passed")];
    row(r[0], r[1], r[2], parts, list).classList.toggle("open", !!bad);
  }
  if (d.state === "draft") row("git-pull-request", "muted", t("This pull request is still a work in progress"), t("Draft pull requests cannot be merged."));
  wrap.append(mark, box);
  return wrap;
}

function githubCheckList(checks) {
  const list = el("ul", "gh-checks");
  for (const c of checks) {
    const [ic, cls] = GH_CHECK[c.state] || ["minus", "muted"];
    const li = el("li");
    const b = el("span", "gh-check " + cls);
    b.appendChild(icon(ic));
    li.append(b, el("span", "gh-check-name", c.name));
    if (c.url) {
      const a = el("button", "gh-link", t("Details"));
      a.addEventListener("click", (e) => (e.stopPropagation(), invoke("open_url", { url: c.url }).catch(() => {})));
      li.appendChild(a);
    }
    list.appendChild(li);
  }
  return list;
}

function githubChecks(d) {
  const box = el("div", "gh-box");
  const head = el("div", "gh-box-head", t("{0} checks", { 0: d.checks.length }));
  box.append(head, githubCheckList(d.checks));
  return box;
}

// the commits, by day, as the Commits tab
function githubCommits(d) {
  const view = el("div", "gh-commits");
  let day = "", list = null;
  for (const c of d.commits) {
    const dd = new Date(c.ms).toLocaleDateString(LANG, { day: "numeric", month: "short", year: "numeric" });
    if (dd !== day) {
      day = dd;
      const h = el("div", "gh-day");
      h.append(icon("git-commit"), el("span", null, t("Commits on {0}", { 0: dd })));
      list = el("div", "gh-box");
      view.append(h, list);
    }
    const row = el("div", "gh-commit");
    const left = el("div", "gh-commit-main");
    const by = el("div", "gh-commit-by");
    by.append(workFace(c.who, 16), el("b", null, c.who), document.createTextNode(" " + t("committed") + " "), workAgo(c.ms));
    left.append(el("div", "gh-commit-title", c.message), by);
    row.append(left, el("code", "gh-sha", c.sha));
    list.appendChild(row);
  }
  if (!d.commits.length) view.appendChild(el("p", "wk-muted gh-pad", t("No commits.")));
  return view;
}

// the files with their diffs, as Files changed shows them; the review at its top
function githubFiles(d) {
  const view = el("div", "gh-files-view");
  const bar = el("div", "gh-files-bar");
  bar.appendChild(el("span", "wk-muted", t("{0} files changed", { 0: d.files.length })));
  if (d.state === "open" || d.state === "draft") bar.appendChild(githubReviewButton());
  view.appendChild(bar);
  for (const f of d.files) {
    const box = el("details", "gh-file-box");
    box.open = f.added + f.removed <= 400;
    const head = el("summary", "gh-file-head");
    head.append(icon("caret-down"), el("span", "gh-add", "+" + f.added), el("span", "gh-del", "-" + f.removed), ghSquares(f.added, f.removed), el("span", "gh-file-name", f.name));
    box.appendChild(head);
    box.appendChild(f.patch ? ghDiff(f.patch) : el("p", "wk-muted gh-pad", f.status === "removed" ? t("This file was deleted.") : t("Large diffs are not rendered by default.")));
    view.appendChild(box);
  }
  return view;
}

function ghDiff(patch) {
  const table = el("table", "gh-diff");
  let a = 0, b = 0;
  for (const line of patch.split("\n")) {
    const tr = el("tr");
    const m = line.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/);
    if (m) {
      a = Number(m[1]);
      b = Number(m[2]);
      tr.className = "hunk";
      tr.append(el("td", "num", "…"), el("td", "num", "…"), el("td", "code", line));
    } else if (line.startsWith("+")) {
      tr.className = "add";
      tr.append(el("td", "num", ""), el("td", "num", String(b++)), el("td", "code", line));
    } else if (line.startsWith("-")) {
      tr.className = "del";
      tr.append(el("td", "num", String(a++)), el("td", "num", ""), el("td", "code", line));
    } else if (line.startsWith("\\")) {
      tr.append(el("td", "num", ""), el("td", "num", ""), el("td", "code wk-muted", line));
    } else {
      tr.append(el("td", "num", String(a++)), el("td", "num", String(b++)), el("td", "code", line));
    }
    table.appendChild(tr);
  }
  return table;
}

function githubSide(d, events) {
  const side = el("aside", "gh-side");
  const part = (title, ...content) => {
    const p = el("div", "gh-side-part");
    p.append(el("div", "gh-side-title", title), ...content);
    side.appendChild(p);
  };
  if (d.kind === "pr") {
    const revs = el("div", "gh-people");
    for (const r of d.reviews) {
      const row = el("div", "gh-person");
      const mark = el("span", "gh-rev " + r.state);
      mark.title = t({ approved: "Approved", changes_requested: "Changes requested", commented: "Commented", pending: "Awaiting review" }[r.state] || r.state);
      mark.appendChild(r.state === "pending" ? el("i", "gh-dot") : icon(r.state === "approved" ? "check" : r.state === "changes_requested" ? "git-diff" : "chat-circle-text"));
      row.append(workFace(r.who, 20), el("b", null, r.who), mark);
      revs.appendChild(row);
    }
    if (d.reviews.some((r) => r.state === "changes_requested")) revs.appendChild(el("p", "wk-muted gh-side-note", t("Requested changes must be addressed to merge this pull request.")));
    part(t("Reviewers"), d.reviews.length ? revs : el("span", "wk-muted", t("No reviews")));
  }
  const who = workFact(d, "assignee").split(", ").filter(Boolean);
  const ppl = el("div", "gh-people");
  for (const a of who) {
    const row = el("div", "gh-person");
    row.append(workFace(a, 20), el("b", null, a));
    ppl.appendChild(row);
  }
  part(t("Assignees"), who.length ? ppl : el("span", "wk-muted", t("No one assigned")));
  const lb = el("div", "gh-labels");
  for (const [name, color] of d.labels) lb.appendChild(ghLabel(name, color));
  part(t("Labels"), d.labels.length ? lb : el("span", "wk-muted", t("None yet")));
  const ms = workFact(d, "milestone");
  if (ms) part(t("Milestone"), el("b", "gh-milestone", ms));
  // everyone in it
  const names = [...new Set([workFact(d, "author"), ...events.map((e) => e.who), ...d.comments.map((c) => c.who)].filter((x) => x && workFaces.has(x)))];
  if (names.length) {
    const faces = el("div", "gh-participants");
    for (const x of names.slice(0, 20)) {
      const f = workFace(x, 26);
      f.title = x;
      faces.appendChild(f);
    }
    part(t("{0} participants", { 0: names.length }), faces);
  }
  return side;
}

function githubCommentForm(d) {
  const item = el("div", "gh-item gh-form");
  const box = el("div", "gh-comment");
  box.appendChild(el("div", "gh-form-title", t("Add a comment")));
  const say = el("textarea", "gh-textarea");
  say.id = "wk-say";
  say.rows = 5;
  say.placeholder = t("Use Markdown to format your comment");
  const foot = el("div", "gh-form-foot");
  const md = el("span", "wk-muted gh-md");
  md.append(icon("text-aa"), el("span", null, t("Markdown is supported")));
  foot.appendChild(md);
  const send = el("button", "gh-btn primary", t("Comment"));
  const go = async () => {
    const text = say.value.trim();
    if (!text) return say.focus();
    send.disabled = true;
    if (await workDo("comment", null, text, t("Commented"))) say.value = "";
    send.disabled = false;
  };
  send.addEventListener("click", go);
  say.addEventListener("keydown", (e) => e.key === "Enter" && (e.ctrlKey || e.metaKey) && (e.preventDefault(), go()));
  if (d.state !== "merged") {
    const open = d.state === "open" || d.state === "draft";
    const mv = el("button", "gh-btn");
    mv.append(icon(open ? (d.kind === "pr" ? "git-pull-request" : "check-circle") : d.kind === "pr" ? "git-pull-request" : "record"), el("span", null, open ? (d.kind === "pr" ? t("Close pull request") : t("Close issue")) : d.kind === "pr" ? t("Reopen pull request") : t("Reopen issue")));
    if (open) mv.classList.add("danger-icon");
    mv.addEventListener("click", async () => {
      mv.disabled = true;
      try {
        const moves = await workMoves();
        const m = moves && moves[0];
        // GitHub sends the comment written first, then closes
        if (m) {
          if (say.value.trim()) await workDo("comment", null, say.value.trim(), t("Commented"));
          await workDo("move", m.id, null, open ? t("Closed") : t("Reopened"));
        }
      } catch (e) {
        toast(t("Couldn't do it: {0}", { 0: String(e) }));
      }
      mv.disabled = false;
    });
    foot.appendChild(mv);
  }
  foot.appendChild(send);
  box.append(say, foot);
  item.append(workFace(workMe(), 40), box);
  return item;
}

// GitHub's review of the whole: a comment, and approve or request changes
function githubReviewButton() {
  const holder = el("span", "gh-pop-holder");
  const b = el("button", "gh-btn primary small");
  b.append(el("span", null, t("Submit review")), icon("caret-down"));
  holder.appendChild(b);
  b.addEventListener("click", () => {
    const had = holder.querySelector(".gh-pop");
    if (had) return had.remove();
    const pop = el("div", "gh-pop");
    pop.appendChild(el("b", null, t("Finish your review")));
    const say = el("textarea", "gh-textarea");
    say.rows = 4;
    say.placeholder = t("Leave a comment");
    pop.appendChild(say);
    let event = "COMMENT";
    for (const [v, l, h] of [["COMMENT", t("Comment"), t("Submit general feedback without explicit approval.")], ["APPROVE", t("Approve"), t("Give your approval to merge these changes.")], ["REQUEST_CHANGES", t("Request changes"), t("Submit feedback that must be addressed before merging.")]]) {
      const row = el("label", "gh-radio");
      const r = el("input");
      r.type = "radio";
      r.name = "gh-review";
      r.checked = v === event;
      r.addEventListener("change", () => (event = v));
      const txt = el("span");
      txt.append(el("b", null, l), el("span", "wk-muted", h));
      row.append(r, txt);
      pop.appendChild(row);
    }
    const acts = el("div", "gh-pop-acts");
    const cancel = el("button", "gh-btn", t("Cancel"));
    cancel.addEventListener("click", () => pop.remove());
    const go = el("button", "gh-btn primary", t("Submit review"));
    go.addEventListener("click", async () => {
      const text = say.value.trim();
      if (event !== "APPROVE" && !text) return toast(t("Write a comment for this review")), say.focus();
      go.disabled = true;
      if (await workDo("review", event, text, event === "APPROVE" ? t("Approved") : event === "REQUEST_CHANGES" ? t("Changes requested") : t("Commented"))) pop.remove();
      go.disabled = false;
    });
    acts.append(cancel, go);
    pop.appendChild(acts);
    holder.appendChild(pop);
    setTimeout(() => say.focus());
  });
  return holder;
}

// ---- Jira: its work item view, as it is now ----------------------------------

const JIRA_TYPE = { bug: ["bug", "#E2483D"], story: ["bookmark-simple", "#63BA3C"], história: ["bookmark-simple", "#63BA3C"], epic: ["lightning", "#904EE2"], épico: ["lightning", "#904EE2"], subtarefa: ["check-square", "#4BADE8"], "sub-task": ["check-square", "#4BADE8"], subtask: ["check-square", "#4BADE8"] };
function jiraType(kind) {
  const [ic, color] = JIRA_TYPE[(kind || "").toLowerCase()] || ["check-square", "#4BADE8"];
  const b = el("span", "jr-type");
  b.style.setProperty("--type", color);
  b.title = kind || "";
  b.appendChild(icon(ic));
  return b;
}
const JIRA_PRIORITY = { highest: ["caret-double-up", "#C9372C"], altíssima: ["caret-double-up", "#C9372C"], crítica: ["caret-double-up", "#C9372C"], high: ["caret-double-up", "#E2483D"], alta: ["caret-double-up", "#E2483D"], medium: ["equals", "#E2B203"], média: ["equals", "#E2B203"], low: ["caret-down", "#1D7AFC"], baixa: ["caret-down", "#1D7AFC"], lowest: ["caret-double-down", "#1D7AFC"], "muito baixa": ["caret-double-down", "#1D7AFC"] };
const jiraLozenge = (word, state) => el("span", "jr-lozenge st-" + (state || "todo"), word);

// a part of the page that folds by its title, as Jira's
function jiraSection(title, ...content) {
  const s = el("details", "jr-section");
  s.open = true;
  const sum = el("summary");
  sum.append(icon("caret-down"), el("h2", null, title));
  s.append(sum, ...content);
  return s;
}

function jiraPage(d) {
  const page = el("div", "jr");
  const top = el("div", "jr-top");
  const main = el("div", "jr-main");
  const side = el("div", "jr-side");
  const parent = d.links.find((k) => k.how === "parent");
  const openLink = (k) => openWorkItem(workOpen.listId, { key: k.key, title: k.title, url: k.url, state: k.state, kind: "" });
  if (parent) {
    const p = el("button", "jr-parent");
    p.append(jiraType(""), el("span", null, parent.key), el("span", "wk-muted", parent.title));
    p.addEventListener("click", () => openLink(parent));
    top.appendChild(p);
  }
  top.appendChild(el("h1", "jr-title", d.title));
  main.appendChild(jiraSection(t("Description"), workHtml("jr-desc", d.body_html, t("Add a description…"))));
  const linkRow = (k) => {
    const row = el("button", "jr-link-row");
    row.append(jiraType(""), el("span", "jr-link-key" + (k.state === "done" ? " done" : ""), k.key), el("span", "jr-link-title", k.title), jiraLozenge(k.state === "done" ? t("Done") : k.state === "doing" ? t("In progress") : t("To do"), k.state));
    row.addEventListener("click", () => openLink(k));
    return row;
  };
  const subs = d.links.filter((k) => k.how === "subtask");
  if (subs.length) {
    const done = subs.filter((k) => k.state === "done").length;
    const bar = el("div", "jr-progress");
    const fill = el("i");
    fill.style.width = (100 * done) / subs.length + "%";
    bar.appendChild(fill);
    const head = el("div", "jr-progress-row");
    head.append(bar, el("span", "wk-muted", t("{0}% done", { 0: Math.round((100 * done) / subs.length) })));
    const list = el("div", "jr-links");
    list.append(...subs.map(linkRow));
    main.appendChild(jiraSection(t("Child work items"), head, list));
  }
  const others = d.links.filter((k) => k.how !== "subtask" && k.how !== "parent");
  if (others.length) {
    const box = el("div", "jr-linked");
    for (const h of [...new Set(others.map((k) => k.how))]) {
      box.appendChild(el("div", "jr-how", t(h)));
      const list = el("div", "jr-links");
      list.append(...others.filter((k) => k.how === h).map(linkRow));
      box.appendChild(list);
    }
    main.appendChild(jiraSection(t("Linked work items"), box));
  }
  main.appendChild(jiraActivity(d));
  // the side: the status (its button moves it), then the fields, then when
  const status = el("button", "jr-status st-" + d.state);
  status.append(el("span", null, d.status), icon("caret-down"));
  status.addEventListener("click", async () => {
    status.disabled = true;
    try {
      const moves = await workMoves();
      if (!moves) return;
      if (!moves.length) return toast(t("No moves from here"));
      showMenu(moves.map((m) => ({ label: m.to && m.to !== m.name ? `${m.name} → ${m.to}` : m.name, act: () => workDo("move", m.id, null, t("Moved to {0}", { 0: m.to || m.name })) })), status);
    } catch (e) {
      toast(t("Couldn't do it: {0}", { 0: String(e) }));
    } finally {
      status.disabled = false;
    }
  });
  side.appendChild(status);
  const det = el("details", "jr-details");
  det.open = true;
  const sum = el("summary");
  sum.append(icon("caret-down"), el("span", null, t("Details")));
  det.appendChild(sum);
  const fields = el("div", "jr-fields");
  const field = (label, value) => {
    const f = el("div", "jr-field");
    f.append(el("div", "jr-label", label), value);
    fields.appendChild(f);
  };
  const person = (name, empty) => {
    const v = el("div", "jr-person");
    if (name) v.append(workFace(name, 24), el("span", null, name));
    else {
      const none = el("span", "jr-nobody");
      none.appendChild(icon("user"));
      v.append(none, el("span", "wk-muted", empty));
    }
    return v;
  };
  field(t("Assignee"), person(workFact(d, "assignee"), t("Unassigned")));
  field(t("Reporter"), person(workFact(d, "reporter"), t("None")));
  const chips = (list) => {
    const v = el("div", "jr-chips");
    if (list.length) v.append(...list.map((l) => el("span", "jr-chip-box", l)));
    else v.appendChild(el("span", "wk-muted", t("None")));
    return v;
  };
  const comps = workFact(d, "components").split(", ").filter(Boolean);
  if (comps.length) field(t("Components"), chips(comps));
  field(t("Labels"), chips(d.labels.map(([n]) => n)));
  const pr = workFact(d, "priority");
  if (pr) {
    const [ic, color] = JIRA_PRIORITY[pr.toLowerCase()] || ["equals", "#E2B203"];
    const v = el("div", "jr-priority");
    const i = icon(ic);
    i.style.color = color;
    v.append(i, el("span", null, pr));
    field(t("Priority"), v);
  }
  const due = workFact(d, "due");
  if (due) field(t("Due date"), el("div", null, new Date(due + "T12:00").toLocaleDateString(LANG, { day: "numeric", month: "short", year: "numeric" })));
  if (parent) field(t("Parent"), el("div", null, parent.key + " " + parent.title));
  det.appendChild(fields);
  side.appendChild(det);
  const when = el("div", "jr-when");
  const c = workFact(d, "created"), u = workFact(d, "updated");
  for (const [word, ms] of [[t("Created"), c], [t("Updated"), u]]) {
    if (!ms) continue;
    const line = el("div");
    line.append(word + " ", workAgo(ms));
    when.appendChild(line);
  }
  side.appendChild(when);
  page.append(top, side, main);
  return page;
}

// Activity: All, Comments or History, newest or oldest first; the comment box on top
function jiraActivity(d) {
  const box = el("section", "jr-activity");
  const head = el("div", "jr-activity-head");
  head.appendChild(el("h2", null, t("Activity")));
  const seg = el("div", "jr-seg");
  let show = "all", newest = false;
  const list = el("div", "jr-feed");
  const draw = () => {
    for (const b of seg.children) b.classList.toggle("on", b.dataset.v === show);
    const items = [];
    if (show !== "history") for (const c of d.comments) items.push({ ms: c.ms, node: () => jiraComment(c) });
    if (show !== "comments") for (const e of d.events) items.push({ ms: e.ms, node: () => jiraHistory(e, d) });
    items.sort((a, b) => (newest ? b.ms - a.ms : a.ms - b.ms));
    list.replaceChildren(...items.map((i) => i.node()));
    if (!items.length) list.appendChild(el("p", "wk-muted", show === "history" ? t("No history.") : t("No comments.")));
  };
  for (const [v, l] of [["all", t("All")], ["comments", t("Comments")], ["history", t("History")]]) {
    const b = el("button", null, l);
    b.dataset.v = v;
    b.addEventListener("click", () => ((show = v), draw()));
    seg.appendChild(b);
  }
  const sort = el("button", "jr-sort");
  sort.title = t("Newest first");
  sort.appendChild(icon("sort-ascending"));
  sort.addEventListener("click", () => {
    newest = !newest;
    sort.replaceChildren(icon(newest ? "sort-descending" : "sort-ascending"));
    sort.title = newest ? t("Oldest first") : t("Newest first");
    draw();
  });
  const bar = el("div", "jr-activity-bar");
  bar.append(seg, sort);
  box.append(head, bar, jiraCommentBox(), list);
  draw();
  return box;
}

function jiraComment(c) {
  const row = el("div", "jr-entry");
  const body = el("div", "jr-entry-body");
  const who = el("div", "jr-who");
  who.append(el("b", null, c.who), c.ms ? workAgo(c.ms) : "");
  body.append(who, workHtml("jr-text", c.html));
  row.append(workFace(c.who, 32), body);
  return row;
}

function jiraHistory(e, d) {
  const row = el("div", "jr-entry");
  const body = el("div", "jr-entry-body");
  const who = el("div", "jr-who-line");
  const [field, from, to] = e.extra || [];
  if (e.kind === "created") who.append(el("b", null, e.who), document.createTextNode(" " + t("created the work item")));
  else who.append(el("b", null, e.who), document.createTextNode(" " + t("changed the") + " "), el("b", null, jiraField(field)));
  const when = el("div", "jr-ago");
  if (e.ms) when.appendChild(workAgo(e.ms));
  body.append(who, when);
  if (e.kind === "changed") {
    const ch = el("div", "jr-change");
    const val = (v, last) => (/^status$/i.test(field || "") ? jiraLozenge(v || t("None"), last && v === d.status ? d.state : "todo") : el("span", v ? null : "wk-muted", v || t("None")));
    ch.append(val(from, false), el("span", "wk-muted", "→"), val(to, true));
    body.appendChild(ch);
  }
  row.append(workFace(e.who, 32), body);
  return row;
}

// Jira's history names its own fields by id; the page names them as Jira's does
const JIRA_FIELDS = { status: "Status", assignee: "Assignee", reporter: "Reporter", priority: "Priority", labels: "Labels", summary: "Summary", description: "Description", resolution: "Resolution", duedate: "Due date", component: "Components", "fix version": "Fix versions", sprint: "Sprint", parent: "Parent", link: "Link", issuetype: "Work type", attachment: "Attachment", rank: "Rank" };
const jiraField = (f) => (JIRA_FIELDS[(f || "").toLowerCase()] ? t(JIRA_FIELDS[(f || "").toLowerCase()]) : f || "");

function jiraCommentBox() {
  const row = el("div", "jr-add");
  const box = el("div", "jr-add-box");
  const say = el("textarea", "jr-textarea");
  say.id = "wk-say";
  say.rows = 1;
  say.placeholder = t("Add a comment…");
  const acts = el("div", "jr-add-acts");
  acts.hidden = true;
  const save = el("button", "jr-btn primary", t("Save"));
  const cancel = el("button", "jr-btn subtle", t("Cancel"));
  acts.append(save, cancel);
  say.addEventListener("focus", () => ((acts.hidden = false), (say.rows = 4), box.classList.add("on")));
  cancel.addEventListener("click", () => ((say.value = ""), (acts.hidden = true), (say.rows = 1), box.classList.remove("on")));
  const go = async () => {
    const text = say.value.trim();
    if (!text) return say.focus();
    save.disabled = true;
    if (await workDo("comment", null, text, t("Commented"))) say.value = "";
    save.disabled = false;
  };
  save.addEventListener("click", go);
  say.addEventListener("keydown", (e) => e.key === "Enter" && (e.ctrlKey || e.metaKey) && (e.preventDefault(), go()));
  box.append(say, acts);
  row.append(workFace(workMe(), 32), box);
  return row;
}

function workSectionMenu(key, anchor) {
  const l = workLists.find((x) => "work:" + x.id === key);
  if (!l) return;
  const got = workRows.get(l.id) || {};
  showMenu([
    { icon: "arrows-clockwise", label: t("Refresh"), act: () => readWork(l.id) },
    got.page && { icon: "arrow-square-out", label: l.source === "jira" ? t("Open in Jira") : t("Open in GitHub"), act: () => invoke("open_url", { url: got.page }).catch(() => {}) },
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

// how to make a token: a button to its page, then each step
function tokenSteps(card, url, label, steps, note) {
  const how = el("div", "hint wk-how");
  const go = el("button", "btn small");
  go.append(icon("arrow-square-out"), el("span", null, label));
  go.addEventListener("click", () => invoke("open_url", { url }).catch(() => {}));
  const list = el("ol");
  for (const s of steps) list.appendChild(el("li", null, t(s)));
  how.append(go, list);
  if (note) how.appendChild(el("p", null, t(note)));
  card.appendChild(how);
}

function tokenField(card, ph, type = "text") {
  const i = el("input", "field");
  i.placeholder = ph;
  i.type = type;
  card.appendChild(i);
  return i;
}

// a Jira account (Settings ▸ Accounts): its site, your e-mail and an API
// token, checked with Jira; `then` once added
function addJiraAccount(then) {
  modal(t("Add a Jira account"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://id.atlassian.com/manage-profile/security/api-tokens", t("Open Atlassian's API tokens page"), [
      "Sign in with the Atlassian account you use at work, if asked.",
      "Click \"Create API token\" (not \"Create API token with scopes\": those work at another address, not here).",
      "Name: ttuyrmsh. Expires on: as far as it lets you (up to a year). Click \"Create\".",
      "Click \"Copy\": the token isn't shown again once the window closes.",
      "Below: the site is the address you open Jira at (company.atlassian.net), the e-mail is your Atlassian login's, the token is the one copied.",
    ], "If the page doesn't open: your photo at the top right of Jira → Manage account → Security → Create and manage API tokens.");
    const site = tokenField(card, t("Site (company.atlassian.net)"));
    const email = tokenField(card, t("Your Atlassian e-mail"));
    const token = tokenField(card, t("API token"), "password");
    workDialogButtons(card, close, async () => {
      await invoke("work_add_jira", { site: site.value, email: email.value, token: token.value });
      toast(t("Jira account added"));
      loadWork();
      if (then) then();
    });
    setTimeout(() => site.focus(), 0);
  });
}

// a GitHub account by a token (Settings ▸ Accounts): a classic one, its
// page opening with the name and the boxes it needs ticked
function addGithubAccount(then) {
  modal(t("Add a GitHub account"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://github.com/settings/tokens/new?description=ttuyrmsh&scopes=repo,read:org", t("Open GitHub's new token page"), [
      "In the browser, sign in to GitHub with the account the lists are for (the company's, or yours). The page makes the token for whoever is signed in.",
      "The page \"New personal access token (classic)\" opens with the note ttuyrmsh and the boxes \"repo\" and \"read:org\" ticked: leave them so.",
      "Expiration: pick one (90 days, or longer). When it runs out, add a new one here.",
      "Click \"Generate token\" at the foot and copy it (it starts with ghp_): it is shown only once.",
      "If the company's organization uses single sign-on: on the tokens list, click \"Configure SSO\" beside this token and \"Authorize\" for the organization. Without it, its repositories don't show.",
      "Paste it below.",
    ]);
    const token = tokenField(card, t("Token (ghp_…)"), "password");
    workDialogButtons(card, close, async () => {
      const login = await invoke("work_add_github", { token: token.value });
      toast(t("GitHub account {0} added", { 0: login }));
      loadWork();
      if (then) then();
    });
    setTimeout(() => token.focus(), 0);
  });
}

// Claude's Anthropic API key (Settings ▸ Accounts)
function addClaudeKey(then) {
  modal(t("Set an API key"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://console.anthropic.com/settings/keys", t("Open Anthropic's API keys page"), [
      "Sign in to the Anthropic Console with the account that pays for the use.",
      "Click \"Create Key\", name it ttuyrmsh and click \"Add\".",
      "Copy the key (it starts with sk-ant-): it is shown only once.",
      "Paste it below. Claude's features run with it from then on.",
    ]);
    const key = tokenField(card, "sk-ant-…", "password");
    workDialogButtons(card, close, async () => {
      await invoke("work_set_claude", { key: key.value });
      toast(t("API key set"));
      if (then) then();
    });
    setTimeout(() => key.focus(), 0);
  });
}

// the command line Claude runs with (Settings ▸ Claude)
function setClaudeCommand(now, then) {
  modal(t("Change the command"), (card, close) => {
    card.classList.add("work-dialog");
    card.appendChild(el("p", "hint", t("As you would type it in a terminal, without -p: for example claude-pessoal --model opus --effort high. Empty: claude.")));
    const line = tokenField(card, "claude", "text");
    line.value = now || "";
    line.spellcheck = false;
    workDialogButtons(card, close, async () => {
      await invoke("work_set_claude_command", { line: line.value });
      toast(line.value.trim() ? t("Claude runs with: {0}", { 0: line.value.trim() }) : t("Claude runs with claude again"));
      if (then) then();
    });
    setTimeout(() => line.focus(), 0);
  });
}

// Cancel and Save; what Save does fails in the card, not closing it
function workDialogButtons(card, close, save) {
  const err = el("p", "hint fail");
  err.hidden = true;
  card.appendChild(err);
  const row = el("div", "btns");
  const cancel = el("button", "btn", t("Cancel"));
  cancel.addEventListener("click", close);
  const ok = el("button", "btn primary", t("Save"));
  row.append(cancel, ok);
  card.appendChild(row);
  ok.addEventListener("click", async () => {
    ok.disabled = true;
    try {
      await save();
      close();
    } catch (e) {
      err.textContent = String(e);
      err.hidden = false;
    }
    ok.disabled = false;
  });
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
