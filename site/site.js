"use strict";
const PT = document.documentElement.lang !== "en";
const say = (en, pt) => (PT ? pt : en);

// ---- the download for this computer
const REL = "https://github.com/rafaelsolli/ttuyrmsh/releases/latest/download/";
// (an iPad says it is a Mac, but has a touch screen)
const mac = /Macintosh/.test(navigator.userAgent) && !(navigator.maxTouchPoints > 1);
const os = mac ? "macos" : /Windows/.test(navigator.userAgent) ? "windows" : /Linux|X11/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent) ? "linux" : null;
for (const b of document.querySelectorAll("[data-get]")) {
  if (!os) continue;
  if (mac) {
    // to the page, not the file: the first opening needs its steps
    b.href = "download.html#macos";
    b.querySelector("span").textContent = say("Download for Mac", "Baixar para Mac");
    continue;
  }
  b.href = REL + (os === "windows" ? "ttuyrmsh-setup.exe" : "ttuyrmsh_amd64.deb");
  b.querySelector("span").textContent = os === "windows" ? say("Download for Windows", "Baixar para Windows") : say("Download for Linux (.deb)", "Baixar para Linux (.deb)");
}
if (os && document.getElementById(os)) document.getElementById(os).classList.add("yours");

// ---- which version that is
const ver = document.getElementById("version");
if (ver) {
  fetch("https://api.github.com/repos/rafaelsolli/ttuyrmsh/releases/latest")
    .then((r) => (r.ok ? r.json() : Promise.reject()))
    .then((r) => {
      const day = new Date(r.published_at).toLocaleDateString(document.documentElement.lang, { day: "numeric", month: "long", year: "numeric" });
      ver.textContent = say(`Version ${r.tag_name.slice(1)}, ${day}`, `Versão ${r.tag_name.slice(1)}, de ${day}`);
    })
    .catch(() => {});
}

// ---- copy a command
for (const pre of document.querySelectorAll("pre")) {
  const b = document.createElement("button");
  b.className = "copy";
  b.textContent = say("Copy", "Copiar");
  b.addEventListener("click", async () => {
    const text = pre.querySelector("code").textContent.split("\n").map((l) => l.replace(/\s+#\s.*$/, "")).join("\n").trim();
    try {
      await navigator.clipboard.writeText(text);
      b.textContent = say("Copied", "Copiado");
    } catch {
      getSelection().selectAllChildren(pre.querySelector("code"));
    }
    setTimeout(() => (b.textContent = say("Copy", "Copiar")), 1500);
  });
  pre.parentElement.classList.contains("code") && pre.parentElement.appendChild(b);
}

// ---- the race: each opens in the time it really takes
const race = document.getElementById("race");
if (race) {
  const lanes = [...race.querySelectorAll("[data-secs]")].map((el) => ({ el, secs: Number(el.dataset.secs), bar: el.querySelector("i"), out: el.querySelector("output") }));
  const words = (n, digits) => n.toLocaleString(document.documentElement.lang, { minimumFractionDigits: digits, maximumFractionDigits: digits }) + " s";
  const longest = Math.max(...lanes.map((l) => l.secs));
  const again = document.getElementById("again");
  let run = 0;
  const done = (l) => {
    l.el.classList.add("open");
    l.bar.style.width = (l.secs / longest) * 100 + "%";
    l.out.textContent = words(l.secs, l.secs < 1 ? 2 : 1);
  };
  const start = () => {
    const mine = ++run, t0 = performance.now();
    again.disabled = true;
    for (const l of lanes) l.el.classList.remove("open");
    const step = (now) => {
      if (mine !== run) return;
      const t = Math.max(0, (now - t0) / 1000);
      let left = false;
      for (const l of lanes) {
        if (l.el.classList.contains("open")) continue;
        if (t >= l.secs) done(l);
        else {
          left = true;
          l.bar.style.width = (t / longest) * 100 + "%";
          l.out.textContent = words(t, 1);
        }
      }
      if (left) requestAnimationFrame(step);
      else again.disabled = false;
    };
    requestAnimationFrame(step);
  };
  // finished until it is seen; still for who asks for less motion
  lanes.forEach(done);
  again.hidden = false;
  again.addEventListener("click", start);
  if (!matchMedia("(prefers-reduced-motion: reduce)").matches) {
    const seen = new IntersectionObserver((es) => {
      if (es.some((e) => e.isIntersecting)) {
        seen.disconnect();
        start();
      }
    }, { threshold: 0.6 });
    seen.observe(race);
  }
}
