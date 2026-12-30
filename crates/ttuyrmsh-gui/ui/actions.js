"use strict";
// Actions of your own: a request to Claude, by name, on a Jira issue, a
// GitHub issue or pull request, a chat, messages, e-mails or an event. It
// starts a session (agents.rs) with all of the item in a file beside it:
// what others wrote is for Claude to read, never part of what you ask.

// [scope, its name, the fields its request may have]
const ACTION_SCOPES = () => [
  ["jira", t("Jira issues"), ["key", "project", "url"]],
  ["issue", t("GitHub issues"), ["key", "repo", "number", "url"]],
  ["pr", t("Pull requests"), ["key", "repo", "number", "branch", "url"]],
  ["chat", t("Chats"), ["key"]],
  ["messages", t("Messages"), ["key"]],
  ["mail", t("E-mail conversations"), ["key"]],
  ["mails", t("E-mails"), ["key", "url"]],
  ["event", t("Calendar events"), ["key", "url"]],
];
// until you change them: shown to you before they go
const firstActions = () => [
  { id: "", name: t("Develop"), icon: "code", scopes: ["jira", "issue"], prompt: t("Develop {key}: read what it asks for, make the change and test it. Tell me before you push anything."), dir: "", edit: true },
  { id: "", name: t("Review"), icon: "eye", scopes: ["pr"], prompt: t("Review the pull request {url}. Tell me what you find; post nothing on it."), dir: "", edit: true },
];

let myActions = { actions: [], dirs: {} };
async function loadActions() {
  const got = await invoke("agent_actions").catch(() => null);
  myActions = got || { actions: firstActions(), dirs: {} };
}
async function saveActions(change) {
  const next = structuredClone(myActions);
  change(next);
  myActions = await invoke("agent_set_actions", { all: next });
}

// ---- the menus ------------------------------------------------------------------

// `item`: { kind, key, title, project, fields, context: async () => text, or { text, pictures } }
function actionItems(item) {
  const mine = myActions.actions.filter((a) => a.scopes.includes(item.kind));
  return [
    ...mine.map((a) => ({ icon: a.icon || "sparkle", label: a.name, act: () => runAction(a, item) })),
    ...(mine.length ? ["-"] : []),
    { icon: "terminal-window", label: t("New session about this…"), act: () => runAction({ name: "", prompt: "", dir: "", edit: true }, item) },
    { icon: "plus", label: t("New action…"), act: () => actionDialog({ scopes: [item.kind] }) },
  ];
}
const actionsOn = () => agentsHere && featureOn("claude");
// a menu's row with them beside it; false where there are none
const actionsRow = (item) => actionsOn() && { icon: "terminal-window", label: t("Claude Code"), sub: () => actionItems(item) };
// a head's button with them under it
function actionsButton(item) {
  const b = el("button", "icon-btn");
  b.title = t("Claude Code");
  b.appendChild(icon("sparkle"));
  b.hidden = !actionsOn();
  b.addEventListener("click", () => showMenu(actionItems(item), b));
  return b;
}

// ---- running one ------------------------------------------------------------------

// only fields of the item: any other {word} is yours, and stays
const fillAction = (text, fields) => text.replace(/\{(\w+)\}/g, (all, k) => (Object.hasOwn(fields, k) ? fields[k] : all));

// the project's folder: as you chose it, else a session's of that name
function actionDir(a, item) {
  const known = a.dir || (item.project && Object.hasOwn(myActions.dirs, item.project) ? myActions.dirs[item.project] : "");
  if (known) return { dir: known, sure: true };
  const repo = (item.project || "").split("/")[1];
  return { dir: (repo && agentDirs().find((d) => d.split(/[\\/]/).pop() === repo)) || "", sure: false };
}

async function startAction(a, item, dir, prompt) {
  const name = [a.name, item.key && item.project ? item.key : item.title].filter(Boolean).join(" · ").slice(0, 80);
  try {
    const got = await item.context();
    const { text: context, pictures = [] } = typeof got === "string" ? { text: got } : got;
    await openTerm(name, dir, (o) => invoke("agent_start", { new: { dir, prompt: fillAction(prompt, item.fields), name, context, pictures, from: { kind: item.kind, key: item.key, title: item.title } }, ...o }));
  } catch (e) {
    toast(t("Couldn't: {0}", { 0: e }));
  }
}

function runAction(a, item) {
  const { dir, sure } = actionDir(a, item);
  const prompt = fillAction(a.prompt, item.fields);
  if (sure && !a.edit) return startAction(a, item, dir, prompt);
  modal(a.name || t("New session about this"), (card, close) => {
    card.classList.add("work-dialog", "ag-new");
    card.appendChild(el("p", "hint", [item.project ? item.key : "", item.title].filter(Boolean).join(" · ")));
    card.appendChild(el("label", "ag-label", t("Request")));
    const ask = el("textarea", "field");
    ask.rows = 5;
    ask.value = prompt;
    card.appendChild(ask);
    const where = folderField(card, dir);
    let keep = null;
    if (!sure && (item.project || a.id)) {
      const row = el("label", "set-choice");
      keep = el("input");
      keep.type = "checkbox";
      keep.checked = !!item.project;
      row.append(keep, el("span", null, item.project ? t("Always this folder for {0}", { 0: item.project }) : t("Always this folder for {0}", { 0: a.name })));
      card.appendChild(row);
    }
    card.appendChild(el("p", "hint", t("Its text, people and comments go along in a file for Claude to read.")));
    const ok = dialogButtons(card, close, async () => {
      const at = where.value.trim();
      if (!at) {
        where.focus();
        throw t("Choose a folder");
      }
      if (keep && keep.checked) await saveActions((all) => {
        if (item.project) all.dirs[item.project] = at;
        else all.actions.find((x) => x.id === a.id).dir = at;
      });
      // once this dialog is gone
      setTimeout(() => startAction(a, item, at, ask.value), 0);
    });
    ok.textContent = t("Start");
    setTimeout(() => (ask.value && !where.value ? where : ask).focus(), 0);
  });
}

// ---- what each place is about ---------------------------------------------------------

const actionDate = (ms) => (ms ? new Date(Number(ms)).toISOString().slice(0, 16).replace("T", " ") + " UTC" : "");
const actionText = (html) => (html ? textOf({ html }) : "");

function workAction(listId, row, source) {
  const key = row.key || "";
  const [repo, number] = key.split("#");
  const jira = source !== "github";
  const fields = jira ? { key, project: key.split("-")[0], url: row.url || "" } : { key, repo, number: number || "", url: row.url || "" };
  const item = { kind: jira ? "jira" : row.kind === "pr" ? "pr" : "issue", key, title: row.title || key, project: jira ? fields.project : repo, fields };
  item.context = async () => {
    const d = await invoke("work_item", { id: listId, key });
    const branch = workFact(d, "branch").split(" → ")[0];
    if (branch) fields.branch = branch; // known only now
    return workContext(d);
  };
  return item;
}

// the list a task on screen is in: it has the account to read it with
const listOf = (r, source) => workLists.find((l) => l.source === source && (workRows.get(l.id)?.rows || []).some((x) => x.key === r.key));

function workContext(d) {
  const out = [`# ${d.key}: ${d.title}`, d.url, "", `status: ${d.status}`];
  for (const [k, v] of d.facts) if (v) out.push(`${k}: ${/^\d{13}$/.test(v) ? actionDate(v) : v}`);
  if (d.labels.length && !workFact(d, "labels")) out.push("labels: " + d.labels.map((l) => l[0]).join(", "));
  const part = (title, lines) => lines.length && out.push("", "## " + title, "", ...lines);
  part("Description", [actionText(d.body_html) || "(empty)"]);
  part("Links", d.links.map((k) => `- ${k.how}: ${k.key} ${k.title} (${k.state}) ${k.url}`));
  part("Checks", d.checks.map((c) => `- ${c.name}: ${c.state} ${c.url}`));
  part("Files changed", d.files.map((f) => `- ${f.name} (${f.status}, +${f.added} -${f.removed})`));
  part("Commits", d.commits.map((c) => `- ${c.sha} ${c.message}`));
  part("Reviews", d.reviews.map((r) => `### ${r.who}, ${r.state}, ${actionDate(r.ms)}\n\n${actionText(r.html)}\n`));
  part("Comments", d.comments.map((c) => `### ${c.who}, ${actionDate(c.ms)}\n\n${actionText(c.html)}\n`));
  return out.join("\n");
}

const chatAction = (c) => ({ kind: "chat", key: c.id, title: c.title, fields: { key: c.id }, context: () => invoke("chat_text", { conv: c.id, first: null, last: null }) });

// a message, or the whole block it is in when Claude has one around it
function messageAction(m) {
  const c = current;
  const f = frames.find((x) => inFrame(x, m)) || { first: m.id, last: m.id };
  return { kind: "messages", key: c.id, title: c.title, fields: { key: c.id }, context: () => invoke("chat_text", { conv: c.id, first: Number(f.first), last: Number(f.last) }) };
}

const mailText = (subject, got) => [`# ${subject}`, ...got.map((r) => `\n## ${r.sender} <${r.email || ""}>, ${actionDate(r.ms)}\nto: ${(r.to || []).join(", ")}${(r.cc || []).length ? "\ncc: " + r.cc.join(", ") : ""}\n\n${actionText(r.html)}`)].join("\n");
const mailAction = (r) => ({ kind: "mail", key: r.conversation, title: r.subject, fields: { key: r.conversation }, context: async () => mailText(r.subject, await invoke("mail_thread", { conversation: r.conversation })) });
function mailsAction(r) {
  const f = mailFrames.find((x) => inMailFrame(x, r));
  const got = f ? mailbox.open.got.filter((x) => inMailFrame(f, x)) : [r];
  const title = r.subject || mailbox.open.row.subject;
  return { kind: "mails", key: r.id, title, fields: { key: r.id, url: r.link || "" }, context: async () => mailText(title, got) };
}

const eventAction = (ev) => ({ kind: "event", key: ev.id, title: ev.subject, fields: { key: ev.id, url: ev.web_link || "" }, context: async () => [
  `# ${ev.subject}`, ev.web_link || "", "", `start: ${actionDate(ev.start_ms)}`, `end: ${actionDate(ev.end_ms)}`, ev.all_day ? "all day" : "", `organizer: ${ev.organizer || ""}`,
  "", "## Guests", "", ...ev.guests.map(([name, email, answer]) => `- ${name} <${email}>: ${answer}`), "", "## Description", "", ev.preview,
].join("\n") });

// ---- Settings › AI --------------------------------------------------------------------

function actionsGroup() {
  const box = el("div");
  const draw = async () => {
    await loadActions();
    const scopes = new Map(ACTION_SCOPES().map(([k, label]) => [k, label]));
    const list = el("div", "acct-list");
    for (const a of myActions.actions) {
      const row = el("div", "acct-row");
      const edit = el("button", "btn small", t("Edit"));
      edit.addEventListener("click", () => actionDialog(a, draw));
      row.append(icon(a.icon || "sparkle"), el("span", "acct-name", a.name), el("span", "hint", a.scopes.map((s) => scopes.get(s)).join(", ")), edit);
      list.appendChild(row);
    }
    const dirs = el("div", "acct-list");
    for (const [project, dir] of Object.entries(myActions.dirs)) {
      const row = el("div", "acct-row");
      const x = el("button", "btn small", t("Remove"));
      x.addEventListener("click", () => saveActions((all) => delete all.dirs[project]).then(draw, (e) => toast(String(e))));
      row.append(icon("folder-simple"), el("span", "acct-name", project), el("span", "hint", dir), x);
      dirs.appendChild(row);
    }
    box.replaceChildren(
      group(t("Actions"), t("Requests of yours to Claude Code, by name: on a Jira issue, a pull request, a chat, an e-mail… They are in the ✦ of an open task and in the menus (right click)."), list, addButton(t("New action…"), () => actionDialog({}, draw))),
      ...(dirs.childNodes.length ? [group(t("Project folders"), t("Where the actions run for each Jira project or repository."), dirs)] : []),
    );
  };
  draw();
  return box;
}

// a new action, or `a` changed
function actionDialog(a, done) {
  const at = myActions.actions.indexOf(a);
  modal(at < 0 ? t("New action") : t("Edit action"), (card, close) => {
    card.classList.add("work-dialog", "ag-new");
    const label = (text) => card.appendChild(el("label", "ag-label", text));
    label(t("Name"));
    const name = tokenField(card, t("Develop"));
    name.value = a.name || "";
    label(t("Icon"));
    let pic = a.icon || "sparkle";
    const grid = el("div", "icon-grid ag-icons");
    for (const n of new Set(["sparkle", "eye", ...ICONS])) {
      const b = el("button", n === pic ? "on" : "");
      b.type = "button";
      b.setAttribute("aria-label", n);
      b.appendChild(icon(n));
      b.addEventListener("click", () => {
        pic = n;
        for (const o of grid.children) o.classList.toggle("on", o === b);
      });
      grid.appendChild(b);
    }
    card.appendChild(grid);
    label(t("Where it shows"));
    const on = new Set(a.scopes || []);
    const places = el("div", "ag-scopes");
    const fields = el("p", "hint");
    // the fields every chosen place has
    const say = () => {
      const lists = ACTION_SCOPES().filter(([k]) => on.has(k)).map((s) => s[2]);
      const all = lists.length ? lists[0].filter((f) => lists.every((l) => l.includes(f))) : [];
      fields.textContent = all.length ? t("Filled in for you: {0}. The text and the comments go along in a file.", { 0: all.map((f) => `{${f}}`).join(" ") }) : t("Choose where it shows.");
    };
    for (const [k, text] of ACTION_SCOPES()) {
      const row = el("label", "set-choice");
      const box = el("input");
      box.type = "checkbox";
      box.checked = on.has(k);
      box.addEventListener("change", () => {
        box.checked ? on.add(k) : on.delete(k);
        say();
      });
      row.append(box, el("span", null, text));
      places.appendChild(row);
    }
    card.appendChild(places);
    label(t("Request"));
    const ask = el("textarea", "field");
    ask.rows = 4;
    ask.placeholder = t("Develop {key}, or a skill: /review {url}");
    ask.value = a.prompt || "";
    card.append(ask, fields);
    say();
    const where = folderField(card, a.dir || "", t("Folder (empty: the project's, asked once)"));
    const row = el("label", "set-choice");
    const edit = el("input");
    edit.type = "checkbox";
    edit.checked = a.edit !== false;
    row.append(edit, el("span", null, t("Show me the request before it goes")));
    card.appendChild(row);
    const ok = dialogButtons(card, close, async () => {
      if (!name.value.trim() || !ask.value.trim() || !on.size) throw t("An action has a name, a request and a place to show.");
      const next = { id: a.id || "", name: name.value, icon: pic, scopes: [...on], prompt: ask.value, dir: where.value.trim(), edit: edit.checked };
      await saveActions((all) => (at < 0 ? all.actions.push(next) : (all.actions[at] = next)));
      if (done) done();
    });
    if (at >= 0) {
      const gone = el("button", "btn danger ag-gone", t("Delete"));
      gone.addEventListener("click", () => saveActions((all) => all.actions.splice(at, 1)).then(() => (close(), done && done()), (e) => toast(String(e))));
      ok.parentNode.prepend(gone);
    }
    setTimeout(() => name.focus(), 0);
  });
}

loadActions();
