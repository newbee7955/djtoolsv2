"""Packaged remote-assist consent test. Windows 96 DPI, Pillow and Node 24.

Run from the v2 root with PYTHONPATH=build/pydeps. Only a disposable profile,
a separate desktop, 127.0.0.1 and signed synthetic Android 0.13 signaling.
No offer, media, system input simulation, clipboard access or desktop captures.
"""

import argparse
import base64
import ctypes as c
import hashlib
import json
import os
import secrets
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFont
from run import B, H, P, demo, expect, fn, k, u, w, wait, waitproc
from tabs import box, children, parent, pid, ping, point, shot, showing

PROMPT = "豆角 · 远程协助请求"
INDICATOR = "豆角 · 正在共享屏幕"
POST_CLOSE = 0x10


def fixture_config(root, profile, port):
    """Write only the test endpoint. The controller generates its own fresh seed."""

    class Blob(c.Structure):
        _fields_ = [("length", w.DWORD), ("data", P)]

    def blob(buf):
        return Blob(len(buf), c.cast(c.c_char_p(buf), P))

    assert root == Path(os.environ["LOCALAPPDATA"]) / "Doujiao2" / "profiles" / profile
    assert profile.startswith("perf-") and root.parents[2].name.startswith("djbench-")
    config = json.dumps({"url": f"ws://127.0.0.1:{port}/v1/signal"}).encode()
    entropy = b"Doujiao2/native-settings/v1"
    protect = fn(c.WinDLL("crypt32"), "CryptProtectData", B, P, P, P, P, P, w.DWORD, P)
    out = Blob()
    expect(
        protect(
            c.byref(blob(config)),
            None,
            c.byref(blob(entropy)),
            None,
            None,
            1,
            c.byref(out),
        )
    )
    try:
        target = root / "remote-assist" / "device.dat"
        target.parent.mkdir(exist_ok=True)
        with target.open("xb") as f:
            f.write(c.string_at(out.data, out.length))
    finally:
        fn(k, "LocalFree", P, P)(out.data)


def signer(**data):
    return subprocess.check_output(
        ["node", str(Path(__file__).with_suffix(".cjs").resolve(strict=True))],
        input=json.dumps(data).encode(),
        timeout=8,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )


class Signal:
    def __init__(self, stream):
        self.stream = stream
        stream.settimeout(8)
        self.file = stream.makefile("rb")
        assert self.file.readline(2048).startswith(b"GET /v1/signal HTTP/1.1")
        headers = {}
        for _ in range(32):
            line = self.file.readline(2048).strip()
            if not line:
                break
            name, value = line.split(b":", 1)
            headers[name.lower()] = value.strip()
        key = headers[b"sec-websocket-key"] + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        accept = base64.b64encode(hashlib.sha1(key).digest())
        stream.sendall(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
            b"Connection: Upgrade\r\nSec-WebSocket-Accept: " + accept + b"\r\n\r\n"
        )
        challenge = secrets.token_hex(32)
        self.server("challenge", challenge=challenge)
        msg = self.recv()
        assert msg["type"] == "register" and msg["payload"]["challenge"] == challenge
        self.key = msg["payload"]["publicKey"]
        signer(verify=msg, publicKey=self.key)
        self.device = msg["from"]
        self.server("registered", deviceCode=self.device)

    def send(self, raw):
        n = len(raw)
        header = bytes([0x81, n]) if n < 126 else struct.pack("!BBH", 0x81, 126, n)
        self.stream.sendall(header + raw)

    def server(self, kind, **payload):
        self.send(
            json.dumps(
                {
                    "v": 1,
                    "from": "server",
                    "type": kind,
                    "timestamp": time.time_ns() // 1000000,
                    "payload": payload,
                }
            ).encode()
        )

    def recv(self):
        while True:
            op, n = self.file.read(2)
            assert op == 0x81 and n & 128
            n &= 127
            assert n != 127
            if n == 126:
                n = int.from_bytes(self.file.read(2), "big")
            mask = self.file.read(4)
            msg = json.loads(
                bytes(b ^ mask[i % 4] for i, b in enumerate(self.file.read(n)))
            )
            if msg["type"] != "ping":
                return msg
            self.server("pong")

    def request(self, code=""):
        raw = signer(to=self.device, code=code)
        self.sent = json.loads(raw)
        self.send(raw)

    def response(self, kind="session-response"):
        reply = self.recv()
        assert reply["type"] == kind, reply["type"]
        assert reply["from"] == self.device and reply["to"] == self.sent["from"]
        signer(verify=reply, publicKey=self.key)
        data = reply["payload"]
        assert (
            data["sessionId"] == self.sent["payload"]["sessionId"]
            and "transport" not in data
        )
        return data


def temporary_code(frame):
    """Read six large digits in the fixture's own 96 DPI invitation card only."""
    left = (frame.width - 960) // 2 + 14
    crop = frame.crop((left, 222, left + 105, 295)).convert("L")
    ink = crop.point(lambda x: 255 if x < 145 else 0)

    def segments(flags):
        start = None
        for i, on in enumerate([*flags, False]):
            if on and start is None:
                start = i
            if not on and start is not None:
                yield start, i
                start = None

    def normalized(im):
        return im.crop(im.getbbox()).resize((16, 24))

    font = ImageFont.truetype("msyhbd.ttc", 24)
    models = {}
    for digit in "0123456789":
        glyph = Image.new("L", (32, 40))
        ImageDraw.Draw(glyph).text((0, 0), digit, font=font, fill=255)
        models[digit] = normalized(glyph)

    def distance(a, b):
        return sum(i * n for i, n in enumerate(ImageChops.difference(a, b).histogram()))

    for y, end in segments(ink.getprojection()[1]):
        if not 16 <= end - y <= 23:
            continue
        line = ink.crop((0, y, ink.width, end))
        spans = list(segments(line.getprojection()[0]))
        if len(spans) != 6:
            continue
        digits = []
        for x, right in spans:
            sample = normalized(line.crop((x, 0, right, line.height)))
            digits.append(min(models, key=lambda d: distance(models[d], sample)))
        return "".join(digits)
    raise AssertionError("missing temporary pairing digits in isolated test card")


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96
    assert u.GetSystemMetrics(80) == 1, "button positions assume one test monitor"
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1360, 830, 0x14))
    if options.upgrade:
        assert (
            waitproc(
                start("--upgrade", str(options.upgrade.resolve(strict=True))).hp, 60000
            )
            == 0
        )
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.8)
    state = json.loads((root / "native-v1/apps.json").read_bytes())
    version = state["remote-assist"]["current"]["version"]
    pinned = version in ("2.10.2", "2.10.3", "2.10.4")
    compact = pinned or version in ("2.9.2", "2.10.0", "2.10.1")
    assert compact or version in ("2.8.2", "2.9.0")

    def pane():
        return next(
            (
                h
                for name, h in children(main).items()
                if "远程协助" in name and parent(h) == main and showing(h)
            ),
            None,
        )

    def snap(h, name):
        time.sleep(0.55)
        ping(h)
        before = time.time_ns()
        shot(h, name)
        assert (screens / (name + ".png")).stat().st_mtime_ns >= before - 100000000
        print(name, box(h), flush=True)

    def visible(name):
        matches = []

        def collect(h, _):
            if pid(h) == pid(view) and showing(h):
                label = c.create_unicode_buffer(128)
                u.GetWindowTextW(h, label, len(label))
                if label.value == name:
                    matches.append(h)
            return True

        u.EnumWindows(c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)(collect), 0)
        assert len(matches) <= 1, "duplicate popup"
        return next(iter(matches), None)

    def top(name):
        wait(lambda: visible(name), name, 9)
        h = visible(name)
        style = fn(u, "GetWindowLongW", c.c_long, H, c.c_int)
        wait(lambda: style(h, -20) & 8, "missing topmost style", 3)
        return h

    with socket.socket() as server:
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        server.settimeout(9)
        fixture_config(root, profile, server.getsockname()[1])
        start("--open", "remote-assist")
        wait(pane, "remote-assist view", 40)
        view = pane()
        snap(view, "offline")
        with Image.open(screens / "offline.png") as im:
            ink = [
                (x, y)
                for y in range(65, 320)
                for x in range(im.width)
                for r, g, b in [im.getpixel((x, y))[:3]]
                if g > r + 45 and g > b + 12
            ]
            assert len(ink) > 800, "missing online button"
            point(view, *(sum(p[i] for p in ink) // len(ink) for i in (0, 1)))
        client, peer = server.accept()
        assert peer[0] == "127.0.0.1"
        with client:
            signal = Signal(client)
            with signal.file:
                snap(view, "online")
                expect(resize(main, 0, 0, 0, 712, 820, 0x14))
                time.sleep(0.25)
                # The default host min-width can leave just enough for two cards.
                # Constrain this disposable plugin HWND to exercise its wrap point.
                expect(resize(view, 0, 0, 0, 570, 729, 0x16))
                snap(view, "narrow")
                expect(resize(main, 0, 0, 0, 1360, 830, 0x14))
                start("--open", "dev-toys")
                wait(
                    lambda: (
                        not showing(view)
                        and any(
                            showing(h) and h != view for h in children(main).values()
                        )
                    ),
                    "switch away from assist",
                )
                signal.request()
                prompt = top(PROMPT)
                snap(prompt, "incoming")
                assert not showing(view) and not visible(INDICATOR)
                expect(u.PostMessageW(prompt, POST_CLOSE, 0, 0))
                denied = signal.response()
                assert (
                    denied["accepted"] is False and denied["reason"] == "request-denied"
                )
                signal.response("disconnect")
                wait(lambda: not visible(PROMPT), "stale popup")
                assert not showing(view) and not visible(INDICATOR)
                print(
                    "Hidden assist tab, independent topmost prompt and signed X rejection PASS",
                    flush=True,
                )
                if options.expire:
                    signal.request()
                    top(PROMPT)
                    then = time.monotonic()
                    client.settimeout(52)
                    try:
                        signal.response("disconnect")
                    finally:
                        client.settimeout(8)
                    assert 41 < time.monotonic() - then < 50
                    wait(lambda: not visible(PROMPT), "expired popup")
                    assert not showing(view) and not visible(INDICATOR)
                    print("Expired request dismissed without sharing PASS", flush=True)
                code = ""
                if options.paired:
                    with Image.open(screens / "online.png") as im:
                        code = temporary_code(im)
                show = fn(u, "ShowWindowAsync", B, H, c.c_int)
                if options.hide:
                    expect(show(main, 0))
                    wait(lambda: not showing(main), "hide fixture host")
                time.sleep(0.8)
                ping(view)
                signal.request(code)
                prompt = top(PROMPT)
                assert not options.hide or not showing(main)
                snap(prompt, "paired" if code else "review")
                if code:
                    point(prompt, *((322, 302) if compact else (295, 242)))
                else:
                    point(prompt, 90, 245 if compact else 280)
                    snap(prompt, "reviewed")
                    point(prompt, 423, 303 if compact else 323)
                allowed = signal.response()
                assert allowed["accepted"] is True and allowed["permission"] == "view"
                assert not showing(view) and not visible(PROMPT)
                bar = top(INDICATOR)
                snap(bar, "indicator")
                if pinned:
                    rect = w.RECT()
                    expect(u.GetWindowRect(bar, c.byref(rect)))
                    assert 0 <= rect.top <= 10 and box(bar)[1] <= 48, box(bar)
                    assert box(bar)[0] < 320
                    point(bar, box(bar)[0] - 95, box(bar)[1] // 2)
                    wait(lambda: box(bar)[0] >= 400, "expand indicator")
                    snap(bar, "indicator-details")
                    assert top(INDICATOR) == bar
                expect(u.PostMessageW(bar, POST_CLOSE, 0, 0))
                wait(lambda: not visible(INDICATOR), "stale sharing indicator")
                signal.response("disconnect")
                assert not options.hide or not showing(main)
                if options.hide:
                    expect(show(main, 4))
                    print("Hidden host PASS", flush=True)
                print(
                    "Signed view-only approval, visible indicator and disconnect PASS",
                    flush=True,
                )
                # A reused window must reset the previous approval and review.
                signal.request()
                retry = top(PROMPT)
                snap(retry, "retry")
                assert not visible(INDICATOR)
                point(retry, *((43, 303) if compact else (465, 323)))
                denied = signal.response()
                assert (
                    denied["accepted"] is False and denied["reason"] == "request-denied"
                )
                signal.response("disconnect")
                wait(lambda: not visible(PROMPT), "retry popup")
                print(
                    "New unpaired visit, no retained permissions and explicit denial PASS",
                    flush=True,
                )
                signal.request()
                retry = top(PROMPT)
                time.sleep(0.5)
                point(retry, 95, 245 if compact else 280)
                time.sleep(0.35)
                point(retry, 418, 303 if compact else 324)
                repeated = signal.response()
                assert repeated["accepted"] is True and repeated["permission"] == "view"
                bar = top(INDICATOR)
                snap(bar, "indicator-reused")
                if pinned:
                    width, height = box(bar)
                    assert width < 320 and height <= 48
                    point(bar, width - 38, height // 2)
                else:
                    point(bar, *((430, 40) if compact else (535, 56)))
                signal.response("disconnect")
                wait(
                    lambda: not visible(INDICATOR),
                    "indicator stayed visible after Stop",
                )
                print(
                    "Second manual view-only session and immediate Stop button PASS",
                    flush=True,
                )
    expect(u.PostMessageW(view, POST_CLOSE, 0, 0))
    wait(lambda: not u.IsWindow(view), "close assist after signaling stops", 12)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--upgrade", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument(
        "--hide", action="store_true", help="hide the host before approval"
    )
    parser.add_argument(
        "--expire", action="store_true", help="also wait for a real 45 s expiration"
    )
    parser.add_argument(
        "--paired",
        action="store_true",
        help="verify the paired control-to-view downgrade",
    )
    options = parser.parse_args()
    options.screens.mkdir(parents=True, exist_ok=True)
    sys.argv[:] = [
        sys.argv[0],
        str(options.core),
        "--screens",
        str(options.screens.resolve()),
    ]
    demo(
        options.core.resolve(strict=True),
        [],
        options.screens.resolve(),
        scenario,
        ("--center",),
    )
