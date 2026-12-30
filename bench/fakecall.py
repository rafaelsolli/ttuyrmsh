#!/usr/bin/env python3
"""A made-up call for the TUI's and the GUI's call panes: it speaks like
`ttuyrmsh call --meeting <link> --events` (JSON lines out, words in) with
nobody real in it and nothing sent anywhere. Ana sends a moving picture,
Bia shares a "screen", Caio only listens, Mia waits in the lobby.
With --to or --ring, a 1:1 call instead (TTUYRMSH_FAKE_RING=Ana makes
the TUI ring).
FAKECALL_CAMERAS=9: that many people with cameras instead (nine come in
at most, as in a real one), no screen. With it, to weigh a busy meeting:
FAKECALL_SCREEN=1 the first one shares a screen as big as a real one's,
FAKECALL_CROWD=90 as many more people without a camera, FAKECALL_ROSTER=1
someone's microphone goes on or off every second, and who speaks changes
four times a second. FAKECALL_GRAIN=40 gives the cameras a texture, as heavy
as real ones.

    TTUYRMSH_CALL_EXE=bench/fakecall.py python3 -I bench/tuishot.py --out x.png --keys "<A-j>" --wait 3
"""
import base64, io, json, os, select, sys, time

from PIL import Image, ImageDraw

if "--help" in sys.argv:
    print("--meeting --to --ring --events --video --camera --camera-off")
    sys.exit(0)


def say(**v):
    v["at"] = time.time() * 1000  # when it was said: how late the page hears it
    sys.stdout.write(json.dumps(v) + "\n")
    sys.stdout.flush()


had = {"microphone": "", "speaker": "", "webcam": "Webcam"}


def devices(word):
    """What there is to call with, and the picks of it."""
    what, _, which = word.partition(" ")
    if what in had:
        had[what] = which
    elif word == "devices":
        of = lambda *names: [{"id": n, "name": n} for n in names]
        say(type="devices", microphone=had["microphone"], speaker=had["speaker"], camera=had["webcam"], picker=True, screens=[], windows=[],
            microphones=[{"id": "", "name": "Built-in"}] + of("Built-in", "Headset"), speakers=[{"id": "", "name": "Speakers"}] + of("Speakers", "Headset"), cameras=of("Webcam", "USB Camera"))
    else:
        return False
    return True


# cameras with a texture, as heavy as real ones (40: some 23 KB at 480 wide)
grain = int(os.environ.get("FAKECALL_GRAIN", 0))
grained = {}  # (line, how wide, which) -> its JPEG
sizes = None  # how wide each line is shown, once the page says


def shown(line, w):
    return w if sizes is None else min(w, sizes.get(line, 0))


def picture(line, w, h, t, a, b, text):
    w, h = shown(line, w), max(2, h * shown(line, w) // w)
    if not w:
        return
    if grain:
        # some made before, one after the other: noise drawn each time would
        # be most of what is measured
        k = (line, w, int(t * 5) % 6)
        if k not in grained:
            noise = Image.effect_noise((w // 3 + 1, h // 3 + 1), grain).resize((w, h), Image.BICUBIC)
            img = Image.composite(Image.new("RGB", (w, h), a), Image.new("RGB", (w, h), (225, 205, 185)), noise)
            ImageDraw.Draw(img).text((12, h - 30), text, fill=(255, 255, 255))
            out = io.BytesIO()
            img.save(out, "JPEG", quality=70)
            grained[k] = base64.b64encode(out.getvalue()).decode()
        return say(type="picture", line=line, jpeg=grained[k])
    img = Image.new("RGB", (w, h), a)
    d = ImageDraw.Draw(img)
    for i in range(0, h, 6):
        d.rectangle([0, i, w, i + 2], fill=tuple(int(x + (y - x) * i / h) for x, y in zip(a, b)))
    x = int((w - w // 4) * (0.5 + 0.5 * __import__("math").sin(t)))
    d.ellipse([x, h // 4, x + w // 4, h // 4 + w // 4], fill=(240, 200, 120))
    d.text((12, h - 30), text, fill=(255, 255, 255))
    out = io.BytesIO()
    img.save(out, "JPEG", quality=70)
    say(type="picture", line=line, jpeg=base64.b64encode(out.getvalue()).decode())


people = [
    {"mri": "8:orgid:ana", "name": "Ana Souza", "line": "3", "screen": None},
    {"mri": "8:orgid:bia", "name": "Bia Lima", "line": None, "screen": "7"},
    {"mri": "8:orgid:caio", "name": "Caio Prado", "line": None, "screen": None},
]
crowd = int(os.environ.get("FAKECALL_CAMERAS", 0))
desk = []
if crowd and os.environ.get("FAKECALL_SCREEN"):
    # a page of small text that scrolls: as heavy as a real screen's JPEG
    for k in range(4):
        img = Image.new("RGB", (1600, 900), (250, 250, 250))
        d = ImageDraw.Draw(img)
        for y in range(0, 900, 14):
            d.text((20, y), " ".join(f"{(y * 7 + x * 13 + k * 14) % 9973:04d}" for x in range(50)), fill=(40, 40, 60))
        desk.append(img)
desks = {}  # (which, how wide) -> its JPEG


def desk_at(k, w):
    if (k, w) not in desks:
        out = io.BytesIO()
        desk[k].resize((w, w * 9 // 16)).save(out, "JPEG", quality=70)
        desks[k, w] = base64.b64encode(out.getvalue()).decode()
    return desks[k, w]


if crowd:
    names = ["Ana Souza", "Bia Lima", "Caio Prado", "Davi Reis", "Eva Nunes", "Fábio Melo", "Gil Rocha", "Helena Dias", "Igor Paz", "Júlia Sá", "Léo Braga", "Nina Alves"]
    people = [{"mri": f"8:orgid:p{i}", "name": names[i % 12], "camera": True, "line": str(i + 2) if i < 9 else None, "screen": None} for i in range(crowd)]
    if desk:
        people[0]["screen"] = "20"
    people += [{"mri": f"8:orgid:q{i}", "name": f"Pessoa {i}", "camera": False, "line": None, "screen": None, "muted": True} for i in range(int(os.environ.get("FAKECALL_CROWD", 0)))]
if "--to" in sys.argv or "--ring" in sys.argv:
    # a 1:1: it rings (there, or here till "answer"), then they talk;
    # the other one's camera comes on by itself, ours when asked
    word = ""
    if "--ring" in sys.argv:
        sys.stdin.readline()  # who calls, as the push said
        say(type="step", text="ringing")
        while word not in ("answer", "decline"):
            word = sys.stdin.readline().strip()
            if not word:
                sys.exit(0)
        if word == "decline":
            say(type="ended", why="declined")
            sys.exit(0)
        say(type="step", text="answering")
    else:
        say(type="step", text="calling")
        time.sleep(0.5)
        say(type="step", text="ringing")
    time.sleep(1)
    say(type="step", text="in the call")
    muted, camera, t0 = False, False, time.time()
    ana = {**people[0], "camera": True, "line": "1"}
    say(type="people", people=[ana])
    while True:
        if select.select([sys.stdin], [], [], 0.125)[0]:
            word = sys.stdin.readline().strip()
            if word in ("", "hangup"):
                break
            if word == "mute":
                muted = not muted
                say(type="muted", muted=muted)
            elif word == "camera":
                camera = not camera
                say(type="camera", on=camera)
            else:
                devices(word)
        t = time.time() - t0
        picture("1", 480, 270, t, (40, 70, 120), (90, 40, 110), "Ana")
        if camera:
            picture("me", 480, 270, -t, (30, 90, 60), (20, 40, 30), "you")
    say(type="ended", why="hung up")
    sys.exit(0)
state = {"muted": True, "camera": False, "screen": False, "lobby": ["Mia Reis"]}
for s in ("joining", "connecting the media", "in the lobby", "in the meeting"):
    say(type="step", text=s)
    time.sleep(0.1)
say(type="people", people=people)
say(type="lobby", names=state["lobby"])
t0 = time.time()
beat = 0
light = False
while True:
    r, _, _ = select.select([sys.stdin], [], [], 0.125)
    if r:
        word = sys.stdin.readline().strip()
        if word in ("", "hangup"):
            say(type="ended", why="hung up")
            break
        if word == "mute":
            state["muted"] = not state["muted"]
            say(type="muted", muted=state["muted"])
        elif word in ("sound", "hand"):
            state[word] = not state.get(word, word == "sound")
            say(type=word, **{"on" if word == "sound" else "up": state[word]})
        elif word.startswith("react "):
            say(type="reaction", who="me", name=word[6:])
        elif word.startswith("mute-person "):
            for p in people:
                p["muted"] = p.get("muted") or p["mri"] == word[12:]
            say(type="people", people=people)
        elif word in ("camera", "screen"):
            state[word] = not state[word]
            say(type=word, on=state[word])
        elif word.startswith("look ") and crowd:
            # who is looked at gets a line, the last one's if none is free
            who = next((p for p in people if p["mri"] == word[5:]), None)
            if who and not who["line"]:
                last = [p for p in people if p["line"]][-1]
                who["line"], last["line"] = last["line"], None
                say(type="people", people=people)
        elif word.startswith("share "):
            state["screen"] = True
            say(type="screen", on=True)
        elif devices(word):
            pass
        elif word.split(" ")[0] == "sizes":
            sizes = {l: int(w) for l, w in (s.split("=") for s in word.split()[1:])}
        elif word.startswith("light "):
            light = word == "light on"
        elif word == "admit" and state["lobby"]:
            say(type="step", text="letting Mia Reis in")
            state["lobby"] = []
            people.append({"mri": "8:orgid:mia", "name": "Mia Reis", "line": None, "screen": None})
            say(type="lobby", names=[])
            say(type="people", people=people)
    t = time.time() - t0
    if crowd:
        beat += 1
        if desk and shown("20", 1600) and (beat % 4 == 1 if light else beat % 2):
            say(type="picture", line="20", jpeg=desk_at(beat // 2 % 4, shown("20", 1600)))
        if os.environ.get("FAKECALL_ROSTER"):
            if beat % 2:
                say(type="speaking", who=[people[beat // 2 % len(people)]["mri"]])
            if beat % 8 == 0:
                people[-1]["muted"] = not people[-1].get("muted")
                say(type="people", people=people)
        for i, p in enumerate(people):
            if p["line"] and not (light and (beat + i) % 3):
                picture(p["line"], 360, 202, t + i, (40 + i * 18, 70, 150 - i * 10), (90, 40 + i * 14, 110), p["name"])
        if state["camera"]:
            picture("me", 480, 270, -t, (30, 90, 60), (20, 40, 30), "you")
        continue
    picture("3", 480, 270, t, (40, 70, 120), (90, 40, 110), "Ana")
    if int(t * 8) % 2 == 0:
        picture("7", 800, 450, t / 3, (230, 230, 235), (200, 210, 230), "Bia's screen")
    if state["camera"]:
        picture("me", 480, 270, -t, (30, 90, 60), (20, 40, 30), "you")
    if state["screen"]:
        picture("screen", 800, 450, t / 2, (60, 60, 60), (20, 20, 20), "your screen")
