"""Synthetic list regression on run.py's private desktop. Never touch the OS clipboard.

python -B tests/perf/lists14.py path/to/dj-core.exe --screens build/lists14
"""

import argparse
import base64
import ctypes as c
import hashlib
import io
import json
import os
import sys
import time
from pathlib import Path

from run import B, H, P, demo, expect, fn, k, u, w, wait
from tabs import box, children, parent, ping, point, shot, showing, type_in

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "build/pydeps"))
from PIL import Image

FIRST = (205, 41, 165)
LAST = (28, 85, 235)


def protect(path, value):
    """Match the local profile vault for newly generated records only."""

    class Blob(c.Structure):
        _fields_ = [("length", w.DWORD), ("data", P)]

    def blob(data):
        return Blob(len(data), c.cast(c.c_char_p(data), P))

    plain = json.dumps(value).encode()
    entropy = b"Doujiao2/native-settings/v1"
    crypt = fn(c.WinDLL("crypt32"), "CryptProtectData", B, P, P, P, P, P, w.DWORD, P)
    out = Blob()
    expect(
        crypt(
            c.byref(blob(plain)),
            None,
            c.byref(blob(entropy)),
            None,
            None,
            1,
            c.byref(out),
        )
    )
    try:
        with path.open("xb") as file:
            file.write(c.string_at(out.data, out.length))
    finally:
        fn(k, "LocalFree", P, P)(out.data)


def seed(root, profile):
    assert root == Path(os.environ["LOCALAPPDATA"]) / "Doujiao2/profiles" / profile
    assert profile.startswith("perf-") and root.parents[2].name.startswith("djbench-")
    clips = root / "clipboard-history"
    gallery = root / "image-editor/gallery"
    clips.mkdir(exist_ok=True)
    gallery.mkdir(parents=True, exist_ok=True)
    assert not (clips / "index.dat").exists() and not any(gallery.iterdir())
    records = []
    for i in range(53):
        color = FIRST if i == 0 else LAST if i == 52 else (51, 103 + i, 65)
        image = Image.new("RGB", (96, 70), color)
        buf = io.BytesIO()
        image.save(buf, "PNG")
        data = buf.getvalue()
        key = 100 + i
        protect(clips / f"{key:016x}.dat", base64.b64encode(data).decode())
        item = {
            "id": key,
            "pinned": False,
            "when": int(time.time()) - i,
            "image": True,
            "app": "synthetic",
            "preview": "needle" if i == 52 else f"image {i}",
            "size": len(data),
            "thumbnail": "",
        }
        records.append({"item": item, "hash": hashlib.sha256(data).hexdigest()})
        if i < 22 or i == 52:
            with (gallery / f"DJ-{1000000001000 - i}.png").open("xb") as out:
                out.write(data)
    protect(
        clips / "index.dat",
        {
            "enabled": False,
            "paused_until": 0,
            "days": 0,
            "limit": 300,
            "excluded": [],
            "records": records,
        },
    )


def scenario(start, job, root, profile, win, core, screens):
    manager = win()
    assert u.GetDpiForWindow(manager) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(manager, 0, 0, 0, 1420, 870, 0x14))
    seed(root, profile)
    slots = json.loads((root / "native-v1/apps.json").read_bytes())

    def choose(app):
        title = slots[app]["current"]["title"]
        start("--open", app)

        def current():
            return next(
                (
                    h
                    for name, h in children(manager).items()
                    if title in name and parent(h) == manager and showing(h)
                ),
                None,
            )

        try:
            wait(current, "opening " + app, 18)
        except RuntimeError:
            print(children(manager), flush=True)
            shot(manager, "missing-" + app)
            raise
        h = current()
        ping(h)
        assert u.GetDpiForWindow(h) == 96 and box(h)[0] >= 1050
        time.sleep(0.9)
        return h

    def snapshot(h, name):
        assert showing(h) and parent(h) == manager
        ping(h)
        target = screens / (name + ".png")
        previous = target.stat().st_mtime_ns if target.exists() else None
        shot(h, name)
        assert target.stat().st_mtime_ns != previous
        with Image.open(target) as im:
            assert im.size == box(h)
            return im.convert("RGB")

    def has(im, color):
        # Only count the thumbnail column, away from the host and toolbar.
        pixels = im.crop((0, 100, 155, im.height - 55)).getcolors(200000)
        return (
            sum(
                n
                for n, rgb in pixels
                if max(abs(a - b) for a, b in zip(rgb, color)) < 10
            )
            > 700
        )

    def check(h, name, color):
        def painted():
            frame = snapshot(h, name)
            return has(frame, color) and not has(
                frame, LAST if color == FIRST else FIRST
            )

        wait(painted, "missing synthetic thumbnail " + name, 8)
        print(name, "PASS", flush=True)

    def scroll(h, name, direction):
        x, y = 395, 475
        pt = w.POINT(x, y)
        expect(fn(u, "ClientToScreen", B, H, c.POINTER(w.POINT))(h, c.byref(pt)))
        expect(u.PostMessageW(h, 0x200, 0, (y << 16) | x))
        color = LAST if direction < 0 else FIRST
        for _ in range(28):
            assert showing(h) and parent(h) == manager
            for _ in range(10):
                expect(
                    u.PostMessageW(
                        h,
                        0x20A,
                        ((direction * 120) & 65535) << 16,
                        (pt.y << 16) | (pt.x & 65535),
                    )
                )
                time.sleep(0.035)
            time.sleep(0.16)
            if has(snapshot(h, name), color):
                check(h, name, color)
                return
        raise AssertionError("list did not reach " + name)

    history = choose("clipboard-history")
    check(history, "clips-first", FIRST)
    scroll(history, "clips-53", -1)
    editor = choose("image-editor")
    toolbar = snapshot(editor, "before-gallery")

    # Fail closed. Only the last outlined button in the empty editor is Gallery.
    def border(x, y):
        return (
            max(abs(a - b) for a, b in zip(toolbar.getpixel((x, y)), (216, 227, 222)))
            <= 5
        )

    edges = [
        x for x in range(520, 642) if sum(border(x, y) for y in range(17, 37)) >= 15
    ]
    assert len(edges) == 2 and 55 <= edges[1] - edges[0] <= 72, edges
    point(editor, sum(edges) // 2, 27)
    check(editor, "gallery-first", FIRST)
    scroll(editor, "gallery-23", -1)
    assert choose("clipboard-history") == history
    check(history, "clips-return", LAST)
    scroll(history, "clips-top", 1)
    # Inject text directly in this offscreen window. Do not use paste or copy.
    point(history, 120, 75)
    time.sleep(0.3)
    type_in(history, "needle")
    time.sleep(0.2)
    expect(u.PostMessageW(history, 0x100, 13, 1))
    expect(u.PostMessageW(history, 0x101, 13, 0xC0000001))
    check(history, "clips-search", LAST)
    assert choose("image-editor") == editor
    check(editor, "gallery-return", LAST)
    scroll(editor, "gallery-top", 1)
    assert choose("clipboard-history") == history
    check(history, "clips-search-preserved", LAST)
    assert len(list((root / "image-editor/gallery").glob("*.png"))) == 23
    print(
        "Synthetic clipboard and gallery batches, search and tab reuse PASS", flush=True
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    args = parser.parse_args()
    screens = args.screens.resolve()
    screens.mkdir(parents=True, exist_ok=True)
    sys.argv[:] = [sys.argv[0], str(args.core), "--screens", str(screens)]
    demo(args.core.resolve(strict=True), [], screens, scenario, ("--center",))
