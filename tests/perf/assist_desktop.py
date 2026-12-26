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
from run import B, H, P, demo, expect, fn, k, u, w, wait, waitproc
from tabs import (
    box,
    capture,
    children,
    parent,
    pid,
    ping,
    point,
    shot,
    showing,
    type_in,
)

TITLE = "豆角 · 远程桌面"
get_rect = fn(u, "GetWindowRect", B, H, c.POINTER(w.RECT))


def sample_motion(view):
    """Observe a changing fixture pixel in the viewer, not a controller counter.

    PrintWindow sampling itself takes time. Missed presentations make this a
    lower bound on visible updates rather than an FPS or latency guarantee.
    """
    width, height = box(view)
    assert (width, height) == (1136, 739)
    g = c.WinDLL("gdi32")
    src = expect(fn(u, "GetDC", H, H)(view))
    dc = expect(fn(g, "CreateCompatibleDC", H, H)(src))
    bmp = expect(
        fn(g, "CreateCompatibleBitmap", H, H, c.c_int, c.c_int)(src, width, height)
    )
    select = fn(g, "SelectObject", H, H, H)
    old = select(dc, bmp)
    paint = fn(u, "PrintWindow", B, H, H, w.UINT)
    pixel = fn(g, "GetPixel", w.DWORD, H, c.c_int, c.c_int)
    samples = changes = 0
    last = None
    start = time.perf_counter()
    try:
        while time.perf_counter() - start < 3:
            expect(paint(view, dc, 3))
            rgb = pixel(dc, 137, 174)
            assert rgb != 0xFFFFFFFF
            gray = rgb & 255
            if last is not None and abs(gray - last) >= 4:
                changes += 1
            last = gray
            samples += 1
            time.sleep(0.002)
        elapsed = time.perf_counter() - start
        print(
            f"Viewer patch changed {changes} times in {elapsed:.3f}s, {samples} samples",
            flush=True,
        )
        assert changes > 12, "static or stalled video"
    finally:
        select(dc, old)
        fn(g, "DeleteObject", B, H)(bmp)
        fn(g, "DeleteDC", B, H)(dc)
        fn(u, "ReleaseDC", c.c_int, H, H)(view, src)


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96 and u.GetSystemMetrics(80) == 1
    size = (u.GetSystemMetrics(0), u.GetSystemMetrics(1))
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1360, 830, 0x14))
    if opt.upgrade:
        upgrade = start("--upgrade", str(opt.upgrade))
        assert waitproc(upgrade.hp, 60000) == 0
        code = w.DWORD()
        expect(fn(k, "GetExitCodeProcess", B, H, P)(upgrade.hp, c.byref(code)))
        assert code.value == 0, code.value
        version = json.loads((root / "native-v1/apps.json").read_bytes())[
            "remote-assist"
        ]["current"]["version"]
        assert opt.upgrade.stem == "remote-assist-" + version
        print("Verified signed plugin", version, flush=True)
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

    def cleared_image(h):
        im = capture(h)
        if not im:
            return False
        # Both interior tiles must be gone. Failed screenshots and the
        # centered waiting label are not evidence of a successful clear.
        for x in (im.width // 4, im.width * 3 // 4):
            if all(105 <= n <= 135 for n in im.getpixel((x, im.height // 2))[:3]):
                return False
        return True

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
            if opt.codec:
                point(view, 303, 259)
                time.sleep(0.5)
                # Drive the signed plugin's actual preferences from a fresh profile.
                point(view, {"H264": 379, "H265": 476, "Jpeg": 575}[opt.codec], 601)
                time.sleep(0.4)
                if opt.codec != "Jpeg":
                    point(view, {30: 505, 45: 550, 60: 598}[opt.fps], 567)
                    time.sleep(0.4)
                shot(view, "settings")
                point(view, 303, 259)
                time.sleep(0.4)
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
            if opt.codec:
                time.sleep(1.65)
            shot(view, "viewer")
            print("Signed plugin received synthetic video", box(view), flush=True)
            hardware = opt.codec in ("H264", "H265") and not opt.legacy_peer
            if hardware:
                sample_motion(view)
            if not opt.baseline:
                point(view, 305, 22)
                time.sleep(0.65)
                shot(view, "quality")
                if hardware and opt.fps == 60:
                    point(view, 861, 348)
                    time.sleep(0.85)
                    shot(view, "45fps")
                    point(view, 908, 348)
                    time.sleep(0.85)
                    shot(view, "60fps")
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
                h = verify_full(132)
                if opt.fallback:
                    (base / "fallback").touch()
                    wait(lambda: full() == h and cleared_image(h), "clear old video", 8)
                    time.sleep(0.4)
                    assert full() == h and cleared_image(h), "stale video returned"
                    shot(h, "waiting-for-jpeg")
                    (base / "resume").touch()
                    assert verify_full(132) == h, "fallback replaced the session window"
                    shot(h, "restored-jpeg")
                    print("PASS delayed JPEG fallback in the same window", flush=True)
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
                rate = (
                    30
                    if not opt.codec or opt.legacy_peer or opt.codec == "Jpeg"
                    else opt.fps
                )
                if hardware and opt.fps == 60:
                    assert "accepted fps 45 tier 2" in result, result
                for tier in (2, 3, 4):
                    assert f"accepted fps {rate} tier {tier}" in result, result
                if opt.codec and not opt.legacy_peer:
                    expected = {
                        "H264": "Some(Avc)",
                        "H265": "Some(Hevc)",
                        "Jpeg": "None",
                    }[opt.codec]
                    assert "codec " + expected in result, result
                    if opt.fallback:
                        assert result.count("codec None") == 1, result
                    elif opt.codec != "Jpeg":
                        assert "codec None" not in result, result
            # Closing the HWND precedes exit of the independent GPUI process.
            # Let it finish so the subsequent tray exit cannot race its cleanup.
            window_process = expect(
                fn(k, "OpenProcess", H, w.DWORD, B, w.DWORD)(0x100000, False, pid(view))
            )
            try:
                expect(u.PostMessageW(view, 0x10, 0, 0))
                wait(
                    lambda: not u.IsWindow(view), "close the viewer before cleanup", 12
                )
                assert waitproc(window_process, 12000) == 0, (
                    "viewer process still running"
                )
                ping(main)
            finally:
                fn(k, "CloseHandle", B, H)(window_process)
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
    parser.add_argument("--codec", choices=("H264", "H265", "Jpeg"))
    parser.add_argument("--fps", type=int, choices=(30, 45, 60), default=60)
    parser.add_argument(
        "--legacy-peer",
        action="store_true",
        help="Use a previous release's fixture executable",
    )
    parser.add_argument(
        "--fallback", action="store_true", help="Delay JPEG after hardware fallback"
    )
    opt = parser.parse_args()
    if opt.fallback and (
        opt.legacy_peer or opt.baseline or opt.codec not in ("H264", "H265")
    ):
        parser.error("--fallback requires a current H264 or H265 fixture")
    opt.fixture = opt.fixture.resolve(strict=True)
    if opt.upgrade:
        opt.upgrade = opt.upgrade.resolve(strict=True)
    opt.screens = opt.screens.resolve()
    opt.screens.mkdir(parents=True, exist_ok=False)
    sys.argv[:] = [__file__, str(opt.core), "--screens", str(opt.screens)]
    demo(opt.core.resolve(strict=True), [], opt.screens, scenario, ("--center",))
