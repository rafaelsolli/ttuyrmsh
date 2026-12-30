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

// The blocks of a side column, from the top. `fill`: the first of them open
// has what the others leave (style.css), so it has no height of its own.
const COLUMNS = [
  { of: ".list", fill: ["mail", "chats", "agents"], blocks: [
    { name: "chats", id: "chats", from: ".list-head", prop: "--chats-h", key: "chatsHeight" },
    { name: "mail", id: "mail-pane" },
    { name: "agents", id: "agents-pane", prop: "--agents-h", key: "agentsHeight" },
  ] },
  { of: ".agenda", fill: ["call", "cal", "tasks", "music"], blocks: [
    { name: "call", id: "callpane" },
    { name: "cal", id: "agenda-body" },
    { name: "tasks", id: "tasks", prop: "--tasks-h", key: "tasksHeight" },
    { name: "music", id: "music", prop: "--music-h", key: "musicHeight" },
  ] },
];

// The line at the top of a block (`grip`) drags, and nothing stops it but
// the column's ends: the blocks it goes into shrink to their least, then
// fold to their title, and dragged back they are as they were. Into a
// folded one, dragged away from it, it opens. A double click makes the block
// `prop` is of follow what it holds (body.<name>-auto, style.css) until the
// next drag. Kept in localStorage, under `key`: the height, or "auto".
// `mid`: the grip is a middle block's; while that one is folded a double
// click is for the block under it (`mid.prop`...).
function dragHeight(grip, box, prop, key, mid) {
  const root = document.documentElement, body = document.body;
  // "--chats-h": chats-auto
  const auto = (prop, on) => body.classList.toggle(prop.slice(2, -2) + "-auto", on);
  const kept = localStorage.getItem(key);
  if (kept === "auto") auto(prop, true), fitBlocks();
  else if (kept) root.style.setProperty(prop, kept);

  const setFold = (name, shut) => (name === "music" ? musicFold() : foldPane(name, shut));
  // the column as it is, in CSS px
  const read = (col) => {
    const zoom = body.getBoundingClientRect().width / parseFloat(getComputedStyle(body).width) || 1;
    const at = (n) => { const r = n.getBoundingClientRect(); return { top: r.top / zoom, bottom: r.bottom / zoom }; };
    const side = document.querySelector("body > " + col.of);
    const blocks = [];
    for (const b of col.blocks) {
      const node = document.getElementById(b.id), first = b.from ? side.querySelector(b.from) : node;
      if (!node || !first.getClientRects().length) continue;
      const shut = foldedPanes.has(b.name);
      const tall = () => (node.getClientRects().length ? at(node).bottom : at(first).bottom) - at(first).top;
      const look = (shut) => {
        body.classList.toggle(b.name + "-folded", shut);
        if (b.name === "music") node.classList.toggle("open", !shut);
      };
      const h = tall();
      // folded for a look, or open: nothing is drawn meanwhile
      look(true);
      const head = tall();
      look(false);
      const off = b.from ? at(node).top - at(first).top : 0;
      const least = off + (parseFloat(getComputedStyle(node).minHeight) || 0);
      look(shut);
      blocks.push({ ...b, node, shut, h, head, off, least, was: b.prop && root.style.getPropertyValue(b.prop) });
    }
    return { blocks, left: Math.max(0, at(side).bottom - at(blocks[0].from ? side.querySelector(blocks[0].from) : blocks[0].node).top - blocks.reduce((n, b) => n + b.h, 0)) };
  };
  const PAST = 40; // how far past its least a block folds, and into a folded one it opens
  // the column with the line over block `n` moved by `d`
  const moved = ({ blocks, left }, fill, n, d) => {
    const now = blocks.map((b) => ({ ...b }));
    const main = fill.find((f) => now.some((b) => b.name === f && !b.shut));
    // the nearest first, but before it the one with no height of its own
    const near = (side) => side.sort((a, b) => (b.name === main) - (a.name === main));
    const over = near(now.slice(0, n).reverse()), under = near(now.slice(n));
    const [grow, give] = d > 0 ? [over, under] : [under, over];
    let to = grow.find((b) => !b.shut), want = Math.abs(d);
    const opens = !to;
    if (opens) {
      if (want < PAST) return now;
      to = grow[0];
      want = Math.max(want, to.least - to.head);
    }
    let got = Math.min(want, left);
    const open = give.filter((b) => !b.shut);
    for (const b of open) {
      const g = Math.min(want - got, Math.max(0, b.h - b.least));
      b.h -= g;
      got += g;
    }
    for (const b of open) {
      if (want - got <= (opens ? 0 : PAST)) break;
      got += b.h - b.head;
      b.h = b.head;
      b.shut = true;
    }
    if (opens) to.h = to.head;
    if (got > 0) to.shut = false;
    to.h += got;
    return now;
  };
  grip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const col = COLUMNS.find((c) => grip.closest("body > " + c.of));
    const y0 = e.clientY, zoom = parseFloat(root.style.zoom) || 1;
    let from = null, n, last;
    const move = (ev) => {
      if (!from) {
        if (Math.abs(ev.clientY - y0) < 3) return;
        from = read(col);
        n = from.blocks.findIndex((b) => b.node.contains(grip));
        // the others stay as they are on screen
        for (const b of from.blocks) if (b.prop) auto(b.prop, false);
      }
      last = moved(from, col.fill, n, (ev.clientY - y0) / zoom);
      const main = col.fill.find((f) => last.some((b) => b.name === f && !b.shut));
      for (const b of last) {
        if (foldedPanes.has(b.name) !== b.shut) setFold(b.name, b.shut);
        b.own = b.prop && !b.shut && b.name !== main;
        if (b.own) root.style.setProperty(b.prop, Math.max(0, Math.round(b.h - b.off)) + "px");
        else if (b.prop) root.style.setProperty(b.prop, b.was); // for when it opens
      }
    };
    const up = () => {
      grip.removeEventListener("pointermove", move);
      grip.removeEventListener("lostpointercapture", up);
      for (const b of last || []) {
        if (b.own) localStorage.setItem(b.key, root.style.getPropertyValue(b.prop));
        else if (b.prop && localStorage.getItem(b.key) === "auto") auto(b.prop, true);
      }
      fitBlocks();
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("lostpointercapture", up);
    grip.setPointerCapture(e.pointerId);
  });
  grip.addEventListener("dblclick", () => {
    const to = mid && foldedPanes.has(mid.pane) ? mid : { prop, key };
    root.style.removeProperty(to.prop);
    auto(to.prop, true);
    fitBlocks();
    localStorage.setItem(to.key, "auto");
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
  if (name === "call" && callWin) return; // in its own window it is all there is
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
