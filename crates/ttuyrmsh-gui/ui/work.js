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

const WORK_FACT = {
  type: "Type", priority: "Priority", assignee: "Assignee", reporter: "Reporter", author: "Author",
  created: "Created", updated: "Updated", due: "Due", labels: "Labels", branch: "Branch", changes: "Changes", files: "Files",
};
const CHECK_ICON = { success: "check-circle", failure: "x", cancelled: "prohibit", pending: "clock", skipped: "minus", neutral: "minus" };
const REVIEW_WORD = { approved: "Approved", changes_requested: "Changes requested", commented: "Commented", pending: "Review requested" };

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

function workHead(r, source) {
  const head = el("div", "res-head wk-head");
  const mark = el("span", "wk-mark st-" + (r.state || ""));
  mark.appendChild(icon(r.kind === "pr" ? "code" : r.kind === "Bug" ? "bug" : WORK_ICON[r.state] || "note"));
  const name = el("div", "wk-title");
  name.append(el("span", "wk-key", r.key), el("h2", null, r.title || r.key));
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
  head.append(mark, name, web, again, x);
  return head;
}

const workWhen = (ms) => new Date(Number(ms)).toLocaleString(LANG, { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });

function drawWorkItem(d, source) {
  const body = el("div", "wk-body");
  // status and facts
  const facts = el("dl", "wk-facts");
  const st = el("span", "wk-status st-" + d.state, source === "github" ? t(d.status) : d.status);
  const dd = el("dd");
  dd.appendChild(st);
  facts.append(el("dt", null, t("Status")), dd);
  for (const [what, v] of d.facts) {
    facts.append(el("dt", null, t(WORK_FACT[what] || what)), el("dd", null, what === "created" || what === "updated" ? workWhen(v) : v));
  }
  body.appendChild(facts);
  body.appendChild(workActions(d, source));
  // a pull request's checks, reviews and files
  if (d.checks.length) {
    const bad = d.checks.filter((c) => c.state === "failure" || c.state === "cancelled").length;
    const wait = d.checks.filter((c) => c.state === "pending").length;
    const sum = bad ? t("{0} failing", { 0: bad }) : wait ? t("{0} running", { 0: wait }) : t("All passed");
    const list = el("ul", "wk-list");
    for (const c of d.checks) {
      const li = el("li", "wk-check st-" + c.state);
      li.append(icon(CHECK_ICON[c.state] || "minus"), el("span", "wk-name", c.name));
      if (c.url) li.addEventListener("click", () => invoke("open_url", { url: c.url }).catch(() => {}));
      list.appendChild(li);
    }
    body.appendChild(workBlock(t("Checks"), sum, list, !!bad));
  }
  if (d.reviews.length) {
    const list = el("ul", "wk-list");
    for (const r of d.reviews) {
      const li = el("li", "wk-review st-" + r.state);
      li.append(icon(r.state === "approved" ? "check-circle" : r.state === "changes_requested" ? "warning-circle" : r.state === "pending" ? "clock" : "chat-circle-text"), el("span", "wk-name", r.who), el("span", "hint", t(REVIEW_WORD[r.state] || r.state)));
      list.appendChild(li);
      if (r.html) {
        const say = el("div", "wk-html wk-say");
        say.innerHTML = r.html; // sanitized in Rust (ammonia)
        list.appendChild(say);
      }
    }
    body.appendChild(workBlock(t("Reviews"), null, list, true));
  }
  if (d.files.length) {
    const list = el("ul", "wk-list wk-files");
    for (const f of d.files) {
      const li = el("li", "wk-file st-" + f.status);
      li.append(el("span", "wk-name", f.name), el("span", "wk-add", "+" + f.added), el("span", "wk-del", "−" + f.removed));
      list.appendChild(li);
    }
    body.appendChild(workBlock(t("Files"), String(d.files.length), list, d.files.length <= 12));
  }
  // a Jira issue's parent, subtasks and links: they open here too
  if (d.links.length) {
    const list = el("ul", "wk-list");
    for (const k of d.links) {
      const li = el("li", "wk-link st-" + k.state);
      li.append(el("span", "hint wk-how", t(k.how)), el("span", "wk-key", k.key), el("span", "wk-name", k.title));
      li.addEventListener("click", () => openWorkItem(workOpen.listId, { key: k.key, title: k.title, url: k.url, state: k.state, kind: "" }));
      list.appendChild(li);
    }
    body.appendChild(workBlock(t("Linked"), String(d.links.length), list, true));
  }
  const desc = el("div", "wk-html wk-desc");
  if (d.body_html) desc.innerHTML = d.body_html; // sanitized in Rust (ammonia)
  else desc.appendChild(el("p", "hint", t("No description.")));
  body.appendChild(workBlock(t("Description"), null, desc, true));
  const cs = el("div", "wk-comments");
  for (const c of d.comments) {
    const box = el("div", "wk-comment");
    const who = el("div", "wk-who");
    who.append(el("b", null, c.who), el("span", "hint", c.ms ? workWhen(c.ms) : ""));
    const html = el("div", "wk-html");
    html.innerHTML = c.html; // sanitized in Rust (ammonia)
    box.append(who, html);
    cs.appendChild(box);
  }
  if (!d.comments.length) cs.appendChild(el("p", "hint", t("No comments.")));
  cs.appendChild(workCommentBox(d));
  body.appendChild(workBlock(t("Comments"), d.comments.length ? String(d.comments.length) : null, cs, true));
  // links in the HTML open outside
  body.addEventListener("click", (e) => {
    const a = e.target.closest(".wk-html a[href]");
    if (!a) return;
    e.preventDefault();
    invoke("open_url", { url: a.href }).catch(() => {});
  });
  $("panel").replaceChildren(workHead({ ...workOpen.row, title: d.title, state: d.state, kind: d.kind }, source), body);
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

function workActions(d, source) {
  const bar = el("div", "wk-acts");
  const move = el("button", "btn small");
  move.append(icon("arrow-right"), el("span", null, t("Move…")));
  move.addEventListener("click", async () => {
    const at = workOpen;
    move.disabled = true;
    try {
      const moves = await invoke("work_moves", { id: at.listId, key: at.row.key });
      if (workOpen !== at) return;
      if (!moves.length) return toast(t("No moves from here"));
      showMenu(moves.map((m) => ({ label: m.to && m.to !== m.name ? `${source === "github" ? t(m.name) : m.name} → ${source === "github" ? t(m.to) : m.to}` : (source === "github" ? t(m.name) : m.name), act: () => workDo("move", m.id, null, t("Moved to {0}", { 0: source === "github" ? t(m.to) : m.to || m.name })) })), move);
    } catch (e) {
      toast(t("Couldn't do it: {0}", { 0: String(e) }));
    } finally {
      move.disabled = false;
    }
  });
  bar.appendChild(move);
  if (d.kind === "pr" && d.state !== "merged" && d.state !== "closed") {
    const ok = el("button", "btn small");
    ok.append(icon("check-circle"), el("span", null, t("Approve")));
    ok.addEventListener("click", () => workDo("review", "APPROVE", $("wk-say") ? $("wk-say").value.trim() : "", t("Approved")));
    const no = el("button", "btn small");
    no.append(icon("warning-circle"), el("span", null, t("Request changes")));
    no.addEventListener("click", () => {
      const say = $("wk-say");
      const text = say ? say.value.trim() : "";
      if (!text) {
        toast(t("Write what to change in the comment box first"));
        if (say) say.focus();
        return;
      }
      workDo("review", "REQUEST_CHANGES", text, t("Changes requested")).then((done) => done && say && (say.value = ""));
    });
    bar.append(ok, no);
  }
  return bar;
}

function workCommentBox(d) {
  const box = el("div", "wk-say-box");
  const say = el("textarea", "field");
  say.id = "wk-say";
  say.rows = 3;
  say.placeholder = d.kind === "pr" || d.kind === "issue" ? t("Write a comment (Markdown)…") : t("Write a comment…");
  const send = el("button", "btn primary small", t("Comment"));
  const go = async () => {
    const text = say.value.trim();
    if (!text) return say.focus();
    send.disabled = true;
    if (await workDo("comment", null, text, t("Commented"))) say.value = "";
    send.disabled = false;
  };
  send.addEventListener("click", go);
  say.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      go();
    }
  });
  const row = el("div", "wk-say-row");
  row.append(el("span", "hint", t("Ctrl+Enter sends")), send);
  box.append(say, row);
  return box;
}

// a part of the page: a title, a word beside it, folding
function workBlock(title, aside, content, open) {
  const box = el("details", "wk-block");
  box.open = open;
  const sum = el("summary");
  sum.append(el("span", "wk-bt", title));
  if (aside) sum.appendChild(el("span", "hint", aside));
  box.append(sum, content);
  return box;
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
