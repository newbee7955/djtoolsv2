"""Minimum host window at 96 DPI, using only run.py's private desktop and synthetic KB."""

import argparse
import ctypes as c
import json
import time
from pathlib import Path

from knowledge14 import seed
from run import B, H, demo, expect, fn, u, w, wait
from tabs import capture, children, parent, ping, point, showing, type_in


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96 and profile.startswith("perf-")
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    ids = sorted(apps, key=lambda p: apps[p]["current"]["order"])

    def size(wide=False):
        width, height = (1420, 870) if wide else (960, 540)
        expect(resize(main, 0, 0, 0, width, height, 0x14))
        time.sleep(0.5)

    def font(n, dark=False):
        tmp = root / "review.tmp"
        spec = {
            "version": 1,
            "base": "dark" if dark else "light",
            "density": "relaxed" if n > 14 else "normal",
            "font_size": n,
            "radius": 8,
            "colors": {},
        }
        tmp.write_text(json.dumps({"active": spec, "saved": []}), encoding="utf8")
        tmp.replace(root / "theme.json")
        time.sleep(1.25)

    def tab(p):
        name = apps[p]["current"]["title"]
        expect(u.PostMessageW(main, 0x111, 1001 + ids.index(p) * 10, 0))

        def active():
            return next(
                (
                    h
                    for title, h in children(main).items()
                    if name in title and parent(h) == main and showing(h)
                ),
                None,
            )

        wait(active, p, 35)
        time.sleep(1.45)
        return active()

    def snap(h, n):
        time.sleep(0.6)
        ping(h)
        image = capture(h)
        assert image and image.getcolors(30) is None
        image.save(screens / (n + ".png"))
        print(n, image.size, flush=True)
        return image.convert("RGB")

    def primary_bottom(im):
        # Bottom-right of the pane contains a solid primary send control.
        area = im.crop((im.width - 125, im.height - 176, im.width, im.height - 42))
        return (
            sum(
                n
                for n, (r, g, b) in area.getcolors(area.width * area.height)
                if g > 85 and g - r > 50 and g - b > 10
            )
            > 680
        )

    size(True)
    h = tab("knowledge-base")
    seed(root, profile)
    point(h, 222, 22)
    time.sleep(0.65)
    size()
    snap(h, "normal14")
    font(18)
    first = snap(h, "normal18")
    snap(main, "host")
    font(18, True)
    snap(h, "records-dark")
    size(True)
    font(14)
    point(h, 278, 222)
    time.sleep(0.55)
    point(h, 583, 171)
    review = snap(h, "actions-wide")
    if not args.baseline:
        # A short review toolbar must not reserve the full scrolling height
        # of a long panel. The selected record should start near the toolbar.
        first_record = review.crop((260, 289, 1170, 410))
        tinted = sum(
            n for n, (r, g, b) in first_record.getcolors(first_record.width * first_record.height)
            if 210 <= r < 234 and g >= r + 10 and g > b > r
        )
        assert tinted > 20000, "review toolbar pushed the selected record below the fold"
    size()
    snap(h, "actions-small")
    font(18)
    actions = snap(h, "actions-largefont")
    if not args.baseline:
        point(h, 256, 187)
        menu = snap(h, "actions-menu")
        for msg, lp in ((0x100, 1), (0x101, 0xC0000001)):
            expect(u.PostMessageW(h, msg, 0x1B, lp))
        time.sleep(0.35)
        restored = snap(h, "actions-return")
        box = (150, 224, 450, 361)
        assert menu.crop(box).tobytes() != actions.crop(box).tobytes(), "menu missing"
        assert menu.crop(box).tobytes() != restored.crop(box).tobytes(), (
            "Esc did not dismiss"
        )
    size(True)
    font(14)
    point(h, 136, 22)
    time.sleep(0.6)
    size()
    snap(h, "ask14")
    font(18)
    ask = snap(h, "ask-narrow")
    point(h, *((298, 177) if args.baseline else (63, 125)))
    filtered = snap(h, "askfilter18")
    if not args.baseline:
        point(h, 150, 332)
        type_in(h, "draft 123")
        with_draft = snap(h, "ask-draft")
        point(h, 65, 127)
        collapsed = snap(h, "ask-return")
        draft_area = (24, 321, 84, 347)
        assert (
            with_draft.crop(draft_area).tobytes() != filtered.crop(draft_area).tobytes()
        )
        assert (
            collapsed.crop(draft_area).tobytes()
            == with_draft.crop(draft_area).tobytes()
        )
    dev = tab("dev-toys")
    editor = snap(dev, "dev18")
    if not args.baseline:
        point(dev, 298, 325)
        point(dev, 507, 32)
        result = snap(dev, "dev-result")
        area = (473, 118, 705, 305)
        assert result.crop(area).tobytes() != editor.crop(area).tobytes()
        point(dev, 344, 323)
        point(dev, 510, 32)
        tabs = snap(dev, "dev-tabs")
        assert tabs.crop(area).tobytes() != result.crop(area).tobytes()
        point(dev, 257, 324)
    font(14)
    snap(dev, "dev14")
    font(18)
    for app in ["file-workspace", "drop-shelf", "settings"]:
        pane = tab(app)
        original = snap(pane, "fs18-" + app)
        if not args.baseline and app == "drop-shelf":
            point(pane, 303, 150)
            expect(u.PostMessageW(pane, 0x200, 0, (76 << 16) | 545))
            referenced = snap(pane, "stash-reference")
            point(pane, 193, 152)
            expect(u.PostMessageW(pane, 0x200, 0, (76 << 16) | 545))
            copied = snap(pane, "stash-copy")
            mode = (157, 139, 231, 162)
            assert original.crop(mode).tobytes() != referenced.crop(mode).tobytes()
            assert original.crop(mode).tobytes() == copied.crop(mode).tobytes()
    # The first synthetic article is a pending review with an amber badge.
    article = first.crop((first.width // 2, 185, first.width, first.height - 50))
    # Match the default warning text exactly. ClearType fringes can look amber too.
    amber = sum(
        n
        for n, rgb in article.getcolors(article.width * article.height)
        if rgb == (148, 83, 9)
    )
    print(
        "pending badge",
        amber,
        "send buttons",
        primary_bottom(ask),
        primary_bottom(filtered),
        flush=True,
    )
    assert first.size == (736, 447)
    assert amber > 25, "no pending article visible at 18 px"
    assert primary_bottom(ask) and primary_bottom(filtered), "send button clipped"
    assert filtered.tobytes() != ask.tobytes(), "filter did not open"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument(
        "--baseline", action="store_true", help="2.0.0 click coordinates"
    )
    args = parser.parse_args()
    screens = args.screens.resolve()
    screens.mkdir(exist_ok=False, parents=True)
    demo(args.core.resolve(strict=True), [], screens, scenario, ("--center",))
