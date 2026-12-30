"use strict";
// Calls in the app: a meeting's, our camera too, and 1:1 ones (sound only:
// the phone in a chat's head calls; one that rings shows on top of the
// right column, to answer or decline). The TUI's program runs them:
// calls.rs. The call shows in the right column, in the calendar's place (Tasks
// stay below; the column's edge drags it wider): the others' cameras (nine
// at most) in a grid as big as the pane fits, everyone else small tiles
// below; the one you click big above the others; who waits in the lobby (let them in); the camera, the microphone
// and Leave at the bottom. Joining opens the browser instead when the
// program can't run calls, or Settings ▸ Calendar says so.

let callMenuFor = ""; // whose arrow was clicked, until its devices come
let callOn = null; // { title, since, step, muted, silent, hand, camera, lobby: [], people: [], speaking: [], focus }
let callCan = false;
if (LIVE) invoke("call_available").then((v) => ((callCan = v), drawCallButton())).catch(() => {});
// Settings > Calendar: fewer pictures a second
const callLight = () => PREF.get("callLight", "0") === "1";
const callInApp = () => callCan && PREF.get("callInApp", "1") === "1";

// what: a join link, or a meeting chat's id; title: what the pane says
async function joinCall(what, title, orElse) {
  if (!callInApp()) return orElse();
  if (callOn) return toast(t("You are in a call already"));
  startCall({ title, what });
  try {
    await invoke("call_join", { url: what, mic: false });
    callPicked();
  } catch (e) {
    callFailed(t("Couldn't join: {0}", { 0: e }));
  }
}

function startCall(what) {
  callTiles.clear();
  callOn = { since: 0, muted: true, camera: false, sharing: false, silent: false, hand: false, lobby: [], people: [], speaking: [], clip: {}, focus: null, step: t("Connecting…"), ...what };
  if (!agenda.open) setAgenda(true);
  drawCall();
  drawCallTiles();
}

function callFailed(why) {
  callOn = null;
  drawCall();
  toast(why);
}

// a meeting chat's Join: not in the chat of the meeting we are in (joined by
// its chat's id, or by a link that has it)
function inCallOf(c) {
  if (!callOn || !callOn.what || !c) return false;
  let what = callOn.what;
  try {
    what = decodeURIComponent(what);
  } catch {}
  return what.toLowerCase().includes(c.id.toLowerCase());
}
function drawJoin() {
  $("join").hidden = !info.meeting || inCallOf(current);
  $("join").disabled = !!callOn;
}

// a 1:1 chat's phone: it rings there at once
const canCall = (c) => callInApp() && !!c && c.kind === "one" && c.key.startsWith("8:orgid:");
function drawCallButton() {
  $("call-person").hidden = !canCall(current);
  $("call-person").disabled = !!callOn;
}
$("call-person").title = t("Call");
$("call-person").addEventListener("click", async () => {
  const c = current;
  if (!canCall(c) || callOn) return;
  startCall({ title: c.title, person: c.key, muted: false, people: [{ mri: c.key, name: c.title }] });
  try {
    await invoke("call_person", { conv: c.id });
    callPicked();
  } catch (e) {
    callFailed(t("Couldn't call: {0}", { 0: e }));
  }
});

// not answered here: Teams web is a click away
function ringInTeams(r) {
  toast(r.video ? t("📞 {0} is calling you (video): answer in Teams", { 0: r.name }) : t("📞 {0} is calling you: answer in Teams", { 0: r.name }));
  const tt = $("toast");
  if (r.conv && tt) {
    tt.style.cursor = "pointer";
    tt.onclick = () => {
      tt.hidden = true;
      tt.onclick = null;
      invoke("open_url", { url: "https://teams.microsoft.com/l/chat/" + encodeURIComponent(r.conv) + "/0" }).catch(() => {});
    };
  }
}

// how a ring stops when all is well; else it couldn't be taken here
const RING_ENDS = ["declined", "no answer", "not available", "cancelled", "answered elsewhere", "forwarded", "they hung up", "hung up"];
const rings = new Map(); // who calls us now: ring number → { r, card }
const ringsOver = new Map(); // ring number → why it stopped
listen("ring", ({ payload: r }) => {
  if (!r.id || !callInApp()) return ringInTeams(r);
  // it may have stopped before its card came
  if (ringsOver.has(r.id)) return RING_ENDS.includes(ringsOver.get(r.id)) || ringInTeams(r);
  const card = el("div", "ring-card");
  const text = el("div", "ring-text");
  text.append(el("b", null, r.name), el("span", null, callOn ? t("is calling you · answering leaves this call") : t("is calling you")));
  const button = (cls, name, title, act) => {
    const b = el("button", "call-btn " + cls);
    b.title = title;
    b.setAttribute("aria-label", title);
    b.append(icon(name));
    b.addEventListener("click", act);
    return b;
  };
  card.append(
    avatar(r.name || "?", "one", null, r.mri, true),
    text,
    button("leave", "phone-x", t("Decline"), () => {
      endRing(r.id);
      invoke("call_decline", { ring: r.id }).catch(() => {});
    }),
    button("answer", "phone", t("Answer the call"), async () => {
      endRing(r.id);
      try {
        // the call we are in ends first, and its pane with it
        await invoke("call_answer", { ring: r.id });
        startCall({ title: r.name, person: r.mri, muted: false, people: [{ mri: r.mri, name: r.name }] });
        callPicked();
      } catch (e) {
        toast(t("Couldn't answer: {0}", { 0: e }));
      }
    }),
  );
  rings.set(r.id, { r, card });
  $("rings").append(card);
  if (!agenda.open) setAgenda(true);
});
// takes its card away: the ring, if it still showed
function endRing(id, why = "") {
  ringsOver.set(id, why);
  const ring = rings.get(id);
  ring?.card.remove();
  rings.delete(id);
  return ring && ring.r;
}
listen("ring-end", ({ payload: { id, why } }) => {
  // declined here: its card is gone already
  const r = endRing(id, why);
  if (!r) return;
  if (why === "answered elsewhere") toast(t("Answered on another device"));
  else if (!RING_ENDS.includes(why)) ringInTeams(r);
});

const CALL_STEPS = {
  connecting: "Connecting…", "joining the meeting": "Joining…", "in the lobby: someone must let you in": "In the lobby: waiting to be let in",
  "the connection was lost": "Connection lost", calling: "Calling…", ringing: "Ringing…", answering: "Answering…",
};
// how a 1:1 ends
const CALL_ENDS = {
  declined: "They declined the call", "no answer": "No answer", "not available": "They aren't available now", "they hung up": "The call ended",
  "answered elsewhere": "Answered on another device", cancelled: "The call ended", forwarded: "The call was forwarded",
};

listen("call", ({ payload: e }) => {
  if (!callOn) return;
  // the app's come by takePictures; made-up ones (bench/shot.py) like this
  if (e.type === "picture") return showPicture(e.line, e.jpeg);
  if (e.type === "devices") return callMenu(e);
  if (e.type === "step") {
    if (e.text === "in the meeting" || e.text === "in the call") {
      callOn.since = Date.now();
      callOn.step = "";
    } else if (CALL_STEPS[e.text]) callOn.step = t(CALL_STEPS[e.text]);
    else if (e.text.startsWith("letting ")) callToast(t("Letting them in"));
    else if (e.text.startsWith("could not let them in")) callToast(t("Couldn't let them in"));
    else if (e.text.startsWith("the camera: ")) callToast(t("Couldn't turn the camera on: {0}", { 0: e.text.slice(12) }));
    else if (e.text.startsWith("the microphone: ")) callToast(t("Couldn't use that microphone: {0}", { 0: e.text.slice(16) }));
    else if (e.text.startsWith("the speaker: ")) callToast(t("Couldn't use that speaker: {0}", { 0: e.text.slice(13) }));
    else if (e.text.startsWith("the clip: ")) callToast(t("Couldn't play it: {0}", { 0: e.text.slice(10) }));
    else if (e.text.startsWith("could not mute them")) callToast(t("Couldn't turn their microphone off: only who organizes or presents can"));
    else if (e.text === "someone turned your microphone off") callToast(t("Someone turned your microphone off"));
    else if (e.text.startsWith("the hand: ")) callToast(t("Couldn't raise or lower your hand: {0}", { 0: e.text.slice(10) }));
    else if (e.text.startsWith("the reaction: ")) callToast(t("Couldn't send the reaction: {0}", { 0: e.text.slice(14) }));
    else if (e.text.startsWith("the screen: ") && e.text !== "the screen: cancelled") callToast(t("Couldn't share the screen: {0}", { 0: e.text.slice(12) }));
  } else if (e.type === "muted") {
    callOn.muted = e.muted;
    drawCallTiles();
  } else if (e.type === "sound") callOn.silent = !e.on;
  else if (e.type === "hand") {
    callOn.hand = e.up;
    drawCallTiles();
  } else if (e.type === "speaking") {
    callOn.speaking = e.who;
    return showSpeaking();
  } else if (e.type === "reaction") return showReaction(e.who, e.name);
  else if (e.type === "screen") {
    callOn.sharing = e.on;
    drawCallTiles();
  } else if (e.type === "camera") {
    callOn.camera = e.on;
    drawCallTiles();
  } else if (e.type === "people") {
    const had = new Set(callOn.people.filter((p) => p.screen).map((p) => p.mri));
    const lit = new Set(callOn.people.filter((p) => p.spotlight).map((p) => p.mri));
    const hands = new Set(callOn.people.filter((p) => p.hand != null).map((p) => p.mri));
    for (const p of e.people) if (p.hand != null && !hands.has(p.mri)) callToast(t("{0} raised their hand", { 0: p.name || t("A guest") }));
    callOn.people = e.people;
    // a line that changed hands: not the last person's picture on the next one
    for (const p of e.people)
      for (const line of [p.line, p.screen]) {
        if (!line || callOwners.get(line) === p.mri) continue;
        callOwners.set(line, p.mri);
        callPictures.delete(line);
      }
    const keys = new Set(["me", ...e.people.map((p) => p.mri), ...e.people.filter((p) => p.screen).map((p) => "screen:" + p.mri)]);
    if (callOn.focus && !keys.has(callOn.focus)) callOn.focus = null;
    // a screen just shared goes big, as in Teams
    const fresh = e.people.find((p) => p.screen && !had.has(p.mri));
    if (fresh) callOn.focus = "screen:" + fresh.mri;
    // someone shown to everyone goes big too, but not over a screen
    const shown = e.people.find((p) => p.spotlight && !lit.has(p.mri));
    if (shown && !(callOn.focus || "").startsWith("screen:")) callOn.focus = shown.mri;
    else if (!shown && lit.has(callOn.focus) && !e.people.some((p) => p.spotlight && p.mri === callOn.focus)) callOn.focus = null;
    drawPeopleSoon();
  } else if (e.type === "playing") clipNews(e);
  else if (e.type === "lobby") callOn.lobby = e.names;
  else if (e.type === "ended" || e.type === "exit") {
    const why = e.type === "ended" && e.why && !["hung up", "done"].includes(e.why) ? e.why : "";
    callOn = null;
    rosterWhere = "";
    callTiles.clear();
    clipQuiet();
    callMenuFor = "";
    if ($("menu")?.classList.contains("call-menu")) closeMenu();
    callPictures.clear();
    callOwners.clear();
    callFloats.clear();
    callLooked = "";
    callSized = null;
    if (loginOver) showWelcome();
    toast(CALL_ENDS[why] ? t(CALL_ENDS[why]) : why ? t("Call ended: {0}", { 0: why }) : t("You left the call"));
  }
  drawCall();
});

// ---- the call in a window of its own, over the others (call_window.rs) ------

// The pane itself goes there and comes back: the same elements, still run
// by this page. The calendar has its place meanwhile.
const callDoc = () => (callWin ? callWin.document : document);
const callToast = (text) => toast(text, callDoc());
let callOpening = false;
// not slowed down while the main window is out of sight
const callSleep = (ms) => new Promise((go) => (callWin || window).setTimeout(go, ms));

async function detachCall() {
  if (callWin || callOpening) return;
  const w = window.open("call.html", "call");
  if (!w) return toast(t("Couldn't open the call's window"));
  callOpening = true;
  const there = () => w.document.readyState === "complete" && !!w.document.body?.classList.contains("call-window");
  for (let i = 0; i < 100 && !there(); i++) await new Promise((go) => setTimeout(go, 50));
  callOpening = false;
  if (!callOn || !there()) {
    if (callOn) toast(t("Couldn't open the call's window"));
    return dockCall();
  }
  closeMenu();
  foldPane("call", false);
  const pane = $("callpane"), doc = w.document;
  callWin = w;
  doc.body.append(pane);
  dressCall();
  doc.addEventListener("mousedown", (e) => e.target.closest("#menu") || closeMenu());
  doc.addEventListener("contextmenu", (e) => e.preventDefault());
  doc.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    closeMenu();
    doc.querySelector(".modal")?.remove();
  });
  doc.addEventListener("visibilitychange", callSeen);
  callMoved();
}

// back in the column: its button, the window's X, or the call's end
function dockCall() {
  if (callWin) {
    closeMenu();
    const pane = $("callpane");
    document.body.classList.remove("call-one");
    callWin = null;
    $("agenda-body").before(pane);
    callMoved();
  }
  invoke("call_window_close").catch(() => {});
}
function callMoved() {
  watchCallSize();
  drawCall();
  drawCallTiles();
  if (callOn) takePictures();
}
listen("call-dock", dockCall);
addEventListener("pagehide", () => callWin && dockCall());
$("call-out").addEventListener("click", () => (callWin ? dockCall() : detachCall()));

// the same theme and size of text as here, also when they change
function dressCall() {
  if (!callWin) return;
  const from = document.documentElement, to = callWin.document.documentElement;
  to.className = from.className;
  to.lang = from.lang;
  to.dataset.theme = from.dataset.theme;
  to.style.zoom = from.style.zoom;
}
new MutationObserver(dressCall).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "style", "class"] });

// the head, the lobby and the buttons
function drawCall() {
  if (!callOn && callWin) return dockCall(); // it draws again, in the column
  $("callpane").hidden = !callOn;
  if (!callOn && foldedPanes.has("call")) foldPane("call", false);
  document.body.classList.toggle("call-on", !!callOn && !callWin);
  document.body.classList.toggle("call-away", !!callWin);
  callDoc().body.classList.toggle("call-one", !!(callOn && callOn.person));
  drawCallButton();
  drawJoin();
  if (!callOn) return;
  $("call-title").textContent = callOn.title || t("Meeting");
  if (callWin) callWin.document.title = $("call-title").textContent;
  const out = $("call-out");
  out.title = callWin ? t("Put the call back in the column") : t("Open the call in its own window, over the others");
  out.setAttribute("aria-label", out.title);
  out.querySelector("use").setAttribute("href", "icons.svg#" + (callWin ? "arrow-square-in" : "arrow-square-out"));
  $("call-state").textContent = callOn.since ? callTime(Date.now() - callOn.since) : callOn.step;
  const mic = $("call-mic");
  mic.classList.toggle("off", callOn.muted);
  mic.title = callOn.muted ? t("Turn the microphone on") : t("Turn the microphone off");
  mic.querySelector("use").setAttribute("href", "icons.svg#" + (callOn.muted ? "microphone-slash" : "microphone"));
  const sound = $("call-sound");
  sound.classList.toggle("off", callOn.silent);
  sound.title = callOn.silent ? t("Hear the call again") : t("Mute the call here: only you stop hearing it");
  sound.querySelector("use").setAttribute("href", "icons.svg#" + (callOn.silent ? "speaker-slash" : "speaker-high"));
  const react = $("call-react");
  react.classList.toggle("on", callOn.hand);
  react.title = callOn.hand ? t("Your hand is up: lower it, or react") : t("React or raise your hand");
  react.querySelector("use").setAttribute("href", "icons.svg#" + (callOn.hand ? "hand-palm" : "smiley"));
  const cam = $("call-cam");
  cam.classList.toggle("off", !callOn.camera);
  cam.title = callOn.camera ? t("Turn the camera off") : t("Turn the camera on");
  cam.querySelector("use").setAttribute("href", "icons.svg#" + (callOn.camera ? "video-camera" : "video-camera-slash"));
  const share = $("call-share");
  share.classList.toggle("on", callOn.sharing);
  share.title = callOn.sharing ? t("Stop sharing") : t("Share your screen");
  const clip = callOn.clip;
  $("call-clip").hidden = !clip.picture && !clip.sound;
  $("call-clip-text").textContent = clip.picture ? t("Everyone sees “{0}”", { 0: clipName(clip.picture) }) : clip.sound ? t("Everyone hears “{0}”", { 0: clipName(clip.sound) }) : "";
  const n = callOn.lobby.length;
  $("call-lobby").hidden = !n;
  $("call-lobby-text").textContent = n === 1 ? t("{0} is waiting in the lobby", { 0: callOn.lobby[0] || t("A guest") }) : t("{0} waiting in the lobby", { 0: n });
}

// a tile: the picture over the person's photo or initials, the name below;
// a click makes it the big one, again puts it back
// seat: { muted, hand, spotlight } of who it shows (none: a screen)
function callTile(key, name, who, line, video, screen, waits, seat) {
  const tile = el("div", "call-tile" + (screen ? " screen" : ""));
  tile.dataset.line = line;
  tile.dataset.key = key;
  tile.title = callOn.focus === key ? t("Back with the others") : t("Show bigger");
  // a screen: its icon until the first picture, never the person's face
  const a = screen ? icon("monitor") : avatar(name || "?", "one", null, who, true);
  a.classList.add("call-avatar");
  const img = el("img", "call-picture");
  img.alt = "";
  // the last picture of its line, so a redraw doesn't blink
  const last = video && callPictures.get(line);
  img.hidden = !last;
  if (last) img.src = last;
  const label = el("span", "call-name", name);
  // their camera is on, but nine others' are shown: a click brings it
  if (waits) label.prepend(icon("video-camera"));
  if (seat && seat.spotlight) label.prepend(callMark("star", t("Shown to everyone")));
  if (seat && seat.muted) label.prepend(callMark("microphone-slash", t("Microphone off")));
  tile.append(a, img, label);
  if (seat && seat.hand != null) {
    const hand = el("span", "call-hand");
    hand.title = t("Hand raised");
    hand.append(icon("hand-palm"));
    if (seat.place) hand.append(String(seat.place));
    tile.append(hand);
  }
  // what can be done about someone: the dots when the mouse is over, or a right click
  if (seat && key !== "me" && !callOn.person) {
    const more = el("button", "call-tile-more");
    more.title = t("More options");
    more.setAttribute("aria-label", more.title);
    more.append(icon("dots-three"));
    const open = (at) =>
      showMenu(
        [
          { label: callOn.focus === key ? t("Back with the others") : t("Show bigger"), icon: "arrows-out-simple", act: () => tile.click() },
          { label: seat.muted ? t("Microphone already off") : t("Turn their microphone off"), icon: "microphone-slash", off: seat.muted, act: () => callSend("mute-person " + key) },
        ],
        at,
      );
    more.addEventListener("click", (e) => {
      e.stopPropagation();
      open(more);
    });
    tile.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      open({ x: e.clientX, y: e.clientY, doc: tile.ownerDocument });
    });
    tile.append(more);
  }
  tile.classList.toggle("speaking", !screen && callOn.speaking.includes(key));
  tile.classList.toggle("video", !!video); // undefined would turn it on
  tile.addEventListener("click", () => {
    callOn.focus = callOn.focus === key ? null : key;
    drawCallTiles();
  });
  return tile;
}

function callMark(name, title) {
  const mark = el("span", "call-mark");
  mark.title = title;
  mark.append(icon(name));
  return mark;
}

// who speaks: a ring around them, the tiles left as they are
function showSpeaking() {
  for (const tile of $("callpane").querySelectorAll(".call-tile:not(.screen)")) tile.classList.toggle("speaking", callOn.speaking.includes(tile.dataset.key));
}

// a reaction floats over who sent it, and goes
const CALL_REACTIONS = [["like", "👍"], ["heart", "❤️"], ["applause", "👏"], ["laugh", "😆"], ["surprised", "😮"]];
const callFloats = new Map(); // key → the emojis still floating
function showReaction(who, name) {
  const emoji = (CALL_REACTIONS.find(([n]) => n === name) || [])[1];
  if (!emoji) return;
  const float = el("span", "call-float", emoji);
  float.style.left = 20 + Math.random() * 55 + "%";
  callFloats.set(who, [...(callFloats.get(who) || []), float].slice(-6));
  $("callpane").querySelector(`.call-tile[data-key="${CSS.escape(who)}"]`)?.append(float);
  setTimeout(() => {
    float.remove();
    callFloats.set(who, (callFloats.get(who) || []).filter((f) => f !== float));
  }, 4000);
}

// a tile stays as long as what it shows does: with a hundred people, one
// microphone made all of them again, a tenth of a second your typing waited
const callTiles = new Map(); // key → { of, tile }
function keptTile(key, ...of) {
  const now = JSON.stringify([callOn.focus === key, ...of]);
  const had = callTiles.get(key);
  if (had && had.of === now) return had.tile;
  const tile = callTile(key, ...of);
  callTiles.set(key, { of: now, tile });
  return tile;
}
function setTiles(box, tiles) {
  // the ones gone first: then those that stay are already in their places
  const stay = new Set(tiles);
  for (const c of [...box.children]) if (!stay.has(c)) c.remove();
  tiles.forEach((tile, i) => box.children[i] !== tile && box.insertBefore(tile, box.children[i] || null));
}

function drawCallTiles() {
  if (!callOn) return;
  const cams = new Set(); // the others' cameras that come in
  const all = [["me", keptTile("me", t("You"), window.__TTUYRMSH_ME__, "me", callOn.camera || callOn.clip.picture, false, false, { muted: callOn.muted, hand: callOn.hand ? 0 : null })]];
  // whose hand went up first
  const queue = callOn.people.filter((p) => p.hand != null).sort((a, b) => a.hand - b.hand).map((p) => p.mri);
  if (callOn.sharing) all.push(["screen:me", keptTile("screen:me", t("Your screen"), null, "screen", true, true)]);
  for (const p of callOn.people) {
    const name = p.name || t("A guest");
    if (p.screen) all.unshift(["screen:" + p.mri, keptTile("screen:" + p.mri, t("{0}'s screen", { 0: name }), p.mri, p.screen, true, true)]);
    all.push([p.mri, keptTile(p.mri, name, p.mri, p.line || "", !!p.line, false, p.camera && !p.line, { ...p, place: queue.length > 1 ? queue.indexOf(p.mri) + 1 : 0 })]);
    if (p.line) cams.add(p.mri);
  }
  const big = all.find(([k]) => k === callOn.focus);
  $("call-stage").hidden = !big;
  setTiles($("call-stage"), big ? [big[1]] : []);
  // nobody picked: the cameras fill the pane; else they line up with the others
  const inGrid = big ? [] : all.filter(([k]) => cams.has(k));
  const rest = all.filter((x) => x !== big && !inGrid.includes(x)).sort((a, b) => cams.has(b[0]) - cams.has(a[0]));
  setTiles($("call-cams"), inGrid.map(([, tile]) => tile));
  setTiles($("call-grid"), rest.map(([, tile]) => tile));
  for (const key of callTiles.keys()) if (!all.some(([k]) => k === key)) callTiles.delete(key);
  // a redraw keeps what floats
  for (const [who, floats] of callFloats) if (floats.length) $("callpane").querySelector(`.call-tile[data-key="${CSS.escape(who)}"]`)?.append(...floats);
  fitCams();
  // whose camera is big: it comes sharper, and always has a line
  const look = callOn.people.some((p) => p.mri === callOn.focus) ? callOn.focus : "";
  if (look !== callLooked && callOn.since) {
    callLooked = look;
    callSend(look ? "look " + look : "look");
  }
  tellSizes();
}

// the cameras' grid: the columns that make its 16:9 tiles biggest with all
// of them in sight, a row of the others showing below
function fitCams() {
  const grid = $("call-cams"), n = grid.children.length;
  grid.hidden = !n;
  $("call-grid").classList.toggle("below", !!n);
  if (!n) return;
  const gap = 6, pane = $("call-scroll");
  const w = pane.clientWidth - 24;
  const h = pane.clientHeight - 12 - Math.min($("call-grid").offsetHeight, 96);
  let best = { cols: 1, tile: 0 };
  for (let cols = 1; cols <= n; cols++) {
    const rows = Math.ceil(n / cols);
    const tile = Math.min((w - gap * (cols - 1)) / cols, (((h - gap * (rows - 1)) / rows) * 16) / 9);
    if (tile > best.tile) best = { cols, tile };
  }
  // a pane too short: tiles still worth looking at, and it scrolls
  const tile = Math.max(Math.floor(best.tile), Math.min(96, w));
  const cols = tile > best.tile ? Math.max(1, Math.floor((w + gap) / (tile + gap))) : best.cols;
  grid.style.gridTemplateColumns = `repeat(${cols}, ${tile}px)`;
}
let callSizes = null;
// by the window it is in: another's doesn't notice
function watchCallSize() {
  callSizes?.disconnect();
  callSizes = new (callWin || window).ResizeObserver(() => callOn && (fitCams(), tellSizes()));
  callSizes.observe($("call-scroll"));
}
watchCallSize();
$("call-scroll").addEventListener("scroll", () => tellSizes(), { passive: true });

const callPictures = new Map(); // line → its last picture (a data: URL)
const callOwners = new Map(); // line → whose picture it carries (mri)
let callLooked = ""; // whose camera we last asked to come sharp
let callSized = null, sizesTimer = 0; // the sizes we last told

// the tiles with a picture that are in sight
function tilesInSight() {
  if (callDoc().hidden) return [];
  const pane = $("call-scroll").getBoundingClientRect();
  return [...$("callpane").querySelectorAll(".call-tile.video")].map((tile) => ({ line: tile.dataset.line, at: tile.getBoundingClientRect() })).filter(({ at }) => at.height && at.bottom > pane.top && at.top < pane.bottom);
}
// the call makes each picture as wide as it is shown, and none out of
// sight; in steps, so dragging the pane's edge doesn't ask at every point
function tellSizes() {
  if (sizesTimer) return;
  sizesTimer = setTimeout(() => {
    sizesTimer = 0;
    if (!callOn || !callOn.since) return;
    const sizes = tilesInSight().map(({ line, at }) => line + "=" + Math.ceil((at.width * (callWin || window).devicePixelRatio) / 40) * 40).sort().join(" ");
    if (sizes === callSized) return;
    callSized = sizes;
    invoke("call_send", { what: "sizes " + sizes }).catch(() => (callSized = null));
  }, 60);
}

// with many people someone's microphone changes all the time, and each
// time every tile is made again: at most once a second. At once when who is
// where changes: a picture never shows under someone else's name.
let rosterDrawn = 0, rosterTimer = 0, rosterWhere = "";
function drawPeopleSoon() {
  const where = JSON.stringify([callOn.focus, callOn.people.map((p) => [p.mri, p.line, p.screen, p.camera, p.spotlight])]);
  if (where !== rosterWhere) {
    rosterWhere = where;
    rosterDrawn = performance.now();
    return drawCallTiles();
  }
  if (rosterTimer) return;
  rosterTimer = setTimeout(() => {
    rosterTimer = 0;
    rosterDrawn = performance.now();
    drawCallTiles();
  }, Math.max(0, rosterDrawn + 1000 - performance.now()));
}

// The pictures are fetched, not sent to us: the newest of each tile in
// sight, all together, and the next ones only once these are drawn. Slower
// while you type, which this same thread has to draw too.
const PICTURES_GAP = 150, PICTURES_LIGHT = 320, PICTURES_TYPING = 400;
let picturesAt = 0, picturesBusy = false, picturesMore = false, typedAt = -1e9;
document.addEventListener("beforeinput", () => (typedAt = performance.now()), true);
const picturesDrawn = () => new Promise((go) => {
  // no frames come to a window out of sight
  const late = setTimeout(go, 500);
  (callWin || window).requestAnimationFrame(() => setTimeout(() => (clearTimeout(late), go()), 0));
});
async function takePictures() {
  picturesMore = true;
  if (picturesBusy) return;
  picturesBusy = true;
  try {
    while (picturesMore && callOn && !callDoc().hidden) {
      const gap = performance.now() - typedAt < 1500 ? PICTURES_TYPING : callLight() ? PICTURES_LIGHT : PICTURES_GAP;
      const wait = picturesAt + gap - performance.now();
      if (wait > 0) await callSleep(wait);
      picturesMore = false;
      picturesAt = performance.now();
      const got = await invoke("call_pictures", { lines: tilesInSight().map(({ line }) => line) });
      if (!callOn) break;
      for (const [line, jpeg] of Object.entries(got)) showPicture(line, jpeg);
      await picturesDrawn();
    }
  } catch (e) {
    console.warn("call pictures", e);
  }
  picturesBusy = false;
}
listen("call-pictures", takePictures);
const callSeen = () => callOn && (tellSizes(), callDoc().hidden || takePictures());
document.addEventListener("visibilitychange", callSeen);

function showPicture(line, jpeg) {
  callPictures.set(line, "data:image/jpeg;base64," + jpeg);
  const tile = $("callpane").querySelector(`.call-tile.video[data-line="${CSS.escape(line)}"]`);
  if (!tile) return;
  const img = tile.querySelector(".call-picture");
  img.src = callPictures.get(line);
  img.hidden = false;
}

const callTime = (ms) => {
  const s = Math.floor(ms / 1000), h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  return (h ? h + ":" + String(m).padStart(2, "0") : m) + ":" + String(r).padStart(2, "0");
};
setInterval(() => callOn && callOn.since && ($("call-state").textContent = callTime(Date.now() - callOn.since)), 1000);

const callSend = (what) => invoke("call_send", { what }).catch((e) => callToast(String(e)));
$("call-cam").addEventListener("click", () => callSend("camera"));
$("call-mic").addEventListener("click", () => callSend("mute"));
$("call-share").addEventListener("click", () => callSend("screen"));
$("call-sound").addEventListener("click", () => callSend("sound"));
$("call-react").addEventListener("click", () => {
  const row = el("div", "call-reactions");
  const names = { like: t("Like"), heart: t("Love"), applause: t("Applause"), laugh: t("Laugh"), surprised: t("Surprised") };
  for (const [name, emoji] of CALL_REACTIONS) {
    const b = el("button", null, emoji);
    b.title = names[name];
    b.setAttribute("aria-label", names[name]);
    // the row stays: several in a row, as in Teams
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      callSend("react " + name);
    });
    row.append(b);
  }
  showMenu([row, "-", { label: callOn.hand ? t("Lower your hand") : t("Raise your hand"), icon: "hand-palm", act: () => callSend("hand") }], $("call-react"));
  overCall($("call-react"));
});

// the open menu goes over its button, its width now known
function overCall(button) {
  const menu = $("menu"), r = button.getBoundingClientRect(), { innerWidth } = menu.ownerDocument.defaultView;
  menu.classList.add("call-menu");
  menu.style.left = Math.max(8, Math.min(r.right - menu.offsetWidth, innerWidth - menu.offsetWidth - 8)) + "px";
  menu.style.top = Math.max(8, r.top - menu.offsetHeight - 4) + "px";
}

// ---- which microphone, speaker, camera, screen: the arrow at a button's right -----

// what was picked is kept for the next calls (by name; one not plugged in
// then: the system's)
const CALL_PICKS = { microphone: "callMicrophone", speaker: "callSpeaker", webcam: "callCamera" };
function callPick(what, id) {
  PREF.set(CALL_PICKS[what], id);
  callSend(what + " " + id);
}
function callPicked() {
  for (const [what, key] of Object.entries(CALL_PICKS)) {
    const id = PREF.get(key, "");
    if (id) callSend(what + " " + id);
  }
  if (callLight()) callSend("light on");
}

for (const [id, title] of [["call-cam", t("Choose the camera")], ["call-share", t("Choose what to share")], ["call-mic", t("Choose the microphone")], ["call-sound", t("Choose the speaker")]]) {
  const more = $(id + "-more");
  more.title = title;
  more.setAttribute("aria-label", title);
  // asked each time: something may have been plugged in
  const ask = async () => {
    callMenuFor = id;
    const kind = CLIP_KINDS[id];
    if (kind) clips[kind] = await invoke("clip_list", { kind }).catch(() => []);
    callSend("devices");
  };
  let wasOpen = false;
  more.addEventListener("mousedown", () => (wasOpen = more.classList.contains("open") && !!$("menu")), true);
  more.addEventListener("click", () => (wasOpen ? closeMenu() : ask()));
  more.parentElement.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    ask();
  });
}

// ---- a clip in the camera's place, or in the microphone's ----------------------------

const CLIP_KINDS = { "call-cam": "camera", "call-mic": "sound" };
const clips = { camera: [], sound: [] }; // the files kept, by name
const CLIP_MOST = 30; // seconds of a video or a sound
const clipName = (file) => file.replace(/\.[^.]*$/, "");
let clipAsked = {}; // what we last asked to play: { picture, sound }
let clipHeard = null; // what plays here too, so we know what they hear

function clipRows(kind) {
  const camera = kind === "camera";
  const rows = clips[kind].map((file) => {
    const box = el("div", "clip-row");
    const it = { label: clipName(file), icon: !camera ? "music-notes" : /\.(film|gif)$/.test(file) ? "film-strip" : "image", act: () => clipPlay(kind, file) };
    const del = el("button", "clip-del");
    del.title = t("Delete “{0}”", { 0: clipName(file) });
    del.setAttribute("aria-label", del.title);
    del.append(icon("trash"));
    del.addEventListener("click", (e) => {
      e.stopPropagation();
      closeMenu();
      confirmDialog(t("Delete “{0}”? Your original file stays where it is.", { 0: clipName(file) }), t("Delete"), () => invoke("clip_remove", { kind, name: file }).catch((x) => callToast(String(x))), callDoc());
    });
    box.append(menuItem(it, box), del);
    return box;
  });
  const add = { label: camera ? t("Add a picture, GIF or video…") : t("Add a sound…"), icon: "plus", act: () => clipPick(kind) };
  return ["-", el("div", "mh", camera ? t("Show for a while, instead of the camera") : t("Play, instead of the microphone")), ...rows, add];
}

async function clipPlay(kind, file) {
  const what = kind === "camera" ? "picture" : "sound";
  clipAsked = what === "picture" ? { picture: file } : { ...clipAsked, sound: file };
  try {
    const sound = await invoke("clip_play", { kind, name: file });
    if (!sound) return;
    clipQuiet();
    const ctx = new AudioContext();
    clipHeard = ctx;
    const from = ctx.createBufferSource(), vol = ctx.createGain();
    from.buffer = await ctx.decodeAudioData(Uint8Array.from(atob(sound), (c) => c.charCodeAt(0)).buffer);
    vol.gain.value = 0.5;
    from.connect(vol).connect(ctx.destination);
    // stopped meanwhile
    if (clipHeard === ctx) from.start();
  } catch (e) {
    callToast(t("Couldn't play it: {0}", { 0: e.message || e }));
  }
}

function clipQuiet() {
  clipHeard?.close().catch(() => {});
  clipHeard = null;
}

function clipNews(e) {
  const had = callOn.clip.picture;
  callOn.clip = { picture: e.picture && (clipAsked.picture || "…"), sound: e.sound && (clipAsked.sound || clipAsked.picture || "…") };
  if (!e.sound) clipQuiet();
  // the camera's own picture, not the clip's last one
  if (!e.picture && had) callPictures.delete("me");
  drawCallTiles();
}
$("call-clip-stop").textContent = t("Stop");
$("call-clip-stop").addEventListener("click", () => {
  if (callOn.clip.picture) callSend("show");
  if (callOn.clip.sound) callSend("play");
});

// held while the picker is open: WebKit forgets one that nothing holds, and
// what was picked then never comes
let clipInput = null;
function clipPick(kind) {
  const input = (clipInput = callDoc().createElement("input")); // of the window that was clicked
  input.type = "file";
  input.accept = kind === "camera" ? "image/png,image/jpeg,image/gif,image/webp,video/*" : "audio/*,video/*";
  input.addEventListener("change", () => input.files[0] && clipAdd(kind, input.files[0]));
  input.click();
}

const clip64 = (bytes) => {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
  return btoa(s);
};

// a sound as the call plays it: 48 kHz, mono, 16 bits; none in it: null
async function clipSound(file) {
  const all = await new OfflineAudioContext(1, 1, 48000).decodeAudioData(await file.arrayBuffer());
  const length = Math.floor(Math.min(all.duration, CLIP_MOST) * 48000);
  if (!length) return null;
  const ctx = new OfflineAudioContext(1, length, 48000);
  const from = ctx.createBufferSource();
  from.buffer = all;
  from.connect(ctx.destination);
  from.start();
  const one = (await ctx.startRendering()).getChannelData(0);
  const out = new Int16Array(one.length);
  for (let i = 0; i < one.length; i++) out[i] = Math.max(-1, Math.min(1, one[i])) * 32767;
  return clip64(new Uint8Array(out.buffer));
}

// a video as pictures with their times: it plays once, unseen, and each
// moment is drawn (so it takes as long as it lasts)
async function clipFrames(file) {
  const video = el("video"), url = URL.createObjectURL(file);
  video.muted = true;
  video.playsInline = true;
  try {
    await new Promise((ok, no) => {
      video.onloadeddata = ok;
      video.onerror = () => no(new Error(t("this computer can't open that video")));
      setTimeout(() => no(new Error(t("this computer can't open that video"))), 15000);
      video.src = url;
    });
    const canvas = el("canvas"), by = Math.min(640 / video.videoWidth, 360 / video.videoHeight);
    canvas.width = Math.max(2, Math.round(video.videoWidth * by));
    canvas.height = Math.max(2, Math.round(video.videoHeight * by));
    const draw = canvas.getContext("2d"), frames = [];
    await video.play();
    let last = -1, moved = Date.now();
    while (!video.ended && video.currentTime < CLIP_MOST) {
      if (video.currentTime > last) {
        last = video.currentTime;
        moved = Date.now();
        draw.drawImage(video, 0, 0, canvas.width, canvas.height);
        frames.push([Math.round(last * 1000), canvas.toDataURL("image/jpeg", 0.8).split(",")[1]]);
      } else if (Date.now() - moved > 8000) throw new Error(t("this computer can't open that video"));
      await new Promise((r) => setTimeout(r, 60));
    }
    return frames;
  } finally {
    video.pause();
    video.removeAttribute("src");
    video.load();
    URL.revokeObjectURL(url);
  }
}

async function clipAdd(kind, file) {
  try {
    if (file.size > 300e6) throw new Error(t("the file is too big"));
    const add = { kind, name: file.name };
    if (kind === "sound") {
      add.sound = await clipSound(file).catch(() => null);
      if (!add.sound) throw new Error(t("this computer can't open that sound"));
    } else if (file.type.startsWith("image/")) add.data = clip64(new Uint8Array(await file.arrayBuffer()));
    else {
      callToast(t("Preparing the video: it takes as long as it lasts, up to {0} s", { 0: CLIP_MOST }));
      // no sound in it is no error
      [add.frames, add.sound] = await Promise.all([clipFrames(file), clipSound(file).catch(() => null)]);
    }
    const name = await invoke("clip_add", add);
    callToast(kind === "camera" ? t("“{0}” is in the camera's menu", { 0: clipName(name) }) : t("“{0}” is in the microphone's menu", { 0: clipName(name) }));
  } catch (e) {
    callToast(t("Couldn't add it: {0}", { 0: e.message || e }));
  }
}

// the devices came: the menu of the arrow that asked, the ones in use ticked
function callMenu(d) {
  const id = callMenuFor;
  callMenuFor = "";
  if (!id || !callOn) return;
  const row = (label, on, act) => ({ label, icon: on ? "check" : el("span", "pad"), act });
  const pick = (what, list, now) => list.map((x) => row(x.id ? x.name : x.name ? t("System default ({0})", { 0: x.name }) : t("System default"), x.id === now, () => callPick(what, x.id)));
  const part = (title, rows, none) => [el("div", "mh", title), ...(rows.length ? rows : [{ label: none, off: true, act() {} }])];
  let items;
  if (id === "call-mic") items = [...part(t("Microphone"), pick("microphone", d.microphones, d.microphone), t("No microphone found")), ...clipRows("sound")];
  else if (id === "call-sound") items = part(t("Speaker"), pick("speaker", d.speakers, d.speaker), t("No speaker found"));
  else if (id === "call-cam") items = [...part(t("Camera"), pick("webcam", d.cameras, d.camera), t("No camera found")), ...clipRows("camera")];
  else {
    const share = (kind, icon, label, n) => ({ label, icon, act: () => callSend("share " + kind + (n ? " " + n : "")) });
    // the system's picker shows them; else they are listed here
    if (d.picker) items = [share("screen", "monitor", t("A screen…")), share("window", "app-window", t("A window…"))];
    else {
      items = part(t("Screens"), d.screens.map((s, n) => share("screen", "monitor", s.name || t("Screen {0}", { 0: n + 1 }), s.id)), t("No screen found"));
      if (d.windows.length) items.push("-", ...part(t("Windows"), d.windows.map((w) => share("window", "app-window", w.name, w.id))));
    }
    if (callOn.sharing) items.push("-", { label: t("Stop sharing"), icon: "x", act: () => callOn && callOn.sharing && callSend("screen") });
  }
  const more = $(id + "-more");
  const shut = !callWin && document.body.classList.contains("agenda-shut");
  showMenu(items, shut ? $(id) : more.parentElement);
  const menu = $("menu");
  overCall(shut ? $(id) : more.parentElement);
  for (const m of $("callpane").querySelectorAll(".call-more")) m.classList.toggle("open", m === more);
  new MutationObserver((_, o) => {
    if (menu.isConnected) return;
    more.classList.remove("open");
    o.disconnect();
  }).observe(menu.ownerDocument.body, { childList: true });
}

$("call-admit").textContent = t("Let in");
$("call-admit").addEventListener("click", () => callSend("admit"));
$("call-leave").title = t("Leave");
$("call-leave").addEventListener("click", () => invoke("call_send", { what: "hangup" }).catch(() => {}));
