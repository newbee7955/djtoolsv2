"""Drive the isolated screenshot fixture. Never send snip to a production build."""

import hashlib
import json
import sys
import time
from pathlib import Path

from PIL import Image
from rail12 import dpi, drag, message, mouse
from run import demo, find, wait
from tabs import box, children, control, parent, pid, ping, shot, showing, type_in


def exercise(start, job, root, profile, win, core, samples):
    main = win()
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    ids = sorted(apps, key=lambda s: apps[s]["current"]["order"])
    editor = "image-editor"

    def open_tab(app):
        message(main, 0x111, 1001 + ids.index(app) * 10)

    def view(app):
        return next(
            (
                h
                for name, h in children(main).items()
                if apps[app]["current"]["title"] in name
            ),
            None,
        )

    def visible(app):
        return view(app) and showing(view(app))

    def ready(app):
        wait(lambda: visible(app), "missing " + app, 45)
        ping(view(app))
        return view(app)

    copied = root / "SIMULATED-SNIP.png"
    saved = root / "SIMULATED-SAVE.png"

    def key(h, n):
        if isinstance(n, str):
            n = ord(n)
        message(h, 0x100, n, 1)
        if showing(h):
            message(h, 0x101, n, 1)
        if showing(h):
            ping(h)
        time.sleep(0.12)

    def overlay():
        def current():
            return find(None, "豆角 · 截图标注")

        wait(lambda: current() and showing(current()), "capture overlay", 24)
        h = current()
        time.sleep(0.45)
        ping(h)
        print("overlay", box(h), dpi(h), flush=True)
        assert box(h) == (1200, 760)
        return h

    def close(h):
        wait(lambda: not showing(h), "overlay stayed open", 8)

    def select(h):
        drag(h, 100, 90, 900, 510)
        time.sleep(0.28)

    def click(h, x, y):
        mouse(h, 0x200, x, y)
        mouse(h, 0x201, x, y, True)
        mouse(h, 0x202, x, y)
        time.sleep(0.22)

    wait(lambda: showing(control(main, 100)), "rail")
    first = "file-workspace"
    open_tab(first)
    src = ready(first)
    assert not view(editor)
    controller = find("Doujiao2.Native." + profile + "." + first, None)
    assert controller
    message(main, 0x8000 + 101, src, main)
    time.sleep(0.3)
    assert not view(editor), "accepted an unrelated controller"
    # Exact message from the shared dock after app-local key matching.
    message(main, 0x8000 + 101, src, controller)
    wait(lambda: view(editor), "cold start hidden image editor", 25)
    time.sleep(0.23)
    assert visible(first) and not visible(editor), "stole selection before snip"
    h = view(editor)
    proc = pid(h)
    cap = overlay()
    assert visible(first) and not visible(editor)
    message(main, 0x8000 + 101, src, controller)
    time.sleep(0.4)
    assert find(None, "豆角 · 截图标注") == cap
    shot(cap, "cold")
    select(cap)
    shot(cap, "selection")
    drag(cap, 145, 146, 340, 310)
    key(cap, "A")
    drag(cap, 566, 196, 395, 248)
    key(cap, "P")
    drag(cap, 205, 379, 358, 435)
    key(cap, "M")
    drag(cap, 660, 125, 849, 260)
    key(cap, "T")
    click(cap, 488, 342)
    type_in(cap, "豆角 2.0")
    time.sleep(0.25)
    shot(cap, "text-input")
    key(cap, 13)
    time.sleep(0.35)
    shot(cap, "annotated")
    assert not copied.exists()
    key(cap, 13)
    close(cap)
    assert ready(editor) == h and pid(h) == proc
    time.sleep(0.45)
    shot(h, "editor")
    click(h, 810, 25)  # save in this disposable gallery before testing exit
    time.sleep(0.6)
    assert copied.exists()
    image = Image.open(copied).convert("RGB")
    image.save(Path(sys.argv[3]) / "output.png")
    print("result", image.size, flush=True)
    assert image.size == (800, 420)
    red = (235, 60, 57)
    for name, region in {
        "rect": (40, 55, 51, 220),
        "arrow": (285, 103, 443, 188),
        "pen": (90, 272, 276, 371),
        "text": (375, 241, 630, 313),
    }.items():
        count = sum(p == red for p in image.crop(region).get_flattened_data())
        assert count > 16, (name, count)
    assert len(set(image.crop((562, 38, 571, 47)).get_flattened_data())) == 1, "mosaic"
    print(
        "cold start, rectangle / arrow / pen / mosaic / text, cropped pixels PASS",
        flush=True,
    )
    previous = copied.read_bytes()
    other = "lan-transfer"
    open_tab(other)
    ready(other)
    message(main, 0x104, 65, (1 << 29) | 1)
    cap = overlay()
    assert visible(other) and not visible(editor)
    select(cap)
    drag(cap, 200, 135, 558, 282)
    key(cap, 27)
    close(cap)
    assert visible(other) and pid(h) == proc and copied.read_bytes() == previous
    print(
        "Alt+A after switching tabs, Escape preserves previous copy and focus PASS",
        flush=True,
    )

    def warm():
        message(main, 0x104, 65, (1 << 29) | 1)
        cap = overlay()
        assert visible(other) and not visible(editor) and pid(h) == proc
        return cap

    cap = warm()
    select(cap)
    click(cap, 403, 544)  # choose arrow on the floating bar
    drag(cap, 552, 170, 276, 244)
    time.sleep(0.6)
    click(cap, 752, 544)  # undo
    time.sleep(0.4)
    shot(cap, "undo")
    click(cap, 850, 544)  # redo
    time.sleep(0.4)
    shot(cap, "redo")
    click(cap, 565, 583)  # save only
    close(cap)
    assert visible(other) and saved.exists() and copied.read_bytes() == previous
    assert Image.open(saved).size == (800, 420)
    assert Image.open(saved).convert("RGB").getpixel((314, 117)) == red
    assert Image.open(Path(sys.argv[3]) / "undo.png").getpixel((414, 207)) != red
    print("floating toolbar selection, undo, redo and PNG-only export PASS", flush=True)
    cap = warm()
    select(cap)
    drag(cap, 900, 510, 820, 460)
    shot(cap, "resize")
    click(cap, 623, 534)
    close(cap)
    assert visible(other) and Image.open(copied).size == (720, 370)
    print("resize and copy-only preserve active tab PASS", flush=True)
    cap = warm()
    select(cap)
    key(cap, 0x72)
    close(cap)
    pin = find(None, "豆角 · 截图贴图")
    assert pin and box(pin) == (800, 420)
    shot(pin, "pin")
    mouse(pin, 0x204, 24, 24)
    close(pin)
    print("F3 pin and dismiss PASS", flush=True)
    cap = warm()
    key(cap, 32)
    shot(cap, "full")
    key(cap, 13)
    close(cap)
    assert ready(editor) == h
    time.sleep(0.5)
    assert Image.open(copied).size == (1200, 760)
    shot(h, "replace")
    key(h, 27)
    time.sleep(0.4)
    shot(h, "preserved")
    assert Image.open(Path(sys.argv[3]) / "preserved.png").getpixel((243, 320)) == red
    print("full screen and decline replacement preserve canvas PASS", flush=True)
    click(h, 373, 27)
    cap = overlay()
    shot(cap, "full-button")
    key(cap, 27)
    close(cap)
    wait(lambda: showing(h) and visible(editor), "restore editor")
    time.sleep(0.6)
    click(h, 264, 27)
    cap = overlay()
    mouse(cap, 0x200, 144, 90)
    time.sleep(0.28)
    shot(cap, "picker")
    key(cap, "C")
    close(cap)
    value = (root / "SIMULATED-COLOR.txt").read_text()
    assert value == "#245884", value
    print("toolbar full and region capture, color picker PASS", flush=True)
    time.sleep(0.6)
    message(main, 0x111, 12)
    wait(lambda: parent(h) and parent(h) != main and showing(h), "float editor")
    frame = parent(h)
    open_tab(first)
    ready(first)
    message(main, 0x8000 + 101, src, controller)
    cap = overlay()
    select(cap)
    key(cap, 27)
    close(cap)
    wait(lambda: showing(h), "restore floating editor")
    assert visible(first) and not view(editor) and parent(h) == frame and pid(h) == proc
    print("floating editor restored PASS", flush=True)


if __name__ == "__main__":
    core = Path(sys.argv[1]).resolve(strict=True)
    mark = (core.parent / "SIMULATED-SNIP").read_text("ascii").strip()
    (package,) = (core.parent / "plugins").glob("image-editor-*.djn")
    data = package.read_bytes()
    if (
        mark.lower() != hashlib.sha256(data).hexdigest()
        or b"SIMULATED-SNIP.png" not in data
    ):
        raise RuntimeError("fixture only")
    if len(sys.argv) > 3:
        Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    demo(core, [], scenario=exercise, launch_args=("--center",))
