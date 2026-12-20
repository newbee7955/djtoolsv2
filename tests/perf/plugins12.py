"""Preview 12 toolbars on a private desktop, with a newly generated test profile.
No system clipboard access, service activation, accounts or actual screen capture.
"""

import argparse
import ctypes as c
import json
import sys
import time
from pathlib import Path

from run import B, H, demo, expect, find, fn, u, w, wait
from tabs import box, children, parent, ping, point, shot, showing, type_in

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "build/pydeps"))
from PIL import Image, ImageChops


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    rows = sorted(
        (
            slot["current"]
            for slot in json.loads((root / "native-v1/apps.json").read_bytes()).values()
        ),
        key=lambda app: app["order"],
    )
    assert len(rows) in (12,16) and len({r["order"] for r in rows}) == len(rows)

    def choose(app):
        i = next(i for i, r in enumerate(rows) if r["id"] == app)
        start("--open", app)

        def visible():
            return next(
                (
                    h
                    for name, h in children(main).items()
                    if rows[i]["title"] in name and showing(h) and parent(h) == main
                ),
                None,
            )

        wait(visible, app, 50)
        h = visible()
        ping(h)
        assert box(h)[0] >= 1050 and box(h)[1] >= 700, box(h)
        time.sleep(0.9)
        return h

    def snapshot(h, name):
        ping(h)
        time.sleep(0.3)
        (screens / (name + ".png")).unlink(missing_ok=True)
        shot(h, name)
        with Image.open(screens / (name + ".png")) as im:
            assert im.size == box(h)
            assert sum(im.convert("L").histogram()[:160]) > 100, name
            print(name, im.size, "PASS", flush=True)
            return im.copy()

    def changed(a, b):
        assert (
            ImageChops.difference(a, b)
            .convert("L")
            .point(lambda v: 255 if v > 20 else 0)
            .histogram()[255]
            > 500
        )

    def green_button(image, y, low, high):
        # Default green primary buttons have a long unbroken band above the label.
        # Fail closed if the shape is absent. Never guess a screen-capture target.
        px = image.load()
        candidates = []
        for top in range(y - 12, y - 6):
            start = None
            for x in range(low, min(high, image.width)):
                r, g, b = px[x, top]
                if g > 85 and g - r > 48 and g - b > 18:
                    if start is None:
                        start = x
                elif start is not None:
                    if 52 <= x - start <= 172:
                        candidates.append((x - start, (start + x) // 2))
                    start = None
        assert candidates, ("primary button not found", y, low, high)
        return max(candidates)[1], y

    def lan_tabs(image):
        # The first selected tab starts at the left inset. The next two
        # buttons have straight 1px border segments, 34px high. Only click
        # when both pairs are present, well below the start-service button.
        px = image.load()

        def runs(y):
            active = False
            spans = []
            for x in range(78, 385):
                hit = all(abs(a - b) <= 4 for a, b in zip(px[x, y], (216, 227, 222)))
                if hit and not active:
                    begin = x
                if active and not hit and x - begin > 40:
                    spans.append((begin, x))
                active = hit
            return spans

        for top in range(186, 435):
            line = runs(top)
            if len(line) != 2:
                continue
            (a, b), (d, e) = line
            if (
                85 <= a <= 155
                and 70 <= b - a <= 130
                and 42 <= e - d <= 96
                and 8 <= d - b <= 36
            ):
                for h in (32, 33, 34):
                    if runs(top + h) == line:
                        return ((a + b) // 2, top + h // 2), (
                            (d + e) // 2,
                            top + h // 2,
                        )
        raise AssertionError("LAN tabs not detected; inspect lan-off.png")

    def controller(name):
        return find("Doujiao2.Native." + profile + "." + name, None)

    wait(
        lambda: controller("system-services") and controller("knowledge-base"),
        "services",
        40,
    )
    for name in ("clipboard-history", "lan-transfer", "image-editor", "drop-shelf"):
        assert not controller(name), name
    assert not (root / "clipboard-history/index.dat").exists()
    wait(
        lambda: any(
            "知识库" in name and showing(h) for name, h in children(main).items()
        ),
        "initial workspace",
        40,
    )
    clips = choose("clipboard-history")
    first = snapshot(clips, "clipboard")
    point(clips, box(clips)[0] - 192, 33)
    second = snapshot(clips, "retention")
    changed(first, second)
    assert not (root / "clipboard-history/index.dat").exists()
    lan = choose("lan-transfer")
    off = snapshot(lan, "lan-off")
    share, message = lan_tabs(off)
    point(lan, *share)
    shared = snapshot(lan, "lan-shared")
    changed(off, shared)
    point(lan, *message)
    messages = snapshot(lan, "lan-messages")
    changed(shared, messages)
    point(lan, 45, message[1])
    restored = snapshot(lan, "lan-received")
    changed(messages, restored)
    # Narrow workspace must still paint the controls. No network listeners started.
    expect(resize(main, 0, 0, 0, 960, 690, 0x14))
    time.sleep(0.6)
    assert snapshot(lan, "lan-compact").width < off.width
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    time.sleep(0.6)
    editor = choose("image-editor")
    before = snapshot(editor, "picture")
    point(editor, 118, 29)  # New blank canvas, second button in first group
    time.sleep(1.25)
    changed(before, snapshot(editor, "canvas"))
    # Draw a red arrow on the generated canvas then verify its pixels in the
    # original-resolution PNG saved by the controller, not just the preview.
    for message, buttons, x, y in [
        (0x200, 0, 280, 275),
        (0x201, 1, 280, 275),
        (0x200, 1, 420, 325),
        (0x200, 1, 690, 460),
        (0x202, 0, 690, 460),
    ]:
        expect(u.PostMessageW(editor, message, buttons, (y << 16) | x))
        time.sleep(0.1)
    time.sleep(0.8)
    snapshot(editor, "arrow")
    point(editor, *green_button(snapshot(editor, "save-button"), 29, 520, 1080))
    gallery = root / "image-editor/gallery"
    wait(lambda: len(list(gallery.glob("*.png"))) == 1, "no image in gallery", 15)
    with Image.open(next(gallery.glob("*.png"))) as frame:
        assert frame.size == (1920, 1080)
        red = sum(
            n
            for n, (r, g, b) in frame.convert("RGB").getcolors(1 << 20)
            if r > 170 and g < 125 and b < 125
        )
        assert red > 1000, red
    print("draw + verify saved pixels PASS", flush=True)
    expect(resize(main, 0, 0, 0, 960, 690, 0x14))
    time.sleep(0.65)
    assert snapshot(editor, "picture-compact").width < before.width
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    time.sleep(0.65)
    shelf = choose("drop-shelf")
    before = snapshot(shelf, "shelf")
    point(shelf, box(shelf)[0] - 50, 32)

    def floating():
        hwnd = find(None, "豆角 · 文件暂存岛")
        return hwnd if hwnd and showing(hwnd) else None

    wait(lambda: floating() and box(floating())[0] > 280, "drawer did not open", 15)
    drawer = floating()
    snapshot(drawer, "drawer")
    point(shelf, box(shelf)[0] - 50, 32)
    wait(lambda: box(drawer)[0] < 100, "collapsed width", 12)
    snapshot(drawer, "folded")
    point(shelf, box(shelf)[0] - 50, 32)
    wait(lambda: box(drawer)[0] > 280, "expand", 10)
    point(shelf, 195, 135)
    # The private desktop posts WM_CHAR directly. Wait for GPUI to mount
    # the focused input handler before sending the first synthetic character.
    time.sleep(0.4)
    ping(shelf)
    type_in(shelf, "staged-42")
    snapshot(shelf, "typed")
    point(shelf, box(shelf)[0] - 70, 135)
    time.sleep(0.65)
    after = snapshot(shelf, "added")
    changed(before, after)
    files = list((root / "drop-shelf").glob("*/*.txt"))
    assert len(files) == 1 and files[0].read_bytes() == b"staged-42", files
    snapshot(drawer, "shared")
    wait(lambda: box(drawer)[0] < 100, "timed collapse", 10)
    expect(u.PostMessageW(drawer, 0x10, 0, 0))
    wait(lambda: not floating(), "close drawer", 8)
    assert choose("drop-shelf") == shelf
    print(
        "Preview 12 LAN tabs, synthetic canvas, shared drawer and auto-collapse PASS",
        flush=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    args = parser.parse_args()
    args.screens.mkdir(parents=True, exist_ok=True)
    sys.argv[:] = [
        sys.argv[0],
        str(args.core),
        "--screens",
        str(args.screens.resolve()),
    ]
    demo(
        args.core.resolve(),
        [],
        args.screens.resolve(),
        scenario,
        ("--open", "knowledge-base"),
    )
