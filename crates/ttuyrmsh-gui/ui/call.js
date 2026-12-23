"use strict";
// A meeting's call in the app, our camera too: the TUI's program runs it
// (calls.rs). It shows in the right column, in the calendar's place (Tasks
// stay below; the column's edge drags it wider): everyone a small tile,
// their picture when their camera is on, the one you click big above the
// others; who waits in the lobby (let them in); the camera, the microphone
// and Leave at the bottom. Joining opens the browser instead when the
// program can't run calls, or Settings ▸ Calendar says so.

let callOn = null; // { title, since, step, muted, camera, lobby: [], people: [], focus }
let callCan = false;
if (LIVE) invoke("call_available").then((v) => (callCan = v)).catch(() => {});
const callInApp = () => callCan && PREF.get("callInApp", "1") === "1";

// what: a join link, or a meeting chat's id; title: what the pane says
async function joinCall(what, title, orElse) {
  if (!callInApp()) return orElse();
  if (callOn) return toast(t("You are in a call already"));
  callOn = { title, since: 0, muted: true, camera: false, sharing: false, lobby: [], people: [], focus: null, step: t("Connecting…") };
  if (!agenda.open) setAgenda(true);
  drawCall();
  drawCallTiles();
  try {
    await invoke("call_join", { url: what, mic: false });
  } catch (e) {
    callOn = null;
    drawCall();
    toast(t("Couldn't join: {0}", { 0: e }));
  }
}

const CALL_STEPS = {
  connecting: "Connecting…", "joining the meeting": "Joining…", "in the lobby: someone must let you in": "In the lobby: waiting to be let in",
  "the connection was lost": "Connection lost",
};

listen("call", ({ payload: e }) => {
  if (!callOn) return;
  if (e.type === "picture") return showPicture(e.line, e.jpeg);
  if (e.type === "step") {
    if (e.text === "in the meeting") {
      callOn.since = Date.now();
      callOn.step = "";
    } else if (CALL_STEPS[e.text]) callOn.step = t(CALL_STEPS[e.text]);
    else if (e.text.startsWith("letting ")) toast(t("Letting them in"));
    else if (e.text.startsWith("could not let them in")) toast(t("Couldn't let them in"));
    else if (e.text.startsWith("the camera: ")) toast(t("Couldn't turn the camera on: {0}", { 0: e.text.slice(12) }));
    else if (e.text.startsWith("the screen: ") && e.text !== "the screen: cancelled") toast(t("Couldn't share the screen: {0}", { 0: e.text.slice(12) }));
  } else if (e.type === "muted") callOn.muted = e.muted;
  else if (e.type === "screen") {
    callOn.sharing = e.on;
    drawCallTiles();
  } else if (e.type === "camera") {
    callOn.camera = e.on;
    drawCallTiles();
  } else if (e.type === "people") {
    const had = new Set(callOn.people.filter((p) => p.screen).map((p) => p.mri));
    callOn.people = e.people;
    const keys = new Set(["me", ...e.people.map((p) => p.mri), ...e.people.filter((p) => p.screen).map((p) => "screen:" + p.mri)]);
    if (callOn.focus && !keys.has(callOn.focus)) callOn.focus = null;
    // a screen just shared goes big, as in Teams
    const fresh = e.people.find((p) => p.screen && !had.has(p.mri));
    if (fresh) callOn.focus = "screen:" + fresh.mri;
    drawCallTiles();
  } else if (e.type === "lobby") callOn.lobby = e.names;
  else if (e.type === "ended" || e.type === "exit") {
    const why = e.type === "ended" && e.why && !["hung up", "done"].includes(e.why) ? e.why : "";
    callOn = null;
    callPictures.clear();
    toast(why ? t("Call ended: {0}", { 0: why }) : t("You left the call"));
  }
  drawCall();
});

// the head, the lobby and the buttons
function drawCall() {
  $("callpane").hidden = !callOn;
  document.body.classList.toggle("call-on", !!callOn);
  if (!callOn) return;
  $("call-title").textContent = callOn.title || t("Meeting");
  $("call-state").textContent = callOn.since ? callTime(Date.now() - callOn.since) : callOn.step;
  const mic = $("call-mic");
  mic.classList.toggle("off", callOn.muted);
  mic.title = callOn.muted ? t("Turn the microphone on") : t("Turn the microphone off");
  mic.querySelector("use").setAttribute("href", "icons.svg#" + (callOn.muted ? "microphone-slash" : "microphone"));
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
function callTile(key, name, who, line, video, screen) {
  const tile = el("div", "call-tile" + (screen ? " screen" : ""));
  tile.dataset.line = line;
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
  tile.append(a, img, el("span", "call-name", name));
  tile.classList.toggle("video", video);
  tile.addEventListener("click", () => {
    callOn.focus = callOn.focus === key ? null : key;
    drawCallTiles();
  });
  return tile;
}

function drawCallTiles() {
  if (!callOn) return;
  const all = [["me", callTile("me", t("You"), window.__TTUYRMSH_ME__, "me", callOn.camera)]];
  if (callOn.sharing) all.push(["screen:me", callTile("screen:me", t("Your screen"), null, "screen", true, true)]);
  for (const p of callOn.people) {
    const name = p.name || t("A guest");
    if (p.screen) all.unshift(["screen:" + p.mri, callTile("screen:" + p.mri, t("{0}'s screen", { 0: name }), p.mri, p.screen, true, true)]);
    all.push([p.mri, callTile(p.mri, name, p.mri, p.line || "", !!p.line)]);
  }
  const big = all.find(([k]) => k === callOn.focus);
  $("call-stage").hidden = !big;
  $("call-stage").replaceChildren(...(big ? [big[1]] : []));
  $("call-grid").replaceChildren(...all.filter((x) => x !== big).map(([, tile]) => tile));
}

const callPictures = new Map(); // line → its last picture (a data: URL)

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
$("call-admit").textContent = t("Let in");
$("call-admit").addEventListener("click", () => callSend("admit"));
$("call-leave").title = t("Leave");
$("call-leave").addEventListener("click", () => invoke("call_send", { what: "hangup" }).catch(() => {}));
