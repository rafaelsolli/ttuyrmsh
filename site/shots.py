#!/usr/bin/env python3
"""The site's pictures (site/img/): the apps' own pages with made-up chats
(bench/shot.py, bench/tuishot.py), in English and Portuguese. Needs
ImageMagick, Chrome and a `--profile fast` build of the CLI and of
ttuyrmsh-core's `demo` example.

    python3 -I site/shots.py [name...]
"""
import os, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
BENCH = os.path.join(HERE, "..", "bench")
# nothing half typed, no reply under way
CLEAN = """(async () => { closeMention(); $("compose").innerHTML = ""; $("compose").dispatchEvent(new Event("input")); $("context-x").click(); $("fmt-toggle").click(); document.activeElement.blur(); await new Promise((r) => setTimeout(r, 150)); %s; return true; })()"""
END = '$("messages").scrollTop = 1e9'
WRITE = """(async () => { closeMention(); setContext(null); setEditor('%s'); await new Promise((r) => setTimeout(r, 200)); return true; })()"""
# the task open, with your actions on it
ACTIONS = """(async () => { closeMention(); agentsHere = true; document.querySelector("#work-list .chat.work").click(); await new Promise((r) => setTimeout(r, 600)); [...document.querySelectorAll("#panel .icon-btn")].find((b) => b.title === t("Claude Code")).click(); await new Promise((r) => setTimeout(r, 300)); return true; })()"""
# name: (scene, script after it, clip, theme[, the window's height])
GUI = {
    "desk": ("agents", None, None, "light", 900),
    "desk-dark": ("agents", None, None, "dark", 900),
    "music": ("agents", None, "1160,614,1500,800", "light", 900),
    "actions": (None, ACTIONS, "360,0,1160,560", "light"),
    "app": ("call", CLEAN % END, None, "light"),
    "app-dark": ("call", CLEAN % END, None, "dark"),
    "chat": (None, CLEAN % '$("messages").scrollTop = 1130', "360,48,1160,700", "light"),
    "write": ("format", {
        "en": WRITE % '<p>Release <b>2.4</b> goes out <span class="hl-3">on Thursday</span>:</p><ul><li>the <span class="fc-5">new calendar</span> is in</li><li><s>photo cache</s> waits for 2.5</li><li>set <code>limit = 250</code> before the build</li></ul>',
        "pt": WRITE % '<p>A versão <b>2.4</b> sai <span class="hl-3">na quinta</span>:</p><ul><li>a <span class="fc-5">agenda nova</span> entrou</li><li><s>cache de fotos</s> fica para a 2.5</li><li>use <code>limite = 250</code> antes do build</li></ul>',
    }, "430,520,1100,773", "light"),
    "mail": ("mail", None, "0,0,1160,773", "light"),
    "agenda": ("event", None, None, "light"),
    "search": ("search", None, "360,0,1160,700", "light"),
    "task": (None, CLEAN % 'document.querySelector("#work-list .chat.work").click(); await new Promise((r) => setTimeout(r, 500))', "360,0,1500,773", "light"),
    "callpane": ("call", None, "1160,0,1500,470", "light"),
    "ring": ("ring", CLEAN % END, "1160,0,1500,300", "light"),
    "frame": ("frame", CLEAN % '$("messages").scrollTop = 1230', "360,48,1160,720", "light"),
    "rewrite": ("claude", None, "430,490,1100,773", "light"),
    "activity": ("activity", None, "700,0,1500,620", "light"),
    "poll": ("poll", CLEAN % END, "360,48,1160,720", "light"),
    "update": ("update", None, "420,170,1140,372", "light"),
}
TUI = {
    "tui": ["--rows", "36", "--cols", "150", "--keys", r"\x1b[B\r"],
}


def run(cmd, out, env=None):
    with tempfile.TemporaryDirectory() as d:
        png = os.path.join(d, "s.png")
        subprocess.run([sys.executable, "-I", *cmd, "--out", png], check=True, stdout=subprocess.DEVNULL, env=env, timeout=60)
        # the terminal comes with a margin for its shadow
        shave = ["-shave", "28x28"] if out.startswith("tui") else []
        subprocess.run(["magick", png, *shave, "-quality", "82", "-define", "webp:method=6", os.path.join(HERE, "img", out + ".webp")], check=True)
    print(out)


def gui(name, lang):
    scene, js, clip, theme, *height = GUI[name]
    cmd = [f"{BENCH}/shot.py", "--lang", lang, "--theme", theme, "--scale", "1.6"]
    cmd += ["--scene", scene] if scene else []
    cmd += ["--height", str(height[0])] if height else []
    js = js[lang] if isinstance(js, dict) else js
    cmd += ["--js", js] if js else []
    cmd += ["--clip", clip] if clip else []
    cmd += ["--words", f"{HERE}/words-en.json"] if lang == "en" else []
    run(cmd, f"{name}-{lang}")


def main():
    want = sys.argv[1:]
    jobs = [(gui, (n, l)) for n in GUI for l in ("en", "pt") if not want or n in want]
    jobs += [(run, ([f"{BENCH}/tuishot.py", *TUI[n]], n)) for n in TUI if not want or n in want]
    with ThreadPoolExecutor(4) as ex:
        for f in [ex.submit(f, *a) for f, a in jobs]:
            f.result()


if __name__ == "__main__":
    main()
