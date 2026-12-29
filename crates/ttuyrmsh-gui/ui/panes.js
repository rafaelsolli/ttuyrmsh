// The columns' widths: the line between two of them drags, a double click
// puts it back. Each has a least width, and so has the conversation
// (style.css, --min-*): with little room the grid narrows the columns
// before the conversation, and what you chose comes back with the room.
// Dragged well past its least, the chats or the calendar fold to their
// strip; the strip's line, dragged out, brings them back.
// Kept in localStorage.

"use strict";

(() => {
  const root = document.documentElement;
  const PANES = ["list", "side", "agenda"];
  const least = (name) => parseFloat(getComputedStyle(root).getPropertyValue("--min-" + name));
  // the used width in CSS px, whatever the zoom
  const widthOf = (node) => parseFloat(getComputedStyle(node).width) || 0;
  const paneOf = (name) => document.querySelector("body > ." + name);
  const shown = () => PANES.filter((n) => getComputedStyle(paneOf(n)).display !== "none");
  // folded to a strip: a width of its own, not one you chose
  const folded = (n) => document.body.classList.contains(n + "-shut");

  const fold = { list: (shut) => foldList(shut), agenda: (shut) => setAgenda(!shut) }; // app.js, agenda.js
  const PAST = 50; // how far past

  let widths = {};
  try { widths = JSON.parse(localStorage.getItem("widths")) || {}; } catch { /* the defaults */ }
  const apply = (name, w) => (w > 0 ? root.style.setProperty("--w-" + name, w + "px") : root.style.removeProperty("--w-" + name));
  const save = () => localStorage.setItem("widths", JSON.stringify(widths));
  for (const n of PANES) apply(n, widths[n]);

  for (const line of document.querySelectorAll(".split")) {
    const name = line.dataset.pane;
    const way = name === "agenda" ? -1 : 1; // the calendar grows to the left
    line.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      const x0 = e.clientX;
      const zoom = parseFloat(root.style.zoom) || 1;
      const now = Object.fromEntries(shown().map((n) => [n, widthOf(paneOf(n))]));
      const start = now[name];
      const conv = widthOf(document.body) - Object.values(now).reduce((a, b) => a + b, 0);
      const min = least(name), max = Math.max(min, start + conv - least("conv"));
      // one width folds and opens in a drag, so that it does not flicker
      const edge = folded(name) ? start + PAST : min - PAST;
      let moved = false;
      const move = (ev) => {
        if (!moved) {
          if (Math.abs(ev.clientX - x0) < 3) return;
          // the others stay as they are on screen, so the line follows the mouse
          moved = true;
          for (const n in now) if (!folded(n)) apply(n, now[n]);
        }
        const to = start + (way * (ev.clientX - x0)) / zoom;
        if (fold[name] && to < edge !== folded(name)) fold[name](to < edge);
        now[name] = Math.round(Math.min(max, Math.max(min, to)));
        apply(name, now[name]);
      };
      const up = () => {
        line.removeEventListener("pointermove", move);
        line.removeEventListener("lostpointercapture", up);
        document.body.classList.remove("split-drag");
        if (!moved) return;
        for (const n in now) if (!folded(n)) widths[n] = now[n];
        if (folded(name)) apply(name, widths[name]); // it comes back as it was
        save();
      };
      document.body.classList.add("split-drag");
      line.addEventListener("pointermove", move);
      line.addEventListener("lostpointercapture", up); // let go, or taken away
      line.setPointerCapture(e.pointerId);
    });
    line.addEventListener("dblclick", () => {
      if (folded(name)) return fold[name](false);
      delete widths[name];
      apply(name, 0);
      save();
    });
  }
})();

// A block of a side column: the line over it (`grip`) drags its height,
// a double click makes it follow what the block holds (body.<name>-auto,
// style.css) until the next drag. The blocks above give way down to their
// least (style.css). Kept in localStorage, under `key`: the height, or
// "auto". `above`: the block is the one over the line, and `prop` the most
// it takes: it may need less.
// `mid`: the grip is a middle block's; while that one is folded its two
// lines move as one, so this one drags the block under it (`mid.box`...).
function dragHeight(grip, box, prop, key, above, mid) {
  const root = document.documentElement;
  const own = { box, prop, key, above };
  const line = () => (mid && foldedPanes.has(mid.pane) ? mid : own);
  // "--chats-h": chats-auto
  const auto = (prop, on) => {
    document.body.classList.toggle(prop.slice(2, -2) + "-auto", on);
    if (on) fitBlocks();
  };
  const kept = localStorage.getItem(key);
  if (kept === "auto") auto(prop, true);
  else if (kept) root.style.setProperty(prop, kept);
  grip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const { box, prop, key, above } = line();
    const used = () => parseFloat(getComputedStyle(box).height) || 0; // CSS px, whatever the zoom
    const y0 = e.clientY, start = used(), zoom = parseFloat(root.style.zoom) || 1;
    let moved = false;
    const move = (ev) => {
      if (!moved && Math.abs(ev.clientY - y0) < 3) return;
      moved = true;
      auto(prop, false);
      root.style.setProperty(prop, Math.max(0, Math.round(start + ((above ? -1 : 1) * (y0 - ev.clientY)) / zoom)) + "px");
    };
    const up = () => {
      grip.removeEventListener("pointermove", move);
      grip.removeEventListener("lostpointercapture", up);
      if (!moved) return;
      // as it ended on screen, not where the mouse went
      if (!above || box.scrollHeight > box.clientHeight + 1) root.style.setProperty(prop, Math.round(used()) + "px");
      localStorage.setItem(key, root.style.getPropertyValue(prop));
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("lostpointercapture", up);
    grip.setPointerCapture(e.pointerId);
  });
  grip.addEventListener("dblclick", () => {
    const { prop, key } = line();
    root.style.removeProperty(prop);
    auto(prop, true);
    localStorage.setItem(key, "auto");
  });
}

// How tall each block is with all it holds, for the ones that follow it:
// --<name>-full. The chats are only a list: style.css does it.
const FITS = { mail: ["mail-pane", "mail-list", "chats"], agents: ["agents-pane", "agents-list", "agents"], tasks: ["tasks", "work-list", "tasks"], music: ["music", "mu-list", "music"] };
function fitBlocks() {
  const px = (node, prop) => parseFloat(getComputedStyle(node)[prop]) || 0;
  const zoom = document.body.getBoundingClientRect().width / px(document.body, "width") || 1;
  for (const [name, [boxId, listId, by]] of Object.entries(FITS)) {
    if (!document.body.classList.contains(by + "-auto")) continue;
    const box = document.getElementById(boxId), list = document.getElementById(listId);
    if (!list || !list.getClientRects().length) continue; // folded: as it was
    const seen = (from, next) => { while (from && !from.getClientRects().length) from = from[next]; return from; };
    const first = seen(list.firstElementChild, "nextElementSibling"), last = seen(list.lastElementChild, "previousElementSibling");
    const rows = first ? last.getBoundingClientRect().bottom - first.getBoundingClientRect().top : 0;
    const rest = box.getBoundingClientRect().height - list.getBoundingClientRect().height;
    const full = Math.ceil((rest + rows) / zoom + px(list, "paddingTop") + px(list, "paddingBottom")) + "px";
    document.documentElement.style.setProperty(`--${name}-full`, full);
  }
}
{
  let due = 0;
  const soon = () => { due = due || requestAnimationFrame(() => { due = 0; fitBlocks(); }); };
  const seen = new MutationObserver(soon);
  for (const [boxId] of Object.values(FITS)) seen.observe(document.getElementById(boxId), { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "hidden", "style"] });
}

// A block folds to its title, by the arrow beside it or the title itself,
// and the others take its room: body.<name>-folded (style.css). Kept in
// localStorage, but for a call's: the next one starts open.
const foldedPanes = new Set((localStorage.getItem("foldedPanes") || "").split(" ").filter(Boolean));
function foldPane(name, shut) {
  if (shut) foldedPanes.add(name);
  else foldedPanes.delete(name);
  localStorage.setItem("foldedPanes", [...foldedPanes].filter((n) => n !== "call").join(" "));
  document.body.classList.toggle(name + "-folded", shut);
  for (const b of document.querySelectorAll(`.fold-btn[data-pane="${name}"]`)) foldLook(b, shut);
}
function foldLook(b, shut) {
  b.title = shut ? t("Expand") : t("Collapse");
  b.setAttribute("aria-label", b.title);
  b.setAttribute("aria-expanded", String(!shut));
}
// the arrow for `title`, to go before it; `toggle`: for a block that folds its own way
function foldButton(name, title, toggle) {
  const run = toggle || (() => foldPane(name, !foldedPanes.has(name)));
  const b = el("button", "fold-btn");
  b.dataset.pane = name;
  b.appendChild(icon("caret-down"));
  foldLook(b, foldedPanes.has(name));
  b.addEventListener("click", run);
  title.classList.add("folds");
  title.addEventListener("click", run);
  return b;
}
// how much waits in a block, beside its title (h1, h2), folded or not; none:
// nothing. `now`: it waits for you to go on
function paneCount(title, n, hint, now) {
  let b = title.nextElementSibling;
  if (!b || !b.classList.contains("pane-n")) title.after((b = el("b", "pane-n")));
  b.textContent = n ? String(n) : "";
  b.title = n ? hint : "";
  b.classList.toggle("waits", !!now);
}
for (const n of foldedPanes) document.body.classList.add(n + "-folded");
