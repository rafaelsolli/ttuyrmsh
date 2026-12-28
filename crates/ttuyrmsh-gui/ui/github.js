"use strict";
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
    dialogButtons(card, close, async () => {
      const login = await invoke("work_add_github", { token: token.value });
      toast(t("GitHub account {0} added", { 0: login }));
      loadWork();
      if (then) then();
    });
    setTimeout(() => token.focus(), 0);
  });
}
