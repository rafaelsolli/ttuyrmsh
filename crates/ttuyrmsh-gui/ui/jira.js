"use strict";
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
    dialogButtons(card, close, async () => {
      await invoke("work_add_jira", { site: site.value, email: email.value, token: token.value });
      toast(t("Jira account added"));
      loadWork();
      if (then) then();
    });
    setTimeout(() => site.focus(), 0);
  });
}
