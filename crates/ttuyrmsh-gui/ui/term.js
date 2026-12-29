"use strict";
// Claude Code in a terminal of ours (term.rs), in the conversation's place.
// xterm.js is read when the first one opens, not at the start.

const terms = new Map(); // id → { term, fit, room, dir }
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
    termCode = script("xterm/xterm.js").then(() => script("xterm/addon-fit.js"));
  }
  return termCode;
}

// xterm.js writes its colours and sizes in <style>s, which the page's
// policy refuses; the same rules in sheets made by script are allowed
function termStyles(root) {
  const sheets = new Map();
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
    if (changed) document.adoptedStyleSheets = [...document.adoptedStyleSheets.filter((x) => ![...sheets.values()].some((h) => h.sheet === x)), ...[...sheets.values()].map((h) => h.sheet)];
  };
  copy();
  const seen = new MutationObserver((l) => l.some((m) => m.target.nodeName === "STYLE" || [...m.addedNodes].some((n) => n.nodeName === "STYLE")) && copy());
  seen.observe(root, { childList: true, subtree: true });
  return () => {
    seen.disconnect();
    const ours = [...sheets.values()].map((h) => h.sheet);
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter((x) => !ours.includes(x));
  };
}

async function openTerm(dir) {
  await termLoad();
  const room = el("div", "term-room");
  const term = new Terminal({ fontFamily: "'JetBrains Mono', 'Ubuntu Mono', 'DejaVu Sans Mono', monospace", fontSize: 13, scrollback: 2000, cursorBlink: false, theme: { background: "#1b1a19", foreground: "#e8e6e3" } });
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  const one = { term, fit, room, dir, id: "" };
  termShow(one);
  term.open(room);
  one.plain = termStyles(room);
  fit.fit();
  const out = new window.__TAURI__.core.Channel();
  let early = 0;
  const ack = (n) => (one.id ? invoke("term_ack", { id: one.id, n }).catch(() => {}) : (early += n));
  out.onmessage = (data) => {
    const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : Uint8Array.from(data);
    if (!bytes.length) return termEnded(one);
    term.write(bytes, () => ack(bytes.length));
  };
  one.id = await invoke("term_open", { dir, cols: term.cols, rows: term.rows, out });
  terms.set(one.id, one);
  if (early) ack(early);
  term.onData((text) => invoke("term_write", { id: one.id, text }).catch((e) => toast(String(e))));
  term.onResize(({ cols, rows }) => invoke("term_size", { id: one.id, cols, rows }).catch(() => {}));
  // its keys are Claude's, not the app's shortcuts
  for (const k of ["keydown", "keyup", "keypress", "paste"]) room.addEventListener(k, (e) => e.stopPropagation());
  new ResizeObserver(() => room.isConnected && fit.fit()).observe(room);
  term.focus();
  return one;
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
  tellViewing();
  const head = el("div", "res-head wk-head");
  const shut = el("button", "icon-btn");
  shut.title = t("Close");
  shut.appendChild(icon("x"));
  shut.addEventListener("click", () => termClose(one));
  head.append(icon("sparkle"), el("span", "web-title", "Claude · " + one.dir), shut);
  $("panel").replaceChildren(head, one.room);
  $("panel").hidden = false;
}

function termEnded(one) {
  one.ended = true;
  one.term.write("\r\n\x1b[2m— " + t("Ended") + " —\x1b[0m");
}

function termClose(one) {
  if (one.id) invoke("term_close", { id: one.id }).catch(() => {});
  terms.delete(one.id);
  one.plain();
  one.term.dispose();
  if (one.room.isConnected) {
    $("panel").replaceChildren();
    closePanel();
  }
}
