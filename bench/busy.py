#!/usr/bin/env python3
"""How the window types while it is busy: from a key to its letter drawn, in
the message box and in an agent's terminal, with agents at work, a call with
nine cameras, and builds taking the processor.

A real window (WebKit as we run it) in a GNOME of its own that shows nowhere,
with made-up chats (ttuyrmsh-core's `demo`), agents (this script, writing as
Claude Code does) and call (fakecall.py). Nothing real is read or sent.

    cargo build --profile fast -p ttuyrmsh-gui && cargo build --profile fast -p ttuyrmsh-core --example demo
    python3 -I bench/busy.py [--bin target/fast/ttuyrmsh-gui] [--cpus 0-3] [--builds 4] [--env JSC_useJIT=1]

Prints, for each load: the key's time (middle, 95th of 100, worst), and the
processor used by the page and by the app, in % of one core.
"""
import argparse, json, os, re, shutil, signal, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))

PAGE = r"""
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const say = (what) => invoke("ready", { what: "busy " + what, at: Date.now() });
  const drawn = () => new Promise((r) => requestAnimationFrame(() => setTimeout(r, 0)));
  try {
    $("welcome").hidden = true;
    const line = (l) => { l.sort((a, b) => a - b); const at = (p) => l[Math.min(l.length - 1, Math.floor(l.length * p))]; return [at(0.5), at(0.95), l[l.length - 1]].map((x) => Math.round(x)).join(" "); };
    const box = async (ms) => {
      if (panel) termLeave();
      await openChat(chats[0].id);
      await wait(400);
      $("compose").focus();
      const l = [], end = performance.now() + ms;
      while (performance.now() < end) {
        const t = performance.now();
        document.execCommand("insertText", false, l.length % 6 ? "a" : " ");
        await drawn();
        l.push(performance.now() - t);
        await wait(110);
      }
      $("compose").innerHTML = "";
      $("compose").dispatchEvent(new Event("input"));
      return line(l);
    };
    const term = async (one, ms) => {
      termShow(one);
      await wait(600);
      const l = [], end = performance.now() + ms;
      for (let i = 0; performance.now() < end; i++) {
        // a word nobody else writes: the one this key ends
        const key = "xyzw"[i % 4], t = performance.now();
        one.term._core._onKey.fire({ key, domEvent: null }); // as a real key: made-up events type nothing
        one.term.input(key);
        const has = () => { const b = one.term.buffer.active; for (let y = 0; y < one.term.rows; y++) { const s = b.getLine(b.baseY + y)?.translateToString(true) || ""; if (s.startsWith("> ")) return s.trimEnd().endsWith(`${i + 1}${key}`); } return false; };
        while (!has() && performance.now() - t < 3000) await wait(1);
        await drawn();
        l.push(performance.now() - t);
        await wait(110);
      }
      one.term.input("\r");
      return line(l);
    };
    const agent = (n) => openTerm("agent " + n, "/tmp", (o) => invoke("agent_start", { new: { dir: "/tmp", name: "agent " + n }, ...o }));
    const both = async (name, one) => {
      await say(name + " start");
      const b = await box(MS), t = one ? await term(one, MS) : "- - -";
      await say(`${name} end | ${b} | ${t}`);
    };
    await both("quiet");
    const one = await agent(1);
    await agent(2);
    await agent(3);
    await wait(800);
    await both("3-agents", one);
    callCan = true;
    await joinCall("https://example.com/meet", "Weekly", () => say("no call"));
    await wait(2500);
    await say("tiles " + document.querySelectorAll("#callpane .call-tile.video").length);
    await both("agents+call", one);
    await say("builds on");
    await wait(1200);
    await both("agents+call+builds", one);
    await say("done");
  } catch (e) { await say("failed " + (e.stack || e)); }
})()
"""


def agent():
    """Writes as Claude Code at work: a line that turns ten times a second,
    code now and then, and the box you type in, drawn again at each key."""
    import select, termios, tty
    fd = sys.stdin.fileno()
    tty.setraw(fd)
    out = sys.stdout.buffer
    typed, keys, n, at = "", 0, 0, 0
    builds = os.environ["BUSY_FLAG"]
    kids = []

    def draw(more=b""):
        spin = "·✢✳✶✻✽"[n % 6]
        foot = f"\x1b[38;2;215;119;87m{spin} Thinking… \x1b[38;2;153;153;153m({n // 10}s · ↓ {n * 7} tokens)\x1b[0m\r\n\x1b[2m{'─' * 90}\x1b[0m\r\n> {typed}\r\n\x1b[2m{'─' * 90}\x1b[0m\r\n  \x1b[38;2;153;153;153mshift+tab to cycle\x1b[0m"
        out.write(b"\x1b[?2026h\r\x1b[4A\x1b[J" + more + foot.encode() + b"\x1b[?2026l")
        out.flush()

    out.write(b"\r\n" * 5)
    while True:
        r, _, _ = select.select([fd], [], [], max(0, at - time.time()))
        if r:
            for c in os.read(fd, 1024).decode(errors="ignore"):
                if c == "\r":
                    typed, keys = "", 0
                elif c.isalpha():
                    keys += 1
                    typed = f"… {keys}{c}"
            draw()
        if time.time() >= at:
            at = time.time() + 0.1
            n += 1
            code = b""
            if n % 15 == 0:
                code = "".join(f"\x1b[38;2;102;217;239mlet\x1b[0m x{i} = \x1b[38;2;230;219;116m\"{n * i % 9973}\"\x1b[0m; \x1b[48;2;34;92;43m+ call(x{i}, {i})\x1b[0m\r\n" for i in range(12)).encode()
            draw(code)
            # what an agent runs, as its own child
            if os.path.exists(builds) and not kids:
                try:
                    os.mkdir(builds + ".taken")
                    for _ in range(int(os.environ["BUSY_BUILDS"])):
                        kids.append(subprocess.Popen([sys.executable, "-I", "-S", "-c", "import time\ne=time.time()+30\nwhile time.time()<e: sum(range(9999))"]))
                except FileExistsError:
                    kids = [None]


def tree(pid):
    out = [pid]
    for p in out:
        try:
            for t in os.listdir(f"/proc/{p}/task"):
                out += [int(k) for k in open(f"/proc/{p}/task/{t}/children").read().split()]
        except OSError:
            pass
    return out


def used(pid):
    """Seconds of processor of the page, and of the app itself."""
    page = app = 0.0
    for p in tree(pid):
        try:
            s = open(f"/proc/{p}/stat").read()
        except OSError:
            continue
        name, f = s[s.index("(") + 1:s.rindex(")")], s[s.rindex(")") + 2:].split()
        cpu = (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")
        if name.startswith("WebKitWeb"):
            page += cpu
        elif p == pid:
            app += cpu
    return page, app


def memory(pid):
    """Of the app and WebKit's processes, in MB (PSS)."""
    kb = 0
    for p in tree(pid):
        try:
            if p == pid or open(f"/proc/{p}/comm").read().startswith("WebKit"):
                kb += int(re.search(r"^Pss:\s+(\d+)", open(f"/proc/{p}/smaps_rollup").read(), re.M)[1])
        except (OSError, TypeError):
            pass
    return kb // 1024


def inside(a, d):
    """In the GNOME of its own: the app, and what it says."""
    shell = subprocess.Popen(["gnome-shell", "--headless", "--virtual-monitor", a.screen, "--wayland-display", "wayland-busy"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    sock = os.path.join(os.environ["XDG_RUNTIME_DIR"], "wayland-busy")
    for _ in range(100):
        if os.path.exists(sock):
            break
        time.sleep(0.1)
    env = dict(os.environ, WAYLAND_DISPLAY="wayland-busy", GDK_BACKEND="wayland", TTUYRMSH_GUI_WEB_PROBE="js:" + (open(os.environ["BUSY_PAGE"]).read() if "BUSY_PAGE" in os.environ else PAGE).replace("MS)", f"{a.ms})"))
    env.pop("DISPLAY", None)
    p = subprocess.Popen([f"{d}/bin/ttuyrmsh-gui"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    signal.signal(signal.SIGALRM, lambda *_: p.kill())
    signal.alarm(a.ms * 7 // 1000 + 45)
    at = None
    log = []
    print(f"{'':20} {'message box ms':>18} {'terminal ms':>18} {'page':>6} {'app':>6} {'MB':>5} {'gnome':>6}   (middle, 95th, worst)", flush=True)
    try:
        for l in p.stderr:
            log.append(l)
            m = re.search(r"ttuyrmsh-gui: busy (.*) at [\d.]+ s", l)
            if not m:
                continue
            w = m[1]
            if w.endswith(" start"):
                at = (time.time(), *used(p.pid), sum(used(shell.pid)))
            elif " end | " in w:
                name, box, term = w.split(" | ")
                t, page, app = time.time() - at[0], *used(p.pid)
                print(f"{name[:-4]:20} {box:>18} {term:>18} {(page - at[1]) / t * 100:5.0f}% {(app - at[2]) / t * 100:5.0f}% {memory(p.pid):5} {(sum(used(shell.pid)) - at[3]) / t * 100:5.0f}%", flush=True)
            elif w == "builds on":
                open(os.environ["BUSY_FLAG"], "w").close()
            elif w == "done":
                break
            else:
                print("  " + w, flush=True)
        else:
            print("ended early:", *log[-8:], sep="\n  ")
    finally:
        # its agents outlive it: they are ours, by their folder
        for q in tree(p.pid)[::-1]:
            try:
                os.kill(q, signal.SIGKILL)
            except OSError:
                pass
        shell.terminate()


def main():
    if "--agent" in sys.argv:
        return agent()
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=os.path.join(HERE, "..", "target", "fast", "ttuyrmsh-gui"))
    ap.add_argument("--demo", default=os.path.join(HERE, "..", "target", "fast", "examples", "demo"))
    ap.add_argument("--cpus", default="0-3", help="only these: the rest of the computer stays free")
    ap.add_argument("--builds", type=int, default=4, help="how many processes an agent's build has")
    ap.add_argument("--ms", type=int, default=4000, help="how long to type in each place")
    ap.add_argument("--env", action="append", default=[], help="NAME=value for the app")
    ap.add_argument("--screen", default="1500x900", help="the made-up screen, all of it the window's when it is another")
    ap.add_argument("--gpu", action="store_true", help="GNOME and the app draw with the real GPU, not the processor")
    ap.add_argument("--nice", type=int, default=0, help="the agents, and what they run, give way by this much")
    ap.add_argument("--inside", help=argparse.SUPPRESS)
    a = ap.parse_args()
    if a.inside:
        return inside(a, a.inside)
    d = tempfile.mkdtemp(prefix="busy")
    try:
        for x in ("bin", "run", "config", "cache", "data", "state"):
            os.mkdir(f"{d}/{x}", 0o700)
        shutil.copy(a.bin, f"{d}/bin/ttuyrmsh-gui")

        def script(name, text):
            open(f"{d}/bin/{name}", "w").write("#!/bin/sh\n" + text)
            os.chmod(f"{d}/bin/{name}", 0o755)
        me = os.path.abspath(__file__)
        script("ttuyrmsh", f'exec "{sys.executable}" "{HERE}/fakecall.py" "$@"\n')
        script("claude", "echo '[]'\n")  # never the real one: it would relink itself in these folders
        env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "TTUYRMSH", "DBUS", "WAYLAND"))}
        env.update(PATH=f"{d}/bin:" + env["PATH"], XDG_RUNTIME_DIR=f"{d}/run", XDG_CONFIG_HOME=f"{d}/config", XDG_CACHE_HOME=f"{d}/cache", XDG_DATA_HOME=f"{d}/data", XDG_STATE_HOME=f"{d}/state",
                   TTUYRMSH_CLAUDE=f"{d}/bin/claude", TTUYRMSH_CALL_EXE=f"{d}/bin/ttuyrmsh", TTUYRMSH_GUI_OFFLINE="1", TTUYRMSH_GUI_NO_NOTIFY="1", TTUYRMSH_GUI_NO_BACKFILL="1", TTUYRMSH_GUI_NO_MAIL="1",
                   TTUYRMSH_GUI_TERM_RUN=f'exec nice -n {a.nice} "{sys.executable}" -I "{me}" --agent', BUSY_FLAG=f"{d}/builds", BUSY_BUILDS=str(a.builds),
                   FAKECALL_CAMERAS="9", FAKECALL_SCREEN="1", FAKECALL_CROWD="30", FAKECALL_ROSTER="1", LIBGL_ALWAYS_SOFTWARE="1", HTTPS_PROXY="http://127.0.0.1:9")
        if a.screen != ap.get_default("screen"):
            env["TTUYRMSH_GUI_SIZE"] = a.screen
        if a.gpu:
            del env["LIBGL_ALWAYS_SOFTWARE"]
        env.update(e.split("=", 1) for e in a.env)
        if os.path.exists(a.demo):
            subprocess.run([a.demo, d], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20)
        subprocess.run(["taskset", "-c", a.cpus, "dbus-run-session", "--", sys.executable, "-I", me, "--inside", d, "--ms", str(a.ms), "--screen", a.screen], env=env, stderr=subprocess.DEVNULL, timeout=a.ms * 8 // 1000 + 70)
    finally:
        # the portal mounts a folder of its own there
        subprocess.run(["fusermount3", "-uz", f"{d}/run/doc"], stderr=subprocess.DEVNULL)
        subprocess.run(["fusermount3", "-uz", f"{d}/run/gvfs"], stderr=subprocess.DEVNULL)
        shutil.rmtree(d, ignore_errors=True)


if __name__ == "__main__":
    main()
