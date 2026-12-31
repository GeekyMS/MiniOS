#!/usr/bin/env python3
"""Records the PC booting MiniOS into its shell, as a GIF (D136).

    python3 kernel/record-boot.py <new folder>

Builds the release PC kernel and loader, boots them in QEMU with no window,
types a few commands on the PC's keyboard, and saves pictures of QEMU's
screen as it goes. ffmpeg turns them into <new folder>/boot.gif. Copy that
to docs/media/boot.gif to update the README.

The folder must not exist yet; it is created and left in place, pictures
included. Nothing is deleted. Needs only Python's standard library, QEMU
and ffmpeg.
"""

import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PROMPT = "minios> "
COMMANDS = ["help", "ls card:", "cat card:DOCS/NOTE.TXT", "ps"]
# Pictures per second while recording, and the GIF's own rate.
RATE = 10
# QEMU's PS/2 key names for the characters the commands use.
KEYS = {" ": "spc", ":": "shift-semicolon", "/": "slash", ".": "dot", "\r": "ret"}
TIMEOUT = 60
# Rows of letters (16 pixels each) the GIF keeps: the boot messages and the
# commands above take 37.
ROWS = 38


def run(*args, **kw):
    subprocess.run(args, check=True, cwd=ROOT, **kw)


def build(out):
    target = os.path.join(ROOT, "target")
    run("cargo", "build", "-q", "--locked", "--release", "-p", "kernel",
        "--target", "x86_64-unknown-none")
    kernel = os.path.join(target, "x86_64-unknown-none/release/kernel")
    env = dict(os.environ, MINIOS_KERNEL=kernel)
    run("cargo", "build", "-q", "--locked", "--release", "-p", "loader",
        "--target", "x86_64-unknown-uefi", env=env)
    loader = os.path.join(target, "x86_64-unknown-uefi/release/loader.efi")
    disk = os.path.join(out, "disk.img")
    run("cargo", "run", "-q", "--locked", "-p", "minios-fat", "--features", "make",
        "--bin", "make-pc-disk", "--", loader, disk)
    return disk


def firmware():
    qemu = shutil.which("qemu-system-x86_64")
    if qemu is None:
        sys.exit("qemu-system-x86_64 not found")
    return os.path.join(os.path.dirname(os.path.realpath(qemu)),
                        "../share/qemu/edk2-x86_64-code.fd")


class Pc:
    def __init__(self, disk, out):
        # WHY: socket paths have a short length limit, and QEMU's monitor
        # cuts a file name at its first blank; the project's folder has one.
        self.short = tempfile.mkdtemp(prefix="minios-rec-")
        self.monitor_path = os.path.join(self.short, "monitor")
        self.serial = os.path.join(out, "serial.log")
        self.qemu = subprocess.Popen(
            ["qemu-system-x86_64", "-M", "q35", "-cpu", "max", "-m", "1G",
             "-display", "none", "-net", "none", "-no-reboot",
             "-monitor", f"unix:{self.monitor_path},server=on,wait=off",
             "-serial", f"file:{self.serial}",
             "-device", "intel-iommu,intremap=on,eim=off",
             "-drive", f"if=pflash,format=raw,readonly=on,file={firmware()}",
             "-drive", f"format=raw,snapshot=on,file={disk}"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        start = time.monotonic()
        while True:
            try:
                self.monitor = socket.socket(socket.AF_UNIX)
                self.monitor.connect(self.monitor_path)
                break
            except OSError:
                self.monitor.close()
                if time.monotonic() - start > TIMEOUT:
                    self.stop()
                    sys.exit("QEMU's monitor never opened")
                time.sleep(0.1)
        self.monitor.setblocking(False)
        self.frames = []

    def command(self, line):
        self.monitor.sendall(line.encode() + b"\n")
        try:
            while self.monitor.recv(65536):
                pass
        except BlockingIOError:
            pass

    def output(self):
        try:
            with open(self.serial, "rb") as f:
                return f.read().decode("utf-8", "replace")
        except FileNotFoundError:
            return ""

    def picture(self, out):
        """Saves one picture of the screen and remembers when it was taken."""
        name = os.path.join(self.short, f"{len(self.frames):05}.ppm")
        self.command(f"screendump {name}")
        self.frames.append((name, time.monotonic()))

    def record_until(self, out, done, limit=TIMEOUT):
        start = time.monotonic()
        while not done():
            if self.qemu.poll() is not None:
                sys.exit("QEMU ended early; serial output in " + self.serial)
            if time.monotonic() - start > limit:
                self.stop()
                sys.exit("timed out; serial output in " + self.serial)
            self.picture(out)
            time.sleep(1 / RATE)

    def record_for(self, out, seconds):
        end = time.monotonic() + seconds
        self.record_until(out, lambda: time.monotonic() >= end)

    def type_line(self, out, text):
        for c in text + "\r":
            key = KEYS.get(c)
            if key is None:
                key = f"shift-{c.lower()}" if c.isupper() else c
            self.command(f"sendkey {key}")
            # A typist's pace, and a picture after each key.
            self.record_for(out, 0.08)

    def stop(self):
        if self.qemu.poll() is None:
            self.qemu.terminate()
            try:
                self.qemu.wait(10)
            except subprocess.TimeoutExpired:
                self.qemu.kill()
                self.qemu.wait()


def size(ppm):
    """The width and height in a PPM picture's header."""
    with open(ppm, "rb") as f:
        fields = f.read(32).split()
    return fields[1], fields[2]


def make_gif(pc, out):
    # Pictures are moved into the output folder, then listed with how long
    # each stayed on screen, so the GIF keeps real time.
    pictures = os.path.join(out, "pictures")
    os.mkdir(pictures)
    saved = []
    for name, at in pc.frames:
        if os.path.exists(name) and os.path.getsize(name) > 0:
            moved = os.path.join(pictures, os.path.basename(name))
            shutil.move(name, moved)
            saved.append((moved, at))
    if not saved:
        sys.exit("no pictures were saved")
    # WHY: before the firmware sets up the screen, QEMU shows a smaller
    # placeholder; ffmpeg would shrink every picture to the first one's size.
    # Only pictures at the kernel's screen size are kept.
    screen = size(saved[-1][0])
    kept = [(name, at) for name, at in saved if size(name) == screen]
    listing = os.path.join(out, "pictures.txt")
    with open(listing, "w") as f:
        for (name, at), nxt in zip(kept, kept[1:] + [(None, kept[-1][1] + 3)]):
            f.write(f"file '{name}'\nduration {max(nxt[1] - at, 0.01):.3f}\n")
        f.write(f"file '{kept[-1][0]}'\n")
    gif = os.path.join(out, "boot.gif")
    # The session fills the screen's top rows only: crop to them, at full
    # size so letters stay sharp. One palette for the whole GIF.
    filters = (f"fps={RATE},crop=iw:{ROWS * 16}:0:0,split[a][b];"
               "[a]palettegen=max_colors=16:stats_mode=full[p];"
               "[b][p]paletteuse=dither=none")
    subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "concat", "-safe", "0",
                    "-i", listing, "-filter_complex", filters, "-loop", "0", gif],
                   check=True)
    return gif


def main():
    if len(sys.argv) != 2:
        sys.exit(f"usage: {sys.argv[0]} <new folder>")
    out = os.path.abspath(sys.argv[1])
    if os.path.exists(out):
        sys.exit(f"{out} already exists; give a new folder")
    if shutil.which("ffmpeg") is None:
        sys.exit("ffmpeg not found (brew install ffmpeg)")
    os.makedirs(out)
    disk = build(out)
    pc = Pc(disk, out)
    try:
        pc.record_until(out, lambda: PROMPT in pc.output())
        pc.record_for(out, 1.5)
        for line in COMMANDS:
            before = pc.output().count(PROMPT)
            pc.type_line(out, line)
            pc.record_until(out, lambda: pc.output().count(PROMPT) > before)
            pc.record_for(out, 2)
    finally:
        pc.stop()
    gif = make_gif(pc, out)
    print(f"{gif}: {os.path.getsize(gif) // 1024} KB, {len(pc.frames)} pictures")
    print(f"QEMU's temporary socket folder, safe to remove: {pc.short}")


if __name__ == "__main__":
    main()
