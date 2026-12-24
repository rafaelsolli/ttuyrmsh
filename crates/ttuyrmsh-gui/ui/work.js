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
function workFace(name, size) {
  const f = el("span", "wk-face", name ? initials(name) : "?");
  f.style.setProperty("--face", `hsl(${hash(name || "?") % 360} 45% 45%)`);
  if (size) f.style.setProperty("--size", size + "px");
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

// ---- GitHub: its pull request (or issue) page ------------------------------

const GH_STATE = { open: ["Open", "git-pull-request"], draft: ["Draft", "git-pull-request"], merged: ["Merged", "git-merge"], closed: ["Closed", "git-pull-request"] };
const GH_ISSUE_STATE = { open: ["Open", "record"], closed: ["Closed", "check-circle"] };
const GH_CHECK = { success: ["check", "ok"], failure: ["x", "bad"], cancelled: ["prohibit", "muted"], pending: ["circle-dashed", "wait"], skipped: ["minus", "muted"], neutral: ["minus", "muted"] };

function githubPage(d) {
  const pr = d.kind === "pr";
  const n = (d.key.split("#")[1] || "");
  const author = workFact(d, "author");
  const page = el("div", "gh");
  // title, its number; the state and what it does
  const title = el("h1", "gh-title");
  title.append(document.createTextNode(d.title + " "), el("span", "gh-num", "#" + n));
  const [word, ic] = (pr ? GH_STATE : GH_ISSUE_STATE)[d.state] || [d.status, "record"];
  const state = el("span", "gh-state st-" + d.state);
  state.append(icon(ic), el("span", null, t(word)));
  const meta = el("div", "gh-meta");
  meta.appendChild(state);
  const line = el("span", "gh-meta-text");
  const [head, base] = workFact(d, "branch").split(" → ");
  if (pr && head) {
    line.append(el("b", null, author), document.createTextNode(" " + (d.state === "merged" ? t("merged into") : t("wants to merge into")) + " "), el("code", "gh-ref", base || ""), document.createTextNode(" " + t("from") + " "), el("code", "gh-ref", head));
  } else {
    line.append(el("b", null, author || ""), document.createTextNode(" " + t("opened this") + " "), workAgo(workFact(d, "created")), document.createTextNode(" · " + t("{0} comments", { 0: d.comments.length })));
  }
  meta.appendChild(line);
  page.append(title, meta);
  // the tabs: the conversation, the checks, the files
  const tabs = el("nav", "gh-tabs");
  const views = {};
  const tab = (key, ic, label, count) => {
    const b = el("button", "gh-tab");
    b.type = "button";
    b.append(icon(ic), el("span", null, label));
    if (count != null) b.appendChild(el("span", "gh-count", String(count)));
    b.addEventListener("click", () => show(key));
    tabs.appendChild(b);
    return b;
  };
  const buttons = { conv: tab("conv", "chat-circle-text", t("Conversation"), d.comments.length + d.reviews.filter((r) => r.state !== "pending").length) };
  if (pr) {
    if (d.checks.length) buttons.checks = tab("checks", "check-square", t("Checks"), d.checks.length);
    buttons.files = tab("files", "file", t("Files changed"), d.files.length || workFact(d, "files"));
    const [add, del] = workFact(d, "changes").split(" ");
    const stat = el("span", "gh-diffstat");
    stat.append(el("span", "gh-add", add || ""), el("span", "gh-del", del || ""));
    tabs.appendChild(stat);
    if (d.state === "open" || d.state === "draft") tabs.appendChild(githubReviewButton());
  }
  const show = (key) => {
    for (const [k, b] of Object.entries(buttons)) b.classList.toggle("on", k === key);
    for (const [k, v] of Object.entries(views)) v.hidden = k !== key;
  };
  page.appendChild(tabs);
  // the conversation: the description first, then comments and reviews by time; the box; the side
  const layout = el("div", "gh-layout");
  const main = el("div", "gh-main");
  const timeline = el("div", "gh-timeline");
  timeline.appendChild(githubComment(author, workFact(d, "created"), d.body_html, true, t("No description provided.")));
  const events = [...d.comments.map((c) => ({ ms: c.ms, c })), ...d.reviews.filter((r) => r.state !== "pending").map((r) => ({ ms: r.ms || 0, r }))].sort((a, b) => a.ms - b.ms);
  for (const e of events) {
    if (e.c) timeline.appendChild(githubComment(e.c.who, e.c.ms, e.c.html, e.c.who === author));
    else timeline.appendChild(githubReview(e.r));
  }
  main.appendChild(timeline);
  if (pr && d.state !== "merged" && d.state !== "closed") main.appendChild(githubMergeBox(d));
  main.appendChild(githubCommentForm(d));
  layout.append(main, githubSide(d));
  views.conv = layout;
  page.appendChild(layout);
  if (buttons.checks) page.appendChild((views.checks = githubChecks(d)));
  if (buttons.files) page.appendChild((views.files = githubFiles(d)));
  show("conv");
  return page;
}

function githubComment(who, ms, html, isAuthor, empty) {
  const item = el("div", "gh-item");
  const box = el("div", "gh-comment");
  const head = el("div", "gh-comment-head");
  head.append(el("b", null, who || "?"), document.createTextNode(" " + t("commented") + " "), ms ? workAgo(ms) : "");
  if (isAuthor) head.appendChild(el("span", "gh-label-author", t("Author")));
  box.append(head, workHtml("gh-body", html, empty));
  item.append(workFace(who, 40), box);
  return item;
}

function githubReview(r) {
  const item = el("div", "gh-event");
  const [ic, cls, word] = r.state === "approved" ? ["check", "ok", t("approved these changes")] : r.state === "changes_requested" ? ["warning-circle", "bad", t("requested changes")] : ["eye", "", t("reviewed")];
  const badge = el("span", "gh-badge " + cls);
  badge.appendChild(icon(ic));
  const text = el("span");
  text.append(workFace(r.who, 20), el("b", null, r.who), document.createTextNode(" " + word + " "), r.ms ? workAgo(r.ms) : "");
  item.append(badge, text);
  if (!r.html) return item;
  const wrap = el("div");
  const box = el("div", "gh-item gh-review-body");
  const c = el("div", "gh-comment");
  c.appendChild(workHtml("gh-body", r.html));
  box.append(el("span", "gh-face-gap"), c);
  wrap.append(item, box);
  return wrap;
}

// as GitHub's box above the comment form: the reviews, then the checks
function githubMergeBox(d) {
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
    if (more) box.appendChild(more);
  };
  const changes = d.reviews.filter((r) => r.state === "changes_requested").length;
  const ok = d.reviews.filter((r) => r.state === "approved").length;
  const asked = d.reviews.filter((r) => r.state === "pending").length;
  if (changes) row("warning-circle", "bad", t("Changes requested"), t("{0} review requesting changes", { 0: changes }));
  else if (ok) row("check", "ok", t("Changes approved"), t("{0} approving review", { 0: ok }));
  else row("eye", "muted", t("Review required"), asked ? t("{0} review requested", { 0: asked }) : t("At least one approving review is required by reviewers with write access."));
  if (d.checks.length) {
    const bad = d.checks.filter((c) => c.state === "failure" || c.state === "cancelled").length;
    const wait = d.checks.filter((c) => c.state === "pending").length;
    const good = d.checks.filter((c) => c.state === "success").length;
    const parts = [bad && t("{0} failing", { 0: bad }), wait && t("{0} in progress", { 0: wait }), good && t("{0} successful", { 0: good })].filter(Boolean).join(", ");
    const list = githubCheckList(d.checks);
    list.hidden = !bad;
    const r = bad ? ["x", "bad", t("Some checks were not successful")] : wait ? ["circle-dashed", "wait", t("Some checks haven't completed yet")] : ["check", "ok", t("All checks have passed")];
    row(r[0], r[1], r[2], parts, list);
    const last = box.querySelectorAll(".gh-merge-row");
    last[last.length - 1].classList.add("gh-click");
    last[last.length - 1].addEventListener("click", () => (list.hidden = !list.hidden));
  }
  if (d.state === "draft") row("git-pull-request", "muted", t("This pull request is still a work in progress"), t("Draft pull requests cannot be merged."));
  return box;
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
  const box = el("div", "gh-box gh-pad");
  box.appendChild(githubCheckList(d.checks));
  return box;
}

function githubFiles(d) {
  const box = el("div", "gh-files");
  for (const f of d.files) {
    const row = el("div", "gh-file");
    const total = f.added + f.removed || 1;
    const squares = el("span", "gh-squares");
    const green = Math.round((f.added / total) * 5);
    for (let i = 0; i < 5; i++) squares.appendChild(el("i", i < green ? "a" : f.removed ? "d" : "n"));
    row.append(el("span", "gh-file-name", f.name), el("span", "gh-add", "+" + f.added), el("span", "gh-del", "−" + f.removed), squares);
    box.appendChild(row);
  }
  if (!d.files.length) box.appendChild(el("p", "wk-muted gh-pad", t("No files.")));
  return box;
}

function githubSide(d) {
  const side = el("aside", "gh-side");
  const part = (title, ...content) => {
    const p = el("div", "gh-side-part");
    p.append(el("div", "gh-side-title", title), ...content);
    side.appendChild(p);
  };
  if (d.kind === "pr") {
    const revs = el("div", "gh-people");
    const seen = new Map();
    for (const r of d.reviews) seen.set(r.who, r.state);
    for (const [who, st] of seen) {
      const row = el("div", "gh-person");
      const mark = el("span", "gh-rev " + st);
      mark.appendChild(icon(st === "approved" ? "check" : st === "changes_requested" ? "warning-circle" : st === "pending" ? "dot-outline" : "chat-circle-text"));
      row.append(workFace(who, 20), el("span", null, who), mark);
      revs.appendChild(row);
    }
    part(t("Reviewers"), seen.size ? revs : el("span", "wk-muted", t("No reviews")));
  }
  const who = workFact(d, "assignee");
  const ppl = el("div", "gh-people");
  for (const a of who.split(", ").filter(Boolean)) {
    const row = el("div", "gh-person");
    row.append(workFace(a, 20), el("span", null, a));
    ppl.appendChild(row);
  }
  part(t("Assignees"), who ? ppl : el("span", "wk-muted", t("No one assigned")));
  const labels = workFact(d, "labels").split(", ").filter(Boolean);
  const lb = el("div", "gh-labels");
  for (const l of labels) {
    const p = el("span", "gh-label", l);
    p.style.setProperty("--label", `hsl(${hash(l) % 360} 60% 50%)`);
    lb.appendChild(p);
  }
  part(t("Labels"), labels.length ? lb : el("span", "wk-muted", t("None yet")));
  return side;
}

function githubCommentForm(d) {
  const item = el("div", "gh-item gh-form");
  const box = el("div", "gh-comment");
  const head = el("div", "gh-form-tabs");
  head.appendChild(el("span", "gh-form-tab on", t("Write")));
  const say = el("textarea", "gh-textarea");
  say.id = "wk-say";
  say.rows = 4;
  say.placeholder = t("Leave a comment");
  const foot = el("div", "gh-form-foot");
  const md = el("span", "wk-muted gh-md");
  md.append(icon("text-aa"), el("span", null, t("Markdown is supported")));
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
  foot.appendChild(md);
  // close or reopen, beside it, as GitHub has them
  if (d.state !== "merged") {
    const open = d.state === "open" || d.state === "draft";
    const mv = el("button", "gh-btn");
    mv.append(icon(open ? (d.kind === "pr" ? "git-pull-request" : "check-circle") : "record"), el("span", null, open ? (d.kind === "pr" ? t("Close pull request") : t("Close issue")) : d.kind === "pr" ? t("Reopen pull request") : t("Reopen issue")));
    mv.addEventListener("click", async () => {
      mv.disabled = true;
      try {
        const moves = await workMoves();
        const m = moves && moves[0];
        if (m) await workDo("move", m.id, say.value.trim() ? null : null, open ? t("Closed") : t("Reopened"));
      } catch (e) {
        toast(t("Couldn't do it: {0}", { 0: String(e) }));
      }
      mv.disabled = false;
    });
    foot.appendChild(mv);
  }
  foot.appendChild(send);
  box.append(head, say, foot);
  item.append(workFace(t("You"), 40), box);
  return item;
}

// GitHub's "Review changes": a comment, and approve or request changes
function githubReviewButton() {
  const b = el("button", "gh-btn primary small");
  b.append(el("span", null, t("Review changes")), icon("caret-down"));
  b.addEventListener("click", () => {
    if (document.querySelector(".gh-pop")) return document.querySelector(".gh-pop").remove();
    const pop = el("div", "gh-pop");
    pop.appendChild(el("b", null, t("Finish your review")));
    const say = el("textarea", "gh-textarea");
    say.rows = 4;
    say.placeholder = t("Leave a comment");
    pop.appendChild(say);
    let event = "COMMENT";
    const opts = [["COMMENT", t("Comment"), t("Submit general feedback without explicit approval.")], ["APPROVE", t("Approve"), t("Give your approval to merge these changes.")], ["REQUEST_CHANGES", t("Request changes"), t("Submit feedback that must be addressed before merging.")]];
    for (const [v, l, h] of opts) {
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
    const go = el("button", "gh-btn primary", t("Submit review"));
    go.addEventListener("click", async () => {
      const text = say.value.trim();
      if (event !== "APPROVE" && !text) return toast(t("Write a comment for this review")), say.focus();
      go.disabled = true;
      if (await workDo("review", event, text, event === "APPROVE" ? t("Approved") : event === "REQUEST_CHANGES" ? t("Changes requested") : t("Commented"))) pop.remove();
      go.disabled = false;
    });
    pop.appendChild(go);
    // under the tabs, at the page's right, as GitHub opens it
    const tabs = b.closest(".gh-tabs");
    pop.style.top = tabs.offsetTop + tabs.offsetHeight + 4 + "px";
    tabs.parentElement.appendChild(pop);
    setTimeout(() => say.focus());
  });
  return b;
}

// ---- Jira: its issue view ---------------------------------------------------

const JIRA_TYPE = { bug: ["bug", "#E2483D"], story: ["bookmark-simple", "#63BA3C"], história: ["bookmark-simple", "#63BA3C"], epic: ["lightning", "#904EE2"], épico: ["lightning", "#904EE2"], subtarefa: ["check-square", "#4BADE8"], "sub-task": ["check-square", "#4BADE8"], subtask: ["check-square", "#4BADE8"] };
function jiraType(kind) {
  const [ic, color] = JIRA_TYPE[(kind || "").toLowerCase()] || ["check-square", "#4BADE8"];
  const b = el("span", "jr-type");
  b.style.setProperty("--type", color);
  b.title = kind || "";
  b.appendChild(icon(ic));
  return b;
}
const JIRA_PRIORITY = { highest: ["arrow-up", "#C9372C"], alta: ["arrow-up", "#E2483D"], high: ["arrow-up", "#E2483D"], altíssima: ["arrow-up", "#C9372C"], média: ["equals", "#E2B203"], medium: ["equals", "#E2B203"], baixa: ["arrow-down", "#1D7AFC"], low: ["arrow-down", "#1D7AFC"], lowest: ["arrow-down", "#388BFF"] };
const jiraLozenge = (word, state) => el("span", "jr-lozenge st-" + (state || "todo"), word);

function jiraPage(d) {
  const page = el("div", "jr");
  const top = el("div", "jr-top");
  const main = el("div", "jr-main");
  const side = el("div", "jr-side");
  top.appendChild(el("h1", "jr-title", d.title));
  const parent = d.links.find((k) => k.how === "parent");
  if (parent) {
    const p = el("button", "jr-parent");
    p.append(jiraType(""), el("span", null, parent.key), el("span", "wk-muted", parent.title));
    p.addEventListener("click", () => openWorkItem(workOpen.listId, { key: parent.key, title: parent.title, url: parent.url, state: parent.state, kind: "" }));
    top.insertBefore(p, top.firstChild);
  }
  const section = (title, ...content) => {
    const s = el("section", "jr-section");
    s.append(el("h2", null, title), ...content);
    main.appendChild(s);
    return s;
  };
  section(t("Description"), workHtml("jr-desc", d.body_html, t("Add a description…")));
  const linkRow = (k) => {
    const row = el("button", "jr-link-row");
    row.append(jiraType(""), el("span", "jr-link-key" + (k.state === "done" ? " done" : ""), k.key), el("span", "jr-link-title", k.title), jiraLozenge(k.state === "done" ? t("Done") : k.state === "doing" ? t("In progress") : t("To do"), k.state));
    row.addEventListener("click", () => openWorkItem(workOpen.listId, { key: k.key, title: k.title, url: k.url, state: k.state, kind: "" }));
    return row;
  };
  const subs = d.links.filter((k) => k.how === "subtask");
  if (subs.length) {
    const done = subs.filter((k) => k.state === "done").length;
    const bar = el("div", "jr-progress");
    const fill = el("i");
    fill.style.width = (100 * done) / subs.length + "%";
    bar.appendChild(fill);
    const list = el("div", "jr-links");
    list.append(...subs.map(linkRow));
    const s = section(t("Child work items"), bar, list);
    s.querySelector("h2").appendChild(el("span", "wk-muted jr-done", t("{0}% done", { 0: Math.round((100 * done) / subs.length) })));
  }
  const others = d.links.filter((k) => k.how !== "subtask" && k.how !== "parent");
  if (others.length) {
    const box = el("div", "jr-links");
    const hows = [...new Set(others.map((k) => k.how))];
    for (const h of hows) {
      box.appendChild(el("div", "jr-how", t(h)));
      box.append(...others.filter((k) => k.how === h).map(linkRow));
    }
    section(t("Linked work items"), box);
  }
  // activity: the comment box on top, as Jira has it, then the comments
  const show = el("div", "jr-show");
  show.append(el("span", "wk-muted", t("Show:")), el("span", "jr-chip", t("All")), el("span", "jr-chip on", t("Comments")));
  const list = el("div", "jr-comments");
  for (const c of d.comments) {
    const row = el("div", "jr-comment");
    const body = el("div", "jr-comment-body");
    const who = el("div", "jr-who");
    who.append(el("b", null, c.who), c.ms ? workAgo(c.ms) : "");
    body.append(who, workHtml("jr-text", c.html));
    row.append(workFace(c.who, 32), body);
    list.appendChild(row);
  }
  section(t("Activity"), show, jiraCommentBox(), list);
  // the side: the status (its button moves it), then the details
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
  det.appendChild(el("summary", null, t("Details")));
  const grid = el("div", "jr-grid");
  const person = (name, empty) => {
    const v = el("span", "jr-person");
    if (name) v.append(workFace(name, 24), el("span", null, name));
    else v.append(workFace("", 24), el("span", "wk-muted", empty));
    return v;
  };
  const rowOf = (label, value) => grid.append(el("span", "jr-label", label), value);
  rowOf(t("Assignee"), person(workFact(d, "assignee"), t("Unassigned")));
  rowOf(t("Reporter"), person(workFact(d, "reporter"), t("None")));
  const labels = workFact(d, "labels").split(", ").filter(Boolean);
  const lb = el("span", "jr-labels");
  if (labels.length) lb.append(...labels.map((l) => el("span", "jr-label-chip", l)));
  else lb.appendChild(el("span", "wk-muted", t("None")));
  rowOf(t("Labels"), lb);
  const pr = workFact(d, "priority");
  if (pr) {
    const [ic, color] = JIRA_PRIORITY[pr.toLowerCase()] || ["equals", "#E2B203"];
    const v = el("span", "jr-priority");
    const i = icon(ic);
    i.style.color = color;
    v.append(i, el("span", null, pr));
    rowOf(t("Priority"), v);
  }
  const due = workFact(d, "due");
  if (due) rowOf(t("Due date"), el("span", null, new Date(due + "T12:00").toLocaleDateString(LANG, { day: "numeric", month: "short", year: "numeric" })));
  if (parent) rowOf(t("Parent"), el("span", null, parent.key));
  det.appendChild(grid);
  side.appendChild(det);
  const when = el("div", "jr-when wk-muted");
  const c = workFact(d, "created"), u = workFact(d, "updated");
  if (c) when.append(el("div", null, t("Created") + " "), workAgo(c));
  if (u) when.append(el("div", null, t("Updated") + " "), workAgo(u));
  side.appendChild(when);
  page.append(top, side, main);
  return page;
}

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
  const cancel = el("button", "jr-btn", t("Cancel"));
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
  row.append(workFace(t("You"), 32), box);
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
