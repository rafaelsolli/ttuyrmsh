// Spotify (Rust: music.rs): the media buttons at the foot of the right
// column, and over them your library, each playlist a section as Tasks'
// lists are. Nothing shows, or is asked, before you connect it
// (Settings ▸ Music).

"use strict";

let musicAccount = null;  // { name, client }
let musicNow = null;      // what plays (spotify.rs, Playing), or none
let musicSeen = 0;        // when `musicNow` was read: the song goes on from there
let musicTimer = null;
let musicAsk = 0;         // each question's number: a late answer to an old one is dropped
let musicLists = null;    // { all: your playlists, error, at }
const musicSongs = new Map(); // a list's uri: { songs, read, total, busy, error }
const musicOpen = new Set(JSON.parse(localStorage.getItem("musicOpen") || "[]")); // the sections open; the rest start shut
let musicFound = null;    // the search's answer in the lists' place: { words, all, error }
const musicShut = () => foldedPanes.has("music");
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
    musicLists = musicFound = null;
    musicSongs.clear();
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
    const was = [musicNow && musicNow.item && musicNow.item.uri, musicNow && musicNow.context].join();
    musicNow = r.playing;
    musicSeen = Date.now();
    musicError = "";
    next = r.next_ms;
    if ([musicNow && musicNow.item && musicNow.item.uri, musicNow && musicNow.context].join() !== was) musicSongChanged();
  } catch (e) {
    if (n !== musicAsk) return;
    musicError = String(e);
  }
  drawMusic();
  musicTimer = setTimeout(readMusic, next);
}

function musicSongChanged() {
  const uri = musicNow && musicNow.item && musicNow.item.uri;
  for (const li of document.querySelectorAll(".mu-row")) li.classList.toggle("on", li.dataset.uri === uri);
  for (const li of document.querySelectorAll("#mu-list > .sec")) li.classList.toggle("on", !!musicNow && li.dataset.sec === musicNow.context);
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

// folded, its title and the buttons stay
function musicFold() {
  foldPane("music", !musicShut());
  drawMusic();
  drawMusicLists();
}

function drawMusic() {
  const box = $("music");
  box.hidden = !musicOn();
  if (box.hidden) return box.replaceChildren();
  if (!box.firstChild) {
    // a block as Tasks is: its line, its head, its search, its sections
    const grip = el("div", "pane-grip");
    dragHeight(grip, box, "--music-h", "musicHeight"); // panes.js
    const head = el("div", "tasks-head pane-head");
    const title = el("h2", null, t("Music"));
    const more = musicButton("dots-three", t("More options"), () => musicMenu(more));
    const find = musicButton("magnifying-glass", t("Search songs, playlists, albums and artists"), () => {
      filters.hidden = !filters.hidden;
      find.classList.toggle("on", !filters.hidden);
      if (filters.hidden) {
        input.value = "";
        searchMusic("");
      } else input.focus();
    }, "mu-find");
    head.append(foldButton("music", title, musicFold), title, more, find);
    const filters = el("div", "filters");
    filters.hidden = true;
    const input = el("input", "field");
    Object.assign(input, { placeholder: t("Search songs, playlists, albums and artists"), autocomplete: "off", spellcheck: false });
    let wait;
    input.addEventListener("input", () => {
      clearTimeout(wait);
      wait = setTimeout(() => searchMusic(input.value.trim()), 450);
    });
    input.addEventListener("keydown", (e) => e.key === "Escape" && find.click());
    filters.appendChild(input);
    const lists = el("ul", "secs");
    lists.id = "mu-list";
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
    box.append(grip, head, filters, lists, line, bar);
    drawMusicLists();
  }
  const p = musicNow, song = p && p.item;
  const about = song ? [song.name, song.by].filter(Boolean).join(" · ") : musicError ? t(musicError) : t("Nothing playing on Spotify");
  const play = p && p.playing
    ? musicButton("pause-fill", t("Pause") + "\n" + about, () => musicDo({ do: "pause" }, { playing: false }), "mu-play")
    : musicButton("play-fill", t("Play") + "\n" + about, () => musicDo({ do: "play" }, { playing: true }), "mu-play");
  play.classList.toggle("bad", !!musicError);
  const mix = musicButton("shuffle", p && p.shuffle ? t("Turn shuffle off") : t("Turn shuffle on"), () => musicDo({ do: "shuffle", on: !(musicNow && musicNow.shuffle) }, { shuffle: !(musicNow && musicNow.shuffle) }), "mu-mix");
  mix.classList.toggle("on", !!(p && p.shuffle));
  mix.setAttribute("aria-pressed", String(!!(p && p.shuffle)));
  $("mu-bar").replaceChildren(
    mix,
    musicButton("skip-back-fill", t("Previous song"), () => musicDo({ do: "previous" }), "mu-skip"),
    play,
    musicButton("skip-forward-fill", t("Next song"), () => musicDo({ do: "next" }), "mu-skip"),
    el("span", "mu-even"), // the shuffle's width: play stays in the middle
  );
  box.classList.toggle("open", !musicShut());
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
  items.push({ icon: "arrows-clockwise", label: t("Refresh"), act: refreshMusicLists });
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
  } catch (err) {
    toast(t("Couldn't: {0}", { 0: t(String(err)) }));
  }
}, "mu-add");

// ---- your library, over the buttons: each list a section ----------------------------------------

// your playlists: read when they first show, and again once they are old
async function readMusicLists() {
  if (musicLists && (musicLists.busy || Date.now() - musicLists.at < 30 * 60e3)) return;
  const was = musicLists && musicLists.all;
  const now = musicLists = { all: was, busy: true, at: 0 };
  try {
    now.all = await invoke("music_playlists");
  } catch (e) {
    now.error = String(e);
  }
  now.busy = false;
  now.at = Date.now();
  if (musicLists === now) drawMusicLists();
}

function refreshMusicLists() {
  musicSongs.clear();
  if (musicLists) musicLists.at = 0;
  drawMusicLists();
}

// a page more of a list's songs
async function readMusicSongs(uri) {
  const got = musicSongs.get(uri) || { songs: [], read: 0, total: 0 };
  if (got.busy) return got;
  got.busy = true;
  got.error = "";
  musicSongs.set(uri, got);
  try {
    const [songs, total] = await invoke("music_songs", { of: uri, from: got.read });
    got.read += 50; // songs Spotify can't play are left out, but count in its pages
    got.songs.push(...songs);
    got.total = total;
  } catch (e) {
    got.error = String(e);
  }
  got.busy = false;
  if (musicSongs.get(uri) === got) drawMusicLists();
  return got;
}

// from `song` on, or from the start; the liked ones are no playlist to
// Spotify: it gets that song and those after it
async function playMusicList(uri, song) {
  if (uri !== "liked") return musicDo(song ? { do: "start", uri: song.uri, context: uri } : { do: "start", uri });
  const got = musicSongs.get(uri) || await readMusicSongs(uri);
  const at = song ? got.songs.indexOf(song) : 0;
  const uris = got.songs.slice(at, at + 50).map((s) => s.uri);
  if (uris.length) musicDo({ do: "songs", uris });
  else toast(got.error ? t("Couldn't: {0}", { 0: t(got.error) }) : t("No songs here"));
}

function musicSection(of) {
  const open = musicOpen.has(of.uri);
  const head = el("li", "sec" + (open ? "" : " shut") + (musicNow && musicNow.context === of.uri ? " on" : ""));
  head.dataset.sec = of.uri;
  head.title = [of.name, of.by].filter(Boolean).join(" · ");
  head.append(
    icon("caret-down"),
    Object.assign(icon(of.kind === "liked" ? "heart-fill" : of.kind === "album" ? "music-notes" : "playlist"), { classList: "ico svc" }),
    el("span", "t", of.name),
    musicButton("play-fill", t("Play"), (e) => {
      e.stopPropagation();
      playMusicList(of.uri);
    }, "more"),
  );
  head.addEventListener("click", () => {
    if (open) musicOpen.delete(of.uri);
    else musicOpen.add(of.uri);
    // an album found is no section of yours to remember
    const mine = new Set(["liked", ...((musicLists && musicLists.all) || []).map((e) => e.uri)]);
    localStorage.setItem("musicOpen", JSON.stringify([...musicOpen].filter((u) => mine.has(u))));
    drawMusicLists();
  });
  if (!open) return [head];
  const rows = el("ul", "rows");
  const got = musicSongs.get(of.uri);
  if (!got) readMusicSongs(of.uri);
  if (got) rows.append(...got.songs.map((e) => musicRow(e, () => playMusicList(of.uri, e), [musicQueueButton(e)])));
  if (!got || (got.busy && !got.songs.length)) rows.appendChild(el("li", "nothing", t("Loading…")));
  else if (got.error) rows.appendChild(el("li", "nothing", t(got.error)));
  else if (!got.songs.length && got.read >= got.total) rows.appendChild(el("li", "nothing", t("No songs here")));
  if (got && got.read && got.read < got.total) {
    const li = el("li", "more-rows");
    const b = el("button", "link", t("Show more"));
    b.disabled = !!got.busy;
    b.addEventListener("click", () => {
      b.disabled = true;
      readMusicSongs(of.uri);
    });
    li.appendChild(b);
    rows.appendChild(li);
  }
  const li = el("li");
  li.appendChild(rows);
  return [head, li];
}

function drawMusicLists() {
  const box = $("mu-list");
  if (!box || musicShut()) return;
  const top = box.scrollTop;
  const out = [];
  if (musicFound) {
    const { all, error } = musicFound;
    if (error) out.push(el("li", "nothing", t(error)));
    else if (!all) out.push(el("li", "nothing", t("Loading…")));
    else if (!all.length) out.push(el("li", "nothing", t("Nothing found")));
    for (const [kind, title] of [["track", t("Songs")], ["playlist", t("Playlists")], ["album", t("Albums")], ["artist", t("Artists")]]) {
      const of = (all || []).filter((e) => e.kind === kind);
      if (!of.length) continue;
      out.push(el("li", "mu-kind", title));
      for (const e of of) {
        if (kind === "playlist" || kind === "album") out.push(...musicSection(e));
        else out.push(musicRow(e, () => musicDo({ do: "start", uri: e.uri }), kind === "track" ? [musicQueueButton(e)] : []));
      }
    }
  } else {
    readMusicLists();
    out.push(...musicSection({ uri: "liked", kind: "liked", name: t("Liked Songs"), by: "" }));
    for (const e of musicLists.all || []) out.push(...musicSection(e));
    if (musicLists.error) out.push(el("li", "nothing", t(musicLists.error)));
    else if (!musicLists.all) out.push(el("li", "nothing", t("Loading…")));
  }
  box.replaceChildren(...out);
  box.scrollTop = top;
}

async function searchMusic(words) {
  if (!words) {
    musicFound = null;
    return drawMusicLists();
  }
  const now = musicFound = { words, all: musicFound && musicFound.all };
  drawMusicLists();
  try {
    now.all = await invoke("music_search", { words });
  } catch (e) {
    now.error = String(e);
  }
  if (musicFound !== now) return; // other words since
  drawMusicLists();
  $("mu-list").scrollTop = 0;
}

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
