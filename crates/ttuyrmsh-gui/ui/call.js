"use strict";
// A meeting's call in the app, our camera too: the TUI's program runs it
// (calls.rs), this bar shows it across the window's top, as Teams' meeting
// bar: the title, how long, who waits in the lobby (let them in), the
// camera, the microphone and Leave. Joining opens the browser instead when the
// program can't run calls, or Settings ▸ Calendar says so.

let callOn = null; // { title, since, muted, lobby: [] }
let callCan = false;
if (LIVE) invoke("call_available").then((v) => (callCan = v)).catch(() => {});
const callInApp = () => callCan && PREF.get("callInApp", "1") === "1";

// what: a join link, or a meeting chat's id; title: what the bar says
async function joinCall(what, title, orElse) {
  if (!callInApp()) return orElse();
  if (callOn) return toast(t("You are in a call already"));
  callOn = { title, since: 0, muted: true, camera: false, lobby: [], step: t("Connecting…") };
  drawCallbar();
  try {
    await invoke("call_join", { url: what, mic: false });
  } catch (e) {
    callOn = null;
    drawCallbar();
    toast(t("Couldn't join: {0}", { 0: e }));
  }
}

const CALL_STEPS = {
  connecting: "Connecting…", "joining the meeting": "Joining…", "in the lobby: someone must let you in": "In the lobby: waiting to be let in",
  "the connection was lost": "Connection lost",
};

listen("call", ({ payload: e }) => {
  if (!callOn) return;
  if (e.type === "step") {
    if (e.text === "in the meeting") {
      callOn.since = Date.now();
      callOn.step = "";
    } else if (CALL_STEPS[e.text]) callOn.step = t(CALL_STEPS[e.text]);
    else if (e.text.startsWith("letting ")) toast(t("Letting them in"));
    else if (e.text.startsWith("could not let them in")) toast(t("Couldn't let them in"));
    else if (e.text.startsWith("the camera: ")) toast(t("Couldn't turn the camera on: {0}", { 0: e.text.slice(12) }));
  } else if (e.type === "muted") callOn.muted = e.muted;
  else if (e.type === "camera") callOn.camera = e.on;
  else if (e.type === "lobby") callOn.lobby = e.names;
  else if (e.type === "ended" || e.type === "exit") {
    const why = e.type === "ended" && e.why && !["hung up", "done"].includes(e.why) ? e.why : "";
    callOn = null;
    toast(why ? t("Call ended: {0}", { 0: why }) : t("You left the call"));
  }
  drawCallbar();
});

function drawCallbar() {
  const bar = $("callbar");
  bar.hidden = !callOn;
  document.body.classList.toggle("call-on", !!callOn);
  if (!callOn) return;
  $("callbar-title").textContent = callOn.title || t("Meeting");
  $("callbar-state").textContent = callOn.since ? callTime(Date.now() - callOn.since) : callOn.step;
  const mic = $("callbar-mic");
  mic.classList.toggle("off", callOn.muted);
  mic.title = callOn.muted ? t("Turn the microphone on") : t("Turn the microphone off");
  mic.querySelector("use").setAttribute("href", "icons.svg#" + (callOn.muted ? "microphone-slash" : "microphone"));
  const cam = $("callbar-cam");
  cam.classList.toggle("off", !callOn.camera);
  cam.title = callOn.camera ? t("Turn the camera off") : t("Turn the camera on");
  cam.querySelector("use").setAttribute("href", "icons.svg#" + (callOn.camera ? "video-camera" : "video-camera-slash"));
  const n = callOn.lobby.length;
  $("callbar-lobby").hidden = !n;
  $("callbar-lobby-text").textContent = n === 1 ? t("{0} is waiting in the lobby", { 0: callOn.lobby[0] || t("A guest") }) : t("{0} waiting in the lobby", { 0: n });
}

const callTime = (ms) => {
  const s = Math.floor(ms / 1000), h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  return (h ? h + ":" + String(m).padStart(2, "0") : m) + ":" + String(r).padStart(2, "0");
};
setInterval(() => callOn && callOn.since && drawCallbar(), 1000);

$("callbar-mic").addEventListener("click", () => invoke("call_send", { what: "mute" }).catch((e) => toast(String(e))));
$("callbar-cam").addEventListener("click", () => invoke("call_send", { what: "camera" }).catch((e) => toast(String(e))));
$("callbar-admit").textContent = t("Let in");
$("callbar-admit").addEventListener("click", () => invoke("call_send", { what: "admit" }).catch((e) => toast(String(e))));
$("callbar-leave").querySelector("span").textContent = t("Leave");
$("callbar-leave").addEventListener("click", () => invoke("call_send", { what: "hangup" }).catch(() => {}));
