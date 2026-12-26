"""Real native Markdown interactions, restricted to run.py's synthetic profile and private desktop."""

import argparse
import ctypes as c
import json
import sys
import time
from pathlib import Path

from PIL import Image, ImageChops
from run import B, H, demo, expect, fn, u, w, wait, waitproc
from tabs import (
    capture,
    children,
    parent,
    ping,
    point,
    shot,
    showing,
    studio_idle,
    type_in,
)


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert profile.startswith("perf-") and u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    if options.upgrade:
        assert (
            waitproc(
                start("--upgrade", str(options.upgrade.resolve(strict=True))).hp, 60000
            )
            == 0
        )
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.8)
    assert json.loads((root / "native-v1/apps.json").read_bytes())["markdown-editor"][
        "current"
    ]["version"] in ("2.9.2", "2.10.0", "2.10.1")
    docs = root / "documents"
    (docs / "a-notes").mkdir()
    (docs / "a-notes" / "my-first-file.md").write_text("test", encoding="utf8")
    start("--open", "markdown-editor")

    def pane():
        return next(
            (
                h
                for text, h in children(main).items()
                if "Markdown" in text and showing(h) and parent(h) == main
            ),
            None,
        )

    wait(pane, "markdown", 30)
    h = pane()

    def snap(name):
        time.sleep(0.45)
        ping(h)
        shot(h, name)

    def changed(a, b, region, threshold=220):
        with (
            Image.open(screens / (a + ".png")) as first,
            Image.open(screens / (b + ".png")) as second,
        ):
            diff = ImageChops.difference(
                first.crop(region).convert("RGB"), second.crop(region).convert("RGB")
            ).convert("L")
            assert sum(diff.histogram()[22:]) > threshold, (a, b, region)

    def key(code):
        for msg, lp in ((0x100, 1), (0x101, 0xC0000001)):
            expect(u.PostMessageW(h, msg, code, lp))
        time.sleep(0.25)

    def open_note_form():
        # WM_CHAR sent directly to the window before the first form frame
        # can still reach the previous editor. Wait for the actual create
        # action below the name field on the 96 DPI compact sidebar.
        point(h, 46, 104)

        def visible():
            frame = capture(h)
            if frame is None:
                return False
            r, g, b = frame.getpixel((28, 255))[:3]
            return g > r + 75 and g > b + 15

        wait(visible, "new note form", 6)

    snap("library")
    point(h, 855, 90)
    type_in(h, "119")
    snap("filtered")
    changed("library", "filtered", (20, 155, 1120, 632), 1000)
    key(13)
    wait(lambda: studio_idle(h), "document still opening", 10)
    snap("edit")
    changed("filtered", "edit", (25, 79, 1160, 590), 2000)
    point(h, 42, 70)
    snap("sidebar")
    expect(resize(main, 0, 0, 0, 990, 594, 0x14))
    snap("compact")
    key(27)
    key(27)
    snap("closed")
    point(h, 37, 67)
    snap("docs-open")
    changed("closed", "docs-open", (13, 94, 278, 425), 420)
    open_note_form()
    type_in(h, "aborted15")
    key(27)
    snap("cancelled")
    assert not (docs / "aborted15.md").exists()
    open_note_form()
    snap("create")
    type_in(h, "sample15")
    key(13)
    snap("created")
    doc = docs / "sample15.md"
    assert doc.is_file(), sorted(x.name for x in docs.glob("*sample*"))
    point(h, 55, 152)
    type_in(h, "sample-text")
    snap("edited")
    point(h, 734, 26)

    def saved():
        # The atomic save can temporarily lock the destination. Never
        # issue another save or count a locked file as a successful write.
        try:
            return "sample-text" in doc.read_text(encoding="utf8")
        except PermissionError:
            return False

    wait(saved, "save", 5)
    wait(lambda: studio_idle(h), "save still processing", 10)
    snap("saved")
    point(h, 76, 29)
    snap("rename")
    type_in(h, "renamed15")
    key(13)
    renamed = docs / "renamed15.md"
    snap("renamed")
    assert renamed.is_file() and not doc.exists()
    assert "sample-text" in renamed.read_text(encoding="utf8")
    point(h, 38, 67)
    snap("renamed-sidebar")
    point(h, 261, 240)
    snap("menu")
    changed("renamed-sidebar", "menu", (145, 251, 285, 339))
    key(27)
    for msg, flag in [(0x200, 0), (0x204, 2), (0x205, 0)]:
        expect(u.PostMessageW(h, msg, flag, (240 << 16) | 100))
        time.sleep(0.05)
    snap("right-menu")
    changed("renamed-sidebar", "right-menu", (96, 243, 229, 323))
    # The first row is the synthetic a-notes directory. A destructive action must only ask.
    point(h, 152, 284)
    snap("confirm-trash")
    changed("renamed-sidebar", "confirm-trash", (304, 69, 699, 377), 3000)
    key(27)
    assert (docs / "a-notes" / "my-first-file.md").read_text(encoding="utf8") == "test"
    point(h, 74, 240)
    snap("subfolder")
    changed("renamed-sidebar", "subfolder", (17, 164, 280, 446), 850)
    open_note_form()
    type_in(h, "nested15")
    key(13)
    snap("nested-note")
    assert (docs / "a-notes" / "nested15.md").is_file()
    assert renamed.read_text(encoding="utf8").strip() == "sample-text"
    print(
        "Markdown document search, create, edit, save, rename, both menus, cancel and subfolder PASS",
        flush=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--upgrade", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    options = parser.parse_args()
    options.screens.mkdir(exist_ok=False, parents=True)
    sys.argv[:] = [
        sys.argv[0],
        str(options.core),
        "--screens",
        str(options.screens.resolve()),
    ]
    demo(options.core.resolve(), [], options.screens.resolve(), scenario, ("--center",))
