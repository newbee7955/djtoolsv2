"""A signed desktop viewer, localhost-only test peer, synthetic frames, no capture or input injection."""

import argparse
import ctypes as c
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit

from assist282 import fixture_config
from run import B, H, demo, expect, fn, u, w, wait, waitproc
from tabs import box, capture, children, parent, pid, ping, point, shot, showing, type_in

TITLE = "豆角 · 远程桌面"
get_rect = fn(u, "GetWindowRect", B, H, c.POINTER(w.RECT))


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96 and u.GetSystemMetrics(80) == 1
    size = (u.GetSystemMetrics(0), u.GetSystemMetrics(1))
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1360, 830, 0x14))
    if opt.upgrade:
        assert waitproc(start("--upgrade", str(opt.upgrade)).hp, 60000) == 0
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.8)

    def pane():
        return next(
            (
                h
                for name, h in children(main).items()
                if "远程协助" in name and parent(h) == main and showing(h)
            ),
            None,
        )

    def full():
        matches = []

        def find(h, _):
            if showing(h) and pid(h) == pid(view):
                label = c.create_unicode_buffer(128)
                u.GetWindowTextW(h, label, len(label))
                if label.value == TITLE:
                    matches.append(h)
            return True

        u.EnumWindows(c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)(find), 0)
        assert len(matches) <= 1
        return next(iter(matches), None)

    def key(h, code):
        for msg, flag in ((0x100, 1), (0x101, 0xC0000001)):
            expect(u.PostMessageW(h, msg, code, flag))
        time.sleep(0.35)

    def visible_image(h, gray=None):
        if not h:
            return False
        im = capture(h)
        if not im:
            return False
        r, g, b = im.getpixel((im.width * 2 // 5, im.height // 2))[:3]
        if gray is not None:
            return all(abs(n - gray) <= 2 for n in (r, g, b))
        return all(105 <= n <= 135 for n in (r, g, b))

    def toolbar_hidden(h):
        # The synthetic top left tile is teal. The floating toolbar covers
        # this point until it retracts, and again on edge hover.
        r, g, b = capture(h).getpixel((12, 8))[:3]
        return g > r + 50 and b > r + 50

    def verify_full(expected=None):
        wait(
            lambda: full() and box(full()) == size and visible_image(full(), expected),
            "monitor-sized remote desktop",
            10,
        )
        h = full()
        rect = w.RECT()
        expect(get_rect(h, c.byref(rect)))
        assert (rect.left, rect.top, rect.right, rect.bottom) == (0, 0, *size)
        assert not parent(h)
        assert pane() == view
        return h

    def switch_tier(h, x, y, gray, name):
        point(h, x, y)
        try:
            wait(lambda: visible_image(h, gray), f"decoded {name} frame", 8)
        except RuntimeError:
            shot(h, name + "-failure")
            raise
        shot(h, name)
        print(f"PASS decoded {name} desktop", flush=True)

    with tempfile.TemporaryDirectory(prefix="dj-assist-") as tmp:
        base = Path(tmp)
        env = dict(os.environ, DJ_ASSIST_FIXTURE=tmp, LOCALAPPDATA=tmp, APPDATA=tmp)
        proc = subprocess.Popen(
            [
                str(opt.fixture),
                "desktop_view_fixture",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ],
            cwd=tmp,
            env=env,
            creationflags=subprocess.CREATE_NO_WINDOW,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
        try:
            wait(lambda: (base / "fixture.json").exists(), "synthetic peer", 15)
            fixture = json.loads((base / "fixture.json").read_bytes())
            addr = urlsplit(fixture["url"])
            assert addr.hostname == "127.0.0.1"
            fixture_config(root, profile, addr.port)
            start("--open", "remote-assist")
            wait(pane, "viewer", 40)
            view = pane()
            time.sleep(0.9)
            im = capture(view)
            ink = [
                (x, y)
                for y in range(65, 320)
                for x in range(im.width)
                for r, g, b in [im.getpixel((x, y))[:3]]
                if g > r + 45 and g > b + 12
            ]
            assert len(ink) > 800
            point(view, *(sum(p[i] for p in ink) // len(ink) for i in (0, 1)))

            def online():
                image = capture(view)
                if image is None:
                    return False
                r, g, b = image.getpixel((645, 341))[:3]
                return g > r + 45 and g > b + 12

            wait(online, "signed peer registered", 15)
            time.sleep(0.45)
            for name, y in [("peer", 172), ("code", 240)]:
                point(view, 695, y)
                time.sleep(0.45)
                ping(view)
                type_in(view, fixture[name])
                ping(view)
                time.sleep(0.25)
            point(view, 770, 338)
            try:
                wait(lambda: visible_image(view, 120), "remote test image", 25)
            except RuntimeError:
                shot(view, "connection-failure")
                if proc.poll() is not None:
                    print(proc.communicate()[0].decode(errors="replace"), flush=True)
                raise
            shot(view, "viewer")
            print("Signed plugin received synthetic video", box(view), flush=True)
            if not opt.baseline:
                point(view, 305, 22)
                time.sleep(0.65)
                shot(view, "quality")
                for x, gray, name in ((1036, 108, "2K"), (1077, 132, "4K")):
                    switch_tier(view, x, 226, gray, name)
                point(view, 305, 22)
                time.sleep(0.25)
            point(view, 135, 21)
            time.sleep(0.75)
            if opt.baseline:
                assert not full() and box(view) != size
                shot(main, "embedded-before")
                print("Baseline F11 remained embedded", box(view), size, flush=True)
                (base / "finish").touch()
            else:
                h = verify_full(132)
                shot(h, "fullscreen")
                wait(lambda: toolbar_hidden(h), "toolbar retracts", 6)
                shot(h, "unobstructed")
                expect(u.PostMessageW(h, 0x200, 0, (2 << 16) | 650))
                wait(lambda: not toolbar_hidden(h), "top edge restores controls", 5)
                point(h, 287, 22)
                time.sleep(0.45)
                shot(h, "full-quality")
                switch_tier(h, size[0] - 155, 139, 120, "full-1080p")
                key(h, 27)
                wait(
                    lambda: not full() and pane() == view and visible_image(view),
                    "Esc restores viewer",
                )
                shot(view, "restored")
                point(view, 300, 22)
                time.sleep(0.45)
                switch_tier(view, 1036, 226, 108, "after-esc-2K")
                point(view, 300, 22)
                time.sleep(0.3)
                key(view, 122)
                h = verify_full(108)
                key(h, 122)
                wait(
                    lambda: not full() and pane() == view and visible_image(view),
                    "F11 restores viewer",
                )
                point(view, 300, 22)
                time.sleep(0.45)
                switch_tier(view, 1077, 226, 132, "after-f11-4K")
                point(view, 300, 22)
                time.sleep(0.3)
                point(view, 135, 21)
                verify_full(132)
                (base / "finish").touch()
                wait(
                    lambda: not full() and pane() == view,
                    "disconnect restores original window",
                )
                print(
                    "PASS fullscreen by button and F11, Esc, F11 and remote disconnect",
                    size,
                    flush=True,
                )
            result = proc.communicate(timeout=12)[0].decode(errors="replace")
            print(result, flush=True)
            assert proc.returncode == 0
            if not opt.baseline:
                for tier in (2, 3, 4):
                    assert f"accepted fps 30 tier {tier}" in result
            expect(u.PostMessageW(view, 0x10, 0, 0))
            wait(lambda: not u.IsWindow(view), "close the viewer before cleanup", 12)
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("core", type=Path)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--screens", required=True, type=Path)
    parser.add_argument("--upgrade", type=Path)
    parser.add_argument("--baseline", action="store_true")
    opt = parser.parse_args()
    opt.fixture = opt.fixture.resolve(strict=True)
    if opt.upgrade:
        opt.upgrade = opt.upgrade.resolve(strict=True)
    opt.screens = opt.screens.resolve()
    opt.screens.mkdir(parents=True, exist_ok=False)
    sys.argv[:] = [__file__, str(opt.core), "--screens", str(opt.screens)]
    demo(opt.core.resolve(strict=True), [], opt.screens, scenario, ("--center",))
