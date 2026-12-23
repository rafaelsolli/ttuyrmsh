#!/usr/bin/env python3
"""A made-up call for the TUI's and the GUI's call panes: it speaks like
`ttuyrmsh call --meeting <link> --events` (JSON lines out, words in) with
nobody real in it and nothing sent anywhere. Ana sends a moving picture,
Bia shares a "screen", Caio only listens, Mia waits in the lobby.

    TTUYRMSH_CALL_EXE=bench/fakecall.py python3 -I bench/tuishot.py --out x.png --keys "<A-j>" --wait 3
"""
import base64, io, json, select, sys, time

from PIL import Image, ImageDraw

if "--help" in sys.argv:
    print("--meeting --events --video --camera --camera-off")
    sys.exit(0)


def say(**v):
    sys.stdout.write(json.dumps(v) + "\n")
    sys.stdout.flush()


def picture(line, w, h, t, a, b, text):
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
state = {"muted": True, "camera": False, "screen": False, "lobby": ["Mia Reis"]}
for s in ("joining", "connecting the media", "in the lobby", "in the meeting"):
    say(type="step", text=s)
    time.sleep(0.1)
say(type="people", people=people)
say(type="lobby", names=state["lobby"])
t0 = time.time()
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
        elif word in ("camera", "screen"):
            state[word] = not state[word]
            say(type=word, on=state[word])
        elif word == "admit" and state["lobby"]:
            say(type="step", text="letting Mia Reis in")
            state["lobby"] = []
            people.append({"mri": "8:orgid:mia", "name": "Mia Reis", "line": None, "screen": None})
            say(type="lobby", names=[])
            say(type="people", people=people)
    t = time.time() - t0
    picture("3", 480, 270, t, (40, 70, 120), (90, 40, 110), "Ana")
    if int(t * 8) % 2 == 0:
        picture("7", 800, 450, t / 3, (230, 230, 235), (200, 210, 230), "Bia's screen")
    if state["camera"]:
        picture("me", 480, 270, -t, (30, 90, 60), (20, 40, 30), "you")
    if state["screen"]:
        picture("screen", 800, 450, t / 2, (60, 60, 60), (20, 20, 20), "your screen")
