// Spotify (Rust: music.rs): the media buttons at the foot of the right
// column, what comes next opening above them, and your library in the
// conversation's place. Nothing shows, or is asked, before you connect it
// (Settings ▸ Music).

"use strict";

let musicAccount = null;  // { name, client }
let musicNow = null;      // what plays (spotify.rs, Playing), or none
let musicSeen = 0;        // when `musicNow` was read: the song goes on from there
let musicTimer = null;
let musicAsk = 0;         // each question's number: a late answer to an old one is dropped
let musicQueueOpen = localStorage.getItem("musicQueue") === "1";
let musicError = "";
const MUSIC_DEVICE = { computer: "desktop", smartphone: "device-mobile", tablet: "device-mobile" };
const musicOn = () => !!musicAccount && featureOn("music");
const musicTime = (ms) => Math.floor(ms / 60000) + ":" + String(Math.floor(ms / 1000) % 60).padStart(2, "0");
const musicAt = () => (musicNow ? Math.min(musicNow.item ? musicNow.item.ms : 0, musicNow.at_ms + (musicNow.playing ? Date.now() - musicSeen : 0)) : 0);

async function loadMusic() {
  musicAccount = await invoke("music_account").catch(() => null);
  if (!musicOn()) {
    clearTimeout(musicTimer);
    musicAsk++;
    musicNow = null;
    if (panel === "music") closePanel();
  }
  drawMusic();
  if (musicOn()) readMusic();
}

// asked while the window shows; again when Rust says it is worth it
async function readMusic() {
  clearTimeout(musicTimer);
  if (!musicOn() || !LIVE || document.hidden) return;
  const n = ++musicAsk;
  let next = 30000;
  try {
    const r = await invoke("music_now");
    if (n !== musicAsk) return;
    const was = musicNow && musicNow.item && musicNow.item.uri;
    musicNow = r.playing;
    musicSeen = Date.now();
    musicError = "";
    next = r.next_ms;
    if ((musicNow && musicNow.item && musicNow.item.uri) !== was) musicSongChanged();
  } catch (e) {
    if (n !== musicAsk) return;
    musicError = String(e);
  }
  drawMusic();
  musicTimer = setTimeout(readMusic, next);
}

function musicSongChanged() {
  if (musicQueueOpen) readMusicQueue();
  const uri = musicNow && musicNow.item && musicNow.item.uri;
  for (const li of document.querySelectorAll(".mu-row")) li.classList.toggle("on", li.dataset.uri === uri);
}

// does it, shows it at once (`now`: what changes), then asks how it ended up
async function musicDo(act, now) {
  if (now && musicNow) {
    musicNow = { ...musicNow, at_ms: musicAt(), ...now };
    musicSeen = Date.now();
    drawMusic();
  }
  clearTimeout(musicTimer);
  musicAsk++;
  // this computer's player takes a few seconds to start
  const slow = setTimeout(() => toast(t("Starting the music…")), 1500);
  try {
    await invoke("music_act", { act });
  } catch (e) {
    toast(t("Couldn't: {0}", { 0: t(String(e)) }));
  }
  clearTimeout(slow);
  // Spotify takes a moment to say what it just did
  clearTimeout(musicTimer);
  musicTimer = setTimeout(readMusic, 600);
}

function musicButton(name, title, run, cls) {
  const b = el("button", "icon-btn" + (cls ? " " + cls : ""));
  b.title = title;
  b.setAttribute("aria-label", title);
  b.appendChild(icon(name));
  b.addEventListener("click", run);
  return b;
}

// ---- the foot of the right column ----------------------------------------------------

// folded, only the buttons stay
function musicFold() {
  musicQueueOpen = !musicQueueOpen;
  localStorage.setItem("musicQueue", musicQueueOpen ? "1" : "0");
  drawMusic();
  if (musicQueueOpen) readMusicQueue();
}

function drawMusic() {
  const box = $("music");
  box.hidden = !musicOn();
  if (box.hidden) return box.replaceChildren();
  if (!box.firstChild) {
    // open, it is a block as Tasks is: its line, its head, the list
    const grip = el("div", "pane-grip");
    dragHeight(grip, box, "--music-h", "musicHeight"); // panes.js
    const head = el("div", "tasks-head pane-head");
    const title = el("h2", null, t("Music"));
    head.append(foldButton("music", title, musicFold), title, musicButton("magnifying-glass", t("Search songs, playlists, albums and artists"), openMusic));
    const next = el("div", "mu-next");
    next.id = "mu-next";
    const line = el("div", "mu-line");
    line.id = "mu-line";
    line.appendChild(el("span"));
    line.addEventListener("click", (e) => {
      if (!musicNow || !musicNow.item) return;
      const r = line.getBoundingClientRect();
      const ms = Math.round(musicNow.item.ms * Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)));
      musicDo({ do: "seek", ms }, { at_ms: ms });
    });
    const bar = el("div", "mu-bar");
    bar.id = "mu-bar";
    box.append(grip, head, next, line, bar);
    if (musicQueueOpen) readMusicQueue();
  }
  const p = musicNow, song = p && p.item;
  const about = song ? [song.name, song.by].filter(Boolean).join(" · ") : musicError ? t(musicError) : t("Nothing playing on Spotify");
  const lib = musicButton("spotify-logo", about + "\n" + t("Open your Spotify library"), openMusic, "mu-lib");
  lib.classList.toggle("bad", !!musicError);
  const play = p && p.playing
    ? musicButton("pause-fill", t("Pause") + (song ? "\n" + about : ""), () => musicDo({ do: "pause" }, { playing: false }), "mu-play")
    : musicButton("play-fill", t("Play") + (song ? "\n" + about : ""), () => musicDo({ do: "play" }, { playing: true }), "mu-play");
  const more = musicButton("dots-three", t("More options"), () => musicMenu(more), "mu-side");
  $("mu-bar").replaceChildren(
    lib,
    el("span", "mu-gap"),
    musicButton("skip-back-fill", t("Previous song"), () => musicDo({ do: "previous" }), "mu-skip"),
    play,
    musicButton("skip-forward-fill", t("Next song"), () => musicDo({ do: "next" }), "mu-skip"),
    el("span", "mu-gap"),
    more,
    ...(musicQueueOpen ? [] : [musicButton("caret-up", t("Show what comes next"), musicFold, "mu-side")]), // open: by its title
  );
  box.classList.toggle("open", musicQueueOpen);
  $("mu-next").hidden = !musicQueueOpen;
  $("mu-line").hidden = !song;
  drawMusicLine();
}

function drawMusicLine() {
  const line = $("mu-line");
  if (!line || !musicNow || !musicNow.item) return;
  const at = musicAt(), all = musicNow.item.ms || 1;
  line.firstChild.style.width = ((at / all) * 100).toFixed(2) + "%";
  line.title = musicTime(at) + " / " + musicTime(all);
}

function musicMenu(anchor) {
  const p = musicNow, song = p && p.item;
  const items = [];
  if (song && song.kind === "track") items.push({ icon: p.liked ? "heart-fill" : "heart", label: p.liked ? t("Remove from Liked Songs") : t("Add to Liked Songs"), act: () => musicDo({ do: "like", uri: song.uri, on: !p.liked }, { liked: !p.liked }) });
  if (p) {
    const mode = { off: "context", context: "track", track: "off" }[p.repeat] || "off";
    items.push(
      { icon: "shuffle", label: p.shuffle ? t("Turn shuffle off") : t("Turn shuffle on"), act: () => musicDo({ do: "shuffle", on: !p.shuffle }, { shuffle: !p.shuffle }) },
      { icon: mode === "track" ? "repeat-once" : "repeat", label: { off: t("Turn repeat off"), context: t("Repeat all"), track: t("Repeat this song") }[mode], act: () => musicDo({ do: "repeat", mode }, { repeat: mode }) },
    );
    if (p.device.volume != null) {
      const row = el("label", "mu-vol");
      const r = el("input");
      Object.assign(r, { type: "range", min: 0, max: 100, value: p.device.volume, title: t("Volume") });
      r.addEventListener("change", () => {
        const percent = Number(r.value);
        musicDo({ do: "volume", percent }, { device: { ...musicNow.device, volume: percent } });
      });
      row.append(icon("speaker-high"), r);
      items.push("-", row);
    }
  }
  if (items.length) items.push("-");
  items.push({ icon: "devices", label: t("Play on another device…"), act: () => musicDevices(anchor) });
  if (song && song.url) items.push({ icon: "arrow-square-out", label: t("Open in Spotify"), act: () => invoke("open_url", { url: song.url }).catch(() => {}) });
  items.push({ icon: "gear-six", label: t("Settings"), act: () => openSettings("music") });
  showMenu(items, anchor);
}

async function musicDevices(anchor) {
  let all;
  try {
    all = await invoke("music_devices");
  } catch (e) {
    return toast(t("Couldn't: {0}", { 0: t(String(e)) }));
  }
  if (!all.length) return toast(t("open Spotify on a device first"));
  // the buttons were drawn again meanwhile: the menu goes by the bar
  showMenu(all.map((d) => ({ icon: d.active ? "check" : MUSIC_DEVICE[d.kind] || "speaker-hifi", label: d.name, act: () => musicDo({ do: "device", id: d.id }) })), anchor.isConnected ? anchor : $("mu-bar"));
}

// ---- rows: a song, a playlist, an album, an artist ------------------------------------------

function musicRow(e, run, extra) {
  const li = el("li", "mu-row");
  li.dataset.uri = e.uri;
  li.title = [e.name, e.by].filter(Boolean).join(" · ");
  if (musicNow && musicNow.item && musicNow.item.uri === e.uri) li.classList.add("on");
  const pic = el("span", "mu-cover" + (e.kind === "artist" ? " round" : ""));
  if (e.cover) {
    const img = el("img");
    img.loading = "lazy";
    img.alt = "";
    img.addEventListener("error", () => pic.replaceChildren(icon("music-notes")));
    img.src = e.cover;
    pic.appendChild(img);
  } else pic.appendChild(icon(e.kind === "liked" ? "heart-fill" : "music-notes"));
  const what = el("span", "mu-what");
  what.append(el("b", null, e.name), el("span", null, e.by));
  const b = el("button", "mu-go");
  b.append(pic, what);
  b.addEventListener("click", run);
  li.append(b, ...(extra || []));
  if (e.ms) li.appendChild(el("span", "mu-ms", musicTime(e.ms)));
  return li;
}

const musicQueueButton = (e) => musicButton("queue", t("Add to the queue"), async () => {
  try {
    await invoke("music_act", { act: { do: "queue", uri: e.uri } });
    toast(t("In the queue: {0}", { 0: e.name }));
    if (musicQueueOpen) setTimeout(readMusicQueue, 600);
  } catch (err) {
    toast(t("Couldn't: {0}", { 0: t(String(err)) }));
  }
}, "mu-add");

// what comes next, opened above the buttons
async function readMusicQueue() {
  const box = $("mu-next");
  if (!box) return;
  const head = el("div", "mu-next-head", t("Next"));
  if (!box.firstChild) box.append(head, el("p", "nothing", t("Loading…")));
  try {
    const all = await invoke("music_queue");
    const list = el("ul", "mu-list");
    // in the playlist it comes from, so that the rest still follows
    list.append(...all.map((e) => musicRow(e, () => musicDo({ do: "start", uri: e.uri, context: musicNow && musicNow.context }))));
    box.replaceChildren(head, all.length ? list : el("p", "nothing", t("Nothing comes next")));
  } catch (e) {
    box.replaceChildren(head, el("p", "nothing", t(String(e))));
  }
}

// ---- the library, in the conversation's place --------------------------------------------------

let musicView = 0; // each view's number: one that comes late doesn't take the place of the next

function openMusic() {
  if (typeof closeMail === "function") closeMail();
  closeResults();
  closeSide();
  if (!panel) {
    $("conv").hidden = true;
    $("empty").hidden = true;
  }
  panel = "music";
  tellViewing();
  $("panel").hidden = false;
  const head = el("div", "res-head mu-head");
  const find = el("input", "field");
  Object.assign(find, { type: "search", id: "mu-find", placeholder: t("Search songs, playlists, albums and artists"), autocomplete: "off", spellcheck: false });
  let wait;
  find.addEventListener("input", () => {
    clearTimeout(wait);
    wait = setTimeout(() => (find.value.trim() ? searchMusic(find.value.trim()) : musicHome()), 450);
  });
  head.append(icon("spotify-logo"), find, musicButton("x", t("Close"), closePanel));
  const body = el("div", "mu-body");
  body.id = "mu-body";
  $("panel").replaceChildren(head, body);
  musicHome();
}

// fills the library with what `read` gives, unless another view came first
async function musicShow(read) {
  const n = ++musicView;
  const body = $("mu-body");
  body.replaceChildren(el("p", "nothing", t("Loading…")));
  let parts;
  try {
    parts = await read();
  } catch (e) {
    parts = [el("p", "nothing", t(String(e)))];
  }
  if (n !== musicView || panel !== "music" || !body.isConnected) return;
  body.replaceChildren(...parts);
  $("panel").scrollTop = 0;
}

function musicList(title, rows) {
  const list = el("ul", "mu-list");
  list.append(...rows);
  return [el("h3", "mu-title", title), list];
}

const musicHome = () => musicShow(async () => {
  const all = await invoke("music_playlists");
  const liked = { uri: "liked", kind: "liked", name: t("Liked Songs"), by: "", ms: 0 };
  return musicList(t("Your library"), [liked, ...all].map((e) => musicRow(e, () => openMusicList(e))));
});

const searchMusic = (words) => musicShow(async () => {
  const all = await invoke("music_search", { words });
  const out = [];
  for (const [kind, title] of [["track", t("Songs")], ["playlist", t("Playlists")], ["album", t("Albums")], ["artist", t("Artists")]]) {
    const of = all.filter((e) => e.kind === kind);
    if (!of.length) continue;
    out.push(...musicList(title, of.map((e) => (kind === "track"
      ? musicRow(e, () => musicDo({ do: "start", uri: e.uri }), [musicQueueButton(e)])
      : musicRow(e, () => (kind === "artist" ? musicDo({ do: "start", uri: e.uri }) : openMusicList(e)))))));
  }
  return out.length ? out : [el("p", "nothing", t("Nothing found"))];
});

// a playlist, an album or the songs you like: its songs, more on a click
const openMusicList = (of) => musicShow(async () => {
  const songs = [];
  const list = el("ul", "mu-list");
  const more = el("button", "btn mu-more", t("Show more"));
  let read = 0; // songs Spotify can't play are left out, but count in its pages
  // the liked ones are no playlist to Spotify: that song and those after it
  const play = (e) => musicDo(of.uri === "liked" ? { do: "songs", uris: songs.slice(songs.indexOf(e), songs.indexOf(e) + 50).map((s) => s.uri) } : { do: "start", uri: e.uri, context: of.uri });
  const page = async () => {
    const [got, total] = await invoke("music_songs", { of: of.uri, from: read });
    read += 50;
    songs.push(...got);
    list.append(...got.map((e) => musicRow(e, () => play(e), [musicQueueButton(e)])));
    more.hidden = read >= total;
  };
  more.addEventListener("click", async () => {
    more.disabled = true;
    await page().catch((e) => toast(t(String(e))));
    more.disabled = false;
  });
  await page();
  const head = el("div", "mu-of");
  const back = musicButton("caret-left", t("Back"), () => {
    const words = $("mu-find").value.trim();
    if (words) searchMusic(words);
    else musicHome();
  });
  const all = el("button", "btn primary", t("Play"));
  all.disabled = !songs.length;
  all.addEventListener("click", () => (of.uri === "liked" ? play(songs[0]) : musicDo({ do: "start", uri: of.uri })));
  head.append(back, el("h3", "mu-title", of.name), all);
  return [head, songs.length ? list : el("p", "nothing", t("No songs here")), more];
});

// ---- Settings ▸ Music -------------------------------------------------------------------------------

function musicSettings() {
  const box = el("div");
  const draw = async () => {
    await loadMusic();
    const about = t("The media buttons at the foot of the right column, and your library. Playing and pausing need Spotify Premium.");
    if (!musicAccount) return box.replaceChildren(group("Spotify", about, el("p", "hint", t("Not connected yet.")), addButton(t("Connect Spotify"), () => connectMusic(draw))));
    const list = el("div", "acct-list");
    list.appendChild(acctLine("spotify-logo", musicAccount.name, t("connected"), () => invoke("music_forget"), draw));
    box.replaceChildren(group("Spotify", about, list, featureToggle("music", t("Show the media buttons"), null, loadMusic), addButton(t("Connect again"), () => connectMusic(draw))), await playerSettings(draw));
  };
  box.appendChild(el("p", "hint", t("Loading…")));
  draw();
  return [box];
}

// this computer as a device of yours (Rust: player.rs): the player, its
// key, the pairing; each step opens once the one before is done
async function playerSettings(draw) {
  const s = await invoke("player_state").catch(() => null);
  const title = t("Play on this computer");
  if (!s || !s.available) return group(title, t("Spotify has no player for this computer: the buttons control your other devices."));
  const step = (n, done, label, detail, ...buttons) => {
    const row = el("div", "acct-row mu-step");
    row.append(icon(done ? "check-circle" : "circle-dashed"), el("span", "acct-name", n + ". " + label), el("span", "hint", detail), ...buttons);
    return row;
  };
  const button = (label, run, off) => {
    const b = el("button", "btn small", label);
    b.disabled = !!off;
    b.addEventListener("click", async () => {
      b.disabled = true;
      try {
        await run(b);
      } catch (e) {
        toast(t("Couldn't: {0}", { 0: t(String(e)) }));
      }
      draw();
    });
    return b;
  };
  const fresh = s.installed && s.days_left > 0;
  const list = el("div", "acct-list");
  list.append(
    step(1, fresh, t("Spotify's player"), !s.installed ? t("14 MB, from Spotify's site") : fresh ? t("this version works for {0} more days", { 0: s.days_left }) : t("this version has ended: get the new one"),
      ...(!fresh || s.days_left <= 14 ? [button(s.installed ? t("Update") : t("Download"), (b) => ((b.textContent = t("Downloading…")), invoke("player_install")))] : [])),
    step(2, s.key, t("Your Soloist key"), s.key ? t("kept by the player, on this computer") : t("made on Spotify's developer page"),
      button(s.key ? t("Change") : t("Enter the key"), () => playerKey(draw), !s.installed)),
    step(3, s.paired, t("Pair it"), s.paired ? s.name : t("once, from the Spotify app"),
      button(s.paired ? t("Pair again") : t("Pair"), () => playerPair(s.name, draw), !fresh || !s.key)),
  );
  const ready = fresh && s.key && s.paired;
  const out = group(title, t("Optional: without it, the buttons control the Spotify open on your other devices. With it, the music plays here when nothing else is playing, with no Spotify open. The player closes with the app."), list);
  if (ready) out.appendChild(el("p", "hint", t("Ready: press play, or pick this computer in ⋯ ▸ Play on another device.")));
  if (s.installed) out.appendChild(addButton(t("Remove the player"), () => confirmDialog(t("Remove the player, its key and its pairing from this computer?"), t("Remove"), async () => {
    await invoke("player_remove").catch((e) => toast(t("Couldn't: {0}", { 0: t(String(e)) })));
    draw();
  })));
  return out;
}

function playerKey(then) {
  modal(t("Your Soloist key"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://developer.spotify.com/dashboard", t("Open Spotify's developer page"), [
      "Sign in with the same Spotify account (Premium) and open \"Spotify Soloist API Key\".",
      "Accept the terms, if asked, and generate a key.",
      "Copy it and paste it below. It is yours alone: don't share it.",
    ]);
    const key = tokenField(card, t("Soloist key"), "password");
    workDialogButtons(card, close, async () => {
      try {
        await invoke("player_key", { key: key.value });
      } catch (e) {
        throw t(String(e));
      }
      key.value = "";
      then();
    });
    setTimeout(() => key.focus(), 0);
  });
}

function playerPair(name, then) {
  modal(t("Pair this computer"), (card, close) => {
    card.classList.add("work-dialog");
    const how = el("div", "hint wk-how");
    const list = el("ol");
    for (const s of [
      t("Open Spotify on your phone or on a computer, on the same network as this one."),
      t("Play anything and open the list of devices (the screen-and-speaker icon)."),
      t("Pick \"{0}\".", { 0: name }),
    ]) list.appendChild(el("li", null, s));
    how.appendChild(list);
    const said = el("p", "hint", t("Waiting for you to pick it…"));
    const row = el("div", "btns");
    const cancel = el("button", "btn", t("Cancel"));
    cancel.addEventListener("click", () => {
      invoke("player_pair_stop").catch(() => {});
      close();
    });
    row.appendChild(cancel);
    card.append(how, said, row);
    invoke("player_pair").then(() => {
      close();
      toast(t("Paired: this computer plays your Spotify now"));
      then();
    }, (e) => (said.textContent = t(String(e))));
  });
}

function connectMusic(then) {
  const client = musicAccount ? musicAccount.client : "";
  modal(t("Connect Spotify"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://developer.spotify.com/dashboard", t("Open Spotify's developer page"), [
      "Sign in with your Spotify account (it has to be Premium) and click \"Create app\".",
      "App name and description: ttuyrmsh, or any you like.",
      "Redirect URIs: paste http://127.0.0.1:8898/callback and click \"Add\".",
      "Tick \"Web API\", accept the terms and click \"Save\".",
      "Copy the \"Client ID\" from the app's page and paste it below. The \"Client secret\" isn't needed.",
      "Save opens Spotify in your browser: click \"Agree\" there.",
    ], "Spotify lets an app like this serve only its owner and five more people: that is why each person makes their own.");
    const id = tokenField(card, "Client ID");
    id.value = client;
    id.spellcheck = false;
    workDialogButtons(card, () => {
      invoke("music_login_stop").catch(() => {});
      close();
    }, async () => {
      try {
        const name = await invoke("music_login", { client: id.value });
        toast(t("Spotify connected: {0}", { 0: name }));
      } catch (e) {
        throw t(String(e));
      }
      if (then) then();
    });
    setTimeout(() => id.focus(), 0);
  });
}

document.addEventListener("visibilitychange", () => {
  if (!document.hidden) readMusic();
});
setInterval(() => {
  if (!document.hidden && musicNow && musicNow.playing) drawMusicLine();
}, 1000);

loadMusic();
