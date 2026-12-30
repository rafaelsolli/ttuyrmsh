"use strict";
// A task's own page (Jira's, GitHub's) in the conversation's place, while
// the web window is on (Settings > General). The page is a webview of its
// own laid over this one (web.rs, `inside`): it shows above anything drawn
// here, so it is told where its room is, and which parts of it to leave free
// for a menu, a dialog or another pane. Only on Linux; elsewhere it opens
// in a window.

const WEB_INSIDE = /Linux/.test(navigator.userAgent);
let webRoom = null; // the box it lies over, in the panel
let webShown = ""; // the page it holds, asked for by us; "" when there is none
let webPlaced = ""; // what it was last told
let webHost = "";
// left for a chat, it goes by itself after this: Jira's page alone takes
// several times the memory of the whole app, and works on unseen. The
// minute is for a quick look elsewhere, with a comment half written.
const WEB_STAYS = 60e3;
let webGoing = 0;

async function openWeb(r, source) {
  const browser = () => invoke("open_url", { url: r.url }).catch((e) => toast(String(e)));
  if (!WEB_INSIDE) return invoke("web_open", { url: r.url }).catch(browser);
  if (typeof closeMail === "function") closeMail();
  closeResults();
  closeSide();
  if (!panel) {
    $("conv").hidden = true;
    $("empty").hidden = true;
  }
  panel = "work";
  tellViewing();
  workOpen = null; // an item still being read does not draw over it
  for (const li of document.querySelectorAll("#work-list .chat")) li.classList.toggle("on", !!r.key && !!li.work && li.work.key === r.key);
  webRoom = el("div", "web-room");
  $("panel").replaceChildren(webHead(r, source, browser), webRoom);
  $("panel").hidden = false;
  webSize.disconnect();
  webSize.observe(webRoom);
  webSeen.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["hidden", "class", "style"] });
  // the same one again: as it was left, with what was being written
  if (webShown === r.url) return webPlace();
  webShown = r.url;
  webHost = "";
  webHostSay();
  try {
    await invoke("web_open", { url: r.url });
  } catch (e) {
    console.warn("web page", e);
    closeWeb();
    return browser();
  }
  webPlaced = "";
  webPlace();
}

function webHead(r, source, browser) {
  const head = el("div", "res-head wk-head");
  const where = el("div", "wk-crumbs");
  where.append(icon(source === "jira" ? "kanban" : "github-logo"), el("span", "web-title", [r.key, r.title].filter(Boolean).join(" · ")), el("span", "web-host", webHost));
  const button = (ic, title, act) => {
    const b = el("button", "icon-btn");
    b.title = title;
    b.appendChild(icon(ic));
    b.addEventListener("click", act);
    return b;
  };
  const go = (what) => () => invoke("web_go", { what }).catch(() => {});
  head.append(
    button("caret-left", t("Back"), go("back")),
    where,
    ...(listOf(r, source) ? [actionsButton(workAction(listOf(r, source).id, r, source))] : []), // actions.js
    button("arrows-clockwise", t("Refresh"), go("reload")),
    button("arrow-square-out", source === "jira" ? t("Open in Jira") : t("Open in GitHub"), browser),
    button("x", t("Close"), closeWeb));
  return head;
}

// the site it is on: its only address bar
function webHostSay() {
  const h = document.querySelector("#panel .web-host");
  if (h) h.textContent = webHost;
}

// closed, not only left: the page goes, and its memory
function closeWeb() {
  const here = webRoom && webRoom.isConnected;
  webRoom = null;
  webShown = webPlaced = "";
  clearTimeout(webGoing);
  webGoing = 0;
  webSize.disconnect();
  webSeen.disconnect();
  if (WEB_INSIDE) invoke("web_close").catch(() => {});
  if (!here) return;
  for (const li of document.querySelectorAll("#work-list .chat.on")) li.classList.remove("on");
  $("panel").replaceChildren();
  closePanel();
}

// what of ours lies over its room, as boxes the page leaves free, and how
// much a dialog darkens the rest; null when nothing of the page is left
function webOver(r) {
  const over = [];
  let dim = 0;
  const add = (c, s) => {
    const b = c.getBoundingClientRect();
    if (!b.width || !b.height || b.left >= r.right || b.right <= r.left || b.top >= r.bottom || b.bottom <= r.top) return true;
    if (b.left <= r.left && b.right >= r.right && b.top <= r.top && b.bottom >= r.bottom) return false;
    over.push([b, parseFloat(s.borderTopLeftRadius) || 0]);
    return true;
  };
  for (const c of document.body.children) {
    if (c.hidden || c.id === "toast" || c.classList.contains("split") || c.classList.contains("offscreen")) continue;
    const s = getComputedStyle(c);
    if (s.display === "none" || (s.position !== "fixed" && s.zIndex === "auto")) continue;
    if (c.classList.contains("modal")) {
      // only its boxes hide the page: the rest of it is a shade
      const shade = /rgba\(.*,\s*([\d.]+)\)/.exec(s.backgroundColor);
      dim = Math.max(dim, shade ? +shade[1] : 0);
      for (const box of c.children) if (!add(box, getComputedStyle(box))) return null;
    } else if (!add(c, s)) return null;
  }
  return { over, dim };
}

// where it goes, as parts of the window: the same whatever the zoom
function webPlace() {
  if (!webShown) return;
  let at = null, over = [], dim = 0;
  if (webRoom && webRoom.isConnected) {
    const r = webRoom.getBoundingClientRect(), w = document.body.getBoundingClientRect();
    const part = (b) => [(b.left - w.left) / w.width, (b.top - w.top) / w.height, b.width / w.width, b.height / w.height];
    const ours = r.width && r.height ? webOver(r) : null;
    if (ours) {
      at = part(r);
      over = ours.over.map(([b, round]) => [...part(b), round / w.width]);
      dim = ours.dim;
    }
  }
  document.body.classList.toggle("web-on", !!at);
  // under a menu or a dialog is not left
  const left = !webRoom || !webRoom.isConnected || $("panel").hidden;
  if (!left) {
    clearTimeout(webGoing);
    webGoing = 0;
  } else webGoing = webGoing || setTimeout(closeWeb, WEB_STAYS);
  const said = JSON.stringify([at, over, dim]);
  if (said === webPlaced) return;
  webPlaced = said;
  invoke("web_place", { at, over, dim }).catch((e) => console.warn("web page", e));
}
let webSoon = 0;
const webLook = () => {
  webSoon = webSoon || requestAnimationFrame(() => {
    webSoon = 0;
    webPlace();
  });
};
const webSize = new ResizeObserver(webLook);
const webSeen = new MutationObserver(webLook);
window.addEventListener("resize", webLook);
listen("web-at", (e) => {
  webHost = e.payload;
  webHostSay();
});
