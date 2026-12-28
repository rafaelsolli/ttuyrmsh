#!/usr/bin/env python3
"""Runs a command on a sound system of its own (PipeWire, two made-up
microphones and two made-up speakers), so tests that pick devices never
touch the computer's sound.

    python3 -I bench/sound.py cargo test --profile fast -p ttuyrmsh-call -- --ignored sound_devices
"""
import os
import subprocess
import sys
import tempfile
import time


def node(name, kind):
    return (f'{{ factory = adapter args = {{ factory.name = support.null-audio-sink node.name = "{name}" node.description = "{name}" '
            f'media.class = "{kind}" audio.position = [ FL FR ] object.linger = true }} }}')


def main():
    with tempfile.TemporaryDirectory(prefix="snd") as d:
        for sub in ("run", "config/pipewire/pipewire.conf.d", "config/wireplumber/wireplumber.conf.d", "state"):
            os.makedirs(f"{d}/{sub}", mode=0o700)
        nodes = [node("Mic A", "Audio/Source/Virtual"), node("Mic B", "Audio/Source/Virtual"), node("Out A", "Audio/Sink"), node("Out B", "Audio/Sink")]
        with open(f"{d}/config/pipewire/pipewire.conf.d/fake.conf", "w") as f:
            f.write("context.objects = [\n" + "\n".join(nodes) + "\n]\n")
        # no real hardware: this one must not take it from the desktop's
        off = ["hardware.audio", "hardware.bluetooth", "hardware.video-capture", "monitor.alsa", "monitor.alsa-midi", "monitor.bluez", "monitor.v4l2", "monitor.libcamera", "support.reserve-device", "support.portal-permissionstore", "support.logind"]
        with open(f"{d}/config/wireplumber/wireplumber.conf.d/fake.conf", "w") as f:
            f.write("wireplumber.profiles = { main = {\n" + "\n".join(f"{x} = disabled" for x in off) + "\n} }\n")
        fake = dict(XDG_RUNTIME_DIR=f"{d}/run", XDG_CONFIG_HOME=f"{d}/config", XDG_STATE_HOME=f"{d}/state", DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent")
        env = {k: v for k, v in os.environ.items() if not k.startswith(("PIPEWIRE", "PULSE", "WIREPLUMBER"))} | fake
        up = []
        try:
            for program in ("pipewire", "wireplumber", "pipewire-pulse"):
                up.append(subprocess.Popen([program], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
                time.sleep(1)
            return subprocess.call(sys.argv[1:], env=env | {"PULSE_SERVER": f"unix:{d}/run/pulse/native"})
        finally:
            for p in reversed(up):
                p.terminate()
                p.wait(timeout=10)


if __name__ == "__main__":
    sys.exit(main())
