// New versions of ttuyrmsh: the button in the top bar and Settings › About,
// where it is installed (updates.rs). Nothing installs by itself.

"use strict";

// what is known (Rust's Status), how far an install is (null: none), and
// whether the new one is in place, waiting for the window to open again
const upd = { status: null, at: null, done: false, error: "" };

function drawNewver() {
  const b = $("newver");
  const r = upd.status && upd.status.new;
  b.hidden = !r;
  if (!r) return;
  b.querySelector("span").textContent = upd.done ? t("Reopen to update") : t("Version {0} is out", { 0: r.version });
}
$("newver").addEventListener("click", () => openSettings("about"));

function updSet(changes) {
  Object.assign(upd, changes);
  drawNewver();
  for (const g of document.querySelectorAll(".upd-group")) g.replaceWith(updatesGroup());
}

function updatesGroup() {
  const s = upd.status;
  const g = group(t("Updates"), null);
  g.classList.add("upd-group");
  if (!s) {
    invoke("update_status").then((s) => updSet({ status: s })).catch(() => {});
    return g;
  }
  const btns = el("div", "upd-btns");
  const button = (label, cls, act) => {
    const b = el("button", "btn" + cls, label);
    b.addEventListener("click", () => act(b));
    btns.appendChild(b);
    return b;
  };
  g.appendChild(el("p", null, s.new ? t("Version {0} is out; this is {1}.", { 0: s.new.version, 1: s.current }) : t("Version {0}", { 0: s.current }) + (s.checked_ms ? " · " + t("the latest") : "")));
  if (upd.done) {
    g.appendChild(el("p", "hint", t("Installed. It runs once the window opens again; your drafts stay.")));
    button(t("Reopen now"), " primary", () => {
      if (document.body.classList.contains("call-on")) return toast(t("Leave the call first"));
      invoke("update_reopen");
    });
  } else if (upd.at !== null) {
    const bar = el("div", "upd-bar");
    const fill = el("span");
    fill.style.width = upd.at + "%";
    bar.appendChild(fill);
    g.append(bar, el("p", "hint", upd.at < 100 ? t("Downloading… {0}%", { 0: upd.at }) : t("Installing…")));
  } else if (s.new) {
    if (s.installs) button(t("Update"), " primary", updInstall);
    else button(t("Open the download page"), " primary", () => invoke("open_url", { url: "https://rafaelsolli.github.io/ttuyrmsh/download.html" }));
    button(t("What's new"), "", () => invoke("open_url", { url: s.new.page }));
  } else {
    button(t("Look for a new version"), "", async (b) => {
      b.disabled = true;
      try {
        updSet({ status: await invoke("update_check"), error: "" });
      } catch (e) {
        updSet({ error: t("Couldn't look for a new version: {0}", { 0: e }) });
      }
    });
  }
  if (btns.childElementCount) g.appendChild(btns);
  if (upd.error) g.appendChild(el("p", "hint", upd.error));
  g.appendChild(toggle(t("Look for new versions once a day"), t("Asks GitHub; nothing about you goes with it, and nothing installs by itself."), s.auto, (on) => {
    s.auto = on;
    invoke("update_auto", { on }).catch((e) => toast(String(e)));
  }));
  return g;
}

async function updInstall() {
  // Windows' installer closes the window
  if (document.body.classList.contains("call-on")) return toast(t("Leave the call first"));
  updSet({ at: 0, error: "" });
  try {
    await invoke("update_install");
    updSet({ at: null, done: true });
  } catch (e) {
    updSet({ at: null, error: t("Not updated: {0}", { 0: e }) });
  }
}

listen("update", ({ payload }) => updSet({ status: payload }));
listen("update_progress", ({ payload }) => updSet({ at: payload }));
invoke("update_status").then((s) => updSet({ status: s })).catch(() => {});
