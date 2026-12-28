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
  callOn = { since: 0, muted: true, camera: false, sharing: false, silent: false, hand: false, lobby: [], people: [], speaking: [], focus: null, step: t("Connecting…"), ...what };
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
  if (e.type === "picture") return showPicture(e.line, e.jpeg);
  if (e.type === "devices") return callMenu(e);
  if (e.type === "step") {
    if (e.text === "in the meeting" || e.text === "in the call") {
      callOn.since = Date.now();
      callOn.step = "";
    } else if (CALL_STEPS[e.text]) callOn.step = t(CALL_STEPS[e.text]);
    else if (e.text.startsWith("letting ")) toast(t("Letting them in"));
    else if (e.text.startsWith("could not let them in")) toast(t("Couldn't let them in"));
    else if (e.text.startsWith("the camera: ")) toast(t("Couldn't turn the camera on: {0}", { 0: e.text.slice(12) }));
    else if (e.text.startsWith("the microphone: ")) toast(t("Couldn't use that microphone: {0}", { 0: e.text.slice(16) }));
    else if (e.text.startsWith("the speaker: ")) toast(t("Couldn't use that speaker: {0}", { 0: e.text.slice(13) }));
    else if (e.text.startsWith("could not mute them")) toast(t("Couldn't turn their microphone off: only who organizes or presents can"));
    else if (e.text === "someone turned your microphone off") toast(t("Someone turned your microphone off"));
    else if (e.text.startsWith("the hand: ")) toast(t("Couldn't raise or lower your hand: {0}", { 0: e.text.slice(10) }));
    else if (e.text.startsWith("the reaction: ")) toast(t("Couldn't send the reaction: {0}", { 0: e.text.slice(14) }));
    else if (e.text.startsWith("the screen: ") && e.text !== "the screen: cancelled") toast(t("Couldn't share the screen: {0}", { 0: e.text.slice(12) }));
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
    for (const p of e.people) if (p.hand != null && !hands.has(p.mri)) toast(t("{0} raised their hand", { 0: p.name || t("A guest") }));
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
    drawCallTiles();
  } else if (e.type === "lobby") callOn.lobby = e.names;
  else if (e.type === "ended" || e.type === "exit") {
    const why = e.type === "ended" && e.why && !["hung up", "done"].includes(e.why) ? e.why : "";
    callOn = null;
    callMenuFor = "";
    if ($("menu")?.classList.contains("call-menu")) closeMenu();
    callPictures.clear();
    callOwners.clear();
    callFloats.clear();
    callLooked = "";
    if (loginOver) showWelcome();
    toast(CALL_ENDS[why] ? t(CALL_ENDS[why]) : why ? t("Call ended: {0}", { 0: why }) : t("You left the call"));
  }
  drawCall();
});

// the head, the lobby and the buttons
function drawCall() {
  $("callpane").hidden = !callOn;
  document.body.classList.toggle("call-on", !!callOn);
  document.body.classList.toggle("call-one", !!(callOn && callOn.person));
  drawCallButton();
  drawJoin();
  if (!callOn) return;
  $("call-title").textContent = callOn.title || t("Meeting");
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
      open({ x: e.clientX, y: e.clientY });
    });
    tile.append(more);
  }
  tile.classList.toggle("speaking", !screen && callOn.speaking.includes(key));
  tile.classList.toggle("video", video);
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
  for (const tile of document.querySelectorAll("#callpane .call-tile:not(.screen)")) tile.classList.toggle("speaking", callOn.speaking.includes(tile.dataset.key));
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
  document.querySelector(`#callpane .call-tile[data-key="${CSS.escape(who)}"]`)?.append(float);
  setTimeout(() => {
    float.remove();
    callFloats.set(who, (callFloats.get(who) || []).filter((f) => f !== float));
  }, 4000);
}

function drawCallTiles() {
  if (!callOn) return;
  const cams = new Set(); // the others' cameras that come in
  const all = [["me", callTile("me", t("You"), window.__TTUYRMSH_ME__, "me", callOn.camera, false, false, { muted: callOn.muted, hand: callOn.hand ? 0 : null })]];
  // whose hand went up first
  const queue = callOn.people.filter((p) => p.hand != null).sort((a, b) => a.hand - b.hand).map((p) => p.mri);
  if (callOn.sharing) all.push(["screen:me", callTile("screen:me", t("Your screen"), null, "screen", true, true)]);
  for (const p of callOn.people) {
    const name = p.name || t("A guest");
    if (p.screen) all.unshift(["screen:" + p.mri, callTile("screen:" + p.mri, t("{0}'s screen", { 0: name }), p.mri, p.screen, true, true)]);
    all.push([p.mri, callTile(p.mri, name, p.mri, p.line || "", !!p.line, false, p.camera && !p.line, { ...p, place: queue.length > 1 ? queue.indexOf(p.mri) + 1 : 0 })]);
    if (p.line) cams.add(p.mri);
  }
  const big = all.find(([k]) => k === callOn.focus);
  $("call-stage").hidden = !big;
  $("call-stage").replaceChildren(...(big ? [big[1]] : []));
  // nobody picked: the cameras fill the pane; else they line up with the others
  const inGrid = big ? [] : all.filter(([k]) => cams.has(k));
  const rest = all.filter((x) => x !== big && !inGrid.includes(x)).sort((a, b) => cams.has(b[0]) - cams.has(a[0]));
  $("call-cams").replaceChildren(...inGrid.map(([, tile]) => tile));
  $("call-grid").replaceChildren(...rest.map(([, tile]) => tile));
  // a redraw keeps what floats
  for (const [who, floats] of callFloats) if (floats.length) document.querySelector(`#callpane .call-tile[data-key="${CSS.escape(who)}"]`)?.append(...floats);
  fitCams();
  // whose camera is big: it comes sharper, and always has a line
  const look = callOn.people.some((p) => p.mri === callOn.focus) ? callOn.focus : "";
  if (look !== callLooked && callOn.since) {
    callLooked = look;
    callSend(look ? "look " + look : "look");
  }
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
new ResizeObserver(() => callOn && fitCams()).observe($("call-scroll"));

const callPictures = new Map(); // line → its last picture (a data: URL)
const callOwners = new Map(); // line → whose picture it carries (mri)
let callLooked = ""; // whose camera we last asked to come sharp

function showPicture(line, jpeg) {
  callPictures.set(line, "data:image/jpeg;base64," + jpeg);
  const tile = document.querySelector(`#callpane .call-tile.video[data-line="${CSS.escape(line)}"]`);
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

const callSend = (what) => invoke("call_send", { what }).catch((e) => toast(String(e)));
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
  const menu = $("menu"), r = button.getBoundingClientRect();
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
}

for (const [id, title] of [["call-cam", t("Choose the camera")], ["call-share", t("Choose what to share")], ["call-mic", t("Choose the microphone")], ["call-sound", t("Choose the speaker")]]) {
  const more = $(id + "-more");
  more.title = title;
  more.setAttribute("aria-label", title);
  // asked each time: something may have been plugged in
  const ask = () => {
    callMenuFor = id;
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

// the devices came: the menu of the arrow that asked, the ones in use ticked
function callMenu(d) {
  const id = callMenuFor;
  callMenuFor = "";
  if (!id || !callOn) return;
  const row = (label, on, act) => ({ label, icon: on ? "check" : el("span", "pad"), act });
  const pick = (what, list, now) => list.map((x) => row(x.id ? x.name : x.name ? t("System default ({0})", { 0: x.name }) : t("System default"), x.id === now, () => callPick(what, x.id)));
  const part = (title, rows, none) => [el("div", "mh", title), ...(rows.length ? rows : [{ label: none, off: true, act() {} }])];
  let items;
  if (id === "call-mic") items = part(t("Microphone"), pick("microphone", d.microphones, d.microphone), t("No microphone found"));
  else if (id === "call-sound") items = part(t("Speaker"), pick("speaker", d.speakers, d.speaker), t("No speaker found"));
  else if (id === "call-cam") items = part(t("Camera"), pick("webcam", d.cameras, d.camera), t("No camera found"));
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
  const shut = document.body.classList.contains("agenda-shut");
  showMenu(items, shut ? $(id) : more.parentElement);
  const menu = $("menu");
  overCall(shut ? $(id) : more.parentElement);
  for (const m of document.querySelectorAll(".call-more")) m.classList.toggle("open", m === more);
  new MutationObserver((_, o) => {
    if (menu.isConnected) return;
    more.classList.remove("open");
    o.disconnect();
  }).observe(document.body, { childList: true });
}

$("call-admit").textContent = t("Let in");
$("call-admit").addEventListener("click", () => callSend("admit"));
$("call-leave").title = t("Leave");
$("call-leave").addEventListener("click", () => invoke("call_send", { what: "hangup" }).catch(() => {}));
