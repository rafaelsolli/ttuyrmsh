"use strict";
// Claude Code in terminals of ours (term.rs), in the conversation's place.
// xterm.js is read when the first one opens, not at the start. A terminal
// left for a chat goes on, out of the page, until its session ends.

const terms = new Map(); // id → { id, term, fit, room, name, dir, ended }
let termOn = null; // the one in the panel
let termCode = null;

function termLoad() {
  const script = (src) => new Promise((ok, no) => {
    const s = el("script");
    s.src = src;
    s.onload = ok;
    s.onerror = () => no(new Error(src));
    document.head.appendChild(s);
  });
  if (!termCode) {
    const css = el("link");
    css.rel = "stylesheet";
    css.href = "xterm/xterm.css";
    document.head.appendChild(css);
    termCode = script("xterm/xterm.js").then(() => Promise.all([script("xterm/addon-fit.js"), script("xterm/addon-web-links.js")]));
  }
  return termCode;
}

// its colours, as the app's theme; the dark one's sixteen are xterm.js's own
const termDark = () => document.documentElement.dataset.theme === "dark";
const termTheme = () => (termDark()
  ? { background: "#1b1a19", foreground: "#e8e6e3", cursor: "#e8e6e3", cursorAccent: "#1b1a19", selectionBackground: "#4f52b2" }
  : {
    background: "#ffffff", foreground: "#242424", cursor: "#242424", cursorAccent: "#ffffff", selectionBackground: "#c9cbf0",
    black: "#242424", red: "#b3261e", green: "#1a7f37", yellow: "#8a6100", blue: "#0550ae", magenta: "#8a3ffc", cyan: "#0b7285", white: "#6e6e6e",
    brightBlack: "#616161", brightRed: "#c4314b", brightGreen: "#237b4b", brightYellow: "#9a6700", brightBlue: "#0969da", brightMagenta: "#8250df", brightCyan: "#1b7c83", brightWhite: "#424242",
  });
// text written for a dark ground (a session from before, a program with
// colours of its own) stays readable on the light one
const termContrast = () => (termDark() ? 1 : 4.5);
addEventListener("theme", () => {
  for (const one of new Set([...terms.values(), termOn].filter(Boolean))) {
    one.term.options.minimumContrastRatio = termContrast();
    one.term.options.theme = termTheme();
    one.tellTheme();
  }
});

// xterm.js writes its colours and sizes in <style>s, which the page's
// policy refuses; the same rules in sheets made by script are allowed
function termStyles(root) {
  const sheets = new Map();
  const others = () => {
    const ours = new Set([...sheets.values()].map((h) => h.sheet));
    return document.adoptedStyleSheets.filter((x) => !ours.has(x));
  };
  const copy = () => {
    let changed = false;
    for (const s of root.querySelectorAll("style")) {
      let had = sheets.get(s);
      if (!had) sheets.set(s, (had = { sheet: new CSSStyleSheet(), text: "" }));
      if (had.text === s.textContent) continue;
      had.text = s.textContent;
      had.sheet.replaceSync(had.text);
      changed = true;
    }
    if (changed) document.adoptedStyleSheets = [...others(), ...[...sheets.values()].map((h) => h.sheet)];
  };
  copy();
  const seen = new MutationObserver((l) => l.some((m) => m.target.nodeName === "STYLE" || [...m.addedNodes].some((n) => n.nodeName === "STYLE")) && copy());
  seen.observe(root, { childList: true, subtree: true });
  return () => {
    seen.disconnect();
    document.adoptedStyleSheets = others();
  };
}

// a terminal on what `start({ cols, rows, out })` runs, which gives its id;
// or, for one that runs since before this window, { id, cols, rows, bytes }:
// its first `bytes` were written before, for that size. What they ask of a
// terminal was answered then, so nothing is said until they are drawn
async function openTerm(name, dir, start, again) {
  await termLoad();
  const room = el("div", "term-room");
  const web = (e, url) => /^https?:/.test(url) && invoke("open_url", { url }).catch((err) => toast(String(err)));
  const term = new Terminal({
    fontFamily: "'JetBrains Mono', 'Ubuntu Mono', 'Cascadia Mono', Menlo, 'DejaVu Sans Mono', monospace",
    fontSize: 13,
    scrollback: 2000,
    cursorBlink: false,
    theme: termTheme(),
    minimumContrastRatio: termContrast(),
    linkHandler: { activate: web },
  });
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  term.loadAddon(new WebLinksAddon.WebLinksAddon(web));
  const one = { id: "", term, fit, room, name, dir, ended: false, tellTheme: () => {} };
  // a program may ask to be told when the theme changes (mode 2031), as
  // Claude Code does with its "auto" theme; xterm.js doesn't know it
  let tells = false;
  for (const [final, on] of [["h", true], ["l", false]]) term.parser.registerCsiHandler({ prefix: "?", final }, (p) => {
    if (p.includes(2031)) tells = on;
    // "hold the drawing" (2026), around each of Claude Code's frames: at its
    // end xterm.js draws every line again, for a spinner that turned. A
    // frame comes here whole (term.rs), and only what changed is drawn
    return p.length === 1 && p[0] === 2026;
  });
  termShow(one);
  term.open(room);
  one.plain = termStyles(room);
  fit.fit();
  const out = new window.__TAURI__.core.Channel();
  // drawn before its id came
  let early = 0;
  const ack = (n) => (one.id ? invoke("term_ack", { id: one.id, n }).catch(() => {}) : (early += n));
  let before = 0; // of the replay, still to come
  const draw = (bytes) => {
    if (!bytes.length) return one.id ? termEnded(one) : void (one.over = true);
    const old = bytes.subarray(0, before);
    before -= old.length;
    if (old.length) term.write(old, () => {
      ack(old.length);
      if (!before && one.quiet) {
        one.quiet = false;
        one.tellTheme(); // changed since, maybe
        if (room.isConnected && room.clientWidth) fit.fit();
        // what is kept of a long session may lack what Claude Code drew long
        // ago and never again (its box's lines, its foot): a new size, and
        // back, and it draws all of it
        const size = (less) => invoke("term_size", { id: one.id, cols: term.cols, rows: term.rows - less }).catch(() => {});
        size(1);
        setTimeout(() => size(0), 150);
      }
    });
    const rest = bytes.subarray(old.length);
    if (rest.length) term.write(rest, () => ack(rest.length));
  };
  let held = []; // come before what it is
  out.onmessage = (data) => {
    const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : Uint8Array.from(data);
    if (held && one.again) held.push(bytes);
    else draw(bytes);
  };
  one.again = again;
  try {
    const got = await start({ cols: term.cols, rows: term.rows, out });
    one.id = again ? got.id : got;
    if (again) {
      before = got.bytes;
      one.quiet = before > 0;
      if (one.quiet) term.resize(got.cols, got.rows);
    }
    const all = held;
    held = null;
    all.forEach(draw);
  } catch (e) {
    termGone(one);
    throw e;
  }
  terms.set(one.id, one);
  nameTerms(); // agents.js
  if (early) ack(early);
  const say = (text) => !one.ended && !one.quiet && invoke("term_write", { id: one.id, text }).catch((e) => toast(String(e)));
  term.onData(say);
  term.onKey(() => (typedAt = performance.now())); // a call's pictures slow down (call.js)
  one.tellTheme = () => tells && say(`\x1b[?997;${termDark() ? 1 : 2}n`);
  term.onResize(({ cols, rows }) => invoke("term_size", { id: one.id, cols, rows }).catch(() => {}));
  term.attachCustomKeyEventHandler((e) => termKey(one, e, say));
  // its keys are Claude's, not the app's shortcuts
  for (const k of ["keydown", "keyup", "keypress", "paste"]) room.addEventListener(k, (e) => e.stopPropagation());
  room.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    e.stopPropagation();
    showMenu([
      { icon: "copy", label: t("Copy"), act: () => termCopy(term) },
      { icon: "note", label: t("Paste"), act: () => termPaste(one, say) },
    ], { x: e.clientX, y: e.clientY });
  });
  // out of the page it has no size: it is told, and comes in larger batches
  let seen = true;
  new ResizeObserver(() => {
    const now = room.isConnected && room.clientWidth > 0;
    if (now !== seen && !one.ended) invoke("term_seen", { id: one.id, seen: (seen = now) }).catch(() => {});
    if (now && !one.quiet) fit.fit();
  }).observe(room);
  // the size it has now, when the replay was for another
  if (again && !one.quiet) fit.fit();
  if (again) invoke("term_size", { id: one.id, cols: term.cols, rows: term.rows }).catch(() => {});
  if (termOn === one) term.focus();
  drawAgents();
  if (one.over) termEnded(one); // before its id came
  return one;
}

function termCopy(term) {
  if (!term.hasSelection()) return false;
  navigator.clipboard.writeText(term.getSelection()).catch((e) => toast(String(e)));
  term.clearSelection();
  return true;
}

// the text, bracketed as a paste; a picture is Claude Code's to take: it
// reads the clipboard itself at Ctrl+V
async function termPaste(one, say) {
  let text = null;
  try {
    text = WEB_INSIDE ? await invoke("paste_text") : await navigator.clipboard.readText();
  } catch (e) {
    console.warn("paste", e);
  }
  if (text) one.term.paste(text);
  else say("\x16");
  one.term.focus();
}

// false: not xterm.js's to handle
function termKey(one, e, say) {
  const key = e.key.toLowerCase();
  // a new line, as Claude Code's own terminal setup makes it
  if (e.key === "Enter" && e.shiftKey && !e.ctrlKey && !e.altKey) {
    if (e.type === "keydown") say("\x1b\r");
    e.preventDefault();
    return false;
  }
  if (e.type !== "keydown" || e.altKey || !(MAC ? e.metaKey : e.ctrlKey)) return true;
  if (key === "v") {
    e.preventDefault();
    termPaste(one, say);
    return false;
  }
  // with nothing selected Ctrl+C is Claude's (stop)
  if (key === "c" && (termCopy(one.term) || e.shiftKey)) {
    e.preventDefault();
    return false;
  }
  return true;
}

function termShow(one) {
  if (typeof closeMail === "function") closeMail();
  closeResults();
  closeSide();
  if (!panel) {
    $("conv").hidden = true;
    $("empty").hidden = true;
  }
  panel = "term";
  termOn = one;
  tellViewing();
  $("panel").replaceChildren(termHead(one), one.room);
  $("panel").hidden = false;
  if (one.id) {
    if (!one.quiet) one.fit.fit();
    one.term.focus();
  }
}

function termHead(one) {
  const head = el("div", "res-head wk-head");
  const button = (ic, title, act) => {
    const b = el("button", "icon-btn");
    b.title = title;
    b.appendChild(icon(ic));
    b.addEventListener("click", act);
    return b;
  };
  const where = el("div", "wk-crumbs");
  where.append(icon("terminal-window"), el("span", "web-title", one.name || t("New session")), el("span", "web-host", [shortDir(one.dir), ...howSaid(one.how)].join(" · ")));
  where.title = one.dir;
  head.append(where);
  if (!one.ended) head.append(button("stop", t("End this session"), () => agentEnd(one)));
  head.append(button("x", one.ended ? t("Close") : t("Leave it running"), () => (one.ended ? termGone(one) : termLeave())));
  return head;
}

// its model and effort, its account
const howSaid = (how) => [agentHow(how), how && how.account].filter(Boolean); // agents.js

// its name, folder or model is known now, or changed
function termNamed(one, name, dir, how) {
  if (one.name === name && one.dir === dir && String(howSaid(one.how)) === String(howSaid(how))) return;
  Object.assign(one, { name, dir, how });
  if (termOn === one && one.room.isConnected) $("panel").firstChild.replaceWith(termHead(one));
}

function termLeave() {
  termOn = null;
  $("panel").replaceChildren();
  closePanel();
  drawAgents();
}

// what ran there ended: it closes, as a terminal does at "exit"; after an
// error its last words stay until you close it
async function termEnded(one) {
  if (one.ended) return;
  one.ended = true;
  const well = await invoke("term_close", { id: one.id }).catch(() => false);
  const onScreen = termOn === one && one.room.isConnected && !$("panel").hidden;
  if (well || !onScreen) {
    termGone(one);
    return drawAgents();
  }
  one.term.write("\r\n\x1b[2m— " + t("Ended") + " —\x1b[0m\x1b[?25l");
  $("panel").firstChild.replaceWith(termHead(one));
}

// ends what runs in terminal `id`, shown in this window or not yet
function termEnd(id) {
  if (terms.has(id)) return termGone(terms.get(id));
  invoke("term_close", { id }).catch((e) => toast(String(e)));
}

function termGone(one) {
  if (one.id && !one.ended) invoke("term_close", { id: one.id }).catch(() => {});
  one.ended = true;
  terms.delete(one.id);
  if (one.plain) one.plain();
  one.term.dispose();
  if (termOn === one) {
    if (one.room.isConnected) termLeave();
    termOn = null;
  }
}
