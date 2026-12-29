// GIFs in the box's picker, by Teams' own search of Giphy
// (teams/src/gifs.rs): what is trending until something is typed. Only the
// ones on screen are asked for, and closing the picker lets go of them. A
// message has the GIF's address; Rust writes Teams' markup.

"use strict";

// a GIF for the box: the small one shows, `data-full` is what is sent
function gifImg(g) {
  const img = el("img", "pic");
  img.alt = g.title;
  img.dataset.full = g.full;
  img.width = g.width;
  img.height = g.height;
  img.src = g.src;
  return img;
}

function insertGif(g) {
  // not in a piece of code, where it would be lost: after it, and after the
  // whole block, not only the <code> in it
  const code = caretBlock() || upTo(codeNode(), "code");
  if (code) {
    const after = document.createRange();
    after.setStartAfter(code);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(after);
  }
  insertPicture(gifImg(g));
}

// { pane, open }: `open` puts the cursor in the search, and asks the first time
function gifPane(pick) {
  const pane = el("div", "gif-pane");
  const head = el("div", "emoji-head");
  const qbox = el("label", "emoji-q");
  const q = el("input");
  q.placeholder = t("Search GIFs");
  qbox.append(q, icon("magnifying-glass"));
  head.append(qbox);
  const body = el("div", "emoji-body");
  pane.append(head, body);

  const say = (text) => body.replaceChildren(el("div", "emoji-none", text));
  const seen = new IntersectionObserver((found) => {
    for (const x of found) {
      if (!x.isIntersecting) continue;
      seen.unobserve(x.target);
      const img = el("img");
      img.alt = x.target.gif.title;
      img.src = x.target.gif.src;
      x.target.appendChild(img);
    }
  }, { root: body, rootMargin: "80px" });
  const show = (list) => {
    seen.disconnect();
    if (!list.length) return say(t("Nothing found"));
    // two columns, each GIF in the shorter one, in its own shape
    const columns = [el("div", "gif-col"), el("div", "gif-col")], tall = [0, 0];
    for (const g of list) {
      const b = el("button", "gif");
      b.gif = g;
      b.title = g.title;
      b.setAttribute("aria-label", g.title || "GIF");
      b.style.aspectRatio = `${g.width} / ${g.height}`;
      b.addEventListener("mousedown", (e) => e.preventDefault());
      b.addEventListener("click", () => pick(g));
      const c = tall[1] < tall[0] ? 1 : 0;
      tall[c] += g.height / g.width;
      columns[c].appendChild(b);
    }
    const grid = el("div", "gif-grid");
    grid.append(...columns);
    body.replaceChildren(grid);
    body.scrollTop = 0;
    for (const b of grid.querySelectorAll(".gif")) seen.observe(b);
  };

  let asked = null, turn = 0, timer = null; // answers may come late
  const ask = async () => {
    clearTimeout(timer);
    const typed = q.value.trim();
    if (typed === asked) return;
    asked = typed;
    const mine = ++turn;
    say(t("Searching…"));
    try {
      const list = await invoke("gif_find", { lang: LANG, q: typed });
      if (mine !== turn) return;
      if (list) show(list);
      else say(t("Your organization has turned GIFs off"));
    } catch (e) {
      if (mine !== turn) return;
      asked = null; // the same words can be tried again
      say(t("Couldn't search GIFs: {0}", { 0: e }));
    }
  };
  // once the typing stops: each search is a request to Teams
  q.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(ask, 400);
  });

  // Enter searches, then takes the first; arrows walk them, from the search down
  pane.addEventListener("keydown", (e) => {
    const all = [...body.querySelectorAll(".gif")];
    const on = document.activeElement;
    if (e.key === "Enter" && e.target === q) {
      e.preventDefault();
      if (q.value.trim() !== asked) return ask();
      if (asked && all[0]) all[0].click();
      return;
    }
    if (e.target === q && e.key !== "ArrowDown") return;
    if (!/^Arrow/.test(e.key)) return;
    e.preventDefault();
    if (!all.includes(on)) return all[0] && all[0].focus();
    if (e.key === "ArrowDown") return on.nextElementSibling && on.nextElementSibling.focus();
    if (e.key === "ArrowUp") return (on.previousElementSibling || q).focus();
    // the one at its side, by height
    const side = e.key === "ArrowRight" ? on.parentNode.nextElementSibling : on.parentNode.previousElementSibling;
    if (!side) return;
    const far = (b) => Math.abs(b.offsetTop - on.offsetTop);
    [...side.children].sort((a, b) => far(a) - far(b))[0]?.focus();
  });

  return {
    pane,
    open() {
      q.focus();
      ask();
    },
  };
}
